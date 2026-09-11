-- Reverse recipe index: which items use a given item as an ingredient.
-- Rebuilt from scratch on every NEU-REPO sync rather than incrementally
-- maintained, since a full items sync is cheap and recipes rarely change
-- between polls.
--
-- Superseded by recipe_ingredients (0006_recipes_rebuild.sql), which is
-- output-indexed across every NEU-REPO recipe shape rather than merged into
-- a single ingredient->item edge; this table is dropped in that migration.
CREATE TABLE IF NOT EXISTS recipe_uses (
    ingredient_id TEXT NOT NULL,
    item_id TEXT NOT NULL,
    PRIMARY KEY (ingredient_id, item_id)
);
CREATE INDEX IF NOT EXISTS idx_recipe_uses_ingredient ON recipe_uses(ingredient_id);
