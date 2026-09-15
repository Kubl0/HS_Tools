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

pub fn get_item(conn: &Connection, item_id: &str) -> rusqlite::Result<Option<ItemRow>> {
    conn.query_row(
        "SELECT id, name, tier, category, npc_sell, recipe_json, raw_json, updated_at
         FROM items WHERE id = ?1",
        params![item_id],
        |row| {
            Ok(ItemRow {
                id: row.get(0)?,
                name: row.get(1)?,
                tier: row.get(2)?,
                category: row.get(3)?,
                npc_sell: row.get(4)?,
                recipe_json: row.get(5)?,
                raw_json: row.get(6)?,
                updated_at: row.get(7)?,
            })
        },
    )
    .optional()
}

/// `(id, name, tier)` for every item — used for in-memory fuzzy search.
/// `items` tops out around ~10-15k rows (NEU-REPO's full item set), so a
/// full scan per search is cheap; not worth indexing/FTS for M2b.
pub fn all_item_summaries(
    conn: &Connection,
) -> rusqlite::Result<Vec<(String, String, Option<String>)>> {
    let mut stmt = conn.prepare("SELECT id, name, tier FROM items")?;
    let rows = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect();
    rows
}

// --- recipe reverse index (RECIPES_REBUILD.md) -----------------------------

/// Items that use `ingredient_id` in some recipe route, joined for display.
/// `DISTINCT` on the *item*, not the recipe row — an item can reach the
/// same ingredient through more than one of its own routes (e.g. two
/// different crafting recipes both using redstone) and should still appear
/// once.
pub fn recipe_uses_for(
    conn: &Connection,
    ingredient_id: &str,
) -> rusqlite::Result<Vec<(String, String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT i.id, i.name, i.tier
         FROM recipe_ingredients ri
         JOIN recipes r ON r.id = ri.recipe_id
         JOIN items i ON i.id = r.output_id
         WHERE ri.ingredient_id = ?1
         ORDER BY i.name",
    )?;
    let rows = stmt
        .query_map(params![ingredient_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect();
    rows
}

// --- recipes index (RECIPES_REBUILD.md) ------------------------------------

/// One row of `recipes`, pre-shaped by `ingest::neu_repo` from a
/// `recipe::NormalizedRecipe` (JSON fields already serialized, `source_type`
/// already stringified) — this module stays free of a `recipe::` dependency,
/// matching the `ItemRow` precedent above.
pub struct RecipeRow {
    pub output_id: String,
    pub output_count: i32,
    pub source_type: String,
    pub source_file: String,
    pub grid_json: Option<String>,
    pub inputs_json: String,
    pub coins_cost: Option<i64>,
    pub duration_secs: Option<i32>,
    pub drop_chance: Option<String>,
    /// Distinct ingredient item ids this recipe references (coins already
    /// excluded) — written into `recipe_ingredients` alongside the recipe
    /// row itself rather than re-derived from `inputs_json` later.
    pub ingredient_ids: Vec<String>,
}

/// Full replace within one transaction — same pattern as the `recipe_uses`
/// index this supersedes (and every other NEU-REPO-derived table): a full
/// sync is cheap enough that diffing the old index against the new recipe
/// set isn't worth it.
pub fn rebuild_recipes(conn: &mut Connection, rows: &[RecipeRow]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        tx.execute("DELETE FROM recipe_ingredients", [])?;
        tx.execute("DELETE FROM recipes", [])?;
        let mut insert_recipe = tx.prepare(
            "INSERT INTO recipes
             (output_id, output_count, source_type, source_file, grid_json, inputs_json, coins_cost, duration_secs, drop_chance)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )?;
        let mut insert_ingredient = tx.prepare(
            "INSERT OR IGNORE INTO recipe_ingredients (recipe_id, ingredient_id) VALUES (?1, ?2)",
        )?;
        for r in rows {
            insert_recipe.execute(params![
                r.output_id,
                r.output_count,
                r.source_type,
                r.source_file,
                r.grid_json,
                r.inputs_json,
                r.coins_cost,
                r.duration_secs,
                r.drop_chance
            ])?;
            let recipe_id = tx.last_insert_rowid();
            for ingredient_id in &r.ingredient_ids {
                insert_ingredient.execute(params![recipe_id, ingredient_id])?;
            }
        }
    }
    tx.commit()
}

