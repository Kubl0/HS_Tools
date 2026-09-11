//! Pure normalizer for NEU-REPO recipe shapes into `NormalizedRecipe` rows,
//! keyed by what they *produce* rather than which file they were found in.
//!
//! See docs/RECIPES_REBUILD.md. Deliberately has no DB or pricing knowledge:
//! `ingest::neu_repo` calls `normalize` once per NEU item file (across all
//! 8820, not just each item's own) and bulk-inserts the results into the
//! `recipes` / `recipe_ingredients` tables; `services::craft` queries those
//! tables by `output_id` rather than re-parsing JSON per lookup. Same
//! tolerant-parsing rule as everything else that touches NEU/Hypixel JSON:
//! unrecognized shapes are skipped, never panicked on.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Pseudo-item id NEU uses for a coin cost (`"SKYBLOCK_COIN:8.0"` in
/// `npc_shop`/`trade`/`katgrade` recipes). Never a real row in `items` —
/// extracted into `NormalizedRecipe::coins_cost` rather than left in
/// `inputs`, since it's a currency amount, not a craftable ingredient.
pub const COIN_ITEM_ID: &str = "SKYBLOCK_COIN";

/// Crafting-grid cell order. `pub(crate)`: `services::craft` reuses this
/// exact order when rendering the 9-cell grid, so the two stay in lockstep
/// by construction rather than by convention.
pub(crate) const CRAFTING_GRID_SLOTS: &[&str] =
    &["A1", "A2", "A3", "B1", "B2", "B3", "C1", "C2", "C3"];

const _: () = assert!(CRAFTING_GRID_SLOTS.len() == 9);

/// Which of the six NEU-REPO recipe shapes a `NormalizedRecipe` came from
/// (docs/RECIPES_REBUILD.md §2). `Drop` is not a craft in any purchasable
/// sense — it's a source, kept in the same table so `get_recipes` can
/// answer "how do I get this" uniformly, but it must never be cost-ranked
/// against a purchasable route (see RECIPES_REBUILD.md AC8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum RecipeSource {
    Crafting,
    Forge,
    Trade,
    NpcShop,
    KatGrade,
    Drop,
}

impl RecipeSource {
    /// The exact string `ingest::neu_repo` stores in `recipes.source_type` —
    /// matches NEU's own `type` value verbatim, except `Drop`: NEU's
    /// `"drops"` names the whole loot-table block, not the one-output-per-
    /// entry row it fans out into here.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RecipeSource::Crafting => "crafting",
            RecipeSource::Forge => "forge",
            RecipeSource::Trade => "trade",
            RecipeSource::NpcShop => "npc_shop",
            RecipeSource::KatGrade => "katgrade",
            RecipeSource::Drop => "drop",
        }
    }

    /// Inverse of `as_str`, for reconstructing a `NormalizedRecipe` from a
    /// stored `recipes` row. `None` for anything unrecognized (tolerant
    /// parsing rule — a corrupt row is skipped, not panicked on).
    pub(crate) fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "crafting" => RecipeSource::Crafting,
            "forge" => RecipeSource::Forge,
            "trade" => RecipeSource::Trade,
            "npc_shop" => RecipeSource::NpcShop,
            "katgrade" => RecipeSource::KatGrade,
            "drop" => RecipeSource::Drop,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ingredient {
    pub item_id: String,
    pub qty: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalizedRecipe {
    /// What this recipe produces — resolved per the §2 table, which is
    /// usually but not always the file it was found in (root cause B).
    pub output_id: String,
    pub output_count: i32,
    pub source_type: RecipeSource,
    /// Provenance: the NEU file stem this entry was read from (e.g.
    /// `"FARM_MERCHANT_NPC"`), shown in the UI so "how do I get this"
    /// answers with *where*.
    pub source_file: String,
    /// 9-cell grid in `CRAFTING_GRID_SLOTS` order, `Some` only for
    /// `Crafting`. Duplicate items across cells are never merged — one
    /// entry per occupied cell, matching the actual grid layout.
    pub grid: Option<[Option<Ingredient>; 9]>,
    /// Flat ingredient list, populated for every source type (for
    /// `Crafting` this is the grid's occupied cells in slot order) except
    /// `Drop`, which has none.
    pub inputs: Vec<Ingredient>,
    pub coins_cost: Option<i64>,
    /// Forge build time or katgrade upgrade time, in seconds.
    pub duration_secs: Option<i32>,
    /// `Drop` only — NEU's chance string verbatim (e.g. `"0.5%"`), never
    /// parsed into a number here since it's display-only, not a cost.
    pub drop_chance: Option<String>,
}

/// Parses an `"ITEM_ID:QTY"` ref (an ingredient, or an output like `result`/
/// `output`/a drop's `id`). Qty defaults to 1 if missing or unparsable
/// rather than dropping the entry — a malformed qty is still evidence the
/// ref is real. Splits on the *last* `:` so a pet id's tier suffix
/// (`"MOSQUITO;4"`) round-trips intact — pets use `;`, never `:`, for that.
fn parse_ingredient_ref(raw: &str) -> Option<Ingredient> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (id, qty) = match raw.rsplit_once(':') {
        Some((id, qty_str)) => (
            id.to_string(),
            qty_str.trim().parse::<f64>().unwrap_or(1.0).round() as i32,
        ),
        None => (raw.to_string(), 1),
    };
    if id.is_empty() {
        return None;
    }
    Some(Ingredient {
        item_id: id,
        qty: qty.max(1),
    })
}

