use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use tauri::{AppHandle, Manager};
use thiserror::Error;

use crate::db::{now_unix, queries, Db};
use crate::recipe;

const REPO_URL: &str = "https://github.com/NotEnoughUpdates/NotEnoughUpdates-REPO.git";
const REPO_DIR_NAME: &str = "neu-repo";
/// "git pull on a daily check" per docs/SPEC.md §3.3.
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 3600);

const RARITIES: &[&str] = &[
    "ADMIN",
    "VERY SPECIAL",
    "SPECIAL",
    "DIVINE",
    "MYTHIC",
    "LEGENDARY",
    "EPIC",
    "RARE",
    "UNCOMMON",
    "COMMON",
];

#[derive(Debug, Error)]
pub(crate) enum NeuRepoError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("tauri path error: {0}")]
    Path(#[from] tauri::Error),
    #[error("git {args} failed: {stderr}")]
    Git { args: String, stderr: String },
    #[error("background task panicked: {0}")]
    Join(#[from] tokio::task::JoinError),
    #[error("forge recipe sync failed: {0}")]
    Forge(#[from] super::forge::ForgeConfigError),
}

/// Clones NEU-REPO on first run, then re-parses on a daily check (`git
/// pull`). Runs once immediately at startup so `items` is populated without
/// waiting a full day on a fresh install.
pub fn spawn_sync_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            if let Err(e) = sync_once(app.clone()).await {
                tracing::warn!(error = %e, "neu-repo sync failed");
            }
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    });
}

async fn sync_once(app: AppHandle) -> Result<(), NeuRepoError> {
    let icons_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || sync_blocking(&app)).await??;
    // Best-effort: a broken icon backfill shouldn't fail the whole sync, so
    // errors are logged inside `backfill_icons` rather than propagated here.
    super::icons::backfill_icons(icons_app).await;
    Ok(())
}

