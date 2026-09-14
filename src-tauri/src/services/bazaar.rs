use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::{now_unix, queries};

pub const VALID_INTERVALS: &[&str] = &["5m", "1h", "1d"];

#[derive(Debug, Error)]
pub enum BazaarError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("invalid interval '{0}', expected one of 5m/1h/1d")]
    InvalidInterval(String),
}

// specta forbids exporting i64 to TypeScript (BigInt precision-loss guard).
// Counts stay i32 (safely bounded); timestamps export as f64 — JS numbers
// are exact integers far past any realistic unix-timestamp magnitude, and
// it avoids the Y2038 ceiling an i32 would hit. The DB itself keeps ts/
// bucket as i64; only these wire structs narrow/widen for TS export.

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct BazaarQuote {
    pub product_id: String,
    pub name: String,
    /// Absolute path to the locally-cached icon file, or `None` if
    /// unavailable -- see `ItemSummary::icon_path`.
    pub icon_path: Option<String>,
    pub buy_price: f64,
    pub sell_price: f64,
    pub buy_volume: i32,
    pub sell_volume: i32,
    pub buy_orders: i32,
    pub sell_orders: i32,
    pub buy_moving_week: i32,
    pub sell_moving_week: i32,
    pub ts: f64,
    pub data_age_seconds: i32,
}

impl BazaarQuote {
    fn from_row(row: queries::BazaarSnapshotRow, name: String, icon_path: Option<String>) -> Self {
        let data_age_seconds = (now_unix() - row.ts).max(0) as i32;
        Self {
            product_id: row.product_id,
            name,
            icon_path,
            buy_price: row.buy_price,
            sell_price: row.sell_price,
            buy_volume: row.buy_volume as i32,
            sell_volume: row.sell_volume as i32,
            buy_orders: row.buy_orders as i32,
            sell_orders: row.sell_orders as i32,
            buy_moving_week: row.buy_moving_week as i32,
            sell_moving_week: row.sell_moving_week as i32,
            ts: row.ts as f64,
            data_age_seconds,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct Candle {
    pub product_id: String,
    pub interval: String,
    pub bucket: f64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i32,
    pub data_age_seconds: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct SpreadRow {
    pub product_id: String,
    pub name: String,
    pub buy_price: f64,
    pub sell_price: f64,
    pub spread: f64,
    /// None when sell_price is 0 (no instant-sell demand) — an undefined
    /// percentage, not a real 0%. Never coerce this to 0.0.
    pub spread_pct: Option<f64>,
    /// Liquidity proxy: min(buy_moving_week, sell_moving_week) from the latest snapshot.
    pub volume: i32,
    pub ts: f64,
    pub data_age_seconds: i32,
}

pub fn get_bazaar_product(
    conn: &Connection,
    product_id: &str,
) -> Result<Option<BazaarQuote>, BazaarError> {
    Ok(queries::latest_bazaar_snapshot_for(conn, product_id)?
        .map(|(row, name, icon_path)| BazaarQuote::from_row(row, name, icon_path)))
}

pub fn search_bazaar(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<BazaarQuote>, BazaarError> {
    let candidates = queries::latest_bazaar_snapshots(conn)?;

    if query.trim().is_empty() {
        let mut quotes: Vec<BazaarQuote> = candidates
            .into_iter()
            .map(|(row, name, icon_path)| BazaarQuote::from_row(row, name, icon_path))
            .collect();
        quotes.sort_by(|a, b| a.name.cmp(&b.name));
        quotes.truncate(limit);
        return Ok(quotes);
    }

    let matcher = SkimMatcherV2::default();
    let mut scored: Vec<(i64, queries::BazaarSnapshotRow, String, Option<String>)> = candidates
        .into_iter()
        .filter_map(|(row, name, icon_path)| {
            let score = matcher
                .fuzzy_match(&name, query)
                .into_iter()
                .chain(matcher.fuzzy_match(&row.product_id, query))
                .max()?;
            Some((score, row, name, icon_path))
        })
        .collect();
    scored.sort_by_key(|(score, _, _, _)| std::cmp::Reverse(*score));
    scored.truncate(limit);

    Ok(scored
        .into_iter()
        .map(|(_, row, name, icon_path)| BazaarQuote::from_row(row, name, icon_path))
        .collect())
}

pub fn get_bazaar_history(
    conn: &Connection,
    product_id: &str,
    interval: &str,
    from: i64,
    to: i64,
) -> Result<Vec<Candle>, BazaarError> {
    if !VALID_INTERVALS.contains(&interval) {
        return Err(BazaarError::InvalidInterval(interval.to_string()));
    }
    let now = now_unix();
    Ok(
        queries::bazaar_candles_range(conn, product_id, interval, from, to)?
            .into_iter()
            .map(|c| Candle {
                product_id: c.product_id,
                interval: interval.to_string(),
                bucket: c.bucket as f64,
                open: c.open,
                high: c.high,
                low: c.low,
                close: c.close,
                volume: c.volume as i32,
                data_age_seconds: (now - c.bucket).max(0) as i32,
            })
            .collect(),
    )
}

pub fn get_bazaar_spreads(
    conn: &Connection,
    min_volume: i64,
    limit: usize,
) -> Result<Vec<SpreadRow>, BazaarError> {
    let candidates = queries::latest_bazaar_snapshots(conn)?;
    let mut rows: Vec<SpreadRow> = candidates
        .into_iter()
        .filter_map(|(row, name, _icon_path)| {
            let liquidity = row.buy_moving_week.min(row.sell_moving_week);
            if liquidity < min_volume {
                return None;
            }
            let spread = row.buy_price - row.sell_price;
            let spread_pct = (row.sell_price > 0.0).then(|| spread / row.sell_price * 100.0);
            let data_age_seconds = (now_unix() - row.ts).max(0) as i32;
            Some(SpreadRow {
                product_id: row.product_id,
                name,
                buy_price: row.buy_price,
                sell_price: row.sell_price,
                spread,
                spread_pct,
                volume: liquidity as i32,
                ts: row.ts as f64,
                data_age_seconds,
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        b.spread
            .partial_cmp(&a.spread)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    rows.truncate(limit);
    Ok(rows)
}