/// Pulls `SKYBLOCK_COIN` entries out of a parsed ingredient list into a
/// summed coin cost — coins are a currency amount (`NormalizedRecipe::coins_cost`),
/// not a craftable ingredient a caller would ever recurse into.
fn split_coins(ingredients: Vec<Ingredient>) -> (Option<i64>, Vec<Ingredient>) {
    let mut coins: i64 = 0;
    let mut rest = Vec::with_capacity(ingredients.len());
    for ing in ingredients {
        if ing.item_id == COIN_ITEM_ID {
            coins += ing.qty as i64;
        } else {
            rest.push(ing);
        }
    }
    (if coins > 0 { Some(coins) } else { None }, rest)
}

fn output_count(route: &Value) -> i32 {
    route
        .get("count")
        .and_then(|v| v.as_f64())
        .map(|c| c.round() as i32)
        .filter(|c| *c > 0)
        .unwrap_or(1)
}

/// `overrideOutputId` else the file stem — the crafting/forge output rule.
/// Every other type names its output through its own field (`result` /
/// `output` / `drops[].id`) and never consults this.
fn resolved_output_id(route: &Value, stem: &str) -> String {
    route
        .get("overrideOutputId")
        .and_then(|v| v.as_str())
        .unwrap_or(stem)
        .to_string()
}

fn parse_string_list_field(route: &Value, field: &str) -> Vec<Ingredient> {
    route
        .get(field)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .filter_map(parse_ingredient_ref)
                .collect()
        })
        .unwrap_or_default()
}

/// Shared by shape 1 (singular `recipe`, no `type`, output forced to `stem`
/// by the caller) and typed `crafting` entries (output resolved via
/// `resolved_output_id`). Grid cells are never merged — one entry per
/// occupied cell — and a coin in a grid cell (never seen in practice, but
/// handled for consistency with every other type) is pulled into
/// `coins_cost` rather than rendered as a grid cell.
fn parse_crafting(route: &Value, output_id: String, source_file: &str) -> Option<NormalizedRecipe> {
    let mut grid: [Option<Ingredient>; 9] = Default::default();
    let mut inputs = Vec::new();
    let mut coins_total: i64 = 0;

    for (i, slot) in CRAFTING_GRID_SLOTS.iter().enumerate() {
        let Some(raw) = route.get(*slot).and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(ing) = parse_ingredient_ref(raw) else {
            continue;
        };
        if ing.item_id == COIN_ITEM_ID {
            coins_total += ing.qty as i64;
            continue;
        }
        grid[i] = Some(ing.clone());
        inputs.push(ing);
    }

    if inputs.is_empty() && coins_total == 0 {
        return None;
    }

    Some(NormalizedRecipe {
        output_id,
        output_count: output_count(route),
        source_type: RecipeSource::Crafting,
        source_file: source_file.to_string(),
        grid: Some(grid),
        inputs,
        coins_cost: (coins_total > 0).then_some(coins_total),
        duration_secs: None,
        drop_chance: None,
    })
}

