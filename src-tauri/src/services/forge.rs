//! Forge profit ranking (docs/SPEC.md §8 M2c, docs/FORGE_DATA.md).
//!
//! Input cost reuses `craft::resolve_market_price` — the exact bazaar → BIN
//! → sale median → NPC resolver the recipe tree already uses — rather than a
//! second resolver (CLAUDE.md: services are the single definition of an
//! operation). Output value has no equivalent to reuse: `resolve_market_price`
//! answers "cheapest way to *acquire* this," which is right for an
//! ingredient but wrong for what forging *produces* — so output value gets
//! its own resolver here, returning both an instant-sell and an order-sell
//! figure (bazaar sell_price vs. buy_price respectively; falls back to the
//! same figure for both once off the bazaar, since BIN/sale-median/NPC-sell
//! don't carry a separate "patient" price the way a bazaar order book does).
//!
//! Every duration this module produces traces back to `forge_recipes.source`/
//! `verified_at` (docs/FORGE_DATA.md) — `duration_verified` on every
//! `ForgeProfit`/`ForgeRecipe` is the caller's signal to render an unverified
//! number as provisional rather than fact, per CLAUDE.md's data-safety rule.

use std::sync::OnceLock;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::queries;
use crate::recipe;
use crate::services::auctions;
use crate::services::bazaar;
use crate::services::craft;

/// Same window `craft::resolve_market_price` uses for its sale-median
/// channel — kept in lockstep so an ingredient and an output resolved via
/// sale median mean the same thing.
const SALE_MEDIAN_WINDOW_DAYS: i64 = 7;

#[derive(Debug, Error)]
pub enum ForgeError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("recipe inputs failed to parse: {0}")]
    BadInputs(#[from] serde_json::Error),
}

// --- Quick Forge config (docs/FORGE_DATA.md) --------------------------------

const QUICK_FORGE_CONFIG_JSON: &str = include_str!("../../config/quick_forge.json");

#[derive(Debug, Deserialize)]
struct QuickForgeLevelBracket {
    min_level: i32,
    max_level: i32,
    reduction_pct: f64,
}

#[derive(Debug, Deserialize)]
struct QuickForgeConfig {
    source: String,
    provisional: bool,
    levels: Vec<QuickForgeLevelBracket>,
}

fn quick_forge_config() -> &'static QuickForgeConfig {
    static CONFIG: OnceLock<QuickForgeConfig> = OnceLock::new();
    CONFIG.get_or_init(|| {
        serde_json::from_str(QUICK_FORGE_CONFIG_JSON)
            .expect("config/quick_forge.json must parse — checked in, not user input")
    })
}

struct QuickForgeInfo {
    reduction_pct: f64,
    provisional: bool,
    source: String,
}

/// `level <= 0` (perk not taken) is 0% — the config's brackets start at 1.
/// A level past the table's last bracket (shouldn't happen; the perk caps at
/// 21) holds at that bracket's value rather than extrapolating.
fn quick_forge_reduction(level: i32) -> QuickForgeInfo {
    let cfg = quick_forge_config();
    let reduction_pct = if level <= 0 {
        0.0
    } else {
        cfg.levels
            .iter()
            .find(|b| level >= b.min_level && level <= b.max_level)
            .or_else(|| cfg.levels.last())
            .map(|b| b.reduction_pct)
            .unwrap_or(0.0)
    };
    QuickForgeInfo {
        reduction_pct,
        provisional: cfg.provisional,
        source: cfg.source.clone(),
    }
}

// --- forge recipe listing ---------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ForgeIngredient {
    pub item_id: String,
    pub name: String,
    pub qty: i32,
    pub icon_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ForgeRecipe {
    pub id: String,
    pub output_item: String,
    pub output_name: String,
    pub output_tier: Option<String>,
    pub output_count: i32,
    pub icon_path: Option<String>,
    pub inputs: Vec<ForgeIngredient>,
    /// `None` only for a recipe with no duration at all (shouldn't happen —
    /// every forge recipe has NEU-REPO's own `duration` as a floor even when
    /// unverified). `duration_verified` says whether to trust it.
    pub base_duration_secs: Option<i32>,
    pub unlock_hotm: Option<i32>,
    pub hotm_note: Option<String>,
    pub source: String,
    pub verified_at: Option<f64>,
    /// `verified_at.is_some()` — surfaced as its own field so the frontend
    /// never has to re-derive "is this provisional" from a timestamp.
    pub duration_verified: bool,
}

fn item_name_and_tier(conn: &Connection, item_id: &str) -> (String, Option<String>) {
    match queries::get_item(conn, item_id) {
        Ok(Some(row)) => (row.name, row.tier),
        _ => (item_id.to_string(), None),
    }
}

