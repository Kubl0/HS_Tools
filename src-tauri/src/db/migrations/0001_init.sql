-- Key-value store for small app state that isn't secret: panel layout,
-- default IGN, last sweep timestamps (M1+), migration bookkeeping helpers.
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
