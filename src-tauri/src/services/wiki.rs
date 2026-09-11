//! Wiki search + article fetch (docs/SPEC.md §3.4, §8 M3).
//!
//! Two community MediaWiki sites are queried since the official
//! wiki.hypixel.net shut down (SPEC.md §3.4) and neither community wiki
//! fully replaces it. `search_wiki` queries both and interleaves the hits
//! rather than picking one; `get_wiki_article` takes an explicit `source`
//! (from the hit the caller picked) since the same title can exist
//! independently -- and differ -- on each wiki.
//!
//! Deviates from the usual ingest -> db -> services *read* path: like the
//! documented M4a profile fetch, this is on-demand (no poller), so this
//! module calls `ingest::wiki` directly rather than only reading rows a
//! poller already wrote ahead of time. `ingest::wiki` remains the only code
//! that touches the network; this module owns the cache-or-fetch decision
//! and the DB writes.

use thiserror::Error;

use serde::{Deserialize, Serialize};

use crate::db::{now_unix, queries, Db};
use crate::ingest::wiki as ingest_wiki;

/// Article cache TTL, per docs/SPEC.md §3.4: 7 days.
const CACHE_TTL_SECONDS: i64 = 7 * 24 * 60 * 60;
/// MediaWiki search results aren't cached (only article HTML is), so an
/// unreasonably large `limit` from a caller would mean two live, expensive
/// upstream searches -- clamp it the same way `craft::search_recipe_items`
/// and friends clamp their own limits.
const MAX_SEARCH_LIMIT: usize = 50;

