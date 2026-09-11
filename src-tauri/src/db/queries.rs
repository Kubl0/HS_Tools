use rusqlite::{params, Connection, OptionalExtension};

pub const BAZAAR_ROLLUP_CHECKPOINT_KEY: &str = "bazaar_rollup_checkpoint";
pub const LAST_BAZAAR_SWEEP_KEY: &str = "last_bazaar_sweep";
pub const LAST_AUCTIONS_SWEEP_LASTUPDATED_KEY: &str = "last_auctions_sweep_lastupdated";

pub fn get_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

// --- items (NEU-REPO) -------------------------------------------------

pub struct ItemRow {
    pub id: String,
    pub name: String,
    pub tier: Option<String>,
    pub category: Option<String>,
    pub npc_sell: Option<f64>,
    pub recipe_json: Option<String>,
    pub raw_json: String,
    pub updated_at: i64,
}

pub fn upsert_items(conn: &mut Connection, rows: &[ItemRow]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO items (id, name, tier, category, npc_sell, recipe_json, raw_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name, tier = excluded.tier, category = excluded.category,
                npc_sell = excluded.npc_sell, recipe_json = excluded.recipe_json,
                raw_json = excluded.raw_json, updated_at = excluded.updated_at",
        )?;
        for r in rows {
            stmt.execute(params![
                r.id,
                r.name,
                r.tier,
                r.category,
                r.npc_sell,
                r.recipe_json,
                r.raw_json,
                r.updated_at
            ])?;
        }
    }
    tx.commit()
}

// --- item icons (ingest::icons) -------------------------------------------

/// `(id, raw_json)` for every item with no `item_icons` row yet — the
/// backfill queue. Once an item gets any row (even `status = 'unavailable'`),
/// it's never re-attempted; a fresh NEU-REPO item shows up here naturally
/// since it won't have a row.
pub fn items_missing_icons(conn: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT i.id, i.raw_json FROM items i
         LEFT JOIN item_icons ic ON ic.item_id = i.id
         WHERE ic.item_id IS NULL",
    )?;
    let rows = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect();
    rows
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_item_icon(
    conn: &Connection,
    item_id: &str,
    status: &str,
    source: Option<&str>,
    icon_path: Option<&str>,
    fetched_at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO item_icons (item_id, status, source, icon_path, fetched_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(item_id) DO UPDATE SET
            status = excluded.status, source = excluded.source,
            icon_path = excluded.icon_path, fetched_at = excluded.fetched_at",
        params![item_id, status, source, icon_path, fetched_at],
    )?;
    Ok(())
}

/// `None` both when there's no row yet and when the item is known to have
/// no icon (`status = 'unavailable'`) — callers don't need to tell those
/// apart, both mean "nothing to display."
pub fn get_item_icon_path(conn: &Connection, item_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT icon_path FROM item_icons WHERE item_id = ?1 AND status = 'ready'",
        params![item_id],
        |row| row.get(0),
    )
    .optional()
}

// --- bazaar snapshots ---------------------------------------------------

#[derive(Debug, Clone)]
pub struct BazaarSnapshotRow {
    pub product_id: String,
    pub ts: i64,
    pub buy_price: f64,
    pub sell_price: f64,
    pub buy_volume: i64,
    pub sell_volume: i64,
    pub buy_orders: i64,
    pub sell_orders: i64,
    pub buy_moving_week: i64,
    pub sell_moving_week: i64,
}

pub fn insert_bazaar_snapshots(
    conn: &mut Connection,
    rows: &[BazaarSnapshotRow],
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT OR IGNORE INTO bazaar_snapshots
             (product_id, ts, buy_price, sell_price, buy_volume, sell_volume,
              buy_orders, sell_orders, buy_moving_week, sell_moving_week)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        )?;
        for r in rows {
            stmt.execute(params![
                r.product_id,
                r.ts,
                r.buy_price,
                r.sell_price,
                r.buy_volume,
                r.sell_volume,
                r.buy_orders,
                r.sell_orders,
                r.buy_moving_week,
                r.sell_moving_week
            ])?;
        }
    }
    tx.commit()
}

const LATEST_SNAPSHOT_SELECT: &str = "SELECT bs.product_id, bs.ts, bs.buy_price, bs.sell_price, \
    bs.buy_volume, bs.sell_volume, bs.buy_orders, bs.sell_orders, bs.buy_moving_week, bs.sell_moving_week, \
    COALESCE(i.name, bs.product_id) \
    FROM bazaar_snapshots bs LEFT JOIN items i ON i.id = bs.product_id";

