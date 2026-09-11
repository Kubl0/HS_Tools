-- Icon cache index: which items have a locally-cached icon file, and where.
-- Populated by ingest::icons after each NEU-REPO sync (see docs/SPEC.md
-- §3.6 / §4). The UI reads this via services::craft to build an asset://
-- URL — it never fetches or generates an icon itself.
CREATE TABLE IF NOT EXISTS item_icons (
    item_id TEXT PRIMARY KEY,
    status TEXT NOT NULL,        -- 'ready' | 'unavailable'
    source TEXT,                 -- 'vanilla' | 'skull' | 'hypixel_pack', NULL when unavailable
    icon_path TEXT,              -- absolute path on disk, NULL when unavailable
    fetched_at INTEGER NOT NULL
);
