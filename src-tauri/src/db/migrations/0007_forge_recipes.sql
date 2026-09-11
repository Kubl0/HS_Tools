-- Forge recipes (docs/SPEC.md §8 M2c, docs/FORGE_DATA.md). Structural data
-- (inputs/output/count) is copied from the `recipes` table's own
-- source_type='forge' rows on every NEU-REPO sync -- forge recipe *shape*
-- doesn't drift the way forge *durations* do. `base_duration_secs` and
-- `unlock_hotm` instead come from the checked-in config
-- (src-tauri/config/forge_recipes.json), which is the only source of truth
-- CLAUDE.md's "never trust an unverified duration" rule allows here.
--
-- `id` is the NEU-REPO output_id itself (matches `items.id` /
-- `recipes.output_id` elsewhere) -- no synthetic key needed since one output
-- item has exactly one forge route in every recipe observed so far.
CREATE TABLE IF NOT EXISTS forge_recipes (
    id TEXT PRIMARY KEY,
    output_item TEXT NOT NULL,
    output_count INTEGER NOT NULL DEFAULT 1,
    inputs_json TEXT NOT NULL,
    base_duration_secs INTEGER,
    unlock_hotm INTEGER,
    -- Extra requirement beyond a bare HotM level -- a collection tier
    -- ("Tungsten III collection") or an NPC/quest gate ("Talking to Dulin").
    -- Not in SPEC.md's original §4 schema sketch; added because real forge
    -- data needs it (see docs/FORGE_DATA.md) -- SPEC.md §4 updated to match.
    hotm_note TEXT,
    -- Provenance for base_duration_secs/unlock_hotm specifically, not the
    -- recipe structure above. 'neu-repo (unverified)' + NULL verified_at
    -- means "not checked against the game or wiki -- do not trust the
    -- coins/hour derived from this row as settled fact" (CLAUDE.md data
    -- safety rule).
    source TEXT NOT NULL,
    verified_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_forge_recipes_output ON forge_recipes(output_item);