/// One `recipes` row as stored — JSON columns still raw strings, `source_type`
/// still the raw stringified enum. `services::craft` deserializes these back
/// into `recipe::NormalizedRecipe`; this module stays free of a `recipe::`
/// dependency either direction, matching `RecipeRow` above.
pub struct StoredRecipeRow {
    pub output_id: String,
    pub output_count: i32,
    pub source_type: String,
    pub source_file: String,
    pub grid_json: Option<String>,
    pub inputs_json: String,
    pub coins_cost: Option<i64>,
    pub duration_secs: Option<i32>,
    pub drop_chance: Option<String>,
}

/// Every recipe that produces `output_id` — the single indexed lookup
/// `recipes.idx_recipes_output` exists for (RECIPES_REBUILD.md §3.2
/// `get_recipes`). Unordered; ranking by resolved cost is a service-layer
/// concern, not a DB one.
pub fn recipes_for_output(
    conn: &Connection,
    output_id: &str,
) -> rusqlite::Result<Vec<StoredRecipeRow>> {
    let mut stmt = conn.prepare(
        "SELECT output_id, output_count, source_type, source_file, grid_json, inputs_json, coins_cost, duration_secs, drop_chance
         FROM recipes WHERE output_id = ?1",
    )?;
    let rows = stmt
        .query_map(params![output_id], |row| {
            Ok(StoredRecipeRow {
                output_id: row.get(0)?,
                output_count: row.get(1)?,
                source_type: row.get(2)?,
                source_file: row.get(3)?,
                grid_json: row.get(4)?,
                inputs_json: row.get(5)?,
                coins_cost: row.get(6)?,
                duration_secs: row.get(7)?,
                drop_chance: row.get(8)?,
            })
        })?
        .collect();
    rows
}

/// Every stored recipe of one `source_type` (e.g. `"forge"`), regardless of
/// output — `ingest::forge` uses this to pull the full forge recipe set out
/// of the already-synced `recipes` table rather than re-parsing NEU-REPO
/// JSON a second time.
pub fn recipes_by_source_type(
    conn: &Connection,
    source_type: &str,
) -> rusqlite::Result<Vec<StoredRecipeRow>> {
    let mut stmt = conn.prepare(
        "SELECT output_id, output_count, source_type, source_file, grid_json, inputs_json, coins_cost, duration_secs, drop_chance
         FROM recipes WHERE source_type = ?1",
    )?;
    let rows = stmt
        .query_map(params![source_type], |row| {
            Ok(StoredRecipeRow {
                output_id: row.get(0)?,
                output_count: row.get(1)?,
                source_type: row.get(2)?,
                source_file: row.get(3)?,
                grid_json: row.get(4)?,
                inputs_json: row.get(5)?,
                coins_cost: row.get(6)?,
                duration_secs: row.get(7)?,
                drop_chance: row.get(8)?,
            })
        })?
        .collect();
    rows
}

// --- item icons (ingest::icons) -------------------------------------------

/// `(id, raw_json)` for every item with no `item_icons` row yet — the
/// backfill queue. A fresh NEU-REPO item shows up here naturally since it
/// won't have a row. Always attempted every sync, regardless of the
/// signature-gating `items_below_best_tier` uses -- a brand new item has
/// never been tried at all, so there's no "did anything change" question to
/// ask first.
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