fn to_forge_recipe(
    conn: &Connection,
    row: queries::ForgeRecipeRow,
) -> Result<ForgeRecipe, ForgeError> {
    let ingredients: Vec<recipe::Ingredient> = serde_json::from_str(&row.inputs_json)?;
    let inputs = ingredients
        .into_iter()
        .map(|ing| {
            let (name, _tier) = item_name_and_tier(conn, &ing.item_id);
            ForgeIngredient {
                icon_path: craft::icon_path_for(conn, &ing.item_id),
                item_id: ing.item_id,
                name,
                qty: ing.qty,
            }
        })
        .collect();

    let (output_name, output_tier) = item_name_and_tier(conn, &row.output_item);

    Ok(ForgeRecipe {
        id: row.id,
        icon_path: craft::icon_path_for(conn, &row.output_item),
        output_item: row.output_item,
        output_name,
        output_tier,
        output_count: row.output_count,
        inputs,
        base_duration_secs: row.base_duration_secs,
        unlock_hotm: row.unlock_hotm,
        hotm_note: row.hotm_note,
        source: row.source,
        verified_at: row.verified_at.map(|v| v as f64),
        duration_verified: row.verified_at.is_some(),
    })
}

pub fn list_forge_recipes(conn: &Connection) -> Result<Vec<ForgeRecipe>, ForgeError> {
    queries::all_forge_recipes(conn)?
        .into_iter()
        .map(|row| to_forge_recipe(conn, row))
        .collect()
}

// --- output value resolution -------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum OutputValueSource {
    Bazaar,
    Bin,
    SaleMedian,
    /// `items.npc_sell` — a guaranteed but usually far-below-market floor,
    /// tried last.
    NpcSell,
}

struct OutputUnitValue {
    instant: f64,
    order: f64,
    data_age_seconds: i32,
    #[allow(dead_code)] // not yet surfaced on ForgeProfit; kept for future UI use
    source: OutputValueSource,
}

/// What one unit of `item_id` is worth if forged and sold — instant-sell
/// (bazaar `sell_price`, i.e. what "Sell Instantly" pays) vs. order-sell
/// (bazaar `buy_price`, i.e. roughly what listing your own sell offer at the
/// current ask nets you once it fills). Off the bazaar, BIN/sale-median/NPC
/// have no equivalent second number, so both fields hold the same value —
/// documented via `source`, not silently duplicated without explanation.
fn resolve_output_unit_value(conn: &Connection, item_id: &str) -> Option<OutputUnitValue> {
    if let Ok(Some(quote)) = bazaar::get_bazaar_product(conn, item_id) {
        if quote.sell_price.is_finite() && quote.sell_price > 0.0 {
            let order = if quote.buy_price.is_finite() && quote.buy_price > 0.0 {
                quote.buy_price
            } else {
                quote.sell_price
            };
            return Some(OutputUnitValue {
                instant: quote.sell_price,
                order,
                data_age_seconds: quote.data_age_seconds,
                source: OutputValueSource::Bazaar,
            });
        }
    }

    if let Ok(Some(bin)) = auctions::get_lowest_bin(conn, item_id) {
        if bin.price.is_finite() && bin.price > 0.0 {
            return Some(OutputUnitValue {
                instant: bin.price,
                order: bin.price,
                data_age_seconds: bin.data_age_seconds,
                source: OutputValueSource::Bin,
            });
        }
    }

    if let Ok(stats) = auctions::get_auction_stats(conn, item_id, SALE_MEDIAN_WINDOW_DAYS) {
        if let Some(median) = stats.median {
            if median.is_finite() && median > 0.0 {
                return Some(OutputUnitValue {
                    instant: median,
                    order: median,
                    data_age_seconds: stats.data_age_seconds,
                    source: OutputValueSource::SaleMedian,
                });
            }
        }
    }

    if let Ok(Some(item)) = queries::get_item(conn, item_id) {
        if let Some(npc_sell) = item.npc_sell {
            if npc_sell.is_finite() && npc_sell > 0.0 {
                return Some(OutputUnitValue {
                    instant: npc_sell,
                    order: npc_sell,
                    data_age_seconds: 0,
                    source: OutputValueSource::NpcSell,
                });
            }
        }
    }

    None
}

