//! Recipe lookups and reverse "what uses this" queries, built on the
//! `recipes` / `recipe_ingredients` index (docs/RECIPES_REBUILD.md §3.2).
//!
//! Three layers:
//! - `get_recipes` — single indexed lookup on `recipes.output_id`: every
//!   known way to obtain an item, any source type, unsorted.
//! - `get_recipe_tree` — recursive, priced, sorted view built on top of
//!   that: cheapest route first per node, cycle detection, depth cap.
//! - `get_recipe_uses` — reverse lookup on `recipe_ingredients`: what
//!   consumes a given item.
//!
//! Per-node cost is a lightweight stand-in for the not-yet-built
//! `get_craft_cost`: `min(direct market price, cheapest of the item's own
//! recipe routes)`, computed recursively down to `depth`. Market price
//! resolution order (SPEC.md §8 M4c / RECIPES_REBUILD.md §3.2): bazaar buy
//! price → lowest active BIN → sale median → NPC (this item's own cheapest
//! pure-coin `npc_shop` route — now resolvable per-product rather than
//! per-merchant-file, root cause B). Anything else resolves to
//! `unit_cost: None`, never a silent 0 (see CLAUDE.md "Data safety").
//!
//! Drop routes (mob loot) never carry a resolved cost, even when their
//! ingredient list is trivially empty — a drop chance is not a purchase
//! price and must never be ranked against one (RECIPES_REBUILD.md AC8).

use rusqlite::Connection;

use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::queries;
use crate::recipe::{self, COIN_ITEM_ID};
use crate::services::auctions;
use crate::services::bazaar;

/// Recursion never expands past this even if a caller passes a larger depth
/// — guards against a pathological/cyclic-but-not-quite-cyclic chain still
/// costing an unbounded number of DB lookups.
const MAX_DEPTH: u32 = 10;

/// Window for the "sale median" price-resolution channel. Not separately
/// specified anywhere; 7 days matches the raw bazaar-snapshot retention
/// window (SPEC.md §10 decision 3) as a reasonable default.
const SALE_MEDIAN_WINDOW_DAYS: i64 = 7;