/// `(id, raw_json, prior_source)` for every item already resolved at a tier
/// worse than the pipeline's ceiling -- `'vanilla'` or `status = 'unavailable'`
/// (`'skull'` is excluded: skull-texture presence is a static property of the
/// item's own NBT, not something that improves as new local resources are
/// found, so those rows are already final). The caller only queries this when
/// the Hypixel pack or vanilla jar's on-disk signature has changed since the
/// last backfill -- see `ingest::icons`' revisit-gating comment -- since
/// otherwise every row here would just re-resolve to the exact same result it
/// already has, forever, for items that may never get a better one.
pub fn items_below_best_tier(
    conn: &Connection,
) -> rusqlite::Result<Vec<(String, String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT i.id, i.raw_json, ic.source FROM items i
         JOIN item_icons ic ON ic.item_id = i.id
         WHERE ic.source = 'vanilla' OR ic.status = 'unavailable'",
    )?;
    let rows = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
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
    COALESCE(i.name, bs.product_id), ic.icon_path \
    FROM bazaar_snapshots bs LEFT JOIN items i ON i.id = bs.product_id \
    LEFT JOIN item_icons ic ON ic.item_id = bs.product_id";

fn map_latest_snapshot_row(
    row: &rusqlite::Row,
) -> rusqlite::Result<(BazaarSnapshotRow, String, Option<String>)> {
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
        row.get(11)?,
    ))
}

/// Latest snapshot per product, joined with the item name and icon path
/// (`item_icons`, see migration 0005) when known.
pub fn latest_bazaar_snapshots(
    conn: &Connection,
) -> rusqlite::Result<Vec<(BazaarSnapshotRow, String, Option<String>)>> {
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
) -> rusqlite::Result<Option<(BazaarSnapshotRow, String, Option<String>)>> {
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

/// Every currently-active BIN listing, unfiltered — for
/// `services::auctions::search_active_bins` (M4d) to fuzzy-match over in
/// memory, same fetch-all-then-match shape as `all_item_summaries`/
/// `latest_bazaar_snapshots`.
pub fn all_active_bins(conn: &Connection) -> rusqlite::Result<Vec<ActiveBinRow>> {
    let mut stmt = conn.prepare(
        "SELECT uuid, item_id, price, count, ends_at, item_name, attributes_json FROM active_bins",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(ActiveBinRow {
                uuid: row.get(0)?,
                item_id: row.get(1)?,
                price: row.get(2)?,
                count: row.get(3)?,
                ends_at: row.get(4)?,
                item_name: row.get(5)?,
                attributes_json: row.get(6)?,
            })
        })?
        .collect();
    rows
}

// --- forge recipes (M2c) ---------------------------------------------------

#[derive(Debug, Clone)]
pub struct ForgeRecipeRow {
    pub id: String,
    pub output_item: String,
    pub output_count: i32,
    pub inputs_json: String,
    pub base_duration_secs: Option<i32>,
    pub unlock_hotm: Option<i32>,
    pub hotm_note: Option<String>,
    pub source: String,
    pub verified_at: Option<i64>,
}

fn map_forge_recipe_row(row: &rusqlite::Row) -> rusqlite::Result<ForgeRecipeRow> {
    Ok(ForgeRecipeRow {
        id: row.get(0)?,
        output_item: row.get(1)?,
        output_count: row.get(2)?,
        inputs_json: row.get(3)?,
        base_duration_secs: row.get(4)?,
        unlock_hotm: row.get(5)?,
        hotm_note: row.get(6)?,
        source: row.get(7)?,
        verified_at: row.get(8)?,
    })
}