// --- forge profit ------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ForgeProfit {
    pub recipe_id: String,
    pub output_item: String,
    pub output_name: String,
    pub icon_path: Option<String>,
    /// Sum of each ingredient's resolved cost (bazaar buy → BIN → sale
    /// median → NPC, via `craft::resolve_market_price`). `None` if any
    /// ingredient has no resolvable price — never a partial sum that quietly
    /// treats a missing ingredient as free.
    pub input_cost: Option<f64>,
    pub output_value_instant: Option<f64>,
    pub output_value_order: Option<f64>,
    pub margin_instant: Option<f64>,
    pub margin_order: Option<f64>,
    pub base_duration_secs: Option<i32>,
    /// `base_duration_secs` after the Quick Forge reduction for the level
    /// passed in.
    pub duration_secs: Option<i32>,
    pub quick_forge_reduction_pct: f64,
    /// The Quick Forge *percentage table itself* is provisional (the wiki
    /// page it comes from contradicts itself — see docs/FORGE_DATA.md), same
    /// meaning as `duration_verified` but for the reduction applied, not the
    /// base duration.
    pub quick_forge_provisional: bool,
    pub quick_forge_source: String,
    pub coins_per_hour_instant: Option<f64>,
    pub coins_per_hour_order: Option<f64>,
    /// Whether `base_duration_secs` itself is wiki/game-verified — `false`
    /// means every coins_per_hour figure here rests on an unconfirmed
    /// number (docs/FORGE_DATA.md).
    pub duration_verified: bool,
    pub data_age_seconds: Option<i32>,
}

fn resolve_input_cost(
    conn: &Connection,
    inputs: &[recipe::Ingredient],
) -> (Option<f64>, Option<i32>) {
    inputs
        .iter()
        .try_fold((0.0_f64, 0_i32), |(sum, age), ing| {
            let resolved = craft::resolve_market_price(conn, &ing.item_id)?;
            Some((
                sum + resolved.cost * ing.qty as f64,
                age.max(resolved.data_age_seconds),
            ))
        })
        .map_or((None, None), |(sum, age)| (Some(sum), Some(age)))
}

fn build_forge_profit(
    conn: &Connection,
    row: &queries::ForgeRecipeRow,
    quick_forge_level: i32,
) -> Result<ForgeProfit, ForgeError> {
    let inputs: Vec<recipe::Ingredient> = serde_json::from_str(&row.inputs_json)?;
    let (input_cost, input_age) = resolve_input_cost(conn, &inputs);

    let output = resolve_output_unit_value(conn, &row.output_item);
    let count = row.output_count.max(1) as f64;
    let output_value_instant = output.as_ref().map(|o| o.instant * count);
    let output_value_order = output.as_ref().map(|o| o.order * count);
    let output_age = output.as_ref().map(|o| o.data_age_seconds);

    let margin_instant = match (output_value_instant, input_cost) {
        (Some(v), Some(c)) => Some(v - c),
        _ => None,
    };
    let margin_order = match (output_value_order, input_cost) {
        (Some(v), Some(c)) => Some(v - c),
        _ => None,
    };

    let qf = quick_forge_reduction(quick_forge_level);
    let duration_secs = row.base_duration_secs.map(|d| {
        ((d as f64) * (1.0 - qf.reduction_pct / 100.0))
            .round()
            .max(0.0) as i32
    });

    let coins_per_hour = |margin: Option<f64>| -> Option<f64> {
        match (margin, duration_secs) {
            (Some(m), Some(d)) if d > 0 => Some(m / (d as f64 / 3600.0)),
            _ => None,
        }
    };

    let data_age_seconds = match (input_age, output_age) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };

    let (output_name, _tier) = item_name_and_tier(conn, &row.output_item);

    Ok(ForgeProfit {
        recipe_id: row.id.clone(),
        output_item: row.output_item.clone(),
        icon_path: craft::icon_path_for(conn, &row.output_item),
        output_name,
        input_cost,
        output_value_instant,
        output_value_order,
        margin_instant,
        margin_order,
        base_duration_secs: row.base_duration_secs,
        duration_secs,
        quick_forge_reduction_pct: qf.reduction_pct,
        quick_forge_provisional: qf.provisional,
        quick_forge_source: qf.source.clone(),
        coins_per_hour_instant: coins_per_hour(margin_instant),
        coins_per_hour_order: coins_per_hour(margin_order),
        duration_verified: row.verified_at.is_some(),
        data_age_seconds,
    })
}

/// `None` when `recipe_id` isn't a known forge recipe — an explicit "no
/// data" per CLAUDE.md rule 1, never a zeroed-out profit.
pub fn get_forge_profit(
    conn: &Connection,
    recipe_id: &str,
    quick_forge_level: i32,
) -> Result<Option<ForgeProfit>, ForgeError> {
    let Some(row) = queries::get_forge_recipe(conn, recipe_id)? else {
        return Ok(None);
    };
    Ok(Some(build_forge_profit(conn, &row, quick_forge_level)?))
}

