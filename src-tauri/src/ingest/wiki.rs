//! MediaWiki client for the two community wikis (docs/SPEC.md §3.4, §8 M3).
//!
//! On-demand only -- no poller. `services::wiki` decides when to call these
//! (cache miss/expiry for articles; every call for search, since search
//! results aren't cached). This module is the only place that touches the
//! wiki network.

use std::sync::OnceLock;
use std::time::Duration;

use serde::Deserialize;
use thiserror::Error;

pub const SOURCE_FANDOM: &str = "fandom";
pub const SOURCE_MCWIKI: &str = "mcwiki";

#[derive(Debug, Error)]
pub enum WikiError {
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("unknown wiki source '{0}'")]
    UnknownSource(String),
}

fn api_url(source: &str) -> Result<&'static str, WikiError> {
    match source {
        SOURCE_FANDOM => Ok("https://hypixel-skyblock.fandom.com/api.php"),
        SOURCE_MCWIKI => Ok("https://hypixelskyblock.minecraft.wiki/api.php"),
        other => Err(WikiError::UnknownSource(other.to_string())),
    }
}

/// Human article URL for "open in browser" / display -- not used for API
/// calls, which always go through `api_url`.
pub fn article_url(source: &str, title: &str) -> Result<String, WikiError> {
    let host = match source {
        SOURCE_FANDOM => "hypixel-skyblock.fandom.com",
        SOURCE_MCWIKI => "hypixelskyblock.minecraft.wiki",
        other => return Err(WikiError::UnknownSource(other.to_string())),
    };
    Ok(format!("https://{host}/wiki/{}", title.replace(' ', "_")))
}

fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(crate::ingest::USER_AGENT)
            .timeout(Duration::from_secs(15))
            .build()
            .expect("failed to build reqwest client")
    })
}

// --- search -----------------------------------------------------------

#[derive(Debug)]
pub struct SearchHit {
    pub title: String,
    pub snippet: String,
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    query: Option<SearchQuery>,
}

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    search: Vec<SearchResultItem>,
}

#[derive(Deserialize)]
struct SearchResultItem {
    title: String,
    #[serde(default)]
    snippet: String,
}