/// Full replace within one transaction, same pattern as `rebuild_recipes` —
/// rebuilt from scratch on every NEU-REPO sync (`ingest::forge::sync`).
pub fn rebuild_forge_recipes(
    conn: &mut Connection,
    rows: &[ForgeRecipeRow],
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        tx.execute("DELETE FROM forge_recipes", [])?;
        let mut stmt = tx.prepare(
            "INSERT INTO forge_recipes
             (id, output_item, output_count, inputs_json, base_duration_secs, unlock_hotm, hotm_note, source, verified_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )?;
        for r in rows {
            stmt.execute(params![
                r.id,
                r.output_item,
                r.output_count,
                r.inputs_json,
                r.base_duration_secs,
                r.unlock_hotm,
                r.hotm_note,
                r.source,
                r.verified_at
            ])?;
        }
    }
    tx.commit()
}

pub fn all_forge_recipes(conn: &Connection) -> rusqlite::Result<Vec<ForgeRecipeRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, output_item, output_count, inputs_json, base_duration_secs, unlock_hotm, hotm_note, source, verified_at
         FROM forge_recipes ORDER BY output_item",
    )?;
    let rows = stmt.query_map([], map_forge_recipe_row)?.collect();
    rows
}

pub fn get_forge_recipe(conn: &Connection, id: &str) -> rusqlite::Result<Option<ForgeRecipeRow>> {
    conn.query_row(
        "SELECT id, output_item, output_count, inputs_json, base_duration_secs, unlock_hotm, hotm_note, source, verified_at
         FROM forge_recipes WHERE id = ?1",
        params![id],
        map_forge_recipe_row,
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

// --- wiki cache (docs/SPEC.md §3.4, §8 M3) -----------------------------

pub struct WikiCacheRow {
    pub html: String,
    pub fetched_at: i64,
    /// The article's own last-edit date on the wiki (MediaWiki
    /// `rvprop=timestamp`), distinct from `fetched_at`. `None` if the
    /// revision-timestamp lookup failed or returned nothing -- CLAUDE.md
    /// rule 4 provenance, never fabricated.
    pub source_date: Option<i64>,
}

pub fn get_wiki_cache(
    conn: &Connection,
    source: &str,
    title: &str,
) -> rusqlite::Result<Option<WikiCacheRow>> {
    conn.query_row(
        "SELECT html, fetched_at, source_date FROM wiki_cache WHERE source = ?1 AND title = ?2",
        params![source, title],
        |row| {
            Ok(WikiCacheRow {
                html: row.get(0)?,
                fetched_at: row.get(1)?,
                source_date: row.get(2)?,
            })
        },
    )
    .optional()
}

pub fn upsert_wiki_cache(
    conn: &Connection,
    source: &str,
    title: &str,
    html: &str,
    fetched_at: i64,
    source_date: Option<i64>,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO wiki_cache (source, title, html, fetched_at, source_date) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(source, title) DO UPDATE SET
            html = excluded.html, fetched_at = excluded.fetched_at, source_date = excluded.source_date",
        params![source, title, html, fetched_at, source_date],
    )?;
    Ok(())
}

// --- calendar events (docs/SPEC.md §8 M3c) -----------------------------

pub struct CalendarEventRow {
    pub id: String,
    pub name: String,
    pub rule_json: String,
    pub notify_lead_secs: i32,
    pub enabled: bool,
    pub verified_at: Option<i64>,
    /// A short, plain-language caveat shown directly in the Timers panel --
    /// distinct from any citation/derivation trivia the seeding config keeps
    /// for itself. `None` for the ordinary case where this event's modeled
    /// window matches what a player would expect.
    pub ui_note: Option<String>,
}

fn map_calendar_event_row(row: &rusqlite::Row) -> rusqlite::Result<CalendarEventRow> {
    Ok(CalendarEventRow {
        id: row.get(0)?,
        name: row.get(1)?,
        rule_json: row.get(2)?,
        notify_lead_secs: row.get(3)?,
        enabled: row.get::<_, i64>(4)? != 0,
        verified_at: row.get(5)?,
        ui_note: row.get(6)?,
    })
}

/// Upserts the checked-in `config/calendar_events.json` rows, preserving each
/// existing row's `enabled` flag on conflict -- a re-seed (every startup)
/// must never silently re-enable an event the user turned off, or blindly
/// disable one config edits happen not to mention.
pub fn upsert_calendar_events(
    conn: &mut Connection,
    rows: &[CalendarEventRow],
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO calendar_events (id, name, rule_json, notify_lead_secs, enabled, verified_at, ui_note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                rule_json = excluded.rule_json,
                notify_lead_secs = excluded.notify_lead_secs,
                verified_at = excluded.verified_at,
                ui_note = excluded.ui_note",
        )?;
        for r in rows {
            stmt.execute(params![
                r.id,
                r.name,
                r.rule_json,
                r.notify_lead_secs,
                r.enabled as i64,
                r.verified_at,
                r.ui_note
            ])?;
        }
    }
    tx.commit()
}

