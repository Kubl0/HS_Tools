//! Forge recipe seeding (docs/SPEC.md §8 M2c, docs/FORGE_DATA.md).
//!
//! Recipe *structure* (inputs, output, count) is pulled straight out of the
//! already-synced `recipes` table (`source_type = 'forge'`) — no need to
//! re-parse NEU-REPO JSON here. `base_duration_secs`/`unlock_hotm`/
//! `hotm_note`/`source`/`verified_at` come from the checked-in config at
//! `config/forge_recipes.json`, keyed by NEU-REPO's own `output_id`. A forge
//! recipe with no config entry (shouldn't happen — every recipe found by
//! `ingest::neu_repo` should have a row, even if only `"neu-repo
//! (unverified)"`) falls back to NEU's own `duration_secs` as an explicitly
//! unverified value rather than being dropped, so `list_forge_recipes` still
//! surfaces something to look into.

use std::collections::HashMap;

use rusqlite::Connection;
use serde::Deserialize;
use thiserror::Error;

use crate::db::queries;

const FORGE_CONFIG_JSON: &str = include_str!("../../config/forge_recipes.json");

#[derive(Debug, Error)]
pub(crate) enum ForgeConfigError {
    #[error("failed to parse config/forge_recipes.json: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
}

#[derive(Debug, Deserialize)]
struct ForgeConfigRow {
    output_id: String,
    base_duration_secs: Option<i32>,
    unlock_hotm: Option<i32>,
    hotm_note: Option<String>,
    source: String,
    /// `"YYYY-MM-DD"`, or `null` when not verified.
    verified_at: Option<String>,
}

/// Days from the civil-calendar epoch (1970-01-01) for a `(y, m, d)` date,
/// via Howard Hinnant's `days_from_civil` algorithm — avoids pulling in a
/// date/time crate for the one thing this needs (parsing a handful of
/// `"YYYY-MM-DD"` strings in a checked-in config file into a unix day).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146097 + doe - 719468
}

fn parse_verified_at(s: &str) -> Option<i64> {
    let mut parts = s.splitn(3, '-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    Some(days_from_civil(y, m, d) * 86400)
}

fn load_config() -> Result<HashMap<String, ForgeConfigRow>, ForgeConfigError> {
    let rows: Vec<ForgeConfigRow> = serde_json::from_str(FORGE_CONFIG_JSON)?;
    Ok(rows.into_iter().map(|r| (r.output_id.clone(), r)).collect())
}

/// Rebuilds `forge_recipes` from the current `recipes` table (already synced
/// by `ingest::neu_repo`) plus the checked-in verification config. Called
/// once per NEU-REPO sync, right after `rebuild_recipes`.
pub(crate) fn sync(conn: &mut Connection) -> Result<(), ForgeConfigError> {
    let config = load_config()?;
    let forge_recipes = queries::recipes_by_source_type(conn, "forge")?;

    let rows: Vec<queries::ForgeRecipeRow> = forge_recipes
        .into_iter()
        .map(|r| {
            let cfg = config.get(&r.output_id);
            let base_duration_secs = cfg.and_then(|c| c.base_duration_secs).or(r.duration_secs);
            let (source, verified_at) = match cfg {
                Some(c) => (
                    c.source.clone(),
                    c.verified_at.as_deref().and_then(parse_verified_at),
                ),
                None => ("neu-repo (unverified)".to_string(), None),
            };
            queries::ForgeRecipeRow {
                id: r.output_id.clone(),
                output_item: r.output_id,
                output_count: r.output_count,
                inputs_json: r.inputs_json,
                base_duration_secs,
                unlock_hotm: cfg.and_then(|c| c.unlock_hotm),
                hotm_note: cfg.and_then(|c| c.hotm_note.clone()),
                source,
                verified_at,
            }
        })
        .collect();

    let count = rows.len();
    queries::rebuild_forge_recipes(conn, &rows)?;
    tracing::info!(count, "forge recipes synced");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_parses_and_every_row_has_a_source() {
        let config = load_config().unwrap();
        assert_eq!(config.len(), 120);
        for (id, row) in &config {
            assert!(!row.source.is_empty(), "{id} has an empty source");
            // Every unverified row must carry a null verified_at, never a
            // fabricated date — the two fields must agree.
            if row.source == "neu-repo (unverified)" {
                assert!(
                    row.verified_at.is_none(),
                    "{id} claims unverified but has a date"
                );
            } else {
                assert!(
                    row.verified_at.is_some(),
                    "{id} has a real source but no date"
                );
            }
        }
    }

    #[test]
    fn civil_date_parses_known_value() {
        // 2026-09-11 -> unix day count * 86400. Cross-checked against
        // `date -d 2026-09-11 +%s` (UTC midnight): 1789084800.
        assert_eq!(parse_verified_at("2026-09-11"), Some(1_789_084_800));
    }

    #[test]
    fn sync_merges_recipe_structure_with_config_metadata() {
        let mut conn = crate::db::open_test_db();
        let row = queries::RecipeRow {
            output_id: "REFINED_DIAMOND".to_string(),
            output_count: 1,
            source_type: "forge".to_string(),
            source_file: "REFINED_DIAMOND".to_string(),
            grid_json: None,
            inputs_json: r#"[{"item_id":"ENCHANTED_DIAMOND_BLOCK","qty":2}]"#.to_string(),
            coins_cost: None,
            duration_secs: Some(99999), // deliberately wrong -- config must win
            drop_chance: None,
            ingredient_ids: vec!["ENCHANTED_DIAMOND_BLOCK".to_string()],
        };
        queries::rebuild_recipes(&mut conn, &[row]).unwrap();

        sync(&mut conn).unwrap();

        let stored = queries::get_forge_recipe(&conn, "REFINED_DIAMOND")
            .unwrap()
            .unwrap();
        assert_eq!(stored.base_duration_secs, Some(28800)); // config value, not 99999
        assert_eq!(stored.unlock_hotm, Some(2));
        assert!(stored.verified_at.is_some());
        assert!(stored.source.starts_with("https://"));
    }

    #[test]
    fn sync_falls_back_to_neu_duration_for_a_recipe_with_no_config_row() {
        let mut conn = crate::db::open_test_db();
        let row = queries::RecipeRow {
            output_id: "SOME_UNSEEDED_FORGE_ITEM".to_string(),
            output_count: 1,
            source_type: "forge".to_string(),
            source_file: "SOME_UNSEEDED_FORGE_ITEM".to_string(),
            grid_json: None,
            inputs_json: "[]".to_string(),
            coins_cost: None,
            duration_secs: Some(123),
            drop_chance: None,
            ingredient_ids: vec![],
        };
        queries::rebuild_recipes(&mut conn, &[row]).unwrap();

        sync(&mut conn).unwrap();

        let stored = queries::get_forge_recipe(&conn, "SOME_UNSEEDED_FORGE_ITEM")
            .unwrap()
            .unwrap();
        assert_eq!(stored.base_duration_secs, Some(123));
        assert_eq!(stored.unlock_hotm, None);
        assert_eq!(stored.source, "neu-repo (unverified)");
        assert_eq!(stored.verified_at, None);
    }
}