/// `action=query&list=search`, per docs/SPEC.md §3.4. `limit` is capped by
/// the caller (`services::wiki`); MediaWiki itself would clamp an
/// unreasonable value anyway, but there's no point asking for more than a
/// sane ceiling.
pub async fn search(source: &str, query: &str, limit: usize) -> Result<Vec<SearchHit>, WikiError> {
    let url = api_url(source)?;
    let limit_str = limit.to_string();
    let resp: SearchResponse = http_client()
        .get(url)
        .query(&[
            ("action", "query"),
            ("list", "search"),
            ("srsearch", query),
            ("srlimit", limit_str.as_str()),
            ("srprop", "snippet"),
            ("format", "json"),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    Ok(resp
        .query
        .map(|q| q.search)
        .unwrap_or_default()
        .into_iter()
        .map(|item| SearchHit {
            title: item.title,
            snippet: strip_snippet_markup(&item.snippet),
        })
        .collect())
}

/// MediaWiki's `srprop=snippet` highlights matches with `<span
/// class="searchmatch">...</span>` and HTML-escapes the surrounding text.
/// The wiki panel shows this as a plain-text preview line, not rendered
/// HTML, so strip tags and unescape the handful of entities MediaWiki
/// actually emits here rather than pulling in a full HTML parser for a
/// one-line snippet.
fn strip_snippet_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for c in input.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

// --- article fetch ------------------------------------------------------

#[derive(Deserialize)]
struct ParseResponse {
    #[serde(default)]
    parse: Option<ParseResult>,
    #[serde(default)]
    error: Option<ApiError>,
}

#[derive(Deserialize)]
struct ParseResult {
    text: ParseText,
}

#[derive(Deserialize)]
struct ParseText {
    #[serde(rename = "*")]
    content: String,
}

#[derive(Deserialize)]
struct ApiError {
    #[allow(dead_code)] // kept for future error-message surfacing, not read yet
    #[serde(default)]
    code: String,
}

/// An article fetch, content plus provenance (CLAUDE.md rule 4).
pub struct FetchedArticle {
    pub html: String,
    /// Unix seconds of the article's last edit on the wiki (MediaWiki
    /// `rvprop=timestamp`) -- distinct from when *we* fetched it.
    /// `None` if the revision-timestamp lookup failed or returned nothing;
    /// never fabricated as "now."
    pub source_date: Option<i64>,
}

async fn fetch_parsed_html(url: &str, title: &str) -> Result<Option<String>, WikiError> {
    let resp: ParseResponse = http_client()
        .get(url)
        .query(&[
            ("action", "parse"),
            ("page", title),
            ("prop", "text"),
            ("format", "json"),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    if resp.error.is_some() {
        return Ok(None);
    }
    Ok(resp.parse.map(|p| p.text.content))
}

#[derive(Deserialize)]
struct RevisionsResponse {
    #[serde(default)]
    query: Option<RevisionsQuery>,
}

#[derive(Deserialize)]
struct RevisionsQuery {
    #[serde(default)]
    pages: Vec<RevisionsPage>,
}

#[derive(Deserialize)]
struct RevisionsPage {
    #[serde(default)]
    revisions: Vec<Revision>,
}

#[derive(Deserialize)]
struct Revision {
    timestamp: String,
}

/// `action=query&prop=revisions&rvprop=timestamp`, `formatversion=2` (a
/// separate, standard core-API call from `action=parse` -- MediaWiki's
/// parse endpoint doesn't return a last-edit timestamp itself). Best-effort:
/// any failure here is the caller's to decide whether to treat as fatal --
/// this fn just reports `Ok(None)` for "no revision info available."
async fn fetch_last_edit_timestamp(url: &str, title: &str) -> Result<Option<i64>, WikiError> {
    let resp: RevisionsResponse = http_client()
        .get(url)
        .query(&[
            ("action", "query"),
            ("titles", title),
            ("prop", "revisions"),
            ("rvprop", "timestamp"),
            ("rvlimit", "1"),
            ("formatversion", "2"),
            ("format", "json"),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let timestamp = resp
        .query
        .map(|q| q.pages)
        .unwrap_or_default()
        .into_iter()
        .next()
        .map(|p| p.revisions)
        .unwrap_or_default()
        .into_iter()
        .next()
        .map(|r| r.timestamp);

    Ok(timestamp.and_then(|t| parse_mediawiki_timestamp(&t)))
}

/// `action=parse&prop=text`, per docs/SPEC.md §3.4, run concurrently with a
/// `rvprop=timestamp` lookup for provenance (CLAUDE.md rule 4). Returns the
/// raw, unsanitized article body HTML (just the `mw-parser-output`
/// fragment, not a full page) -- `services::wiki` owns caching, and the
/// frontend owns DOMPurify sanitization + chrome stripping + link
/// rewriting.
///
/// `Ok(None)` means the wiki reported the page doesn't exist (MediaWiki
/// returns this as a 200 with an `error` object, not an HTTP error status)
/// -- a legitimate "no such article" result, not a failure. Any transport
/// failure or unexpected API error fetching the *content* is `Err`; a
/// failure fetching just the *timestamp* is not fatal to the whole
/// result -- it's logged by the caller and `source_date` comes back `None`.
pub async fn fetch_article_html(
    source: &str,
    title: &str,
) -> Result<Option<FetchedArticle>, WikiError> {
    let url = api_url(source)?;
    let (content_result, revision_result) = tokio::join!(
        fetch_parsed_html(url, title),
        fetch_last_edit_timestamp(url, title)
    );

    let Some(html) = content_result? else {
        return Ok(None);
    };

    let source_date = match revision_result {
        Ok(ts) => ts,
        Err(e) => {
            tracing::warn!(error = %e, source, title, "wiki revision timestamp lookup failed");
            None
        }
    };

    Ok(Some(FetchedArticle { html, source_date }))
}

/// Parses a MediaWiki API timestamp (`rvprop=timestamp`, ISO 8601 UTC, e.g.
/// `"2024-05-01T12:34:56Z"`) into unix seconds. MediaWiki always emits
/// exactly this shape for API timestamps, so this only handles that one
/// shape (no offsets, no fractional seconds) rather than pulling in a
/// datetime crate for a single field.
fn parse_mediawiki_timestamp(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let minute: i64 = s.get(14..16)?.parse().ok()?;
    let second: i64 = s.get(17..19)?.parse().ok()?;

    Some(days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second)
}

/// Howard Hinnant's `days_from_civil` (proleptic Gregorian, days since
/// 1970-01-01, public-domain algorithm) -- avoids a datetime-crate
/// dependency for the one date computation this module needs.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = (m + 9) % 12; // [0, 11]
    let doy = (153 * mp + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146097 + doe - 719468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_url_rejects_unknown_source() {
        assert!(matches!(
            api_url("wiki.hypixel.net"),
            Err(WikiError::UnknownSource(_))
        ));
    }

    #[test]
    fn article_url_replaces_spaces_with_underscores() {
        let url = article_url(SOURCE_FANDOM, "The Forge Table").unwrap();
        assert_eq!(
            url,
            "https://hypixel-skyblock.fandom.com/wiki/The_Forge_Table"
        );
    }

    #[test]
    fn strip_snippet_markup_removes_highlight_spans_and_unescapes() {
        let raw = "The <span class=\"searchmatch\">Forge</span> &amp; you";
        assert_eq!(strip_snippet_markup(raw), "The Forge & you");
    }

    // Oracles cross-checked against JS `Date.parse` (a trusted independent
    // ISO-8601 parser), including two real `rvprop=timestamp` values pulled
    // live from each wiki's Enchanting article during this milestone.
    #[test]
    fn parse_mediawiki_timestamp_epoch() {
        assert_eq!(parse_mediawiki_timestamp("1970-01-01T00:00:00Z"), Some(0));
    }

    #[test]
    fn parse_mediawiki_timestamp_leap_year() {
        assert_eq!(
            parse_mediawiki_timestamp("2024-05-01T00:00:00Z"),
            Some(1_714_521_600)
        );
    }

    #[test]
    fn parse_mediawiki_timestamp_real_fandom_value() {
        assert_eq!(
            parse_mediawiki_timestamp("2025-12-25T06:46:37Z"),
            Some(1_766_645_197)
        );
    }

    #[test]
    fn parse_mediawiki_timestamp_real_mcwiki_value() {
        assert_eq!(
            parse_mediawiki_timestamp("2026-08-11T19:12:52Z"),
            Some(1_786_475_572)
        );
    }

    #[test]
    fn parse_mediawiki_timestamp_rejects_malformed_input() {
        assert_eq!(parse_mediawiki_timestamp("not-a-timestamp"), None);
        assert_eq!(parse_mediawiki_timestamp("2024-05-01T00:00:00+02:00"), None);
    }
}