pub fn all_calendar_events(conn: &Connection) -> rusqlite::Result<Vec<CalendarEventRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, rule_json, notify_lead_secs, enabled, verified_at, ui_note FROM calendar_events ORDER BY id",
    )?;
    let rows = stmt.query_map([], map_calendar_event_row)?.collect();
    rows
}

pub fn set_calendar_event_enabled(
    conn: &Connection,
    id: &str,
    enabled: bool,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE calendar_events SET enabled = ?2 WHERE id = ?1",
        params![id, enabled as i64],
    )?;
    Ok(())
}

// --- timers (docs/SPEC.md §8 M3c) ---------------------------------------

pub struct TimerRow {
    pub id: i64,
    pub label: String,
    pub kind: String,
    pub started_at: i64,
    pub target_at: i64,
    pub repeat_secs: Option<i64>,
    pub notify: bool,
    /// Always `true` via `list_active_timers` (`WHERE active = 1`); `get_timer`
    /// has no such filter, so `dismiss_timer` reads this directly to refuse
    /// reviving an already-cancelled timer.
    pub active: bool,
    pub meta_json: Option<String>,
    /// `None` while counting down normally; set to the sweep's `now` the
    /// moment `target_at` is noticed passed, instead of immediately
    /// deactivating/rescheduling -- the row stays `active = 1` with a past
    /// `target_at` until `dismiss_timer` clears it (see migration 0014).
    pub fired_at: Option<i64>,
}

fn map_timer_row(row: &rusqlite::Row) -> rusqlite::Result<TimerRow> {
    Ok(TimerRow {
        id: row.get(0)?,
        label: row.get(1)?,
        kind: row.get(2)?,
        started_at: row.get(3)?,
        target_at: row.get(4)?,
        repeat_secs: row.get(5)?,
        notify: row.get::<_, i64>(6)? != 0,
        active: row.get::<_, i64>(7)? != 0,
        meta_json: row.get(8)?,
        fired_at: row.get(9)?,
    })
}

const TIMER_COLUMNS: &str =
    "id, label, kind, started_at, target_at, repeat_secs, notify, active, meta_json, fired_at";

pub fn list_active_timers(conn: &Connection) -> rusqlite::Result<Vec<TimerRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {TIMER_COLUMNS} FROM timers WHERE active = 1 ORDER BY target_at ASC"
    ))?;
    let rows = stmt.query_map([], map_timer_row)?.collect();
    rows
}

