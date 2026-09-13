-- Timers & the SkyBlock calendar (docs/SPEC.md §8 M3c).
--
-- `timers` covers both free-form user timers (`create_timer`) and one-click
-- forge-slot timers (`create_forge_timer`) -- `kind` distinguishes them for
-- the UI, `meta_json` carries kind-specific extras (e.g. the forge recipe id)
-- without a schema change per timer kind. `target_at` is the only thing a
-- restart-survival recompute reads -- never derive a timer's remaining time
-- from elapsed process time, since the app is closed most of the time.
CREATE TABLE IF NOT EXISTS timers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    label TEXT NOT NULL,
    kind TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    target_at INTEGER NOT NULL,
    repeat_secs INTEGER,
    notify INTEGER NOT NULL DEFAULT 1,
    active INTEGER NOT NULL DEFAULT 1,
    meta_json TEXT
);
CREATE INDEX IF NOT EXISTS idx_timers_active ON timers(active, target_at);

-- Recurring SkyBlock calendar events, stored as *rules* (an anchor + repeat
-- interval, both in SkyBlock days since the SkyBlock Epoch) rather than
-- precomputed instances -- `services::calendar::list_upcoming_events`
-- derives the next occurrence(s) from the rule at read time. `rule_json`
-- shape: `{"anchor_sb_day_of_epoch": i64, "interval_sb_days": i64,
-- "duration_sb_days": f64}` (see docs/SPEC.md M3c notes for how each of the
-- 8 seeded events' numbers were derived from the wiki).
--
-- Seeded from the checked-in `config/calendar_events.json` on every startup
-- (`ingest::calendar::seed`), upserted so a user's `enabled` toggle survives
-- a re-seed after a config update -- never a blind overwrite of that column.
CREATE TABLE IF NOT EXISTS calendar_events (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    rule_json TEXT NOT NULL,
    notify_lead_secs INTEGER NOT NULL DEFAULT 0,
    enabled INTEGER NOT NULL DEFAULT 1,
    -- Unverified (NULL) rows are rendered as provisional in the UI, same
    -- meaning as `forge_recipes.verified_at` (CLAUDE.md data safety rule).
    verified_at INTEGER
);