fn parse_forge(route: &Value, stem: &str) -> Option<NormalizedRecipe> {
    let (coins_cost, inputs) = split_coins(parse_string_list_field(route, "inputs"));
    if inputs.is_empty() && coins_cost.is_none() {
        return None;
    }
    let duration_secs = route
        .get("duration")
        .and_then(|v| v.as_f64())
        .map(|d| d.round() as i32);

    Some(NormalizedRecipe {
        output_id: resolved_output_id(route, stem),
        output_count: output_count(route),
        source_type: RecipeSource::Forge,
        source_file: stem.to_string(),
        grid: None,
        inputs,
        coins_cost,
        duration_secs,
        drop_chance: None,
    })
}

/// `trade`'s `cost` is a single `"ITEM:COUNT"` string, not an array (unlike
/// `npc_shop`). Output comes from `result`, never `overrideOutputId` — that
/// key doesn't apply to this shape.
fn parse_trade(route: &Value, stem: &str) -> Option<NormalizedRecipe> {
    let cost = route
        .get("cost")
        .and_then(|v| v.as_str())
        .and_then(parse_ingredient_ref)?;
    let (coins_cost, inputs) = split_coins(vec![cost]);
    if inputs.is_empty() && coins_cost.is_none() {
        return None;
    }
    let result = parse_ingredient_ref(route.get("result")?.as_str()?)?;

    Some(NormalizedRecipe {
        output_id: result.item_id,
        output_count: result.qty,
        source_type: RecipeSource::Trade,
        source_file: stem.to_string(),
        grid: None,
        inputs,
        coins_cost,
        duration_secs: None,
        drop_chance: None,
    })
}

/// `npc_shop`'s `cost` is always an array (unlike `trade`), even when it
/// only ever holds one coin entry in practice. Output comes from `result`,
/// which may carry a `:qty` suffix (`"WHEAT:3"`).
fn parse_npc_shop(route: &Value, stem: &str) -> Option<NormalizedRecipe> {
    let (coins_cost, inputs) = split_coins(parse_string_list_field(route, "cost"));
    if inputs.is_empty() && coins_cost.is_none() {
        return None;
    }
    let result = parse_ingredient_ref(route.get("result")?.as_str()?)?;

    Some(NormalizedRecipe {
        output_id: result.item_id,
        output_count: result.qty,
        source_type: RecipeSource::NpcShop,
        source_file: stem.to_string(),
        grid: None,
        inputs,
        coins_cost,
        duration_secs: None,
        drop_chance: None,
    })
}

/// Kat pet-upgrade: the lower-tier pet (`input`, itself an item id that
/// recurses like any other ingredient) plus a coin cost plus optional item
/// costs (`items`). `output` is the literal upgraded pet id
/// (`"MOSQUITO;4"`) — never run through `parse_ingredient_ref`, since a
/// trailing `:qty` never applies here and would wrongly strip nothing (no
/// `:` present) but the `;` tier suffix must round-trip untouched either
/// way. Always produces exactly one of the upgraded pet.
fn parse_katgrade(route: &Value, stem: &str) -> Option<NormalizedRecipe> {
    let mut raw = Vec::new();
    if let Some(input) = route.get("input").and_then(|v| v.as_str()) {
        raw.push(Ingredient {
            item_id: input.to_string(),
            qty: 1,
        });
    }
    raw.extend(parse_string_list_field(route, "items"));
    let (coins_from_items, inputs) = split_coins(raw);

    let coins_field = route
        .get("coins")
        .and_then(|v| v.as_f64())
        .filter(|c| *c > 0.0)
        .map(|c| c.round() as i64);
    let coins_cost = match (coins_field, coins_from_items) {
        (Some(a), Some(b)) => Some(a + b),
        (Some(a), None) => Some(a),
        (None, b) => b,
    };

    if inputs.is_empty() && coins_cost.is_none() {
        return None;
    }
    let output = route.get("output").and_then(|v| v.as_str())?;
    let duration_secs = route
        .get("time")
        .and_then(|v| v.as_f64())
        .map(|t| t.round() as i32);

    Some(NormalizedRecipe {
        output_id: output.to_string(),
        output_count: 1,
        source_type: RecipeSource::KatGrade,
        source_file: stem.to_string(),
        grid: None,
        inputs,
        coins_cost,
        duration_secs,
        drop_chance: None,
    })
}