fn map_latest_snapshot_row(row: &rusqlite::Row) -> rusqlite::Result<(BazaarSnapshotRow, String)> {
    Ok((
        BazaarSnapshotRow {
            product_id: row.get(0)?,
            ts: row.get(1)?,
            buy_price: row.get(2)?,
            sell_price: row.get(3)?,
            buy_volume: row.get(4)?,
            sell_volume: row.get(5)?,
            buy_orders: row.get(6)?,
            sell_orders: row.get(7)?,
            buy_moving_week: row.get(8)?,
            sell_moving_week: row.get(9)?,
        },
        row.get(10)?,
    ))
}

/// Latest snapshot per product, joined with the item name when known.
pub fn latest_bazaar_snapshots(
    conn: &Connection,
) -> rusqlite::Result<Vec<(BazaarSnapshotRow, String)>> {
    let sql = format!(
        "{LATEST_SNAPSHOT_SELECT}
         JOIN (SELECT product_id, MAX(ts) AS ts FROM bazaar_snapshots GROUP BY product_id) latest
           ON bs.product_id = latest.product_id AND bs.ts = latest.ts"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], map_latest_snapshot_row)?.collect();
    rows
}

pub fn latest_bazaar_snapshot_for(
    conn: &Connection,
    product_id: &str,
) -> rusqlite::Result<Option<(BazaarSnapshotRow, String)>> {
    let sql =
        format!("{LATEST_SNAPSHOT_SELECT} WHERE bs.product_id = ?1 ORDER BY bs.ts DESC LIMIT 1");
    conn.query_row(&sql, params![product_id], map_latest_snapshot_row)
        .optional()
}

pub fn prune_bazaar_snapshots(conn: &Connection, cutoff_ts: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM bazaar_snapshots WHERE ts < ?1",
        params![cutoff_ts],
    )
}

/// Minimal per-snapshot data needed to build OHLCV candles.
pub struct RawSnapshotPoint {
    pub product_id: String,
    pub ts: i64,
    pub buy_price: f64,
    pub sell_price: f64,
    pub buy_volume: i64,
    pub sell_volume: i64,
}

/// Ordered by (product_id, ts) so callers can accumulate per-bucket state in
/// a single streaming pass.
pub fn bazaar_snapshots_since(
    conn: &Connection,
    since_ts: i64,
) -> rusqlite::Result<Vec<RawSnapshotPoint>> {
    let mut stmt = conn.prepare(
        "SELECT product_id, ts, buy_price, sell_price, buy_volume, sell_volume
         FROM bazaar_snapshots WHERE ts >= ?1 ORDER BY product_id, ts",
    )?;
    let rows = stmt
        .query_map(params![since_ts], |row| {
            Ok(RawSnapshotPoint {
                product_id: row.get(0)?,
                ts: row.get(1)?,
                buy_price: row.get(2)?,
                sell_price: row.get(3)?,
                buy_volume: row.get(4)?,
                sell_volume: row.get(5)?,
            })
        })?
        .collect();
    rows
}

// --- bazaar candles -------------------------------------------------------

#[derive(Debug, Clone)]
pub struct CandleRow {
    pub product_id: String,
    pub bucket: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i64,
}

pub fn upsert_bazaar_candles(
    conn: &mut Connection,
    interval: &str,
    candles: &[CandleRow],
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO bazaar_candles (product_id, bucket, interval, open, high, low, close, volume)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(product_id, interval, bucket) DO UPDATE SET
                open = excluded.open, high = excluded.high, low = excluded.low,
                close = excluded.close, volume = excluded.volume",
        )?;
        for c in candles {
            stmt.execute(params![
                c.product_id,
                c.bucket,
                interval,
                c.open,
                c.high,
                c.low,
                c.close,
                c.volume
            ])?;
        }
    }
    tx.commit()
}

// --- auction sales (auctions_ended, M2a) ----------------------------------

#[derive(Debug, Clone)]
pub struct AuctionSaleRow {
    pub uuid: String,
    pub item_id: Option<String>,
    pub ts: i64,
    pub price: f64,
    pub bin: bool,
    /// `None` only when identity decode failed outright — see
    /// `ItemIdentity::count` in `ingest::hypixel`.
    pub count: Option<i32>,
    pub item_name: Option<String>,
    pub tier: Option<String>,
    pub attributes_json: Option<String>,
}