#[derive(Debug, Error)]
pub enum CraftError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum CostSource {
    Bazaar,
    Bin,
    /// Nearest-rank median over completed sales in the last
    /// `SALE_MEDIAN_WINDOW_DAYS` days — a real clearing price, used when
    /// there's no bazaar listing or active BIN.
    SaleMedian,
    /// This item's own cheapest pure-coin `npc_shop` route.
    Npc,
    /// Cheapest resolved cost came from crafting the item's own recipe
    /// rather than buying it directly.
    Recipe,
    /// The flat 1-coin-per-unit leaf for `SKYBLOCK_COIN` costs.
    Coins,
    /// No bazaar listing, no active BIN, no sale history, no NPC route, and
    /// no priceable recipe route.
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ItemSummary {
    pub item_id: String,
    pub name: String,
    pub tier: Option<String>,
    /// Absolute path to the locally-cached icon file, or `None` if
    /// unavailable. Populated by `ingest::icons`, read-only here — see
    /// CLAUDE.md rule 2 ("UI never touches the network"): this is a cache
    /// lookup, never a fetch. The frontend turns this into a displayable
    /// URL via Tauri's `convertFileSrc`.
    pub icon_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct RecipeIngredient {
    pub count: i32,
    pub node: RecipeNode,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct RecipeRoute {
    pub source_type: recipe::RecipeSource,
    /// Provenance: the NEU file this route was found in (e.g.
    /// `"FARM_MERCHANT_NPC"`) — shown in the UI so "how do I get this"
    /// answers with *where*, per RECIPES_REBUILD.md §4.
    pub source_file: String,
    pub output_count: i32,
    pub ingredients: Vec<RecipeIngredient>,
    /// Cost to produce `output_count` units via this route. `None` if any
    /// ingredient's own cost is unresolved, or unconditionally for
    /// `source_type == Drop` — a drop chance is never a cost (AC8).
    pub total_cost: Option<f64>,
    /// Oldest `data_age_seconds` among this route's ingredients — the whole
    /// total is only as fresh as its stalest input. `None` iff `total_cost`
    /// is `None`.
    pub data_age_seconds: Option<i32>,
    /// `source_type == Drop` only — NEU's chance string verbatim (e.g.
    /// `"0.5%"`). Display-only, never parsed into a cost.
    pub drop_chance: Option<String>,
    /// Forge build time or katgrade upgrade time, in seconds. `None` for
    /// every other source type.
    pub duration_secs: Option<i32>,
    /// For `source_type == Crafting` only: the 9 crafting-grid cells, in
    /// `recipe::CRAFTING_GRID_SLOTS` order (A1,A2,A3,B1,B2,B3,C1,C2,C3),
    /// each holding an index into `ingredients` or `None` for an empty
    /// cell. `None` (not an empty vec) for every other source type —
    /// forge/trade/katgrade/npc_shop/drop have no cell geometry to draw.
    ///
    /// This indexes into `ingredients` rather than duplicating it: a
    /// crafting route's `ingredients` are already exactly its occupied
    /// cells in slot order (see `recipe::parse_crafting` — crafting
    /// ingredients are deliberately never merged), so the grid is just a
    /// view over them, not a second copy of a — potentially large,
    /// recursive — subtree.
    pub grid: Option<Vec<Option<i32>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct RecipeNode {
    pub item_id: String,
    pub name: String,
    pub tier: Option<String>,
    /// Cheapest resolved cost for one unit of this item.
    pub unit_cost: Option<f64>,
    pub cost_source: CostSource,
    /// True when this item already appears as an ancestor of itself in the
    /// current path — recursion stops here rather than looping forever.
    pub is_cycle: bool,
    /// True when the depth cap was reached here and this item does have
    /// further recipe routes that simply weren't expanded.
    pub truncated: bool,
    /// All known acquisition routes, cheapest per-unit cost first. Empty
    /// when the item has no known recipe (raw material / bazaar-only).
    pub routes: Vec<RecipeRoute>,
    /// Age of the price data behind `unit_cost` — the bazaar/BIN/sale/NPC
    /// snapshot age directly, or the oldest ingredient age feeding a
    /// Recipe-sourced cost. `None` iff `unit_cost` is `None` (see
    /// CLAUDE.md: every quantitative claim needs a data age; this is the
    /// one on this node's cost figure specifically).
    pub data_age_seconds: Option<i32>,
    /// Absolute path to the locally-cached icon file, or `None` if
    /// unavailable. See `ItemSummary::icon_path`.
    pub icon_path: Option<String>,
}

/// Looks up the locally-cached icon path for an item, if any (see
/// `ingest::icons`). Never fetches or generates one — a pure DB read.
/// `pub(crate)`: reused by `services::forge`.
pub(crate) fn icon_path_for(conn: &Connection, item_id: &str) -> Option<String> {
    queries::get_item_icon_path(conn, item_id).ok().flatten()
}

/// One resolved cost: the price itself, where it came from, and how stale
/// that source is. `pub(crate)`: `services::forge` reuses this for forge
/// ingredient cost, same resolution order, rather than a second resolver.
pub(crate) struct ResolvedCost {
    pub(crate) cost: f64,
    pub(crate) source: CostSource,
    pub(crate) data_age_seconds: i32,
}

/// Bazaar buy price → lowest active BIN → sale median → NPC → `None`.
/// `SKYBLOCK_COIN` is a fixed 1-coin-per-unit leaf, never looked up, always
/// fresh. `pub(crate)`: reused by `services::forge` for ingredient cost.
pub(crate) fn resolve_market_price(conn: &Connection, item_id: &str) -> Option<ResolvedCost> {
    if item_id == COIN_ITEM_ID {
        return Some(ResolvedCost {
            cost: 1.0,
            source: CostSource::Coins,
            data_age_seconds: 0,
        });
    }

    if let Ok(Some(quote)) = bazaar::get_bazaar_product(conn, item_id) {
        if quote.buy_price.is_finite() && quote.buy_price > 0.0 {
            return Some(ResolvedCost {
                cost: quote.buy_price,
                source: CostSource::Bazaar,
                data_age_seconds: quote.data_age_seconds,
            });
        }
    }

    if let Ok(Some(quote)) = auctions::get_lowest_bin(conn, item_id) {
        if quote.price.is_finite() && quote.price > 0.0 {
            return Some(ResolvedCost {
                cost: quote.price,
                source: CostSource::Bin,
                data_age_seconds: quote.data_age_seconds,
            });
        }
    }

    if let Ok(stats) = auctions::get_auction_stats(conn, item_id, SALE_MEDIAN_WINDOW_DAYS) {
        if let Some(median) = stats.median {
            if median.is_finite() && median > 0.0 {
                return Some(ResolvedCost {
                    cost: median,
                    source: CostSource::SaleMedian,
                    data_age_seconds: stats.data_age_seconds,
                });
            }
        }
    }

    // This item's own cheapest pure-coin npc_shop route (no other item
    // cost alongside the coins) — static reference data refreshed on every
    // NEU-REPO sync, not a live feed, so `data_age_seconds: 0` by the same
    // convention as the `Coins` leaf above.
    if let Ok(routes) = get_recipes(conn, item_id) {
        let npc_unit = routes
            .iter()
            .filter(|r| r.source_type == recipe::RecipeSource::NpcShop && r.inputs.is_empty())
            .filter_map(|r| {
                r.coins_cost
                    .map(|c| c as f64 / r.output_count.max(1) as f64)
            })
            .fold(f64::INFINITY, f64::min);
        if npc_unit.is_finite() {
            return Some(ResolvedCost {
                cost: npc_unit,
                source: CostSource::Npc,
                data_age_seconds: 0,
            });
        }
    }

    None
}

fn from_stored_row(row: &queries::StoredRecipeRow) -> Option<recipe::NormalizedRecipe> {
    Some(recipe::NormalizedRecipe {
        output_id: row.output_id.clone(),
        output_count: row.output_count,
        source_type: recipe::RecipeSource::parse(&row.source_type)?,
        source_file: row.source_file.clone(),
        grid: row
            .grid_json
            .as_deref()
            .and_then(|j| serde_json::from_str(j).ok()),
        inputs: serde_json::from_str(&row.inputs_json).ok()?,
        coins_cost: row.coins_cost,
        duration_secs: row.duration_secs,
        drop_chance: row.drop_chance.clone(),
    })
}

/// Single indexed lookup on `recipes.output_id` — every known way to obtain
/// `item_id`, any source type, unsorted. Rows that fail to deserialize
/// (shouldn't happen — this is our own previously-serialized data, not
/// external input) are skipped rather than propagated as an error, per the
/// project's tolerant-parsing rule.
pub fn get_recipes(
    conn: &Connection,
    item_id: &str,
) -> Result<Vec<recipe::NormalizedRecipe>, CraftError> {
    Ok(queries::recipes_for_output(conn, item_id)?
        .iter()
        .filter_map(from_stored_row)
        .collect())
}

/// `NormalizedRecipe::grid` already carries a full `Ingredient` per cell in
/// slot order, and `build_node` below constructs its flat `ingredients`
/// list by walking that same 9-cell array in the same order — so the k-th
/// occupied cell is always `ingredients[k]`. This just records that mapping
/// as cell-index -> ingredient-index, without a second copy of the
/// (potentially large, recursive) ingredient subtree.
fn build_grid_indices(grid: &[Option<recipe::Ingredient>; 9]) -> Vec<Option<i32>> {
    let mut next_ingredient_index = 0i32;
    grid.iter()
        .map(|cell| {
            cell.as_ref().map(|_| {
                let idx = next_ingredient_index;
                next_ingredient_index += 1;
                idx
            })
        })
        .collect()
}

/// (per-unit cost, staleness) for a route, `None` if the route's total cost
/// isn't fully resolved — always the case for a drop route (`total_cost` is
/// forced `None` at construction, see `build_node`).
fn route_unit_cost(route: &RecipeRoute) -> Option<(f64, i32)> {
    let total = route.total_cost?;
    Some((
        total / route.output_count.max(1) as f64,
        route.data_age_seconds.unwrap_or(0),
    ))
}

fn build_node(
    conn: &Connection,
    item_id: &str,
    depth_remaining: u32,
    ancestors: &mut Vec<String>,
) -> Result<RecipeNode, CraftError> {
    let market = resolve_market_price(conn, item_id);

    if ancestors.contains(&item_id.to_string()) {
        let item_row = queries::get_item(conn, item_id)?;
        let (unit_cost, cost_source, data_age_seconds) = match market {
            Some(m) => (Some(m.cost), m.source, Some(m.data_age_seconds)),
            None => (None, CostSource::Unknown, None),
        };
        return Ok(RecipeNode {
            item_id: item_id.to_string(),
            name: item_row
                .as_ref()
                .map(|r| r.name.clone())
                .unwrap_or_else(|| item_id.to_string()),
            tier: item_row.and_then(|r| r.tier),
            unit_cost,
            cost_source,
            is_cycle: true,
            truncated: false,
            routes: Vec::new(),
            data_age_seconds,
            icon_path: icon_path_for(conn, item_id),
        });
    }

    let item_row = queries::get_item(conn, item_id)?;
    let name = item_row
        .as_ref()
        .map(|r| r.name.clone())
        .unwrap_or_else(|| item_id.to_string());
    let tier = item_row.as_ref().and_then(|r| r.tier.clone());

    if depth_remaining == 0 {
        let has_routes = !get_recipes(conn, item_id)?.is_empty();
        let (unit_cost, cost_source, data_age_seconds) = match market {
            Some(m) => (Some(m.cost), m.source, Some(m.data_age_seconds)),
            None => (None, CostSource::Unknown, None),
        };
        return Ok(RecipeNode {
            item_id: item_id.to_string(),
            name,
            tier,
            unit_cost,
            cost_source,
            is_cycle: false,
            truncated: has_routes,
            routes: Vec::new(),
            data_age_seconds,
            icon_path: icon_path_for(conn, item_id),
        });
    }

    let normalized_routes = get_recipes(conn, item_id)?;

    ancestors.push(item_id.to_string());
    let mut routes = Vec::with_capacity(normalized_routes.len());
    for nr in normalized_routes {
        let is_drop = nr.source_type == recipe::RecipeSource::Drop;

        let mut ingredients = Vec::with_capacity(nr.inputs.len());
        for ing in &nr.inputs {
            let node = build_node(conn, &ing.item_id, depth_remaining - 1, ancestors)?;
            ingredients.push(RecipeIngredient {
                count: ing.qty,
                node,
            });
        }

        // `None` (not 0) if any ingredient's cost is unresolved — a partial
        // sum would understate the route as if the missing ingredient were
        // free (see CLAUDE.md "Data safety"). Drop routes are forced to
        // `None` unconditionally rather than folded — they have no
        // ingredients, which would otherwise trivially fold to `Some(0.0)`
        // and let a mob drop sort as "free," ahead of every purchasable
        // route. A drop chance is not a purchase cost (RECIPES_REBUILD.md
        // AC8).
        let total_cost_and_age = if is_drop {
            None
        } else {
            ingredients
                .iter()
                .try_fold((0.0_f64, 0_i32), |(sum, age), ing| {
                    let unit_cost = ing.node.unit_cost?;
                    let ing_age = ing.node.data_age_seconds.unwrap_or(0);
                    Some((sum + unit_cost * ing.count as f64, age.max(ing_age)))
                })
                .map(|(sum, age)| (sum + nr.coins_cost.unwrap_or(0) as f64, age))
        };

        let grid = nr.grid.as_ref().map(build_grid_indices);

        routes.push(RecipeRoute {
            source_type: nr.source_type,
            source_file: nr.source_file,
            output_count: nr.output_count,
            ingredients,
            total_cost: total_cost_and_age.map(|(cost, _)| cost),
            data_age_seconds: total_cost_and_age.map(|(_, age)| age),
            drop_chance: nr.drop_chance,
            duration_secs: nr.duration_secs,
            grid,
        });
    }
    ancestors.pop();

    routes.sort_by(|a, b| match (route_unit_cost(a), route_unit_cost(b)) {
        (Some((x, _)), Some((y, _))) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        // Neither route has a resolved cost, so this isn't a price
        // comparison either way — but still prefer a non-drop route first,
        // so an unpriced crafting route (which has a grid worth showing)
        // doesn't lose the default/first slot to an unpriced drop route.
        (None, None) => {
            let a_drop = a.source_type == recipe::RecipeSource::Drop;
            let b_drop = b.source_type == recipe::RecipeSource::Drop;
            a_drop.cmp(&b_drop)
        }
    });

    let recipe_best = routes.first().and_then(route_unit_cost);
    let (unit_cost, cost_source, data_age_seconds) = match (market, recipe_best) {
        (Some(m), Some((r, r_age))) if r < m.cost => (Some(r), CostSource::Recipe, Some(r_age)),
        (Some(m), _) => (Some(m.cost), m.source, Some(m.data_age_seconds)),
        (None, Some((r, r_age))) => (Some(r), CostSource::Recipe, Some(r_age)),
        (None, None) => (None, CostSource::Unknown, None),
    };

    Ok(RecipeNode {
        item_id: item_id.to_string(),
        name,
        tier,
        unit_cost,
        cost_source,
        is_cycle: false,
        truncated: false,
        routes,
        data_age_seconds,
        icon_path: icon_path_for(conn, item_id),
    })
}

/// `None` when `item_id` isn't a known item at all. An item that exists but
/// has no recipe still returns `Some` with an empty `routes` — that's a
/// meaningful "raw material / bazaar-only" answer, not a missing-item one.
pub fn get_recipe_tree(
    conn: &Connection,
    item_id: &str,
    depth: u32,
) -> Result<Option<RecipeNode>, CraftError> {
    if queries::get_item(conn, item_id)?.is_none() {
        return Ok(None);
    }
    let mut ancestors = Vec::new();
    let node = build_node(conn, item_id, depth.min(MAX_DEPTH), &mut ancestors)?;
    Ok(Some(node))
}

/// Reverse lookup: every item whose recipe references `item_id` as an
/// ingredient, from the index built at NEU-REPO ingest time.
pub fn get_recipe_uses(conn: &Connection, item_id: &str) -> Result<Vec<ItemSummary>, CraftError> {
    Ok(queries::recipe_uses_for(conn, item_id)?
        .into_iter()
        .map(|(item_id, name, tier)| {
            let icon_path = icon_path_for(conn, &item_id);
            ItemSummary {
                item_id,
                name,
                tier,
                icon_path,
            }
        })
        .collect())
}

/// `(item_id, name, tier)` — the shape `queries::all_item_summaries` and
/// `queries::recipe_uses_for` both return, before icon lookup is layered on.
type ItemRow = (String, String, Option<String>);

/// Minimal fuzzy item search scoped to the `recipe <item>` / `uses <item>`
/// palette commands. Deliberately not named `search_items` — that's the
/// general items service (separate M2 scope, not yet built) and will likely
/// want richer ranking/filtering than this.
pub fn search_recipe_items(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<ItemSummary>, CraftError> {
    let items = queries::all_item_summaries(conn)?;

    // Icon lookups happen only after truncating to `limit` — no point
    // querying `item_icons` for candidates that get discarded.
    let top: Vec<ItemRow> = if query.trim().is_empty() {
        let mut out = items;
        out.sort_by(|a, b| a.1.cmp(&b.1));
        out.truncate(limit);
        out
    } else {
        let matcher = SkimMatcherV2::default();
        let mut scored: Vec<(i64, ItemRow)> = items
            .into_iter()
            .filter_map(|(item_id, name, tier)| {
                let score = matcher
                    .fuzzy_match(&name, query)
                    .into_iter()
                    .chain(matcher.fuzzy_match(&item_id, query))
                    .max()?;
                Some((score, (item_id, name, tier)))
            })
            .collect();
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored.truncate(limit);
        scored.into_iter().map(|(_, item)| item).collect()
    };

    Ok(top
        .into_iter()
        .map(|(item_id, name, tier)| {
            let icon_path = icon_path_for(conn, &item_id);
            ItemSummary {
                item_id,
                name,
                tier,
                icon_path,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{now_unix, open_test_db};
    use crate::ingest::neu_repo;

    fn item(id: &str, recipe_json: Option<&str>) -> queries::ItemRow {
        queries::ItemRow {
            id: id.to_string(),
            name: id.to_string(),
            tier: None,
            category: None,
            npc_sell: None,
            recipe_json: recipe_json.map(str::to_string),
            raw_json: "{}".to_string(),
            updated_at: now_unix(),
        }
    }

    fn set_bazaar_price(conn: &mut Connection, product_id: &str, buy_price: f64) {
        queries::insert_bazaar_snapshots(
            conn,
            &[queries::BazaarSnapshotRow {
                product_id: product_id.to_string(),
                ts: now_unix(),
                buy_price,
                sell_price: buy_price * 0.9,
                buy_volume: 0,
                sell_volume: 0,
                buy_orders: 0,
                sell_orders: 0,
                buy_moving_week: 0,
                sell_moving_week: 0,
            }],
        )
        .unwrap();
    }

    /// Seeds the `recipes` / `recipe_ingredients` tables the same way a real
    /// NEU-REPO sync would: `(stem, item_json)` pairs go through
    /// `recipe::normalize` and `neu_repo::to_recipe_row`, exactly like
    /// `ingest::neu_repo::sync_blocking` does. Exercising the real
    /// normalize -> row -> insert pipeline in tests (rather than hand-built
    /// `RecipeRow`s) catches mismatches between the two that a synthetic
    /// fixture would hide.
    fn seed_recipes(conn: &mut Connection, entries: &[(&str, &str)]) {
        let rows: Vec<queries::RecipeRow> = entries
            .iter()
            .flat_map(|(stem, json)| {
                let value: serde_json::Value = serde_json::from_str(json).unwrap();
                recipe::normalize(stem, &value)
            })
            .map(neu_repo::to_recipe_row)
            .collect();
        queries::rebuild_recipes(conn, &rows).unwrap();
    }

    #[test]
    fn raw_material_prices_from_bazaar() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF", None)]).unwrap();
        set_bazaar_price(&mut conn, "LEAF", 5.0);

        let node = get_recipe_tree(&conn, "LEAF", 3).unwrap().unwrap();
        assert_eq!(node.unit_cost, Some(5.0));
        assert_eq!(node.cost_source, CostSource::Bazaar);
        assert!(node.routes.is_empty());
        assert_eq!(node.data_age_seconds, Some(0));
    }

    #[test]
    fn unknown_item_returns_none() {
        let conn = open_test_db();
        assert!(get_recipe_tree(&conn, "NOPE", 3).unwrap().is_none());
    }

    #[test]
    fn get_recipes_is_a_flat_indexed_lookup_independent_of_the_tree() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF", None), item("TWIG", None)]).unwrap();
        seed_recipes(
            &mut conn,
            &[("TWIG", r#"{"recipe":{"A2":"LEAF:2","count":1}}"#)],
        );

        let routes = get_recipes(&conn, "TWIG").unwrap();
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].source_type, recipe::RecipeSource::Crafting);
        assert_eq!(routes[0].source_file, "TWIG");
        assert_eq!(routes[0].inputs[0].item_id, "LEAF");

        assert!(get_recipes(&conn, "NOPE").unwrap().is_empty());
    }

    #[test]
    fn recipe_cost_rolls_up_from_ingredients() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF", None), item("TWIG", None)]).unwrap();
        seed_recipes(
            &mut conn,
            &[("TWIG", r#"{"recipe":{"A2":"LEAF:2","count":1}}"#)],
        );
        set_bazaar_price(&mut conn, "LEAF", 5.0);

        let node = get_recipe_tree(&conn, "TWIG", 3).unwrap().unwrap();
        assert_eq!(node.unit_cost, Some(10.0));
        assert_eq!(node.cost_source, CostSource::Recipe);
        assert_eq!(node.routes.len(), 1);
        assert_eq!(node.routes[0].total_cost, Some(10.0));
        assert_eq!(node.routes[0].ingredients[0].count, 2);
        assert_eq!(node.routes[0].ingredients[0].node.item_id, "LEAF");
    }

    #[test]
    fn cheaper_market_price_wins_over_recipe() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF", None), item("TWIG", None)]).unwrap();
        seed_recipes(
            &mut conn,
            &[("TWIG", r#"{"recipe":{"A2":"LEAF:2","count":1}}"#)],
        );
        set_bazaar_price(&mut conn, "LEAF", 5.0); // recipe cost would be 10
        set_bazaar_price(&mut conn, "TWIG", 1.0); // but TWIG is directly cheaper

        let node = get_recipe_tree(&conn, "TWIG", 3).unwrap().unwrap();
        assert_eq!(node.unit_cost, Some(1.0));
        assert_eq!(node.cost_source, CostSource::Bazaar);
    }

    #[test]
    fn multi_recipe_routes_are_ranked_cheapest_first() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF", None), item("BRANCH", None)]).unwrap();
        seed_recipes(
            &mut conn,
            &[(
                "BRANCH",
                r#"{"recipes":[
                    {"type":"crafting","A2":"LEAF:3","count":1},
                    {"type":"crafting","A2":"LEAF:1","count":1}
                ]}"#,
            )],
        );
        set_bazaar_price(&mut conn, "LEAF", 5.0);

        let node = get_recipe_tree(&conn, "BRANCH", 3).unwrap().unwrap();
        assert_eq!(node.routes.len(), 2);
        // cheapest route (1x LEAF = 5) sorts first, even though it was second in the JSON
        assert_eq!(node.routes[0].total_cost, Some(5.0));
        assert_eq!(node.routes[0].ingredients[0].count, 1);
        assert_eq!(node.routes[1].total_cost, Some(15.0));
        assert_eq!(node.unit_cost, Some(5.0));
    }

    #[test]
    fn recipe_cycle_is_detected_and_does_not_recurse_forever() {
        let mut conn = open_test_db();
        // A needs B, B needs A: a two-item cycle with no way out.
        queries::upsert_items(&mut conn, &[item("ITEM_A", None), item("ITEM_B", None)]).unwrap();
        seed_recipes(
            &mut conn,
            &[
                ("ITEM_A", r#"{"recipe":{"A2":"ITEM_B:1","count":1}}"#),
                ("ITEM_B", r#"{"recipe":{"A2":"ITEM_A:1","count":1}}"#),
            ],
        );

        let node = get_recipe_tree(&conn, "ITEM_A", 8).unwrap().unwrap();
        assert!(!node.is_cycle);
        let b_node = &node.routes[0].ingredients[0].node;
        assert_eq!(b_node.item_id, "ITEM_B");
        assert!(!b_node.is_cycle);
        let a_again = &b_node.routes[0].ingredients[0].node;
        assert_eq!(a_again.item_id, "ITEM_A");
        assert!(a_again.is_cycle);
        assert!(a_again.routes.is_empty());
        // Cycle has no priceable route anywhere in the loop, so cost is unknown.
        assert_eq!(node.unit_cost, None);
        assert_eq!(node.cost_source, CostSource::Unknown);
    }

    #[test]
    fn depth_cap_truncates_without_expanding_further() {
        let mut conn = open_test_db();
        queries::upsert_items(
            &mut conn,
            &[item("LEAF", None), item("TWIG", None), item("BRANCH", None)],
        )
        .unwrap();
        seed_recipes(
            &mut conn,
            &[
                ("TWIG", r#"{"recipe":{"A2":"LEAF:2","count":1}}"#),
                ("BRANCH", r#"{"recipe":{"A2":"TWIG:2","count":1}}"#),
            ],
        );
        set_bazaar_price(&mut conn, "LEAF", 5.0);

        // depth 1: BRANCH expands to TWIG, but TWIG itself is not expanded further.
        let node = get_recipe_tree(&conn, "BRANCH", 1).unwrap().unwrap();
        let twig_node = &node.routes[0].ingredients[0].node;
        assert_eq!(twig_node.item_id, "TWIG");
        assert!(twig_node.routes.is_empty());
        assert!(twig_node.truncated);
        assert_eq!(twig_node.unit_cost, None); // no direct market price for TWIG
        assert_eq!(node.unit_cost, None); // so BRANCH's recipe cost can't resolve either
    }

    #[test]
    fn recipe_uses_reverse_lookup() {
        let mut conn = open_test_db();
        queries::upsert_items(
            &mut conn,
            &[item("LEAF", None), item("TWIG", None), item("BRANCH", None)],
        )
        .unwrap();
        seed_recipes(
            &mut conn,
            &[
                ("TWIG", r#"{"recipe":{"A2":"LEAF:2","count":1}}"#),
                ("BRANCH", r#"{"recipe":{"A2":"LEAF:1","count":1}}"#),
            ],
        );

        let uses = get_recipe_uses(&conn, "LEAF").unwrap();
        let ids: Vec<&str> = uses.iter().map(|i| i.item_id.as_str()).collect();
        assert_eq!(ids, vec!["BRANCH", "TWIG"]); // alphabetical, per recipe_uses_for's ORDER BY name

        assert!(get_recipe_uses(&conn, "TWIG").unwrap().is_empty());
    }

    #[test]
    fn recipe_uses_dedupes_an_item_reachable_via_two_of_its_own_routes() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF", None), item("BRANCH", None)]).unwrap();
        seed_recipes(
            &mut conn,
            &[(
                "BRANCH",
                r#"{"recipes":[
                    {"type":"crafting","A2":"LEAF:1","count":1},
                    {"type":"forge","inputs":["LEAF:9"],"duration":10}
                ]}"#,
            )],
        );

        let uses = get_recipe_uses(&conn, "LEAF").unwrap();
        assert_eq!(uses.len(), 1, "BRANCH must appear once, not once per route");
        assert_eq!(uses[0].item_id, "BRANCH");
    }

    #[test]
    fn search_recipe_items_fuzzy_matches_name_or_id() {
        let mut conn = open_test_db();
        queries::upsert_items(
            &mut conn,
            &[item("ENCHANTED_REDSTONE", None), item("LEAF", None)],
        )
        .unwrap();

        let results = search_recipe_items(&conn, "redstone", 10).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].item_id, "ENCHANTED_REDSTONE");
    }

    #[test]
    fn crafting_route_exposes_a_9_cell_grid() {
        let mut conn = open_test_db();
        queries::upsert_items(
            &mut conn,
            &[item("LEAF", None), item("TWIG", None), item("BRANCH", None)],
        )
        .unwrap();
        seed_recipes(
            &mut conn,
            &[(
                "BRANCH",
                r#"{"recipe":{"A1":"LEAF:1","C3":"TWIG:2","count":1}}"#,
            )],
        );
        set_bazaar_price(&mut conn, "LEAF", 2.0);
        set_bazaar_price(&mut conn, "TWIG", 3.0);

        let node = get_recipe_tree(&conn, "BRANCH", 3).unwrap().unwrap();
        let route = &node.routes[0];
        let grid = route
            .grid
            .as_ref()
            .expect("crafting route must expose a grid");
        assert_eq!(grid.len(), 9);

        // A1 is cell 0, C3 is cell 8 in CRAFTING_GRID_SLOTS order.
        let a1 = grid[0].expect("A1 should be occupied");
        let c3 = grid[8].expect("C3 should be occupied");
        assert_eq!(route.ingredients[a1 as usize].node.item_id, "LEAF");
        assert_eq!(route.ingredients[c3 as usize].node.item_id, "TWIG");

        // Every other cell is empty.
        let occupied: Vec<usize> = grid
            .iter()
            .enumerate()
            .filter_map(|(i, cell)| cell.map(|_| i))
            .collect();
        assert_eq!(occupied, vec![0, 8]);
    }

    #[test]
    fn crafting_route_does_not_merge_duplicate_cells() {
        let mut conn = open_test_db();
        // Mirrors Enchanted Redstone Dust's real recipe shape: the same
        // ingredient in 5 separate cells.
        queries::upsert_items(&mut conn, &[item("LEAF", None), item("TWIG", None)]).unwrap();
        seed_recipes(
            &mut conn,
            &[(
                "TWIG",
                r#"{"recipe":{"A2":"LEAF:32","B1":"LEAF:32","B2":"LEAF:32","B3":"LEAF:32","C2":"LEAF:32","count":1}}"#,
            )],
        );
        set_bazaar_price(&mut conn, "LEAF", 5.0);

        let node = get_recipe_tree(&conn, "TWIG", 3).unwrap().unwrap();
        let route = &node.routes[0];

        // One entry per occupied cell, not collapsed into a single 160-count entry.
        assert_eq!(route.ingredients.len(), 5);
        assert!(route.ingredients.iter().all(|ing| ing.count == 32));
        // Cost math is unaffected by un-merging: 5 cells x 32 x 5.0 = 800.
        assert_eq!(route.total_cost, Some(800.0));

        let grid = route.grid.as_ref().unwrap();
        assert_eq!(grid.iter().filter(|c| c.is_some()).count(), 5);
        // Every occupied cell points at a distinct ingredient index.
        let mut indices: Vec<i32> = grid.iter().filter_map(|c| *c).collect();
        indices.sort_unstable();
        assert_eq!(indices, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn non_crafting_routes_have_no_grid() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF", None), item("TWIG", None)]).unwrap();
        seed_recipes(
            &mut conn,
            &[(
                "TWIG",
                r#"{"recipes":[{"type":"forge","inputs":["LEAF:2"],"count":1,"duration":60}]}"#,
            )],
        );
        set_bazaar_price(&mut conn, "LEAF", 5.0);

        let node = get_recipe_tree(&conn, "TWIG", 3).unwrap().unwrap();
        assert!(node.routes[0].grid.is_none());
        assert_eq!(node.routes[0].source_type, recipe::RecipeSource::Forge);
    }

    #[test]
    fn drop_route_never_ranks_above_a_purchasable_route_and_carries_no_cost() {
        let mut conn = open_test_db();
        // GEM is obtainable two ways: an expensive crafting recipe, and a
        // mob drop with no defined cost. The drop must never look "cheaper"
        // just because it has no ingredients to sum (RECIPES_REBUILD.md AC8).
        queries::upsert_items(
            &mut conn,
            &[
                item("LEAF", None),
                item("GEM", None),
                item("WOLF_MONSTER", None),
            ],
        )
        .unwrap();
        seed_recipes(
            &mut conn,
            &[
                ("GEM", r#"{"recipe":{"A2":"LEAF:100","count":1}}"#),
                (
                    "WOLF_MONSTER",
                    r#"{"recipes":[{"type":"drops","drops":[{"id":"GEM","chance":"1%"}]}]}"#,
                ),
            ],
        );
        set_bazaar_price(&mut conn, "LEAF", 5.0);

        let node = get_recipe_tree(&conn, "GEM", 3).unwrap().unwrap();
        assert_eq!(node.routes.len(), 2);

        let crafting = node
            .routes
            .iter()
            .find(|r| r.source_type == recipe::RecipeSource::Crafting)
            .unwrap();
        let drop = node
            .routes
            .iter()
            .find(|r| r.source_type == recipe::RecipeSource::Drop)
            .unwrap();

        assert_eq!(crafting.total_cost, Some(500.0));
        assert_eq!(
            drop.total_cost, None,
            "a drop route must never carry a cost"
        );
        assert_eq!(drop.drop_chance.as_deref(), Some("1%"));
        assert_eq!(drop.source_file, "WOLF_MONSTER");

        // The priced crafting route sorts first even though it's expensive
        // and the drop's (nonexistent) cost would trivially look like 0.
        assert_eq!(node.routes[0].source_type, recipe::RecipeSource::Crafting);
        assert_eq!(node.unit_cost, Some(500.0));
        assert_eq!(node.cost_source, CostSource::Recipe);
    }

    #[test]
    fn npc_shop_route_resolves_as_a_market_price_channel() {
        let mut conn = open_test_db();
        // WHEAT bought from a merchant for coins, no bazaar/BIN listing at all.
        queries::upsert_items(
            &mut conn,
            &[item("WHEAT", None), item("FARM_MERCHANT_NPC", None)],
        )
        .unwrap();
        seed_recipes(
            &mut conn,
            &[(
                "FARM_MERCHANT_NPC",
                r#"{"recipes":[{"type":"npc_shop","cost":["SKYBLOCK_COIN:7"],"result":"WHEAT:3"}]}"#,
            )],
        );

        let node = get_recipe_tree(&conn, "WHEAT", 1).unwrap().unwrap();
        assert_eq!(node.unit_cost, Some(7.0 / 3.0));
        assert_eq!(node.cost_source, CostSource::Npc);
        assert_eq!(node.data_age_seconds, Some(0));
    }

    #[test]
    fn sale_median_resolves_when_no_bazaar_or_bin_listing_exists() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("RARE_DROP", None)]).unwrap();
        queries::insert_auction_sales(
            &mut conn,
            &[
                queries::AuctionSaleRow {
                    uuid: "s1".to_string(),
                    item_id: Some("RARE_DROP".to_string()),
                    ts: now_unix(),
                    price: 100.0,
                    bin: true,
                    count: Some(1),
                    item_name: None,
                    tier: None,
                    attributes_json: None,
                },
                queries::AuctionSaleRow {
                    uuid: "s2".to_string(),
                    item_id: Some("RARE_DROP".to_string()),
                    ts: now_unix(),
                    price: 200.0,
                    bin: true,
                    count: Some(1),
                    item_name: None,
                    tier: None,
                    attributes_json: None,
                },
            ],
        )
        .unwrap();

        let node = get_recipe_tree(&conn, "RARE_DROP", 1).unwrap().unwrap();
        assert_eq!(node.cost_source, CostSource::SaleMedian);
        assert!(node.unit_cost.is_some());
    }

    #[test]
    fn icon_path_is_populated_when_cached_and_none_otherwise() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF", None), item("TWIG", None)]).unwrap();
        queries::upsert_item_icon(
            &conn,
            "LEAF",
            "ready",
            Some("vanilla"),
            Some("/icons/LEAF.png"),
            now_unix(),
        )
        .unwrap();
        queries::upsert_item_icon(&conn, "TWIG", "unavailable", None, None, now_unix()).unwrap();

        let leaf = get_recipe_tree(&conn, "LEAF", 1).unwrap().unwrap();
        assert_eq!(leaf.icon_path.as_deref(), Some("/icons/LEAF.png"));

        let twig = get_recipe_tree(&conn, "TWIG", 1).unwrap().unwrap();
        assert_eq!(twig.icon_path, None);

        // Same lookup flows through ItemSummary (search + reverse-uses), not
        // just RecipeNode.
        let results = search_recipe_items(&conn, "LEAF", 10).unwrap();
        assert_eq!(results[0].icon_path.as_deref(), Some("/icons/LEAF.png"));
    }

    /// RECIPES_REBUILD.md AC3 + AC4, run against a real NEU-REPO clone (same
    /// "real, non-committed local files" pattern as `ingest::icons`'s and
    /// `ingest::neu_repo`'s coverage tests):
    /// `SBC_TEST_NEU_REPO_ITEMS_DIR=<clone>/items cargo test recipes_rebuild_ac3_and_ac4 -- --ignored --nocapture`
    #[test]
    #[ignore = "requires a real, non-committed local NEU-REPO clone — see doc comment"]
    fn recipes_rebuild_ac3_and_ac4_against_real_neu_repo() {
        let items_dir = std::env::var("SBC_TEST_NEU_REPO_ITEMS_DIR")
            .expect("set SBC_TEST_NEU_REPO_ITEMS_DIR to a real NEU-REPO items/ directory");

        let (items, normalized) = neu_repo::parse_items(std::path::Path::new(&items_dir)).unwrap();
        let rows: Vec<queries::RecipeRow> = normalized
            .into_iter()
            .map(neu_repo::to_recipe_row)
            .collect();

        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &items).unwrap();
        queries::rebuild_recipes(&mut conn, &rows).unwrap();

        // AC3: cross-file lookup — three distinct source files for WHEAT.
        let wheat_routes = get_recipes(&conn, "WHEAT").unwrap();
        let source_files: std::collections::HashSet<&str> = wheat_routes
            .iter()
            .map(|r| r.source_file.as_str())
            .collect();
        println!("WHEAT source files: {source_files:?}");
        assert!(source_files.contains("FARM_MERCHANT_NPC"));
        assert!(source_files.contains("WINDMILL_OPERATOR_NPC"));
        assert!(source_files.contains("WHEAT"));

        // AC4: one confirmed example of each of the six types.
        let large_sack = get_recipes(&conn, "LARGE_FORAGING_SACK").unwrap();
        assert!(
            large_sack
                .iter()
                .any(|r| r.source_type == recipe::RecipeSource::Crafting && r.grid.is_some()),
            "LARGE_FORAGING_SACK must resolve as a crafting recipe with a grid"
        );

        let jade_gem = get_recipes(&conn, "PERFECT_JADE_GEM").unwrap();
        assert!(
            jade_gem
                .iter()
                .any(|r| r.source_type == recipe::RecipeSource::Forge),
            "PERFECT_JADE_GEM must resolve as a forge recipe"
        );

        let mosquito4 = get_recipes(&conn, "MOSQUITO;4").unwrap();
        assert!(
            mosquito4
                .iter()
                .any(|r| r.source_type == recipe::RecipeSource::KatGrade),
            "MOSQUITO;4 must resolve as a katgrade recipe"
        );

        let crooked = get_recipes(&conn, "CROOKED_ARTIFACT").unwrap();
        assert!(
            crooked
                .iter()
                .any(|r| r.source_type == recipe::RecipeSource::Trade),
            "CROOKED_ARTIFACT must resolve as a trade recipe"
        );

        assert!(
            wheat_routes
                .iter()
                .any(|r| r.source_type == recipe::RecipeSource::NpcShop),
            "WHEAT must resolve an npc_shop route"
        );

        let glacite_jewel = get_recipes(&conn, "GLACITE_JEWEL").unwrap();
        assert!(
            glacite_jewel
                .iter()
                .any(|r| r.source_type == recipe::RecipeSource::Drop
                    && r.source_file == "ICE_WALKER_MONSTER"),
            "GLACITE_JEWEL must resolve a drop route from ICE_WALKER_MONSTER"
        );

        println!("RECIPES_REBUILD.md AC3 and AC4 verified against real NEU-REPO clone");
    }
}