#[allow(clippy::too_many_arguments)]
pub fn insert_timer(
    conn: &Connection,
    label: &str,
    kind: &str,
    started_at: i64,
    target_at: i64,
    repeat_secs: Option<i64>,
    notify: bool,
    meta_json: Option<&str>,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO timers (label, kind, started_at, target_at, repeat_secs, notify, active, meta_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7)",
        params![label, kind, started_at, target_at, repeat_secs, notify as i64, meta_json],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn get_timer(conn: &Connection, id: i64) -> rusqlite::Result<Option<TimerRow>> {
    conn.query_row(
        &format!("SELECT {TIMER_COLUMNS} FROM timers WHERE id = ?1"),
        params![id],
        map_timer_row,
    )
    .optional()
}

pub fn deactivate_timer(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE timers SET active = 0 WHERE id = ?1", params![id])?;
    Ok(())
}

/// Rearms a repeating timer for its next cycle rather than inserting a new
/// row -- keeps one stable id across every recurrence of the same timer.
/// Always clears `fired_at`: every caller (the dismiss flow) is rescheduling
/// specifically *because* the fired state is being acknowledged.
pub fn reschedule_timer(
    conn: &Connection,
    id: i64,
    started_at: i64,
    target_at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE timers SET started_at = ?2, target_at = ?3, fired_at = NULL WHERE id = ?1",
        params![id, started_at, target_at],
    )?;
    Ok(())
}

/// Marks a timer as fired-and-awaiting-dismissal (see migration 0014) --
/// called once by the sweep the moment `target_at` is noticed passed,
/// instead of immediately deactivating/rescheduling it.
pub fn mark_timer_fired(conn: &Connection, id: i64, fired_at: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE timers SET fired_at = ?2 WHERE id = ?1",
        params![id, fired_at],
    )?;
    Ok(())
}

// --- Mojang UUID cache (docs/SPEC.md §8 M4a) ----------------------------

pub struct MojangCacheRow {
    pub uuid: String,
    pub ign: String,
    pub resolved_at: i64,
}

pub fn get_mojang_cache(
    conn: &Connection,
    ign_lower: &str,
) -> rusqlite::Result<Option<MojangCacheRow>> {
    conn.query_row(
        "SELECT uuid, ign, resolved_at FROM mojang_uuid_cache WHERE ign_lower = ?1",
        params![ign_lower],
        |row| {
            Ok(MojangCacheRow {
                uuid: row.get(0)?,
                ign: row.get(1)?,
                resolved_at: row.get(2)?,
            })
        },
    )
    .optional()
}

pub fn upsert_mojang_cache(
    conn: &Connection,
    ign_lower: &str,
    uuid: &str,
    ign: &str,
    resolved_at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO mojang_uuid_cache (ign_lower, uuid, ign, resolved_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(ign_lower) DO UPDATE SET
            uuid = excluded.uuid, ign = excluded.ign, resolved_at = excluded.resolved_at",
        params![ign_lower, uuid, ign, resolved_at],
    )?;
    Ok(())
}

// --- SkyBlock profiles cache (docs/SPEC.md §4, §8 M4a) ------------------

pub struct ProfileRow {
    pub profile_id: String,
    pub player_uuid: String,
    pub ign: String,
    pub cute_name: Option<String>,
    pub game_mode: Option<String>,
    pub selected: bool,
    pub data_json: String,
    pub fetched_at: i64,
}

const PROFILE_COLUMNS: &str =
    "profile_id, player_uuid, ign, cute_name, game_mode, selected, data_json, fetched_at";

fn map_profile_row(row: &rusqlite::Row) -> rusqlite::Result<ProfileRow> {
    Ok(ProfileRow {
        profile_id: row.get(0)?,
        player_uuid: row.get(1)?,
        ign: row.get(2)?,
        cute_name: row.get(3)?,
        game_mode: row.get(4)?,
        selected: row.get::<_, i64>(5)? != 0,
        data_json: row.get(6)?,
        fetched_at: row.get(7)?,
    })
}

pub fn get_profiles_for_player(
    conn: &Connection,
    player_uuid: &str,
) -> rusqlite::Result<Vec<ProfileRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PROFILE_COLUMNS} FROM profiles WHERE player_uuid = ?1 ORDER BY selected DESC, cute_name ASC"
    ))?;
    let rows = stmt
        .query_map(params![player_uuid], map_profile_row)?
        .collect();
    rows
}