fn sync_blocking(app: &AppHandle) -> Result<(), NeuRepoError> {
    let data_dir = app.path().app_data_dir()?;
    std::fs::create_dir_all(&data_dir)?;
    let repo_dir = data_dir.join(REPO_DIR_NAME);

    if repo_dir.join(".git").exists() {
        run_git(&repo_dir, &["pull", "--ff-only"])?;
    } else {
        run_git(
            &data_dir,
            &["clone", "--depth", "1", REPO_URL, REPO_DIR_NAME],
        )?;
    }

    let (items, normalized_recipes) = parse_items(&repo_dir.join("items"))?;
    let count = items.len();
    let recipe_rows: Vec<queries::RecipeRow> =
        normalized_recipes.into_iter().map(to_recipe_row).collect();

    let db = app.state::<Db>();
    let mut conn = db.0.lock().expect("db mutex poisoned");
    queries::upsert_items(&mut conn, &items)?;
    queries::rebuild_recipes(&mut conn, &recipe_rows)?;
    super::forge::sync(&mut conn)?;

    tracing::info!(
        count,
        recipes = recipe_rows.len(),
        "neu-repo items ingested"
    );
    Ok(())
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<(), NeuRepoError> {
    let output = Command::new("git").current_dir(cwd).args(args).output()?;
    if !output.status.success() {
        return Err(NeuRepoError::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(())
}

/// Strips Minecraft `§`-prefixed color/format codes.
///
/// `pub(crate)`: also reused by `hypixel.rs`'s identity-only NBT decode to
/// clean item display names.
pub(crate) fn strip_color_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\u{00a7}' {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// NEU item files don't carry a dedicated rarity field; it's embedded in the
/// last non-empty lore line (e.g. "§6§lLEGENDARY DUNGEON SWORD"). Best-effort
/// only — items with no recognizable rarity line are left untiered.
///
/// `pub(crate)`: also reused by `hypixel.rs`'s identity-only NBT decode,
/// since `auctions_ended` doesn't expose `tier` as plain JSON either.
pub(crate) fn extract_tier(lore: &[String]) -> Option<String> {
    for line in lore.iter().rev() {
        let clean = strip_color_codes(line).to_uppercase();
        if clean.trim().is_empty() {
            continue;
        }
        for r in RARITIES {
            if clean.contains(r) {
                return Some((*r).to_string());
            }
        }
    }
    None
}

/// Converts one `recipe::NormalizedRecipe` into the DB-column-shaped
/// `queries::RecipeRow` — JSON fields serialized, `source_type` stringified,
/// `ingredient_ids` pulled from `inputs` for the reverse index. Kept here
/// (ingest) rather than in `recipe.rs`, matching the `ItemRow` precedent:
/// `recipe.rs` stays a pure normalizer with no DB-shape knowledge.
pub(crate) fn to_recipe_row(nr: recipe::NormalizedRecipe) -> queries::RecipeRow {
    let grid_json = nr.grid.as_ref().and_then(|g| serde_json::to_string(g).ok());
    let inputs_json = serde_json::to_string(&nr.inputs).unwrap_or_else(|_| "[]".to_string());
    let ingredient_ids = nr.inputs.iter().map(|i| i.item_id.clone()).collect();

    queries::RecipeRow {
        output_id: nr.output_id,
        output_count: nr.output_count,
        source_type: nr.source_type.as_str().to_string(),
        source_file: nr.source_file,
        grid_json,
        inputs_json,
        coins_cost: nr.coins_cost,
        duration_secs: nr.duration_secs,
        drop_chance: nr.drop_chance,
        ingredient_ids,
    }
}

/// Parses one NEU item file into both its `items` row and every recipe it
/// defines — one `fs::read_to_string` and one JSON parse serves both, rather
/// than re-reading the file separately for each.
fn parse_item_file(path: &Path) -> Option<(queries::ItemRow, Vec<recipe::NormalizedRecipe>)> {
    let raw = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;

    let internalname = value
        .get("internalname")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })?;

    let displayname = value
        .get("displayname")
        .and_then(|v| v.as_str())
        .unwrap_or(&internalname);
    let name = strip_color_codes(displayname);

    let lore: Vec<String> = value
        .get("lore")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let tier = extract_tier(&lore);

    // Not present on most items; NEU-REPO has no reliable per-item category
    // field in this file shape, so this stays unpopulated in M1.
    let category = None;

    let npc_sell = value.get("npc_sell_price").and_then(|v| v.as_f64());

    // Some items use a single "recipe" object, others a "recipes" array
    // (alternate crafting paths). Normalize to a JSON array either way.
    // Kept alongside the item row as a raw-ish convenience field; the
    // `recipes` table below (built from `recipe::normalize`) is the source
    // of truth for lookups, keyed by output rather than by this file.
    let recipe_json = if let Some(recipes) = value.get("recipes") {
        Some(recipes.to_string())
    } else {
        value
            .get("recipe")
            .map(|r| serde_json::json!([r]).to_string())
    };

    let recipes = recipe::normalize(&internalname, &value);

    Some((
        queries::ItemRow {
            id: internalname,
            name,
            tier,
            category,
            npc_sell,
            recipe_json,
            raw_json: raw,
            updated_at: now_unix(),
        },
        recipes,
    ))
}

/// Walks every file in `items/` **once**, in file-name order, and returns
/// both the per-item rows and every recipe found across all of them — a
/// recipe's `output_id` need not match the file it came from (root cause B,
/// RECIPES_REBUILD.md §1), so this collects globally rather than per-item.
pub(crate) fn parse_items(
    dir: &Path,
) -> Result<(Vec<queries::ItemRow>, Vec<recipe::NormalizedRecipe>), NeuRepoError> {
    let mut items = Vec::new();
    let mut recipes = Vec::new();
    let mut skipped = 0u32;
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((items, recipes)),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let path: PathBuf = entry?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        match parse_item_file(&path) {
            Some((row, rs)) => {
                items.push(row);
                recipes.extend(rs);
            }
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        tracing::debug!(skipped, "skipped unparseable neu-repo item files");
    }
    Ok((items, recipes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_test_db;

    fn write_item(dir: &Path, filename: &str, json: &str) {
        std::fs::write(dir.join(filename), json).unwrap();
    }

    #[test]
    fn parse_items_collects_recipes_across_files_not_just_the_items_own_file() {
        // Root cause B (RECIPES_REBUILD.md §1): WHEAT is obtainable from
        // WHEAT.json itself *and* from a merchant file that names it via
        // `result`, never touching WHEAT's own internalname.
        let dir = std::env::temp_dir().join(format!("sbc_test_neu_repo_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        write_item(
            &dir,
            "WHEAT.json",
            r#"{"internalname":"WHEAT","recipe":{"A1":"HAY_BLOCK:1","count":9}}"#,
        );
        write_item(
            &dir,
            "FARM_MERCHANT_NPC.json",
            r#"{"internalname":"FARM_MERCHANT_NPC","recipes":[
                {"type":"npc_shop","cost":["SKYBLOCK_COIN:7"],"result":"WHEAT:3"}
            ]}"#,
        );

        let result = parse_items(&dir);
        std::fs::remove_dir_all(&dir).ok();
        let (items, recipes) = result.unwrap();

        assert_eq!(items.len(), 2);
        let wheat_routes: Vec<_> = recipes.iter().filter(|r| r.output_id == "WHEAT").collect();
        assert_eq!(
            wheat_routes.len(),
            2,
            "WHEAT must be reachable from both its own file and the merchant's"
        );
        let source_files: std::collections::HashSet<&str> = wheat_routes
            .iter()
            .map(|r| r.source_file.as_str())
            .collect();
        assert!(source_files.contains("WHEAT"));
        assert!(source_files.contains("FARM_MERCHANT_NPC"));
    }

    /// RECIPES_REBUILD.md AC1: builds the real recipe index against an
    /// actual NEU-REPO clone and checks `COUNT(DISTINCT output_id) = 4448`,
    /// plus a per-`source_type` breakdown to compare against §1's measured
    /// table. Same "real, non-committed local files" pattern as
    /// `ingest::icons`'s coverage tests — not runnable in CI, run manually:
    /// `SBC_TEST_NEU_REPO_ITEMS_DIR=<clone>/items cargo test recipe_index_coverage_report -- --ignored --nocapture`
    #[test]
    #[ignore = "requires a real, non-committed local NEU-REPO clone — see doc comment"]
    fn recipe_index_coverage_report() {
        let items_dir = std::env::var("SBC_TEST_NEU_REPO_ITEMS_DIR")
            .expect("set SBC_TEST_NEU_REPO_ITEMS_DIR to a real NEU-REPO items/ directory");

        let (items, normalized) = parse_items(Path::new(&items_dir)).unwrap();
        println!("items parsed: {}", items.len());
        println!("normalized recipe rows (pre-insert): {}", normalized.len());

        let rows: Vec<queries::RecipeRow> = normalized.into_iter().map(to_recipe_row).collect();

        let mut conn = open_test_db();
        queries::upsert_items(&mut conn, &items).unwrap();
        queries::rebuild_recipes(&mut conn, &rows).unwrap();

        let distinct_outputs: i64 = conn
            .query_row("SELECT COUNT(DISTINCT output_id) FROM recipes", [], |r| {
                r.get(0)
            })
            .unwrap();
        println!("COUNT(DISTINCT output_id) = {distinct_outputs}");

        let mut stmt = conn
            .prepare("SELECT source_type, COUNT(*) FROM recipes GROUP BY source_type ORDER BY source_type")
            .unwrap();
        let breakdown: Vec<(String, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        for (source_type, n) in &breakdown {
            println!("  {source_type}: {n}");
        }

        assert_eq!(
            distinct_outputs, 4448,
            "AC1: distinct items obtainable by some recipe must be 4448"
        );
    }
}
