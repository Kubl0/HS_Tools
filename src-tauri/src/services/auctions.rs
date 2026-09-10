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
