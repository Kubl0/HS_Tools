-- Item database, populated from NEU-REPO (items/*.json).
CREATE TABLE IF NOT EXISTS items (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    tier TEXT,
    category TEXT,
    npc_sell REAL,
    recipe_json TEXT,
    raw_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

-- Bazaar snapshots, one row per product per poll (60s cadence). Raw rows are
-- pruned after 7 days by the nightly rollup job; bazaar_candles is the
-- long-term record.
CREATE TABLE IF NOT EXISTS bazaar_snapshots (
    product_id TEXT NOT NULL,
    ts INTEGER NOT NULL,
    buy_price REAL NOT NULL,
    sell_price REAL NOT NULL,
    buy_volume INTEGER NOT NULL,
    sell_volume INTEGER NOT NULL,
    buy_orders INTEGER NOT NULL,
    sell_orders INTEGER NOT NULL,
    buy_moving_week INTEGER NOT NULL,
    sell_moving_week INTEGER NOT NULL,
    PRIMARY KEY (product_id, ts)
);
CREATE INDEX IF NOT EXISTS idx_bz_product_ts ON bazaar_snapshots(product_id, ts DESC);

-- Rolled-up candles, computed nightly from bazaar_snapshots. Never pruned.
CREATE TABLE IF NOT EXISTS bazaar_candles (
    product_id TEXT NOT NULL,
    bucket INTEGER NOT NULL,
    interval TEXT NOT NULL,
    open REAL NOT NULL,
    high REAL NOT NULL,
    low REAL NOT NULL,
    close REAL NOT NULL,
    volume INTEGER NOT NULL,
    PRIMARY KEY (product_id, interval, bucket)
);
CREATE INDEX IF NOT EXISTS idx_bz_candle_lookup ON bazaar_candles(product_id, interval, bucket DESC);