/// Mob loot table — a *source*, not a recipe: no inputs, no grid. One
/// `NormalizedRecipe` per `drops[]` entry since a single `type: "drops"`
/// block on a `*_MONSTER` file routinely names several distinct outputs
/// (e.g. `ICE_WALKER_MONSTER` drops five different gear pieces plus an
/// attribute shard). `drops[].id` is parsed the same way as any other
/// ingredient ref — it may carry both a pet-tier suffix and a `:qty`
/// (`"ATTRIBUTE_SHARD_ICE_ESSENCE;1:1"`), and `parse_ingredient_ref` splits
/// on the last `:` so the `;1` survives intact. `chance` is kept as NEU's
/// raw string (`"0.5%"`) — display-only, never a cost, never ranked against
/// a purchasable route.
fn parse_drops(route: &Value, stem: &str) -> Vec<NormalizedRecipe> {
    route
        .get("drops")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| {
                    let id_raw = entry.get("id").and_then(|v| v.as_str())?;
                    let parsed = parse_ingredient_ref(id_raw)?;
                    let drop_chance = entry
                        .get("chance")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    Some(NormalizedRecipe {
                        output_id: parsed.item_id,
                        output_count: parsed.qty,
                        source_type: RecipeSource::Drop,
                        source_file: stem.to_string(),
                        grid: None,
                        inputs: Vec::new(),
                        coins_cost: None,
                        duration_secs: None,
                        drop_chance,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn normalize_route(route: &Value, stem: &str) -> Vec<NormalizedRecipe> {
    let Some(recipe_type) = route.get("type").and_then(|v| v.as_str()) else {
        return Vec::new();
    };
    match recipe_type {
        "crafting" => parse_crafting(route, resolved_output_id(route, stem), stem)
            .into_iter()
            .collect(),
        "forge" => parse_forge(route, stem).into_iter().collect(),
        "trade" => parse_trade(route, stem).into_iter().collect(),
        "npc_shop" => parse_npc_shop(route, stem).into_iter().collect(),
        "katgrade" => parse_katgrade(route, stem).into_iter().collect(),
        "drops" => parse_drops(route, stem),
        _ => Vec::new(),
    }
}

/// Normalizes one NEU item file's recipe data into every route it defines,
/// keyed by what each route produces. `stem` is the file's own name (e.g.
/// `"FARM_MERCHANT_NPC"`) — used as the fallback/forced output id per shape
/// and always recorded as `source_file` for provenance.
///
/// Reads both the singular `recipe` key (2007 items, implicitly crafting,
/// no `type` field — see RECIPES_REBUILD.md §1 root cause A) and the plural
/// `recipes` array (1387 items, each entry typed) — 6 items carry both and
/// contribute routes from each. Malformed or unrecognized entries are
/// skipped, never panicked on.
pub fn normalize(stem: &str, item: &Value) -> Vec<NormalizedRecipe> {
    let mut out = Vec::new();

    if let Some(recipe) = item.get("recipe") {
        out.extend(parse_crafting(recipe, stem.to_string(), stem));
    }

    if let Some(routes) = item.get("recipes").and_then(|v| v.as_array()) {
        for route in routes {
            out.extend(normalize_route(route, stem));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(json: &str) -> Value {
        serde_json::from_str(json).unwrap()
    }

    fn grid_ids(nr: &NormalizedRecipe) -> Vec<Option<&str>> {
        nr.grid
            .as_ref()
            .expect("crafting recipe must have a grid")
            .iter()
            .map(|c| c.as_ref().map(|i| i.item_id.as_str()))
            .collect()
    }

    // --- shape 1: singular `recipe`, no `type` (AMBER_POWER_SCROLL-shaped) ---

    #[test]
    fn singular_recipe_with_no_type_field_resolves_as_crafting_output_stem() {
        let item = v(r#"{
            "internalname": "AMBER_POWER_SCROLL",
            "recipe": {
                "A1":"", "A2":"", "A3":"",
                "B1":"", "B2":"ENCHANTED_PAPER:16", "B3":"ENCHANTED_PAPER:16",
                "C1":"", "C2":"ENCHANTED_PAPER:16", "C3":"FINE_AMBER_GEM:16"
            }
        }"#);
        let recipes = normalize("AMBER_POWER_SCROLL", &item);
        assert_eq!(recipes.len(), 1);
        let nr = &recipes[0];
        assert_eq!(nr.output_id, "AMBER_POWER_SCROLL");
        assert_eq!(nr.output_count, 1);
        assert_eq!(nr.source_type, RecipeSource::Crafting);
        assert_eq!(nr.source_file, "AMBER_POWER_SCROLL");
        assert_eq!(nr.inputs.len(), 4);
        let grid = grid_ids(nr);
        assert_eq!(grid[4], Some("ENCHANTED_PAPER")); // B2
        assert_eq!(grid[5], Some("ENCHANTED_PAPER")); // B3
        assert_eq!(grid[7], Some("ENCHANTED_PAPER")); // C2
        assert_eq!(grid[8], Some("FINE_AMBER_GEM")); // C3
        assert_eq!(grid[0], None); // A1 empty
    }

    #[test]
    fn singular_recipe_honors_count_field_when_present() {
        // WHEAT-shaped: single A1 slot, explicit count: 9.
        let item = v(r#"{"recipe":{"A1":"HAY_BLOCK:1","count":9}}"#);
        let recipes = normalize("WHEAT", &item);
        assert_eq!(recipes.len(), 1);
        assert_eq!(recipes[0].output_count, 9);
        assert_eq!(recipes[0].output_id, "WHEAT");
    }

    // --- shape 2: typed `crafting` in the `recipes` array ---

    #[test]
    fn typed_crafting_uses_override_output_id_and_does_not_merge_duplicate_cells() {
        // LARGE_FORAGING_SACK-shaped: 8 duplicate ENCHANTED_BIRCH_LOG cells.
        let item = v(r#"{"recipes":[{
            "A1":"ENCHANTED_BIRCH_LOG:8","A2":"ENCHANTED_BIRCH_LOG:8","A3":"ENCHANTED_BIRCH_LOG:8",
            "B1":"ENCHANTED_BIRCH_LOG:8","B2":"MEDIUM_FORAGING_SACK:1","B3":"ENCHANTED_BIRCH_LOG:8",
            "C1":"ENCHANTED_BIRCH_LOG:8","C2":"ENCHANTED_BIRCH_LOG:8","C3":"ENCHANTED_BIRCH_LOG:8",
            "type":"crafting","count":1,"overrideOutputId":"LARGE_FORAGING_SACK"
        }]}"#);
        let recipes = normalize("LARGE_FORAGING_SACK", &item);
        assert_eq!(recipes.len(), 1);
        let nr = &recipes[0];
        assert_eq!(nr.output_id, "LARGE_FORAGING_SACK");
        assert_eq!(nr.source_type, RecipeSource::Crafting);
        // All 9 cells occupied, not collapsed — 8 birch log entries stay separate.
        assert_eq!(nr.inputs.len(), 9);
        assert_eq!(
            nr.inputs
                .iter()
                .filter(|i| i.item_id == "ENCHANTED_BIRCH_LOG")
                .count(),
            8
        );
        let grid = grid_ids(nr);
        assert_eq!(grid.iter().filter(|c| c.is_some()).count(), 9);
        assert_eq!(grid[4], Some("MEDIUM_FORAGING_SACK")); // B2
    }

    #[test]
    fn typed_crafting_without_override_falls_back_to_stem() {
        let item = v(r#"{"recipes":[{"A1":"REDSTONE:1","type":"crafting"}]}"#);
        let recipes = normalize("SOME_ITEM", &item);
        assert_eq!(recipes[0].output_id, "SOME_ITEM");
    }

    // --- forge ---

    #[test]
    fn forge_uses_override_output_id_inputs_array_and_duration() {
        // PERFECT_JADE_GEM-shaped.
        let item = v(r#"{"recipes":[{
            "type":"forge",
            "inputs":["FLAWLESS_JADE_GEM:5","JADE_CRYSTAL:1"],
            "count":1,
            "overrideOutputId":"PERFECT_JADE_GEM",
            "duration":72000
        }]}"#);
        let recipes = normalize("PERFECT_JADE_GEM", &item);
        assert_eq!(recipes.len(), 1);
        let nr = &recipes[0];
        assert_eq!(nr.output_id, "PERFECT_JADE_GEM");
        assert_eq!(nr.source_type, RecipeSource::Forge);
        assert_eq!(nr.grid, None);
        assert_eq!(nr.inputs.len(), 2);
        assert_eq!(nr.duration_secs, Some(72000));
    }

    // --- trade ---

    #[test]
    fn trade_cost_is_a_single_string_and_output_from_result() {
        // CROOKED_ARTIFACT-shaped: result has no `:qty` suffix.
        let item = v(r#"{"recipes":[{
            "type":"trade","cost":"ENCHANTED_EMERALD:38","result":"CROOKED_ARTIFACT"
        }]}"#);
        let recipes = normalize("CROOKED_ARTIFACT", &item);
        assert_eq!(recipes.len(), 1);
        let nr = &recipes[0];
        assert_eq!(nr.output_id, "CROOKED_ARTIFACT");
        assert_eq!(nr.output_count, 1);
        assert_eq!(nr.source_type, RecipeSource::Trade);
        assert_eq!(
            nr.inputs,
            vec![Ingredient {
                item_id: "ENCHANTED_EMERALD".to_string(),
                qty: 38
            }]
        );
    }

    // --- npc_shop ---

    #[test]
    fn npc_shop_cost_is_an_array_and_multiple_entries_yield_multiple_outputs() {
        // FARM_MERCHANT_NPC-shaped: one file, several npc_shop entries, each
        // naming a different product — this is root cause B in miniature.
        let item = v(r#"{"recipes":[
            {"type":"npc_shop","cost":["SKYBLOCK_COIN:7"],"result":"WHEAT:3"},
            {"type":"npc_shop","cost":["SKYBLOCK_COIN:7"],"result":"CARROT_ITEM:3"}
        ]}"#);
        let recipes = normalize("FARM_MERCHANT_NPC", &item);
        assert_eq!(recipes.len(), 2);
        let wheat = recipes.iter().find(|r| r.output_id == "WHEAT").unwrap();
        assert_eq!(wheat.output_count, 3);
        assert_eq!(wheat.source_type, RecipeSource::NpcShop);
        assert_eq!(wheat.source_file, "FARM_MERCHANT_NPC");
        assert!(
            wheat.inputs.is_empty(),
            "the coin cost must not appear in inputs"
        );
        assert_eq!(wheat.coins_cost, Some(7));
        assert!(recipes.iter().any(|r| r.output_id == "CARROT_ITEM"));
    }

    // --- katgrade ---

    #[test]
    fn katgrade_folds_input_items_and_coins_output_is_literal_pet_id() {
        // MOSQUITO;4-shaped.
        let item = v(r#"{"recipes":[{
            "type":"katgrade","coins":2500000,"time":432000,
            "input":"MOSQUITO;3","output":"MOSQUITO;4","items":["TARANTULA_SILK:64"]
        }]}"#);
        let recipes = normalize("MOSQUITO;4", &item);
        assert_eq!(recipes.len(), 1);
        let nr = &recipes[0];
        assert_eq!(nr.output_id, "MOSQUITO;4"); // AC5: `;4` intact, not split
        assert_eq!(nr.output_count, 1);
        assert_eq!(nr.source_type, RecipeSource::KatGrade);
        assert_eq!(nr.coins_cost, Some(2_500_000));
        assert_eq!(nr.duration_secs, Some(432000));
        let ids: Vec<&str> = nr.inputs.iter().map(|i| i.item_id.as_str()).collect();
        assert!(ids.contains(&"MOSQUITO;3")); // input pet id also intact
        assert!(ids.contains(&"TARANTULA_SILK"));
        assert!(
            !ids.contains(&COIN_ITEM_ID),
            "coins must not leak into inputs"
        );
    }

    // --- drops ---

    #[test]
    fn drops_yields_one_normalized_recipe_per_drop_and_preserves_tiered_qty_ids() {
        // ICE_WALKER_MONSTER-shaped.
        let item = v(r#"{"recipes":[{
            "type":"drops","name":"Glacite Walker","coins":8,
            "drops":[
                {"id":"GLACITE_JEWEL","chance":"0.5%"},
                {"id":"GLACITE_HELMET","chance":"0.5%"},
                {"id":"ATTRIBUTE_SHARD_ICE_ESSENCE;1:1","chance":"100%"}
            ]
        }]}"#);
        let recipes = normalize("ICE_WALKER_MONSTER", &item);
        assert_eq!(recipes.len(), 3);
        assert!(recipes.iter().all(|r| r.source_type == RecipeSource::Drop));
        assert!(recipes
            .iter()
            .all(|r| r.inputs.is_empty() && r.grid.is_none()));
        assert!(recipes
            .iter()
            .all(|r| r.source_file == "ICE_WALKER_MONSTER"));

        let jewel = recipes
            .iter()
            .find(|r| r.output_id == "GLACITE_JEWEL")
            .unwrap();
        assert_eq!(jewel.drop_chance.as_deref(), Some("0.5%"));

        // The pet-tier-like `;1` survives; only the trailing `:1` count is stripped.
        let shard = recipes
            .iter()
            .find(|r| r.output_id == "ATTRIBUTE_SHARD_ICE_ESSENCE;1")
            .expect("`;1` suffix must survive the `:1` count split");
        assert_eq!(shard.output_count, 1);
    }

    // --- cross-cutting ---

    #[test]
    fn items_with_neither_key_yield_no_recipes() {
        let item = v(r#"{"internalname":"SOME_MOB_DROP_ONLY_ITEM"}"#);
        assert!(normalize("SOME_MOB_DROP_ONLY_ITEM", &item).is_empty());
    }

    #[test]
    fn unrecognized_type_is_skipped_without_dropping_sibling_routes() {
        let item = v(r#"{"recipes":[
            {"type":"some_future_type","foo":"bar"},
            {"type":"trade","cost":"EMERALD:1","result":"X"}
        ]}"#);
        let recipes = normalize("X", &item);
        assert_eq!(recipes.len(), 1);
        assert_eq!(recipes[0].source_type, RecipeSource::Trade);
    }

    #[test]
    fn six_items_carrying_both_singular_and_plural_keys_contribute_both() {
        let item = v(r#"{
            "recipe": {"A1":"LEAF:1"},
            "recipes": [{"type":"forge","inputs":["TWIG:1"],"duration":10}]
        }"#);
        let recipes = normalize("BOTH_SHAPES", &item);
        assert_eq!(recipes.len(), 2);
        assert!(recipes
            .iter()
            .any(|r| r.source_type == RecipeSource::Crafting));
        assert!(recipes.iter().any(|r| r.source_type == RecipeSource::Forge));
    }

    #[test]
    fn malformed_recipe_value_does_not_panic() {
        assert!(normalize("X", &v(r#"{"recipe": "not an object"}"#)).is_empty());
        assert!(normalize("X", &v(r#"{"recipes": "not an array"}"#)).is_empty());
        assert!(normalize("X", &v("{}")).is_empty());
    }
}
