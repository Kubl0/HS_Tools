-- Completed sales from auctions_ended (M2a). Append-only, one row per
-- completed auction; polled every 60s to catch that endpoint's rolling
-- 60s window before it rolls off permanently.
CREATE TABLE IF NOT EXISTS auction_sales (
    uuid TEXT PRIMARY KEY,
    item_id TEXT,
    ts INTEGER NOT NULL,
    price REAL NOT NULL,
    bin INTEGER NOT NULL,
    -- NULL only when item_bytes' identity decode failed outright (never a
    -- stand-in for a real stack size — see ingest::hypixel::ItemIdentity).
    count INTEGER,
    item_name TEXT,
    tier TEXT,
    attributes_json TEXT
);
CREATE INDEX IF NOT EXISTS idx_sales_item_ts ON auction_sales(item_id, ts DESC);

-- Current active BIN listings, replaced transactionally on each 5m sweep
-- of /skyblock/auctions (non-BIN auction-style listings are not stored).
CREATE TABLE IF NOT EXISTS active_bins (
    uuid TEXT PRIMARY KEY,
    item_id TEXT,
    price REAL NOT NULL,
    -- NULL only when item_bytes' identity decode failed outright (never a
    -- stand-in for a real stack size — see ingest::hypixel::ItemIdentity).
    count INTEGER,
    ends_at INTEGER NOT NULL,
    item_name TEXT,
    attributes_json TEXT,
    swept_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_active_bins_item_price ON active_bins(item_id, price ASC);
