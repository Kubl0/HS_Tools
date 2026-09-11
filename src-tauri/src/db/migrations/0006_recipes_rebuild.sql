-- Recipe subsystem rebuild (docs/RECIPES_REBUILD.md). Supersedes recipe_uses
-- with an output-indexed recipes table built from ALL recipe shapes found
-- across NEU-REPO (crafting/forge/trade/npc_shop/katgrade/drops), keyed by
-- what each entry produces rather than which file it was found in — see
-- RECIPES_REBUILD.md §1 root cause B.
DROP TABLE IF EXISTS recipe_uses;

CREATE TABLE IF NOT EXISTS recipes (
    id INTEGER PRIMARY KEY,
    output_id TEXT NOT NULL,
    output_count INTEGER NOT NULL DEFAULT 1,
    source_type TEXT NOT NULL,
    source_file TEXT NOT NULL,
    grid_json TEXT,              -- NULL for non-crafting
    inputs_json TEXT NOT NULL,
    coins_cost INTEGER,
    duration_secs INTEGER,
    drop_chance TEXT
);
CREATE INDEX IF NOT EXISTS idx_recipes_output ON recipes(output_id);

-- Reverse index, derived from inputs_json at insert time: which recipes
-- consume a given ingredient. Rebuilt from scratch on every NEU-REPO sync,
-- same pattern as the recipe_uses table this replaces.
CREATE TABLE IF NOT EXISTS recipe_ingredients (
    recipe_id INTEGER NOT NULL,
    ingredient_id TEXT NOT NULL,
    PRIMARY KEY (recipe_id, ingredient_id)
);
CREATE INDEX IF NOT EXISTS idx_ringr_ingredient ON recipe_ingredients(ingredient_id);
