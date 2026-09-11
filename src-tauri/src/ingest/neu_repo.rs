use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use tauri::{AppHandle, Manager};
use thiserror::Error;

use crate::db::{now_unix, queries, Db};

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
enum NeuRepoError {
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

    let items = parse_items(&repo_dir.join("items"))?;
    let count = items.len();

    let db = app.state::<Db>();
    let mut conn = db.0.lock().expect("db mutex poisoned");
    queries::upsert_items(&mut conn, &items)?;

    tracing::info!(count, "neu-repo items ingested");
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

fn parse_item_file(path: &Path) -> Option<queries::ItemRow> {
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
    let recipe_json = if let Some(recipes) = value.get("recipes") {
        Some(recipes.to_string())
    } else {
        value
            .get("recipe")
            .map(|r| serde_json::json!([r]).to_string())
    };

    Some(queries::ItemRow {
        id: internalname,
        name,
        tier,
        category,
        npc_sell,
        recipe_json,
        raw_json: raw,
        updated_at: now_unix(),
    })
}

fn parse_items(dir: &Path) -> Result<Vec<queries::ItemRow>, NeuRepoError> {
    let mut out = Vec::new();
    let mut skipped = 0u32;
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let path: PathBuf = entry?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        match parse_item_file(&path) {
            Some(row) => out.push(row),
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        tracing::debug!(skipped, "skipped unparseable neu-repo item files");
    }
    Ok(out)
}
