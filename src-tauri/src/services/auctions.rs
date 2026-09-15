use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::{now_unix, queries};

#[derive(Debug, Error)]
pub enum AuctionsError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
}

// See CLAUDE.md's specta i64 rule: counts stay i32, timestamps widen to f64.

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct PriceQuote {
    pub item_id: String,
    pub price: f64,
    /// `None` when the listing's item_bytes couldn't be decoded — never a
    /// stand-in for a real stack size.
    pub count: Option<i32>,
    pub item_name: Option<String>,
    pub ends_at: f64,
    pub data_age_seconds: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct Sale {
    pub uuid: String,
    pub item_id: String,
    pub ts: f64,
    pub price: f64,
    pub bin: bool,
    /// `None` when this sale's item_bytes couldn't be decoded — never a
    /// stand-in for a real stack size.
    pub count: Option<i32>,
    pub item_name: Option<String>,
    pub tier: Option<String>,
    pub data_age_seconds: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct AuctionStats {
    pub item_id: String,
    pub count: i32,
    /// `None` when no sales fell in the window — an absent stat, not a real 0.
    pub median: Option<f64>,
    pub p25: Option<f64>,
    pub p75: Option<f64>,
    pub data_age_seconds: i32,
}

/// Cheapest current BIN listing for `item_id`, from the last full sweep.
pub fn get_lowest_bin(
    conn: &Connection,
    item_id: &str,
) -> Result<Option<PriceQuote>, AuctionsError> {
    let now = now_unix();
    Ok(
        queries::lowest_active_bin_for(conn, item_id)?.map(|(row, swept_at)| PriceQuote {
            item_id: row.item_id.unwrap_or_else(|| item_id.to_string()),
            price: row.price,
            count: row.count,
            item_name: row.item_name,
            ends_at: row.ends_at as f64,
            data_age_seconds: (now - swept_at).max(0) as i32,
        }),
    )
}

/// Completed sales for `item_id` in the last `days`, newest first.
pub fn get_sale_history(
    conn: &Connection,
    item_id: &str,
    days: i64,
) -> Result<Vec<Sale>, AuctionsError> {
    let now = now_unix();
    let since = now - days.max(0) * 86_400;
    Ok(queries::sale_history_for(conn, item_id, since)?
        .into_iter()
        .map(|r| Sale {
            uuid: r.uuid,
            item_id: r.item_id.unwrap_or_else(|| item_id.to_string()),
            ts: r.ts as f64,
            price: r.price,
            bin: r.bin,
            count: r.count,
            item_name: r.item_name,
            tier: r.tier,
            data_age_seconds: (now - r.ts).max(0) as i32,
        })
        .collect())
}

/// Nearest-rank median/p25/p75 over completed sales for `item_id` in the
/// last `days`. `data_age_seconds` reflects the most recent sale in the
/// window, since that's what tells the caller whether the aggregate is
/// still fresh — not when the aggregate itself was computed.
pub fn get_auction_stats(
    conn: &Connection,
    item_id: &str,
    days: i64,
) -> Result<AuctionStats, AuctionsError> {
    let now = now_unix();
    let since = now - days.max(0) * 86_400;
    let rows = queries::sale_history_for(conn, item_id, since)?;

    let mut prices: Vec<f64> = rows.iter().map(|r| r.price).collect();
    prices.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let latest_ts = rows.iter().map(|r| r.ts).max();

    let percentile = |p: f64| -> Option<f64> {
        if prices.is_empty() {
            return None;
        }
        let idx = (((prices.len() - 1) as f64) * p).round() as usize;
        prices.get(idx).copied()
    };

    Ok(AuctionStats {
        item_id: item_id.to_string(),
        count: prices.len() as i32,
        median: percentile(0.5),
        p25: percentile(0.25),
        p75: percentile(0.75),
        data_age_seconds: latest_ts.map(|ts| (now - ts).max(0) as i32).unwrap_or(0),
    })
}

/// One real, currently-active BIN listing — enough to reconstruct a partial
/// `nbt::ItemStack` via `services::valuation::item_stack_from_stored_identity`
/// (M4d), so the Item Inspector can select a real listing to value instead
/// of only pasting raw bytes.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct ActiveBinRef {
    pub uuid: String,
    pub item_id: String,
    pub item_name: String,
    pub price: f64,
    pub count: i32,
    pub ends_at: f64,
    /// Raw `ExtraAttributes` JSON, carried through so selecting a listing
    /// can call `services::valuation::item_stack_from_stored_identity`
    /// directly — without it, a selection would need a second DB round
    /// trip by `uuid` to fetch the same data this search already read.
    pub attributes_json: Option<String>,
}

/// Fuzzy-matches currently-active BIN listings by item name — same fetch-
/// all-then-match-in-memory shape as `craft::search_recipe_items`/
/// `bazaar::search_bazaar`. Rows with no `item_id`/`item_name` (an identity-
/// decode failure upstream, see `ingest::hypixel::ItemIdentity`) are
/// excluded — nothing to search or reconstruct an `ItemStack` from. Sorted
/// by `price` ascending (cheapest first, the natural order for "pick one to
/// inspect"), not by fuzzy-match score.
pub fn search_active_bins(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<ActiveBinRef>, AuctionsError> {
    let rows = queries::all_active_bins(conn)?;

    let candidates: Vec<ActiveBinRef> = rows
        .into_iter()
        .filter_map(|row| {
            Some(ActiveBinRef {
                uuid: row.uuid,
                item_id: row.item_id?,
                item_name: row.item_name?,
                price: row.price,
                count: row.count.unwrap_or(1),
                ends_at: row.ends_at as f64,
                attributes_json: row.attributes_json,
            })
        })
        .collect();

    let mut matched: Vec<ActiveBinRef> = if query.trim().is_empty() {
        candidates
    } else {
        let matcher = SkimMatcherV2::default();
        candidates
            .into_iter()
            .filter(|c| matcher.fuzzy_match(&c.item_name, query).is_some())
            .collect()
    };

    matched.sort_by(|a, b| {
        a.price
            .partial_cmp(&b.price)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    matched.truncate(limit);
    Ok(matched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_test_db;

    fn bin_row(
        uuid: &str,
        item_id: Option<&str>,
        item_name: Option<&str>,
        price: f64,
    ) -> queries::ActiveBinRow {
        queries::ActiveBinRow {
            uuid: uuid.to_string(),
            item_id: item_id.map(str::to_string),
            price,
            count: Some(1),
            ends_at: 0,
            item_name: item_name.map(str::to_string),
            attributes_json: None,
        }
    }

    #[test]
    fn search_active_bins_fuzzy_matches_sorts_by_price_and_excludes_decode_failures() {
        let mut conn = open_test_db();
        queries::replace_active_bins(
            &mut conn,
            &[
                bin_row("a", Some("HYPERION"), Some("Hyperion"), 500_000_000.0),
                bin_row("b", Some("HYPERION"), Some("Hyperion"), 400_000_000.0),
                bin_row(
                    "c",
                    Some("ASPECT_OF_THE_VOID"),
                    Some("Aspect of the Void"),
                    50_000_000.0,
                ),
                // Identity-decode failure upstream -- no item_id/item_name.
                bin_row("d", None, None, 1.0),
            ],
            0,
        )
        .unwrap();

        let results = search_active_bins(&conn, "hyperion", 10).unwrap();

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].uuid, "b"); // cheaper Hyperion listing first
        assert_eq!(results[1].uuid, "a");
        assert!(results.iter().all(|r| r.item_id == "HYPERION"));
    }

    #[test]
    fn search_active_bins_empty_query_returns_cheapest_overall() {
        let mut conn = open_test_db();
        queries::replace_active_bins(
            &mut conn,
            &[
                bin_row("a", Some("HYPERION"), Some("Hyperion"), 500_000_000.0),
                bin_row(
                    "c",
                    Some("ASPECT_OF_THE_VOID"),
                    Some("Aspect of the Void"),
                    50_000_000.0,
                ),
            ],
            0,
        )
        .unwrap();

        let results = search_active_bins(&conn, "", 10).unwrap();

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].uuid, "c");
    }
}