/// Ranked by `coins_per_hour_instant` — the conservative figure (what you'd
/// actually get selling right now), descending, per SPEC.md §8 M2c: "3m
/// profit over 4 hours beats 5m profit over 20." `coins_per_hour_order` is
/// still returned on every row for the UI to show alongside it. Recipes
/// where the instant coins/hour can't be computed (missing price data, or an
/// unverified/absent duration) sort last rather than being dropped — the
/// caller can still see them and see *why* they're unranked.
///
/// `min_margin` filters on `margin_instant` when given; a recipe with no
/// resolved margin is excluded by a `Some` filter (nothing to compare) but
/// always included when `min_margin` is `None`.
pub fn rank_forge_profits(
    conn: &Connection,
    quick_forge_level: i32,
    min_margin: Option<f64>,
) -> Result<Vec<ForgeProfit>, ForgeError> {
    let rows = queries::all_forge_recipes(conn)?;
    let mut profits: Vec<ForgeProfit> = rows
        .iter()
        .map(|row| build_forge_profit(conn, row, quick_forge_level))
        .collect::<Result<_, _>>()?;

    if let Some(min_margin) = min_margin {
        profits.retain(|p| p.margin_instant.is_some_and(|m| m >= min_margin));
    }

    profits.sort_by(
        |a, b| match (a.coins_per_hour_instant, b.coins_per_hour_instant) {
            (Some(x), Some(y)) => y.partial_cmp(&x).unwrap_or(std::cmp::Ordering::Equal),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        },
    );

    Ok(profits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{now_unix, open_test_db};

    fn seed_forge_recipe(
        conn: &mut Connection,
        id: &str,
        inputs: &[(&str, i32)],
        output_count: i32,
        base_duration_secs: Option<i32>,
        verified: bool,
    ) {
        let inputs_json = serde_json::to_string(
            &inputs
                .iter()
                .map(|(id, qty)| recipe::Ingredient {
                    item_id: id.to_string(),
                    qty: *qty,
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
        // Plain INSERT, not `rebuild_forge_recipes` -- that's a full
        // replace (matches `rebuild_recipes`'s own full-sync semantics) and
        // would wipe out rows seeded by earlier calls in the same test.
        conn.execute(
            "INSERT INTO forge_recipes
             (id, output_item, output_count, inputs_json, base_duration_secs, unlock_hotm, hotm_note, source, verified_at)
             VALUES (?1,?2,?3,?4,?5,?6,NULL,?7,?8)",
            rusqlite::params![
                id,
                id,
                output_count,
                inputs_json,
                base_duration_secs,
                2,
                if verified {
                    "https://example.test/wiki"
                } else {
                    "neu-repo (unverified)"
                },
                verified.then_some(now_unix()),
            ],
        )
        .unwrap();
    }

    fn item(id: &str) -> queries::ItemRow {
        queries::ItemRow {
            id: id.to_string(),
            name: id.to_string(),
            tier: None,
            category: None,
            npc_sell: None,
            recipe_json: None,
            raw_json: "{}".to_string(),
            updated_at: now_unix(),
        }
    }

    fn set_bazaar(conn: &mut Connection, product_id: &str, buy: f64, sell: f64) {
        queries::insert_bazaar_snapshots(
            conn,
            &[queries::BazaarSnapshotRow {
                product_id: product_id.to_string(),
                ts: now_unix(),
                buy_price: buy,
                sell_price: sell,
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

    #[test]
    fn unknown_recipe_id_returns_none() {
        let conn = open_test_db();
        assert!(get_forge_profit(&conn, "NOPE", 0).unwrap().is_none());
    }

    #[test]
    fn profit_computed_from_bazaar_both_sides() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF"), item("TWIG")]).unwrap();
        seed_forge_recipe(&mut conn, "TWIG", &[("LEAF", 10)], 1, Some(3600), true);
        set_bazaar(&mut conn, "LEAF", 2.0, 1.5); // cost to buy = 2.0/ea
        set_bazaar(&mut conn, "TWIG", 100.0, 80.0); // instant-sell=80, order-sell(buy_price)=100

        let profit = get_forge_profit(&conn, "TWIG", 0).unwrap().unwrap();
        assert_eq!(profit.input_cost, Some(20.0)); // 10 * 2.0
        assert_eq!(profit.output_value_instant, Some(80.0));
        assert_eq!(profit.output_value_order, Some(100.0));
        assert_eq!(profit.margin_instant, Some(60.0));
        assert_eq!(profit.margin_order, Some(80.0));
        assert_eq!(profit.duration_secs, Some(3600)); // no quick forge at level 0
        assert_eq!(profit.coins_per_hour_instant, Some(60.0));
        assert_eq!(profit.coins_per_hour_order, Some(80.0));
        assert!(profit.duration_verified);
    }

    #[test]
    fn quick_forge_reduces_duration_and_raises_coins_per_hour() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF"), item("TWIG")]).unwrap();
        seed_forge_recipe(&mut conn, "TWIG", &[("LEAF", 1)], 1, Some(3600), true);
        set_bazaar(&mut conn, "LEAF", 1.0, 1.0);
        set_bazaar(&mut conn, "TWIG", 100.0, 100.0);

        // Level 10 -> 15% reduction per config/quick_forge.json.
        let profit = get_forge_profit(&conn, "TWIG", 10).unwrap().unwrap();
        assert_eq!(profit.quick_forge_reduction_pct, 15.0);
        assert_eq!(profit.duration_secs, Some(3060)); // 3600 * 0.85
        assert!(profit.quick_forge_provisional); // config is marked provisional
    }

    #[test]
    fn missing_ingredient_price_makes_input_cost_none_not_a_partial_sum() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("MYSTERY"), item("TWIG")]).unwrap();
        seed_forge_recipe(&mut conn, "TWIG", &[("MYSTERY", 1)], 1, Some(60), true);
        // No bazaar/BIN/sale/NPC data for MYSTERY at all.
        set_bazaar(&mut conn, "TWIG", 50.0, 50.0);

        let profit = get_forge_profit(&conn, "TWIG", 0).unwrap().unwrap();
        assert_eq!(profit.input_cost, None);
        assert_eq!(profit.margin_instant, None);
        assert_eq!(profit.coins_per_hour_instant, None);
    }

    #[test]
    fn unverified_duration_still_computes_but_is_flagged() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF"), item("TWIG")]).unwrap();
        seed_forge_recipe(&mut conn, "TWIG", &[("LEAF", 1)], 1, Some(3600), false);
        set_bazaar(&mut conn, "LEAF", 1.0, 1.0);
        set_bazaar(&mut conn, "TWIG", 10.0, 10.0);

        let profit = get_forge_profit(&conn, "TWIG", 0).unwrap().unwrap();
        assert!(!profit.duration_verified);
        // Still computes -- unverified isn't the same as unusable.
        assert!(profit.coins_per_hour_instant.is_some());
    }

    #[test]
    fn rank_forge_profits_sorts_by_coins_per_hour_not_raw_margin() {
        let mut conn = open_test_db();
        queries::upsert_items(
            &mut conn,
            &[item("LEAF"), item("SLOW_ITEM"), item("FAST_ITEM")],
        )
        .unwrap();
        // SLOW_ITEM: 5m margin over 20 hours.
        seed_forge_recipe(&mut conn, "SLOW_ITEM", &[("LEAF", 1)], 1, Some(72000), true);
        set_bazaar(&mut conn, "SLOW_ITEM", 5_000_001.0, 5_000_001.0);
        // FAST_ITEM: 3m margin over 4 hours.
        seed_forge_recipe(&mut conn, "FAST_ITEM", &[("LEAF", 1)], 1, Some(14400), true);
        set_bazaar(&mut conn, "FAST_ITEM", 3_000_001.0, 3_000_001.0);
        set_bazaar(&mut conn, "LEAF", 1.0, 1.0);

        let ranked = rank_forge_profits(&conn, 0, None).unwrap();
        let ids: Vec<&str> = ranked.iter().map(|p| p.recipe_id.as_str()).collect();
        assert_eq!(ids, vec!["FAST_ITEM", "SLOW_ITEM"]);
    }

    #[test]
    fn rank_forge_profits_puts_unranked_recipes_last() {
        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &[item("LEAF"), item("PRICED"), item("UNPRICED")])
            .unwrap();
        seed_forge_recipe(&mut conn, "PRICED", &[("LEAF", 1)], 1, Some(3600), true);
        seed_forge_recipe(&mut conn, "UNPRICED", &[("LEAF", 1)], 1, Some(3600), true);
        set_bazaar(&mut conn, "LEAF", 1.0, 1.0);
        set_bazaar(&mut conn, "PRICED", 10.0, 10.0);
        // UNPRICED has no market data at all.

        let ranked = rank_forge_profits(&conn, 0, None).unwrap();
        assert_eq!(ranked.last().unwrap().recipe_id, "UNPRICED");
    }
}