/// `INSERT OR IGNORE`: auctions_ended's rolling 60s window can overlap
/// slightly between polls, and `uuid` is the auction's own id, so a repeat
/// is a harmless no-op rather than a real duplicate sale.
pub fn insert_auction_sales(
    conn: &mut Connection,
    rows: &[AuctionSaleRow],
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT OR IGNORE INTO auction_sales
             (uuid, item_id, ts, price, bin, count, item_name, tier, attributes_json)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )?;
        for r in rows {
            stmt.execute(params![
                r.uuid,
                r.item_id,
                r.ts,
                r.price,
                r.bin,
                r.count,
                r.item_name,
                r.tier,
                r.attributes_json
            ])?;
        }
    }
    tx.commit()
}

fn map_sale_row(row: &rusqlite::Row) -> rusqlite::Result<AuctionSaleRow> {
    Ok(AuctionSaleRow {
        uuid: row.get(0)?,
        item_id: row.get(1)?,
        ts: row.get(2)?,
        price: row.get(3)?,
        bin: row.get(4)?,
        count: row.get(5)?,
        item_name: row.get(6)?,
        tier: row.get(7)?,
        attributes_json: row.get(8)?,
    })
}

/// Ordered newest-first, matching how sale history is displayed.
pub fn sale_history_for(
    conn: &Connection,
    item_id: &str,
    since_ts: i64,
) -> rusqlite::Result<Vec<AuctionSaleRow>> {
    let mut stmt = conn.prepare(
        "SELECT uuid, item_id, ts, price, bin, count, item_name, tier, attributes_json
         FROM auction_sales WHERE item_id = ?1 AND ts >= ?2 ORDER BY ts DESC",
    )?;
    let rows = stmt
        .query_map(params![item_id, since_ts], map_sale_row)?
        .collect();
    rows
}

// --- active bins (auctions sweep, M2a) ------------------------------------

#[derive(Debug, Clone)]
pub struct ActiveBinRow {
    pub uuid: String,
    pub item_id: Option<String>,
    pub price: f64,
    /// `None` only when identity decode failed outright — see
    /// `ItemIdentity::count` in `ingest::hypixel`.
    pub count: Option<i32>,
    pub ends_at: i64,
    pub item_name: Option<String>,
    pub attributes_json: Option<String>,
}

/// Transactional replace: the whole table is swapped for the new sweep's
/// contents in one transaction, per docs/SPEC.md §8 M2a, so a reader never
/// observes a half-swept table.
pub fn replace_active_bins(
    conn: &mut Connection,
    rows: &[ActiveBinRow],
    swept_at: i64,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        tx.execute("DELETE FROM active_bins", [])?;
        let mut stmt = tx.prepare(
            "INSERT INTO active_bins
             (uuid, item_id, price, count, ends_at, item_name, attributes_json, swept_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        )?;
        for r in rows {
            stmt.execute(params![
                r.uuid,
                r.item_id,
                r.price,
                r.count,
                r.ends_at,
                r.item_name,
                r.attributes_json,
                swept_at
            ])?;
        }
    }
    tx.commit()
}

pub fn lowest_active_bin_for(
    conn: &Connection,
    item_id: &str,
) -> rusqlite::Result<Option<(ActiveBinRow, i64)>> {
    conn.query_row(
        "SELECT uuid, item_id, price, count, ends_at, item_name, attributes_json, swept_at
         FROM active_bins WHERE item_id = ?1 ORDER BY price ASC LIMIT 1",
        params![item_id],
        |row| {
            Ok((
                ActiveBinRow {
                    uuid: row.get(0)?,
                    item_id: row.get(1)?,
                    price: row.get(2)?,
                    count: row.get(3)?,
                    ends_at: row.get(4)?,
                    item_name: row.get(5)?,
                    attributes_json: row.get(6)?,
                },
                row.get(7)?,
            ))
        },
    )
    .optional()
}

pub fn bazaar_candles_range(
    conn: &Connection,
    product_id: &str,
    interval: &str,
    from: i64,
    to: i64,
) -> rusqlite::Result<Vec<CandleRow>> {
    let mut stmt = conn.prepare(
        "SELECT product_id, bucket, open, high, low, close, volume
         FROM bazaar_candles
         WHERE product_id = ?1 AND interval = ?2 AND bucket BETWEEN ?3 AND ?4
         ORDER BY bucket ASC",
    )?;
    let rows = stmt
        .query_map(params![product_id, interval, from, to], |row| {
            Ok(CandleRow {
                product_id: row.get(0)?,
                bucket: row.get(1)?,
                open: row.get(2)?,
                high: row.get(3)?,
                low: row.get(4)?,
                close: row.get(5)?,
                volume: row.get(6)?,
            })
        })?
        .collect();
    rows
}