#[derive(Debug, Error)]
pub enum WikiServiceError {
    #[error("wiki request failed: {0}")]
    Wiki(#[from] ingest_wiki::WikiError),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("db mutex poisoned")]
    Poisoned,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct WikiHit {
    pub source: String,
    pub source_label: String,
    pub title: String,
    pub snippet: String,
    pub url: String,
    pub data_age_seconds: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct WikiArticle {
    pub source: String,
    pub source_label: String,
    pub title: String,
    pub html: String,
    pub url: String,
    pub data_age_seconds: i32,
    /// Unix seconds of the article's last edit *on the wiki* -- provenance
    /// (CLAUDE.md rule 4), distinct from `data_age_seconds` (our cache
    /// freshness). `f64` per project convention for wire-facing timestamps.
    /// `None` if the wiki's revision-timestamp lookup failed or returned
    /// nothing -- never fabricated.
    pub source_date: Option<f64>,
}

fn source_label(source: &str) -> &'static str {
    match source {
        ingest_wiki::SOURCE_FANDOM => "Fandom",
        ingest_wiki::SOURCE_MCWIKI => "minecraft.wiki",
        _ => "Wiki",
    }
}

fn to_wiki_hit(source: &str, hit: ingest_wiki::SearchHit) -> WikiHit {
    WikiHit {
        source: source.to_string(),
        source_label: source_label(source).to_string(),
        url: ingest_wiki::article_url(source, &hit.title).unwrap_or_default(),
        title: hit.title,
        snippet: hit.snippet,
        // Search is never cached -- always a live result.
        data_age_seconds: 0,
    }
}

/// Interleaves two lists round-robin (a, b, a, b, ...), then whatever's left
/// of the longer one. Keeps a search that's genuinely stronger on one wiki
/// from crowding the other entirely out of a truncated result list.
fn interleave<T>(a: Vec<T>, b: Vec<T>) -> Vec<T> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let mut ai = a.into_iter();
    let mut bi = b.into_iter();
    loop {
        match (ai.next(), bi.next()) {
            (Some(x), Some(y)) => {
                out.push(x);
                out.push(y);
            }
            (Some(x), None) => {
                out.push(x);
                out.extend(ai);
                break;
            }
            (None, Some(y)) => {
                out.push(y);
                out.extend(bi);
                break;
            }
            (None, None) => break,
        }
    }
    out
}

/// Queries both wikis and interleaves their hits, truncated to `limit`
/// total. Each source is asked for up to `limit` of its own hits (not
/// `limit`/2) so the interleave -- not a starved per-source ask -- is what
/// keeps the merged list balanced.
///
/// A single source failing (timeout, that wiki down) doesn't blank the
/// whole result: it's logged and treated as empty, unless *both* fail,
/// which is a genuine "search unavailable" case and returns `Err`.
pub async fn search_wiki(query: &str, limit: usize) -> Result<Vec<WikiHit>, WikiServiceError> {
    let limit = limit.clamp(1, MAX_SEARCH_LIMIT);
    let (fandom_result, mcwiki_result) = tokio::join!(
        ingest_wiki::search(ingest_wiki::SOURCE_FANDOM, query, limit),
        ingest_wiki::search(ingest_wiki::SOURCE_MCWIKI, query, limit),
    );

    // Pattern-matching on the owned pair (rather than `.is_err()` +
    // `.unwrap_err()`) both handles "both failed" and gives each arm below
    // ownership of its own result without re-checking.
    let (fandom_result, mcwiki_result) = match (fandom_result, mcwiki_result) {
        (Err(e), Err(_)) => return Err(e.into()),
        pair => pair,
    };

    let take = |source: &'static str,
                result: Result<Vec<ingest_wiki::SearchHit>, ingest_wiki::WikiError>|
     -> Vec<WikiHit> {
        match result {
            Ok(hits) => hits.into_iter().map(|h| to_wiki_hit(source, h)).collect(),
            Err(e) => {
                tracing::warn!(error = %e, source, "wiki search failed");
                Vec::new()
            }
        }
    };

    let fandom = take(ingest_wiki::SOURCE_FANDOM, fandom_result);
    let mcwiki = take(ingest_wiki::SOURCE_MCWIKI, mcwiki_result);

    Ok(interleave(fandom, mcwiki).into_iter().take(limit).collect())
}

fn to_article(
    source: &str,
    title: &str,
    html: String,
    data_age_seconds: i64,
    source_date: Option<i64>,
) -> WikiArticle {
    WikiArticle {
        source: source.to_string(),
        source_label: source_label(source).to_string(),
        url: ingest_wiki::article_url(source, title).unwrap_or_default(),
        title: title.to_string(),
        html,
        data_age_seconds: data_age_seconds.max(0) as i32,
        source_date: source_date.map(|d| d as f64),
    }
}

/// Cache-or-fetch: serves a fresh (< 7 day) cached row without touching the
/// network; otherwise fetches live and upserts the cache. A live fetch that
/// comes back "page doesn't exist" or fails outright falls back to a stale
/// cached row when one exists, rather than failing the whole panel over a
/// transient outage or a wiki hiccup -- the returned `data_age_seconds`
/// tells the caller honestly how stale that is.
///
/// `Ok(None)` means: no cache entry, and the wiki says the page doesn't
/// exist -- an explicit "no article" result (CLAUDE.md rule 1), not a
/// zeroed-out placeholder.
pub async fn get_wiki_article(
    db: &Db,
    source: &str,
    title: &str,
) -> Result<Option<WikiArticle>, WikiServiceError> {
    let now = now_unix();

    let cached = {
        let conn = db.0.lock().map_err(|_| WikiServiceError::Poisoned)?;
        queries::get_wiki_cache(&conn, source, title)?
    };

    if let Some(row) = &cached {
        if now - row.fetched_at < CACHE_TTL_SECONDS {
            return Ok(Some(to_article(
                source,
                title,
                row.html.clone(),
                now - row.fetched_at,
                row.source_date,
            )));
        }
    }

    match ingest_wiki::fetch_article_html(source, title).await {
        Ok(Some(fetched)) => {
            {
                let conn = db.0.lock().map_err(|_| WikiServiceError::Poisoned)?;
                queries::upsert_wiki_cache(
                    &conn,
                    source,
                    title,
                    &fetched.html,
                    now,
                    fetched.source_date,
                )?;
            }
            Ok(Some(to_article(
                source,
                title,
                fetched.html,
                0,
                fetched.source_date,
            )))
        }
        Ok(None) => Ok(cached.map(|row| {
            to_article(
                source,
                title,
                row.html,
                now - row.fetched_at,
                row.source_date,
            )
        })),
        Err(e) => {
            if let Some(row) = cached {
                tracing::warn!(error = %e, source, title, "wiki fetch failed, serving stale cache");
                return Ok(Some(to_article(
                    source,
                    title,
                    row.html,
                    now - row.fetched_at,
                    row.source_date,
                )));
            }
            Err(e.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_test_db;

    #[test]
    fn interleave_alternates_and_appends_the_remainder() {
        let a = vec!["a1", "a2", "a3"];
        let b = vec!["b1"];
        assert_eq!(interleave(a, b), vec!["a1", "b1", "a2", "a3"]);
    }

    #[test]
    fn interleave_handles_empty_sides() {
        let a: Vec<i32> = vec![];
        let b = vec![1, 2];
        assert_eq!(interleave(a, b), vec![1, 2]);
    }

    #[test]
    fn wiki_cache_round_trips_through_queries() {
        let conn = open_test_db();
        assert!(queries::get_wiki_cache(&conn, "fandom", "Enchanting")
            .unwrap()
            .is_none());

        queries::upsert_wiki_cache(&conn, "fandom", "Enchanting", "<p>hi</p>", 1_000, Some(500))
            .unwrap();
        let row = queries::get_wiki_cache(&conn, "fandom", "Enchanting")
            .unwrap()
            .unwrap();
        assert_eq!(row.html, "<p>hi</p>");
        assert_eq!(row.fetched_at, 1_000);
        assert_eq!(row.source_date, Some(500));

        queries::upsert_wiki_cache(&conn, "fandom", "Enchanting", "<p>updated</p>", 2_000, None)
            .unwrap();
        let row = queries::get_wiki_cache(&conn, "fandom", "Enchanting")
            .unwrap()
            .unwrap();
        assert_eq!(row.html, "<p>updated</p>");
        assert_eq!(row.fetched_at, 2_000);
        assert_eq!(row.source_date, None);
    }

    #[test]
    fn to_article_clamps_negative_age_to_zero() {
        let article = to_article(
            "fandom",
            "Enchanting",
            "<p>hi</p>".to_string(),
            -5,
            Some(123),
        );
        assert_eq!(article.data_age_seconds, 0);
        assert_eq!(article.source_date, Some(123.0));
    }
}