/// Replaces every cached profile row for one player in a single transaction
/// -- mirrors `replace_active_bins`'s delete-then-insert shape, scoped to
/// `player_uuid` rather than the whole table (other players' cached rows
/// are untouched).
pub fn replace_profiles_for_player(
    conn: &mut Connection,
    player_uuid: &str,
    rows: &[ProfileRow],
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        tx.execute(
            "DELETE FROM profiles WHERE player_uuid = ?1",
            params![player_uuid],
        )?;
        let mut stmt = tx.prepare(
            "INSERT INTO profiles
             (profile_id, player_uuid, ign, cute_name, game_mode, selected, data_json, fetched_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        )?;
        for r in rows {
            stmt.execute(params![
                r.profile_id,
                r.player_uuid,
                r.ign,
                r.cute_name,
                r.game_mode,
                r.selected as i64,
                r.data_json,
                r.fetched_at,
            ])?;
        }
    }
    tx.commit()
}

// --- tracked players (docs/SPEC.md §8 M4a) -------------------------------

pub struct TrackedPlayerRow {
    pub uuid: String,
    pub ign: String,
    pub added_at: i64,
}

pub fn list_tracked_players(conn: &Connection) -> rusqlite::Result<Vec<TrackedPlayerRow>> {
    let mut stmt =
        conn.prepare("SELECT uuid, ign, added_at FROM tracked_players ORDER BY added_at ASC")?;
    let rows = stmt
        .query_map([], |row| {
            Ok(TrackedPlayerRow {
                uuid: row.get(0)?,
                ign: row.get(1)?,
                added_at: row.get(2)?,
            })
        })?
        .collect();
    rows
}

pub fn add_tracked_player(
    conn: &Connection,
    uuid: &str,
    ign: &str,
    added_at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO tracked_players (uuid, ign, added_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(uuid) DO UPDATE SET ign = excluded.ign",
        params![uuid, ign, added_at],
    )?;
    Ok(())
}

pub fn remove_tracked_player(conn: &Connection, uuid: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM tracked_players WHERE uuid = ?1", params![uuid])?;
    Ok(())
}

// --- item_valuations (docs/SPEC.md §3, §8 M4c) -----------------------------

pub struct ItemValuationRow {
    pub base: Option<f64>,
    pub total: f64,
    pub breakdown_json: String,
    pub unpriced_json: String,
    pub computed_at: i64,
}

