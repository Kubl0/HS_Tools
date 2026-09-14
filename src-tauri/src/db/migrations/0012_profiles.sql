-- Mojang IGN -> UUID resolution (docs/SPEC.md §8 M4a). Keyless, on-demand
-- only -- resolved the first time an IGN is looked up, never polled.
-- Keyed by lowercased IGN since Mojang's lookup is case-insensitive;
-- `ign` keeps the last-seen canonical casing for display. `resolved_at`
-- backs a soft staleness re-check (see ingest::mojang) since a username can
-- be freed and reused by a different account after a rename -- a stale
-- mapping is a real, if rare, risk that a permanent cache would hide.
CREATE TABLE IF NOT EXISTS mojang_uuid_cache (
    ign_lower TEXT PRIMARY KEY,
    uuid TEXT NOT NULL,
    ign TEXT NOT NULL,
    resolved_at INTEGER NOT NULL
);

-- SkyBlock profiles (docs/SPEC.md §4), one row per (profile, player).
-- `data_json` is the *entire* raw member object Hypixel returned for this
-- player within this profile, kept verbatim regardless of how much of it
-- `services::profile` maps into typed sections -- see that module's doc
-- comment: the exact member JSON shape (skills/slayer/dungeons/mining_core/
-- collection sub-objects) is not yet verified against a live payload, since
-- this was built without a Hypixel API key. Keeping the raw JSON means a
-- wrong or outdated field-name guess in the parser never loses data
-- permanently -- a fix can re-derive from what's already stored, with no
-- re-fetch needed.
--
-- `game_mode`/`selected` extend the §4 sketch (needed for the multi-profile
-- switcher) but aren't gated by any per-field API setting, unlike the
-- member data itself.
--
-- `fetched_at` backs the 10-minute on-demand TTL (§8 M4a) -- the same
-- cache-or-fetch shape `services::wiki` already established for
-- `wiki_cache` (see that module's doc comment for why this on-demand shape
-- deviates from the ingest -> db -> services poller flow every other
-- domain uses).
CREATE TABLE IF NOT EXISTS profiles (
    profile_id TEXT NOT NULL,
    player_uuid TEXT NOT NULL,
    ign TEXT NOT NULL,
    cute_name TEXT,
    game_mode TEXT,
    selected INTEGER NOT NULL DEFAULT 0,
    data_json TEXT NOT NULL,
    networth REAL,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (profile_id, player_uuid)
);
CREATE INDEX IF NOT EXISTS idx_profiles_player ON profiles(player_uuid, fetched_at DESC);

-- Saved/tracked players for the profile panel's switcher (§8 M4a "save
-- tracked players") -- separate from `meta.default_ign` (a single
-- free-text fallback read elsewhere), this is a small ordered list the
-- user deliberately builds up via "track this player."
CREATE TABLE IF NOT EXISTS tracked_players (
    uuid TEXT PRIMARY KEY,
    ign TEXT NOT NULL,
    added_at INTEGER NOT NULL
);