pub fn get_item_valuation(
    conn: &Connection,
    item_hash: &str,
    price_epoch: i64,
) -> rusqlite::Result<Option<ItemValuationRow>> {
    conn.query_row(
        "SELECT base, total, breakdown_json, unpriced_json, computed_at
         FROM item_valuations WHERE item_hash = ?1 AND price_epoch = ?2",
        params![item_hash, price_epoch],
        |row| {
            Ok(ItemValuationRow {
                base: row.get(0)?,
                total: row.get(1)?,
                breakdown_json: row.get(2)?,
                unpriced_json: row.get(3)?,
                computed_at: row.get(4)?,
            })
        },
    )
    .optional()
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_item_valuation(
    conn: &Connection,
    item_hash: &str,
    price_epoch: i64,
    base: Option<f64>,
    total: f64,
    breakdown_json: &str,
    unpriced_json: &str,
    computed_at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO item_valuations
            (item_hash, price_epoch, base, total, breakdown_json, unpriced_json, computed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(item_hash, price_epoch) DO UPDATE SET
            base = excluded.base, total = excluded.total,
            breakdown_json = excluded.breakdown_json, unpriced_json = excluded.unpriced_json,
            computed_at = excluded.computed_at",
        params![
            item_hash,
            price_epoch,
            base,
            total,
            breakdown_json,
            unpriced_json,
            computed_at
        ],
    )?;
    Ok(())
}

// --- chat history (docs/SPEC.md §6, §8 M5 5c) ---------------------------

pub struct ChatConversationRow {
    pub id: i64,
    pub title: String,
    pub provider: String,
    pub model: String,
    pub created_at: i64,
    pub updated_at: i64,
}

fn map_chat_conversation_row(row: &rusqlite::Row) -> rusqlite::Result<ChatConversationRow> {
    Ok(ChatConversationRow {
        id: row.get(0)?,
        title: row.get(1)?,
        provider: row.get(2)?,
        model: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

const CHAT_CONVERSATION_COLUMNS: &str = "id, title, provider, model, created_at, updated_at";

pub fn insert_chat_conversation(
    conn: &Connection,
    title: &str,
    provider: &str,
    model: &str,
    now: i64,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO chat_conversations (title, provider, model, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?4)",
        params![title, provider, model, now],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn list_chat_conversations(conn: &Connection) -> rusqlite::Result<Vec<ChatConversationRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {CHAT_CONVERSATION_COLUMNS} FROM chat_conversations ORDER BY updated_at DESC"
    ))?;
    let rows = stmt.query_map([], map_chat_conversation_row)?.collect();
    rows
}

pub fn get_chat_conversation(
    conn: &Connection,
    id: i64,
) -> rusqlite::Result<Option<ChatConversationRow>> {
    conn.query_row(
        &format!("SELECT {CHAT_CONVERSATION_COLUMNS} FROM chat_conversations WHERE id = ?1"),
        params![id],
        map_chat_conversation_row,
    )
    .optional()
}

pub fn delete_chat_conversation(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM chat_conversations WHERE id = ?1", params![id])?;
    Ok(())
}

pub struct ChatMessageRow {
    pub turn_json: String,
    pub hit_round_cap: bool,
    pub number_flags_json: Option<String>,
}

/// One turn to append, as the caller (`services::chat`) wants it stored --
/// `hit_round_cap`/`number_flags_json` are only ever non-default on the
/// final synthesized Assistant turn of a user-message cycle, never on the
/// intermediate tool-call/tool-result turns alongside it.
pub struct NewChatMessage {
    pub turn_json: String,
    pub hit_round_cap: bool,
    pub number_flags_json: Option<String>,
}

pub fn get_chat_messages(conn: &Connection, conversation_id: i64) -> rusqlite::Result<Vec<ChatMessageRow>> {
    let mut stmt = conn.prepare(
        "SELECT seq, turn_json, hit_round_cap, number_flags_json FROM chat_messages
         WHERE conversation_id = ?1 ORDER BY seq ASC",
    )?;
    let rows = stmt
        .query_map(params![conversation_id], |row| {
            Ok(ChatMessageRow {
                turn_json: row.get(1)?,
                hit_round_cap: row.get::<_, i64>(2)? != 0,
                number_flags_json: row.get(3)?,
            })
        })?
        .collect();
    rows
}

/// Appends `messages` in order, `seq` continuing from whatever's already
/// stored for this conversation (never renumbered) -- one transaction so a
/// mid-turn crash can't leave a partial tool-call/tool-result sequence
/// behind. Also bumps `chat_conversations.updated_at` so the conversation
/// list (`list_chat_conversations`, ordered by it) reflects recent activity.
pub fn append_chat_messages(
    conn: &mut Connection,
    conversation_id: i64,
    messages: &[NewChatMessage],
    now: i64,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        let next_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM chat_messages WHERE conversation_id = ?1",
            params![conversation_id],
            |row| row.get(0),
        )?;
        let mut stmt = tx.prepare(
            "INSERT INTO chat_messages (conversation_id, seq, turn_json, hit_round_cap, number_flags_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (i, m) in messages.iter().enumerate() {
            stmt.execute(params![
                conversation_id,
                next_seq + i as i64,
                m.turn_json,
                m.hit_round_cap as i64,
                m.number_flags_json,
                now,
            ])?;
        }
        tx.execute(
            "UPDATE chat_conversations SET updated_at = ?2 WHERE id = ?1",
            params![conversation_id, now],
        )?;
    }
    tx.commit()
}
