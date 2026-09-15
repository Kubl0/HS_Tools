//! Item icon resolution and caching (docs/SPEC.md §3.6 / §4).
//!
//! Runs after each NEU-REPO sync (see `ingest::neu_repo::sync_once`) — never
//! on the UI's behalf, same "ingest writes, UI reads" rule as everything
//! else in this app. Three tiers, tried in order, each falling through to
//! the next on any failure:
//!
//! 1. **Custom-textured items** (pets, hats, reforge stones, ...): identified
//!    by a `SkullOwner` player-head texture embedded in the item's `nbttag`
//!    SNBT blob. The texture is a full player-skin PNG fetched once from
//!    `textures.minecraft.net`; only the 8x8 face (+ hat-layer overlay) is
//!    cropped out and cached as the item's icon.
//! 2. **Hypixel's own SkyBlock resource pack**: the pack the server pushes on
//!    join covers ~1092 items with their actual in-game look — closer to
//!    correct than the vanilla fallback for anything visually reskinned via
//!    modern item-model components. Resolved by walking the pack's
//!    item-definition -> model -> `textures.layer0` chain (see
//!    `resolve_hypixel_pack_texture_paths`) — **never `parent`**, which sets
//!    3D display transforms and has nothing to do with the inventory icon;
//!    636 of 1278 models in the pack have `parent: "item/paper"`, and
//!    following it was a real, shipped bug that resolved ~half the pack to
//!    a generic paper icon (see docs/ICON_PIPELINE.md §1). No rendering
//!    engine is needed or used — 1271 of 1278 models are already a flat PNG,
//!    and the pack's own model-tree data is unambiguous about which branch
//!    is the inventory icon (see `resolve_model_refs`). The 7 exceptions
//!    (true 3D geometry, no `layer0`) fall through to the next tier.
//!    Auto-discovered via `find_hypixel_pack`: the standard vanilla
//!    `server-resource-packs` location, then Lunar Client's per-profile
//!    download cache (confirmed against a real Lunar install; the vanilla
//!    path remains unconfirmed on real hardware — see SPEC.md §9/§10).
//!    Re-discovered fresh on every run rather than cached, which is what
//!    makes this "poll every sync" rather than a one-time check — cheap
//!    since the pack is confirmed stable session-to-session. Coverage
//!    confirmed worth the complexity against real data — see SPEC.md §3.6.
//!    Resolved via the nbttag's own `ItemModel` value directly, when it's
//!    itself `hypixel_skyblock:`-namespaced (`resolve_hypixel_pack_png_by_item_model`)
//!    — the more authoritative signal, tried first — falling back to
//!    `item_id`'s lowercased basename against the pack's own index
//!    (`resolve_hypixel_pack_png`) when `ItemModel` doesn't resolve. Both
//!    exist because NEU-REPO's id and the pack's own naming for the same
//!    item sometimes disagree entirely (id/basename mismatch) or collide
//!    with an unrelated item (the opal-gem tiers) — `ItemModel` alone
//!    correctly handles both, but isn't present on every item, hence the
//!    fallback (see SPEC.md §3.6's "ItemModel prefix bug" note and
//!    docs/ICON_AUDIT_FINDINGS.md §3).
//! 3. **Vanilla items**: `itemid` (e.g. `"minecraft:redstone"`) maps to a
//!    texture file inside the *user's own* Minecraft client jar
//!    (`assets/minecraft/textures/item/<name>.png`, falling back to
//!    `.../block/<name>.png`) — but the nbttag's `ItemModel` data-component
//!    override, when present, is tried first (see
//!    `extract_vanilla_model_name`): `itemid` frequently names a generic
//!    carrier item (`"paper"` for most cosmetic reskins; occasionally a
//!    removed pre-flattening name like `"minecraft:reeds"`), while
//!    `ItemModel` is the field the game itself uses to pick the item's real
//!    look. Extracted from a jar the user already holds a license to —
//!    nothing Mojang-derived is bundled in or redistributed by this app. If
//!    no local install is found, vanilla icons simply stay unavailable;
//!    there's no bundled fallback sprite set (see SPEC.md §10).
//!
//! Same ethics boundary on both pack- and jar-reading: this only ever reads
//! the user's own already-downloaded, already-licensed local cache. Nothing
//! extracted is ever bundled, committed, or redistributed — it stays under
//! the app's own data dir like the rest of the icon cache.
//!
//! Known gap: neither the Hypixel pack nor the vanilla jar can reproduce
//! *dynamic* model state (a bow mid-draw, an animated drill head) — both
//! resolve branching model trees to one deterministic, representative
//! variant (see `resolve_model_refs`), not the exact live game state.
//!
//! Every outcome — including "no icon available" — is recorded in
//! `item_icons` so a later sync never re-attempts a permanently-unresolvable
//! item. Tolerant throughout: a missing jar, a missing texture, a failed
//! fetch, or unparsable SNBT all fall back to "unavailable", never a panic.

use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read, Seek};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use governor::clock::DefaultClock;
use governor::state::{InMemoryState, NotKeyed};
use governor::{Quota, RateLimiter};
use image::imageops::{self, FilterType};
use image::ImageFormat;
use tauri::{AppHandle, Manager};
use thiserror::Error;
use zip::ZipArchive;

use crate::db::{now_unix, queries, Db};

const ICON_DIR_NAME: &str = "icons";
/// Stores `resource_signature`'s combined pack+jar fingerprint from the last
/// backfill, gating `items_below_best_tier` (see that fn's doc comment and
/// `backfill_icons_inner`) so a stable setup doesn't re-resolve thousands of
/// already-final rows every sync forever.
const ICON_TIER_SIGNATURE_META_KEY: &str = "icon_tier_signature";
/// `textures.minecraft.net` publishes no documented rate limit; this is a
/// one-time backfill plus small incremental top-ups (see module docs), not
/// a per-poll operation, so a conservative pace costs nothing but a slower
/// first run.
const SKULL_FETCH_PER_SECOND: u32 = 3;

type SkullFetchLimiter = RateLimiter<NotKeyed, InMemoryState, DefaultClock>;

#[derive(Debug, Error)]
enum IconBackfillError {
    #[error("tauri path error: {0}")]
    Path(#[from] tauri::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
}

fn icon_dir(app: &AppHandle) -> Result<PathBuf, tauri::Error> {
    Ok(app.path().app_data_dir()?.join(ICON_DIR_NAME))
}

/// Filesystem-safe encoding of an item id for use as a filename. NEU ids
/// are almost always `[A-Z0-9_]+`, but a few pet-tier ids use `;` (e.g.
/// `"ARMADILLO;1"`) — harmless on most platforms but not guaranteed
/// everywhere, so anything outside a conservative allowlist is replaced
/// rather than trusted verbatim.
fn sanitize_filename(item_id: &str) -> String {
    item_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Finds the user's Minecraft client jar via the default per-OS install
/// location, picking whichever installed version's jar was modified most
/// recently — a reasonable proxy for "the version they actually play,"
/// since SkyBlock item textures haven't meaningfully changed across recent
/// versions. Returns `None` (never an error) if Minecraft isn't installed
/// there; there's no settings field yet for a custom path (see SPEC.md
/// §10), so that's the only case vanilla icons handle today.
fn find_minecraft_jar() -> Option<PathBuf> {
    let versions_dir = if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var("APPDATA").ok()?).join(".minecraft/versions")
    } else if cfg!(target_os = "macos") {
        dirs::home_dir()?.join("Library/Application Support/minecraft/versions")
    } else {
        dirs::home_dir()?.join(".minecraft/versions")
    };

    fs::read_dir(&versions_dir)
        .ok()?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let dir_name = entry.file_name().to_str()?.to_string();
            let jar = entry.path().join(format!("{dir_name}.jar"));
            let modified = fs::metadata(&jar).ok()?.modified().ok()?;
            Some((modified, jar))
        })
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, jar)| jar)
}

/// URL substring identifying Hypixel's own resourcepack CDN in a Lunar
/// Client download-log entry (see `find_hypixel_pack_via_log`). Confirmed
/// against a real log line: `https://resourcepacks.hypixel.net/SkyBlock/
/// <uuid>/84.zip`.
const HYPIXEL_PACK_URL_MARKER: &str = "resourcepacks.hypixel.net";

/// Finds a locally-cached copy of Hypixel's SkyBlock resource pack: the
/// standard vanilla-launcher location first, then Lunar Client's per-profile
/// download cache. `None` (never an error) if nothing matches — the pack
/// tier then simply stays inert, same as a missing vanilla jar.
///
/// **Location confirmed empirically on Windows only.** The vanilla path is
/// Mojang's long-standing, version-independent convention but has never
/// been seen populated on the development machine; the Lunar path
/// (`~/.lunarclient/profiles/<profile>/downloads/`) *was* confirmed there
/// by hand — untested on macOS/Linux Lunar installs, and untested against
/// any launcher besides vanilla and Lunar (Prism, MultiMC, CurseForge, ...
/// each keep their own conventions this doesn't check). See SPEC.md §9/§10.
fn find_hypixel_pack() -> Option<PathBuf> {
    find_hypixel_pack_in_vanilla_dir().or_else(find_hypixel_pack_in_lunar_profiles)
}

fn find_hypixel_pack_in_vanilla_dir() -> Option<PathBuf> {
    let dir = if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var("APPDATA").ok()?).join(".minecraft/server-resource-packs")
    } else if cfg!(target_os = "macos") {
        dirs::home_dir()?.join("Library/Application Support/minecraft/server-resource-packs")
    } else {
        dirs::home_dir()?.join(".minecraft/server-resource-packs")
    };
    find_matching_pack_in_dir(&dir)
}

/// Lunar Client (unlike vanilla) keeps its own data directly under the
/// user's home directory on every OS, not an OS-specific app-data
/// location — confirmed against a real `~/.lunarclient` install.
fn find_hypixel_pack_in_lunar_profiles() -> Option<PathBuf> {
    let profiles_dir = dirs::home_dir()?.join(".lunarclient/profiles");
    for profile_entry in fs::read_dir(&profiles_dir).ok()?.filter_map(|e| e.ok()) {
        let downloads_dir = profile_entry.path().join("downloads");
        if let Some(found) = find_hypixel_pack_via_log(&downloads_dir) {
            return Some(found);
        }
        if let Some(found) = find_matching_pack_in_dir(&downloads_dir) {
            return Some(found);
        }
    }
    None
}

/// Lunar Client keeps an NDJSON download audit log (`downloads/log.json`,
/// one JSON object per line) recording each download's source `url`,
/// content `hash`, and the `id` subdirectory it landed in — e.g.
/// `{"id":"242681e6-...","url":"https://resourcepacks.hypixel.net/
/// SkyBlock/.../84.zip","hash":"933396ba...",...}`, with the file itself at
/// `downloads/<id>/<hash>`. Using the log's most recent matching line
/// avoids opening every cached file as a zip — a real shortcut when a
/// profile's downloads folder also holds shaderpacks, other servers'
/// packs, etc. Entries are chronological, so the last match is the current
/// one even if Hypixel's pack was re-downloaded across sessions.
fn find_hypixel_pack_via_log(downloads_dir: &Path) -> Option<PathBuf> {
    let log = fs::read_to_string(downloads_dir.join("log.json")).ok()?;
    let latest = log.lines().rev().find_map(|line| {
        let entry: serde_json::Value = serde_json::from_str(line).ok()?;
        let url = entry.get("url")?.as_str()?;
        if !url.contains(HYPIXEL_PACK_URL_MARKER) {
            return None;
        }
        let id = entry.get("id")?.as_str()?.to_string();
        let hash = entry.get("hash")?.as_str()?.to_string();
        Some((id, hash))
    })?;
    let path = downloads_dir.join(latest.0).join(latest.1);
    path.is_file().then_some(path)
}

/// Recursively opens every file under `dir` as a zip and returns the first
/// one whose `pack.mcmeta` matches Hypixel's known description — the
/// fallback when there's no download log to shortcut through (the vanilla
/// `server-resource-packs` case, or a Lunar profile with a stale/missing
/// log). Files here are named by bare content hash with **no extension**
/// (confirmed empirically — see SPEC.md §9), so this can't glob by `*.zip`.
fn find_matching_pack_in_dir(dir: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()?.filter_map(|e| e.ok()) {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if let Some(found) = find_matching_pack_in_dir(&path) {
                return Some(found);
            }
            continue;
        }
        let Ok(file) = fs::File::open(&path) else {
            continue;
        };
        let Ok(mut archive) = ZipArchive::new(file) else {
            continue;
        };
        if is_hypixel_pack_archive(&mut archive) {
            return Some(path);
        }
    }
    None
}

/// Opens an identified pack file and builds its item index in one step, for
/// use as `resolve_icon`'s `hypixel_pack` argument.
/// Cheap "has this resource changed since last backfill" fingerprint for
/// `items_below_best_tier`'s revisit gate: file path + size + mtime, not a
/// content hash. Not cryptographic and not meant to be -- a false negative
/// (a genuine change that happens to keep the same size and mtime) just
/// means one sync's worth of potential improvement waits for the next
/// actual change, never a regression, since an item already at a working
/// tier is left untouched either way. `"none"` when the resource isn't
/// found at all, so a none -> found transition (the pack getting
/// discovered for the first time, which is exactly the gap this exists to
/// close -- see SPEC.md decision #13's "known gap") is itself a change.
fn resource_signature(path: Option<&Path>) -> String {
    let Some(path) = path else {
        return "none".to_string();
    };
    match fs::metadata(path) {
        Ok(meta) => {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("{}:{}:{}", path.display(), meta.len(), mtime)
        }
        Err(_) => "none".to_string(),
    }
}

fn open_hypixel_pack(path: &Path) -> Option<HypixelPack> {
    let file = fs::File::open(path).ok()?;
    let mut archive = ZipArchive::new(file).ok()?;
    let index = build_hypixel_pack_index(&mut archive);
    Some(HypixelPack { archive, index })
}

/// Tries `assets/minecraft/textures/item/<name>.png`, then `.../block/`, for
/// an already-unprefixed vanilla name. Doesn't attempt legacy numeric
/// `damage`-value variants (e.g. old wool colors) — out of scope for now;
/// those items just stay unavailable.
fn resolve_vanilla_png_by_name(jar: &mut ZipArchive<fs::File>, name: &str) -> Option<Vec<u8>> {
    for candidate in [
        format!("assets/minecraft/textures/item/{name}.png"),
        format!("assets/minecraft/textures/block/{name}.png"),
    ] {
        if let Ok(mut entry) = jar.by_name(&candidate) {
            let mut bytes = Vec::new();
            if entry.read_to_end(&mut bytes).is_ok() {
                return Some(bytes);
            }
        }
    }
    None
}

fn resolve_vanilla_png(jar: &mut ZipArchive<fs::File>, itemid: &str) -> Option<Vec<u8>> {
    let name = itemid.strip_prefix("minecraft:")?;
    resolve_vanilla_png_by_name(jar, name)
}

/// Pulls the raw `minecraft:item_model` data-component override out of an
/// item's `nbttag` SNBT blob, if present (surfaced there as `ItemModel` by
/// the NEU-REPO export tooling), with no namespace handling — that's up to
/// the caller (see `extract_vanilla_model_name` for the `minecraft:`-only
/// case, and `resolve_icon` for the `hypixel_skyblock:` case,
/// docs/ICON_AUDIT_FINDINGS.md §3). Same narrow, tolerant string-scan
/// approach as `extract_skull_texture_url` — this is a real, common field
/// (present on the large majority of items in the real dataset), not a rare
/// exception, worth a dedicated tolerant scan rather than a full NBT parser.
fn extract_item_model(nbttag: &str) -> Option<String> {
    let key_start = nbttag.find("ItemModel:\"")? + "ItemModel:\"".len();
    let key_end = key_start + nbttag[key_start..].find('"')?;
    Some(nbttag[key_start..key_end].to_string())
}

/// The `minecraft:`-namespaced case of `extract_item_model`, for the
/// vanilla-jar tier.
///
/// Exists because NEU-REPO's `itemid` field frequently names a generic
/// carrier item Hypixel reskins client-side — `"paper"` for the vast
/// majority of cosmetic reskins, but also legacy pre-flattening names that
/// no longer exist in a modern jar at all (e.g. `ENCHANTED_SUGAR_CANE`'s
/// `itemid` is the pre-1.13 `"minecraft:reeds"`, removed from the game;
/// `ItemModel` correctly says `"minecraft:sugar_cane"`). `ItemModel` is the
/// vanilla data component the game itself uses to pick the item's actual
/// look, so it is strictly more accurate than `itemid` whenever the two
/// disagree — never a downgrade for the common case where they already
/// match. Only `minecraft:`-namespaced values are returned here; a
/// `hypixel_skyblock:`-namespaced one is handled separately, directly
/// against the pack, one tier earlier (see `resolve_icon`) — it used to be
/// silently discarded by this same function, which was the root cause
/// docs/ICON_AUDIT_FINDINGS.md §3 found for 227 items falling back to a
/// generic vanilla icon (mostly `paper.png`) despite the pack holding their
/// real texture under `ItemModel`'s own path.
fn extract_vanilla_model_name(nbttag: &str) -> Option<String> {
    extract_item_model(nbttag)?
        .strip_prefix("minecraft:")
        .map(str::to_string)
}

/// `pack.mcmeta` `description` values seen on the real Hypixel SkyBlock pack
/// (confirmed against two snapshots three days apart, byte-identical except
/// one new item). **Not a guarantee** — Hypixel could rename the pack in a
/// future update, in which case this stops matching and every item just
/// falls through to the vanilla-jar tier; there's no way to verify this
/// stays true short of re-checking after game updates (see SPEC.md §9).
const HYPIXEL_PACK_DESCRIPTIONS: &[&str] = &["Hypixel SkyBlock"];

/// `assets/hypixel_skyblock/items/item/<category.../<name>.json` — the
/// item-definition entry point. Category path depth varies (0 to several
/// levels, e.g. `slayer/blaze/swords/mawdredge_dagger.json`), so the index
/// key is just the final `<name>` segment, lowercased.
const HYPIXEL_PACK_ITEM_PREFIX: &str = "assets/hypixel_skyblock/items/item/";
const HYPIXEL_PACK_NAMESPACE: &str = "hypixel_skyblock:";

/// Lowercased item name -> full item-definition JSON path within the pack.
/// Built once per pack open; a name collision (two different items sharing
/// a lowercased basename across categories) silently keeps whichever was
/// indexed first — not observed in the real pack, but not structurally
/// impossible either, so worth naming as a known edge case.
type HypixelPackIndex = HashMap<String, String>;

fn build_hypixel_pack_index<R: Read + Seek>(pack: &mut ZipArchive<R>) -> HypixelPackIndex {
    let mut index = HashMap::new();
    for i in 0..pack.len() {
        let Ok(entry) = pack.by_index(i) else {
            continue;
        };
        let Some(without_prefix) = entry.name().strip_prefix(HYPIXEL_PACK_ITEM_PREFIX) else {
            continue;
        };
        let Some(without_suffix) = without_prefix.strip_suffix(".json") else {
            continue;
        };
        let Some(stem) = without_suffix.rsplit('/').next() else {
            continue;
        };
        let key = stem.to_lowercase();
        // Only 5 stems collide in the real pack (all opal gem tiers under
        // two different categories) — picking whichever was indexed first
        // is deterministic (zip central-directory order is stable) and
        // good enough; not worth category-aware matching for 5 items.
        if let Some(existing) = index.get(&key) {
            tracing::debug!(
                item = key,
                kept = existing,
                skipped = entry.name(),
                "Hypixel pack: item name collision, keeping first-indexed entry"
            );
            continue;
        }
        index.insert(key, entry.name().to_string());
    }
    index
}

/// Best-effort identification of a cached resource pack as Hypixel's own,
/// by `pack.mcmeta` description match. See `HYPIXEL_PACK_DESCRIPTIONS`.
fn is_hypixel_pack_archive<R: Read + Seek>(pack: &mut ZipArchive<R>) -> bool {
    let Ok(mut entry) = pack.by_name("pack.mcmeta") else {
        return false;
    };
    let mut buf = String::new();
    if entry.read_to_string(&mut buf).is_err() {
        return false;
    }
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&buf) else {
        return false;
    };
    json.get("pack")
        .and_then(|p| p.get("description"))
        .and_then(|d| d.as_str())
        .map(|description| HYPIXEL_PACK_DESCRIPTIONS.contains(&description))
        .unwrap_or(false)
}

/// Walks a modern item-model tree down to the ordered list of concrete model
/// references that make up the inventory icon — more than one only for
/// `composite` (drills etc.), where each layer must be alpha-composited in
/// array order; every other node type resolves to exactly one.
///
/// Per docs/ICON_PIPELINE.md §3/§1: this is a **representative pick, not a
/// live simulation** — branching nodes don't have access to real item/game
/// state — but the branch each one picks is taken directly from what the
/// pack's own data declares, not guessed:
/// - `condition`: `on_false`, always — the resting/default state for every
///   case in the pack (undrawn bow, non-selected item, uncast rod).
/// - `select`: when `property` is `"minecraft:display_context"` (the only
///   property seen on `select` nodes here), the case whose `when` list
///   includes `"gui"` **is** the inventory icon by the pack's own
///   declaration — not a heuristic. Any other property (or no matching
///   case) falls back to `fallback`.
/// - `range_dispatch`: `fallback` if present (the state before any entry's
///   threshold is met), else the entry with the lowest `threshold` — never
///   just the first array entry, which isn't guaranteed to be the lowest.
/// - `composite`: **every** entry in `models`, resolved and composited in
///   order (bottom to top) — not just the first layer. Only 11 items in the
///   pack use this.
///
/// Type strings appear both bare (`"condition"`) and namespaced
/// (`"minecraft:condition"`) in the wild; normalized by stripping a leading
/// `minecraft:` before matching.
///
/// **Never follows `parent`.** A model's `parent` field (e.g.
/// `"item/paper"`) sets 3D display transforms for holding the item in hand —
/// it is unrelated to the inventory icon, which is always `textures.layer0`.
/// 636 of 1278 models in the real pack have `parent: "item/paper"`; treating
/// `parent` as a texture source was the root cause of a prior bug that
/// resolved ~half the pack to a generic paper icon (docs/ICON_PIPELINE.md §1).
///
/// **Cross-checked against an independent implementation** (SkyCryptWebsite's
/// renderer, read-only for comparison — its AGPLv3/unlicensed source was
/// never copied or ported, only used to sanity-check this algorithm before
/// writing it). That renderer evaluates `condition`/`range_dispatch` against
/// real simulated render-context state rather than a fixed branch, which is
/// a more general approach than this module's — but for every `condition`
/// property actually used in the real pack (`selected`, `using_item`,
/// `minecraft:fishing_rod/cast`, `keybind_down`) the correct state for a
/// static inventory icon is always false, and its `range_dispatch` nodes
/// only ever key on `cooldown`/`use_duration`, both naturally `0` at rest —
/// so real evaluation and this module's fixed `on_false`/`fallback` choices
/// necessarily agree for every real branch in this pack. It also confirmed
/// `parent` is never used for icon selection, matching this module's
/// approach. It also has a "special" model type not seen in the Hypixel
/// SkyBlock pack specifically (verified empirically: not present in either
/// reference snapshot) and no case in this pack was found where a
/// `range_dispatch` lacks `fallback` — that branch here is defensive, never
/// exercised by real data.
fn resolve_model_refs(node: &serde_json::Value) -> Vec<String> {
    let Some(node_type) = node.get("type").and_then(|t| t.as_str()) else {
        return Vec::new();
    };
    let node_type = node_type.strip_prefix("minecraft:").unwrap_or(node_type);

    match node_type {
        "model" => node
            .get("model")
            .and_then(|m| m.as_str())
            .map(|m| vec![m.to_string()])
            .unwrap_or_default(),
        "condition" => node
            .get("on_false")
            .map(resolve_model_refs)
            .unwrap_or_default(),
        "select" => {
            let is_display_context =
                node.get("property").and_then(|p| p.as_str()) == Some("minecraft:display_context");
            let gui_case = is_display_context.then(|| {
                node.get("cases")
                    .and_then(|c| c.as_array())
                    .and_then(|cases| {
                        cases.iter().find(|case| {
                            case.get("when")
                                .and_then(|w| w.as_array())
                                .map(|whens| whens.iter().any(|w| w.as_str() == Some("gui")))
                                .unwrap_or(false)
                        })
                    })
            });
            match gui_case.flatten() {
                Some(case) => case
                    .get("model")
                    .map(resolve_model_refs)
                    .unwrap_or_default(),
                None => node
                    .get("fallback")
                    .map(resolve_model_refs)
                    .unwrap_or_default(),
            }
        }
        "range_dispatch" => {
            let chosen = match node.get("fallback") {
                Some(fallback) => Some(fallback),
                None => node
                    .get("entries")
                    .and_then(|e| e.as_array())
                    .and_then(|entries| {
                        entries.iter().min_by(|a, b| {
                            let threshold = |e: &serde_json::Value| {
                                e.get("threshold").and_then(|t| t.as_f64()).unwrap_or(0.0)
                            };
                            threshold(a)
                                .partial_cmp(&threshold(b))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                    })
                    .and_then(|entry| entry.get("model")),
            };
            chosen.map(resolve_model_refs).unwrap_or_default()
        }
        "composite" => node
            .get("models")
            .and_then(|m| m.as_array())
            .map(|models| models.iter().flat_map(resolve_model_refs).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn read_json_entry<R: Read + Seek>(
    pack: &mut ZipArchive<R>,
    path: &str,
) -> Option<serde_json::Value> {
    let mut entry = pack.by_name(path).ok()?;
    let mut buf = String::new();
    entry.read_to_string(&mut buf).ok()?;
    serde_json::from_str(&buf).ok()
}

/// Namespaced model ref (`hypixel_skyblock:item/foo/bar`) -> the texture
/// path it declares as `textures.layer0` (or `particle`, for the one model
/// in the pack that has no `layer0`), within this pack. `None` if the model
/// doesn't exist, fails to parse, has neither texture key, or references a
/// texture outside the `hypixel_skyblock` namespace (a bare `"item/paper"`
/// ref means vanilla — not resolvable from inside this pack).
fn resolve_layer0_texture_path<R: Read + Seek>(
    pack: &mut ZipArchive<R>,
    model_ref: &str,
) -> Option<String> {
    let model_path = format!(
        "assets/hypixel_skyblock/models/{}.json",
        model_ref.strip_prefix(HYPIXEL_PACK_NAMESPACE)?
    );
    let model_json = read_json_entry(pack, &model_path)?;
    let textures = model_json.get("textures")?;
    let texture_ref = textures
        .get("layer0")
        .or_else(|| textures.get("particle"))?
        .as_str()?;
    Some(format!(
        "assets/hypixel_skyblock/textures/{}.png",
        texture_ref.strip_prefix(HYPIXEL_PACK_NAMESPACE)?
    ))
}

/// Resolves an already-located item-definition JSON path to the ordered
/// list of texture paths that make up its icon — length 1 for the 99% case,
/// more only for `composite` items. The shared second half of both
/// `resolve_hypixel_pack_texture_paths` (item_id, via the basename index)
/// and `resolve_hypixel_pack_texture_paths_by_item_model` (a direct
/// `ItemModel` path, bypassing the index — docs/ICON_AUDIT_FINDINGS.md §3).
///
/// `None` for the 7 true-3D models in the pack (geometry via `elements`,
/// no `layer0` at all) and for anything the model tree doesn't resolve a
/// path for — both fall through to the next tier, same as an item missing
/// from the pack entirely. No rendering engine substitutes for these; see
/// docs/ICON_PIPELINE.md §2/§3.
fn resolve_hypixel_pack_texture_paths_for_item_json<R: Read + Seek>(
    pack: &mut ZipArchive<R>,
    item_json_path: &str,
) -> Option<Vec<String>> {
    let item_json = read_json_entry(pack, item_json_path)?;
    let model_refs = resolve_model_refs(item_json.get("model")?);
    if model_refs.is_empty() {
        return None;
    }
    model_refs
        .iter()
        .map(|model_ref| resolve_layer0_texture_path(pack, model_ref))
        .collect::<Option<Vec<_>>>()
}

/// Resolves `item_id` to the ordered list of texture paths that make up its
/// icon, via the basename index (`item_id.to_lowercase()` -> item-definition
/// path — see `build_hypixel_pack_index`). Used directly by tests to assert
/// *which file* an item resolves to (see docs/ICON_PIPELINE.md §7.1/§7.4);
/// `resolve_hypixel_pack_png` builds on this to actually extract and, when
/// needed, composite the bytes.
fn resolve_hypixel_pack_texture_paths<R: Read + Seek>(
    pack: &mut ZipArchive<R>,
    index: &HypixelPackIndex,
    item_id: &str,
) -> Option<Vec<String>> {
    let item_json_path = index.get(&item_id.to_lowercase())?.clone();
    resolve_hypixel_pack_texture_paths_for_item_json(pack, &item_json_path)
}

/// Extracts the actual icon PNG bytes for an already-resolved list of
/// texture paths. The single-layer case (99% of items) returns the texture
/// file's bytes completely unmodified — no decode, no re-encode, no
/// cropping (see docs/ICON_PIPELINE.md §6: pack textures are already
/// complete sprites, unlike the skull tier's 8x8 face crop). Only a
/// `composite` item (multiple layers) is actually decoded and
/// alpha-composited, in array order, bottom layer first.
fn extract_hypixel_pack_png<R: Read + Seek>(
    pack: &mut ZipArchive<R>,
    texture_paths: &[String],
) -> Option<Vec<u8>> {
    if let [only] = texture_paths {
        let mut entry = pack.by_name(only).ok()?;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).ok()?;
        return Some(bytes);
    }

    let mut layers = Vec::with_capacity(texture_paths.len());
    for path in texture_paths {
        let mut entry = pack.by_name(path).ok()?;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).ok()?;
        layers.push(image::load_from_memory(&bytes).ok()?.to_rgba8());
    }
    let mut canvas = layers.first()?.clone();
    for layer in &layers[1..] {
        imageops::overlay(&mut canvas, layer, 0, 0);
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(canvas)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .ok()?;
    Some(out)
}

/// Extracts `item_id`'s icon PNG bytes from an already-identified Hypixel
/// pack, via the basename index. See `extract_hypixel_pack_png` for the
/// actual byte-extraction/compositing.
fn resolve_hypixel_pack_png<R: Read + Seek>(
    pack: &mut ZipArchive<R>,
    index: &HypixelPackIndex,
    item_id: &str,
) -> Option<Vec<u8>> {
    let texture_paths = resolve_hypixel_pack_texture_paths(pack, index, item_id)?;
    extract_hypixel_pack_png(pack, &texture_paths)
}

/// Resolves a `hypixel_skyblock:`-namespaced `ItemModel` nbttag value
/// directly against the pack, bypassing the `item_id`-based basename index
/// entirely. `ItemModel` is a more direct signal than the index whenever
/// it's present and namespaced this way — it's the field the game itself
/// uses, immune to the id/basename disagreements the index depends on not
/// having (docs/ICON_PIPELINE.md §9's collision case, `TITANIUM_DRILL_3` /
/// `titanium_drill_dr_x555`, etc.) — see docs/ICON_AUDIT_FINDINGS.md §3 for
/// the audit that found this signal was being read and then discarded.
///
/// `ItemModel`'s value takes one of two shapes in the real pack, both
/// starting with the same `hypixel_skyblock:` prefix:
/// - An item-*definition* path (`assets/hypixel_skyblock/items/...json`) —
///   tried first, since this is the only shape that can be a `composite`
///   (e.g. drills/daggers) and correctly walks the full
///   `resolve_model_refs` branch tree, the same as the index-based path
///   does.
/// - A direct *model* path (`assets/hypixel_skyblock/models/...json`) with
///   its own `textures.layer0` — the common case (206 of the 222 items the
///   audit found stuck). Falls back to this when no item-definition file
///   exists at that path.
fn resolve_hypixel_pack_png_by_item_model<R: Read + Seek>(
    pack: &mut ZipArchive<R>,
    item_model: &str,
) -> Option<Vec<u8>> {
    let stem = item_model.strip_prefix(HYPIXEL_PACK_NAMESPACE)?;
    let item_json_path = format!("assets/hypixel_skyblock/items/{stem}.json");
    if let Some(texture_paths) =
        resolve_hypixel_pack_texture_paths_for_item_json(pack, &item_json_path)
    {
        return extract_hypixel_pack_png(pack, &texture_paths);
    }
    let texture_path = resolve_layer0_texture_path(pack, item_model)?;
    extract_hypixel_pack_png(pack, std::slice::from_ref(&texture_path))
}

/// An identified, opened Hypixel resource pack, indexed once and reused
/// across the whole backfill run.
struct HypixelPack {
    archive: ZipArchive<fs::File>,
    index: HypixelPackIndex,
}

/// Pulls the `textures.minecraft.net` skin URL out of a `SkullOwner`
/// item's `nbttag` SNBT blob, if present. `nbttag` is SNBT text, not JSON
/// (unquoted keys, `1B` byte suffixes, NEU's own `[0:{...}]` indexed-array
/// quirk) — parsing it properly would mean pulling in a full NBT/SNBT
/// parser for one field, so this does a narrow, tolerant string scan
/// instead: find `SkullOwner`, then the `Value:"..."` inside it (always a
/// well-formed base64 string with no embedded quotes), base64-decode, and
/// pull `textures.SKIN.url` out of the resulting JSON.
fn extract_skull_texture_url(nbttag: &str) -> Option<String> {
    let skull_owner_start = nbttag.find("SkullOwner")?;
    let rest = &nbttag[skull_owner_start..];
    let value_start = rest.find("Value:\"")? + "Value:\"".len();
    let value_end = value_start + rest[value_start..].find('"')?;
    let base64_value = &rest[value_start..value_end];

    let decoded = BASE64.decode(base64_value).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    json.get("textures")?
        .get("SKIN")?
        .get("url")?
        .as_str()
        .map(str::to_string)
}

/// Crops the 8x8 base face plus its hat-layer overlay out of a player skin,
/// composites them, and upscales 8x with nearest-neighbor so the result
/// isn't a blurry 8-pixel square in the UI. Standard Minecraft skin layout:
/// base face at (8,8), hat overlay at (40,8), both 8x8 — unchanged since
/// the "modern" 64x64 skin format.
fn crop_skull_face(skin_bytes: &[u8]) -> Option<Vec<u8>> {
    let skin = image::load_from_memory(skin_bytes).ok()?;
    let mut face = skin.crop_imm(8, 8, 8, 8).to_rgba8();
    let hat = skin.crop_imm(40, 8, 8, 8).to_rgba8();
    imageops::overlay(&mut face, &hat, 0, 0);

    let upscaled = imageops::resize(&face, 64, 64, FilterType::Nearest);
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(upscaled)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .ok()?;
    Some(out)
}

async fn fetch_and_crop_skull_icon(http: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    let response = http.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let skin_bytes = response.bytes().await.ok()?;
    crop_skull_face(&skin_bytes)
}

/// Three tiers, in priority order — see the module doc comment for why each
/// exists and what it can't do:
/// 1. Skull-texture custom items: their `itemid` is almost always the
///    generic `"minecraft:skull"`, which carries no real visual identity —
///    the actual look only exists in the skin texture, so this always takes
///    priority over the other two when present.
/// 2. Hypixel's own resource pack. Tried two ways, in order: first, if the
///    nbttag's `ItemModel` is itself `hypixel_skyblock:`-namespaced,
///    resolved directly from that path (`resolve_hypixel_pack_png_by_item_model`)
///    — the more authoritative signal (the field the game itself uses) and
///    the only one of the two that disambiguates a basename collision
///    correctly (the opal-gem tiers); falls back to the `item_id`-keyed
///    basename index (`resolve_hypixel_pack_png`) when `ItemModel` is
///    absent, non-`hypixel_skyblock:`, or doesn't itself resolve. See
///    docs/ICON_AUDIT_FINDINGS.md §3 for the audit that found `ItemModel`
///    was needed here at all: it was already being read for tier 3 but
///    silently discarded whenever it didn't match `minecraft:`, and even a
///    fallback-only ordering (try the index first) turned out to miss the
///    basename-collision case, since the index there doesn't fail, it just
///    picks the wrong one of two matches.
/// 3. The vanilla jar, keyed by `itemid` — but preferring the `ItemModel`
///    nbttag override when it's `minecraft:`-namespaced, since it's the more
///    accurate of the two whenever they disagree (see
///    `extract_vanilla_model_name`).
async fn resolve_icon(
    item_id: &str,
    raw_json: &str,
    hypixel_pack: Option<&mut HypixelPack>,
    jar: Option<&mut ZipArchive<fs::File>>,
    http: &reqwest::Client,
    limiter: &SkullFetchLimiter,
) -> Option<(Vec<u8>, &'static str)> {
    let value: serde_json::Value = serde_json::from_str(raw_json).ok()?;
    let nbttag = value.get("nbttag").and_then(|v| v.as_str());
    let item_model = nbttag.and_then(extract_item_model);

    if let Some(url) = nbttag.and_then(extract_skull_texture_url) {
        limiter.until_ready().await;
        if let Some(icon) = fetch_and_crop_skull_icon(http, &url).await {
            return Some((icon, "skull"));
        }
    }

    if let Some(pack) = hypixel_pack {
        // ItemModel, when hypixel_skyblock:-namespaced, is tried BEFORE the
        // basename index, not just as a fallback when the index misses
        // entirely — it's the more authoritative signal (the field the game
        // itself uses) and, critically, it's the only one of the two that
        // disambiguates a basename collision correctly (the opal-gem tiers,
        // docs/ICON_PIPELINE.md §4/§9): the index lookup below *succeeds*
        // for those, just against the wrong one of two colliding entries, so
        // trying it first would never even reach the ItemModel path. See
        // docs/ICON_AUDIT_FINDINGS.md §3.
        let hsb_model = item_model
            .as_deref()
            .filter(|m| m.starts_with(HYPIXEL_PACK_NAMESPACE));
        if let Some(model) = hsb_model {
            if let Some(icon) = resolve_hypixel_pack_png_by_item_model(&mut pack.archive, model) {
                return Some((icon, "hypixel_pack"));
            }
        }
        if let Some(icon) = resolve_hypixel_pack_png(&mut pack.archive, &pack.index, item_id) {
            return Some((icon, "hypixel_pack"));
        }
    }

    let jar = jar?;

    if let Some(model_name) = nbttag.and_then(extract_vanilla_model_name) {
        if let Some(bytes) = resolve_vanilla_png_by_name(jar, &model_name) {
            return Some((bytes, "vanilla"));
        }
    }

    let itemid = value.get("itemid").and_then(|v| v.as_str())?;
    resolve_vanilla_png(jar, itemid).map(|bytes| (bytes, "vanilla"))
}

/// Entry point called from `neu_repo::sync_once` after every sync. Never
/// propagates an error to the caller — a broken icon backfill shouldn't
/// take down NEU-REPO ingest, it should just log and leave items
/// unavailable for the next sync to retry.
pub async fn backfill_icons(app: AppHandle) {
    if let Err(e) = backfill_icons_inner(&app).await {
        tracing::warn!(error = %e, "icon backfill failed");
    }
}

async fn backfill_icons_inner(app: &AppHandle) -> Result<(), IconBackfillError> {
    let icon_dir = icon_dir(app)?;
    fs::create_dir_all(&icon_dir)?;

    // Discovery happens up front, before we know whether anything is
    // pending, because the signature check below needs both paths
    // regardless.
    let jar_path = find_minecraft_jar();
    let mut jar = jar_path.as_deref().and_then(|path| {
        fs::File::open(path).ok().and_then(|f| ZipArchive::new(f).ok())
    });
    if jar.is_none() {
        tracing::info!(
            "no local Minecraft install found; vanilla item icons will stay unavailable"
        );
    }

    // Re-discovered every run (once per NEU-REPO sync — startup, then daily)
    // rather than cached across runs: the pack is confirmed stable between
    // real sessions, so this is cheap, and it's the natural way to notice a
    // newly-cached or updated copy without any separate polling mechanism.
    let pack_path = find_hypixel_pack();
    let mut hypixel_pack = pack_path.as_deref().and_then(open_hypixel_pack);
    if hypixel_pack.is_none() {
        tracing::info!("no cached Hypixel resource pack found; that tier will stay inert this run");
    }

    // Items already resolved at a worse tier (`items_below_best_tier`) only
    // get re-attempted when the pack or jar's own on-disk fingerprint has
    // changed since the last backfill -- otherwise every one of them would
    // re-resolve to the exact same result, forever, including the majority
    // that will never get a better tier because no matching texture exists
    // for them anywhere. See `resource_signature` and that query's doc
    // comment.
    let current_signature = format!(
        "pack={} jar={}",
        resource_signature(pack_path.as_deref()),
        resource_signature(jar_path.as_deref()),
    );

    let pending: Vec<(String, String, Option<String>)> = {
        let db = app.state::<Db>();
        let conn = db.0.lock().expect("db mutex poisoned");

        let missing = queries::items_missing_icons(&conn)?
            .into_iter()
            .map(|(item_id, raw_json)| (item_id, raw_json, None));

        let stored_signature = queries::get_meta(&conn, ICON_TIER_SIGNATURE_META_KEY)?;
        let signature_changed = stored_signature.as_deref() != Some(current_signature.as_str());
        // Deliberately logged before the query, not after, and on separate
        // branches -- "skipped" must mean `items_below_best_tier` was never
        // called at all, not just that it happened to return zero rows.
        let revisit = if signature_changed && (hypixel_pack.is_some() || jar.is_some()) {
            let revisit = queries::items_below_best_tier(&conn)?;
            tracing::info!(
                revisit_candidates = revisit.len(),
                "icon backfill revisit: signature changed, querying items_below_best_tier"
            );
            revisit
        } else {
            tracing::info!(
                signature_changed,
                "icon backfill revisit: skipped, items_below_best_tier not queried"
            );
            Vec::new()
        };

        if signature_changed {
            queries::set_meta(&conn, ICON_TIER_SIGNATURE_META_KEY, &current_signature)?;
        }

        missing.chain(revisit).collect()
    };
    if pending.is_empty() {
        return Ok(());
    }

    let http = reqwest::Client::builder()
        .user_agent(crate::ingest::USER_AGENT)
        .build()
        .expect("failed to build reqwest client");
    let limiter = RateLimiter::direct(Quota::per_second(
        NonZeroU32::new(SKULL_FETCH_PER_SECOND).unwrap(),
    ));

    let mut ready = 0u32;
    let mut unavailable = 0u32;
    let mut improved = 0u32;

    for (item_id, raw_json, prior_source) in pending {
        let outcome = resolve_icon(
            &item_id,
            &raw_json,
            hypixel_pack.as_mut(),
            jar.as_mut(),
            &http,
            &limiter,
        )
        .await;
        let path = icon_dir.join(format!("{}.png", sanitize_filename(&item_id)));

        let (status, source, stored_path) = match outcome {
            Some((bytes, source)) => match fs::write(&path, &bytes) {
                Ok(()) => {
                    ready += 1;
                    (
                        "ready",
                        Some(source),
                        Some(path.to_string_lossy().into_owned()),
                    )
                }
                Err(e) => {
                    tracing::warn!(item_id, error = %e, "failed to write icon file");
                    unavailable += 1;
                    ("unavailable", None, None)
                }
            },
            None => {
                unavailable += 1;
                ("unavailable", None, None)
            }
        };

        // Only meaningful for revisit candidates (`prior_source: Some(_)`);
        // a brand new item has nothing to compare against.
        if let Some(prior) = &prior_source {
            if source != Some(prior.as_str()) {
                improved += 1;
            }
        }

        let db = app.state::<Db>();
        let conn = db.0.lock().expect("db mutex poisoned");
        queries::upsert_item_icon(
            &conn,
            &item_id,
            status,
            source,
            stored_path.as_deref(),
            now_unix(),
        )?;
    }

    tracing::info!(ready, unavailable, improved, "icon backfill complete");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn extracts_skull_texture_url_from_snbt() {
        let nbttag = r#"{ExtraAttributes:{id:"AMBER_MATERIAL"},SkullOwner:{Id:"x",Properties:{textures:[0:{Name:"textures",Value:"eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90ZXh0dXJlcy5taW5lY3JhZnQubmV0L3RleHR1cmUvYWJjMTIzIn19fQ=="}]}}}"#;
        let url = extract_skull_texture_url(nbttag).expect("should find a url");
        assert_eq!(url, "http://textures.minecraft.net/texture/abc123");
    }

    #[test]
    fn missing_skull_owner_returns_none() {
        assert!(extract_skull_texture_url(r#"{ExtraAttributes:{id:"REDSTONE"}}"#).is_none());
    }

    #[test]
    fn malformed_snbt_does_not_panic() {
        assert!(extract_skull_texture_url("SkullOwner:{Value:\"not-closed").is_none());
        assert!(extract_skull_texture_url("SkullOwner but no Value field at all").is_none());
        assert!(extract_skull_texture_url("").is_none());
    }

    #[test]
    fn extracts_vanilla_model_name_from_real_enchanted_sugar_cane_nbttag() {
        // Real shape from ENCHANTED_SUGAR_CANE: `itemid` is the removed
        // pre-flattening "minecraft:reeds", but ItemModel correctly names
        // the modern texture.
        let nbttag = r#"{ExtraAttributes:{id:"ENCHANTED_SUGAR_CANE"},HideFlags:254,ItemModel:"minecraft:sugar_cane",display:{Name:"§9Enchanted Sugar Cane"},ench:[]}"#;
        assert_eq!(
            extract_vanilla_model_name(nbttag).as_deref(),
            Some("sugar_cane")
        );
    }

    #[test]
    fn extract_vanilla_model_name_ignores_non_minecraft_namespace() {
        let nbttag = r#"{ItemModel:"hypixel_skyblock:item/foo"}"#;
        assert!(extract_vanilla_model_name(nbttag).is_none());
    }

    #[test]
    fn missing_item_model_returns_none() {
        assert!(extract_vanilla_model_name(r#"{ExtraAttributes:{id:"REDSTONE"}}"#).is_none());
    }

    #[test]
    fn malformed_item_model_does_not_panic() {
        assert!(extract_vanilla_model_name("ItemModel:\"not-closed").is_none());
        assert!(extract_vanilla_model_name("").is_none());
    }

    #[test]
    fn sanitize_filename_keeps_safe_chars_and_replaces_the_rest() {
        assert_eq!(
            sanitize_filename("ENCHANTED_REDSTONE"),
            "ENCHANTED_REDSTONE"
        );
        assert_eq!(sanitize_filename("ARMADILLO;1"), "ARMADILLO_1");
    }

    // --- Hypixel resource pack (synthetic fixtures only — see the module
    // doc comment: the real pack is never committed to this repo). -------

    /// Builds an in-memory zip from `(path, contents)` pairs, using deflate
    /// like a real resource pack. `contents` for a `.png` entry can be any
    /// bytes — tests only care that the *path resolution* reaches it, not
    /// that it decodes as a real image (`crop_skull_face`'s image-decoding
    /// path is tested separately, against real skin bytes elsewhere).
    fn build_zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (path, contents) in files {
            writer.start_file(*path, options).unwrap();
            writer.write_all(contents).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn build_test_pack(files: &[(&str, &[u8])]) -> ZipArchive<Cursor<Vec<u8>>> {
        ZipArchive::new(Cursor::new(build_zip_bytes(files))).unwrap()
    }

    /// A fresh, uniquely-named temp directory for filesystem-based discovery
    /// tests. Not cleaned up afterward — `std::env::temp_dir()` is the OS's
    /// own scratch space, and leaving a few KB behind per test run is a
    /// reasonable trade for not needing a `tempfile`-style crate dependency.
    fn temp_test_dir(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sbc-icons-test-{name}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const HYPIXEL_MCMETA: &[u8] =
        br#"{"pack":{"pack_format":84,"min_format":84,"max_format":84,"description":"Hypixel SkyBlock"}}"#;

    #[test]
    fn identifies_a_pack_by_matching_description() {
        let mut pack = build_test_pack(&[("pack.mcmeta", HYPIXEL_MCMETA)]);
        assert!(is_hypixel_pack_archive(&mut pack));
    }

    #[test]
    fn rejects_a_pack_with_a_different_description() {
        let mcmeta = br#"{"pack":{"pack_format":84,"description":"Some Other Pack"}}"#;
        let mut pack = build_test_pack(&[("pack.mcmeta", mcmeta)]);
        assert!(!is_hypixel_pack_archive(&mut pack));
    }

    #[test]
    fn rejects_a_pack_with_no_mcmeta_at_all() {
        let mut pack = build_test_pack(&[("assets/foo.txt", b"nothing here")]);
        assert!(!is_hypixel_pack_archive(&mut pack));
    }

    #[test]
    fn resolve_model_refs_handles_a_direct_leaf() {
        let node: serde_json::Value =
            serde_json::from_str(r#"{"type":"minecraft:model","model":"hypixel_skyblock:item/x"}"#)
                .unwrap();
        assert_eq!(resolve_model_refs(&node), vec!["hypixel_skyblock:item/x"]);
    }

    #[test]
    fn resolve_model_refs_condition_picks_on_false_never_on_true() {
        let node: serde_json::Value = serde_json::from_str(
            r#"{"type":"condition","on_false":{"type":"model","model":"hypixel_skyblock:item/rest"},"on_true":{"type":"model","model":"hypixel_skyblock:item/drawn"}}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_model_refs(&node),
            vec!["hypixel_skyblock:item/rest"]
        );
    }

    #[test]
    fn resolve_model_refs_select_with_display_context_prefers_the_gui_case() {
        let node: serde_json::Value = serde_json::from_str(
            r#"{"type":"minecraft:select","property":"minecraft:display_context","cases":[{"model":{"type":"minecraft:model","model":"hypixel_skyblock:item/icon"},"when":["gui","ground"]}],"fallback":{"type":"minecraft:model","model":"hypixel_skyblock:item/in_hand"}}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_model_refs(&node),
            vec!["hypixel_skyblock:item/icon"]
        );
    }

    #[test]
    fn resolve_model_refs_select_falls_back_when_no_case_matches_gui() {
        let node: serde_json::Value = serde_json::from_str(
            r#"{"type":"minecraft:select","property":"minecraft:display_context","cases":[{"model":{"type":"minecraft:model","model":"hypixel_skyblock:item/other"},"when":["firstperson_righthand"]}],"fallback":{"type":"minecraft:model","model":"hypixel_skyblock:item/in_hand"}}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_model_refs(&node),
            vec!["hypixel_skyblock:item/in_hand"]
        );
    }

    #[test]
    fn resolve_model_refs_select_with_other_property_always_uses_fallback() {
        // Only "minecraft:display_context" cases identify the inventory
        // icon by definition; any other property's "gui"-looking case (if
        // one even existed) would mean something else entirely.
        let node: serde_json::Value = serde_json::from_str(
            r#"{"type":"minecraft:select","property":"some_other_property","cases":[{"model":{"type":"minecraft:model","model":"hypixel_skyblock:item/decoy"},"when":["gui"]}],"fallback":{"type":"minecraft:model","model":"hypixel_skyblock:item/in_hand"}}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_model_refs(&node),
            vec!["hypixel_skyblock:item/in_hand"]
        );
    }

    #[test]
    fn resolve_model_refs_range_dispatch_prefers_fallback_over_any_entry() {
        let node: serde_json::Value = serde_json::from_str(
            r#"{"type":"range_dispatch","fallback":{"type":"model","model":"hypixel_skyblock:item/base"},"entries":[{"threshold":0.5,"model":{"type":"model","model":"hypixel_skyblock:item/pulling"}}]}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_model_refs(&node),
            vec!["hypixel_skyblock:item/base"]
        );
    }

    #[test]
    fn resolve_model_refs_range_dispatch_without_fallback_picks_lowest_threshold() {
        // Entries deliberately out of order — must pick by actual minimum
        // threshold (0.2), not by array position (which would wrongly pick
        // the 0.8 entry here).
        let node: serde_json::Value = serde_json::from_str(
            r#"{"type":"range_dispatch","entries":[
                {"threshold":0.8,"model":{"type":"model","model":"hypixel_skyblock:item/high"}},
                {"threshold":0.2,"model":{"type":"model","model":"hypixel_skyblock:item/low"}},
                {"threshold":0.4,"model":{"type":"model","model":"hypixel_skyblock:item/mid"}}
            ]}"#,
        )
        .unwrap();
        assert_eq!(resolve_model_refs(&node), vec!["hypixel_skyblock:item/low"]);
    }

    #[test]
    fn resolve_model_refs_composite_resolves_every_layer_in_order() {
        let node: serde_json::Value = serde_json::from_str(
            r#"{"type":"composite","models":[{"type":"model","model":"hypixel_skyblock:item/head"},{"type":"model","model":"hypixel_skyblock:item/handle"}]}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_model_refs(&node),
            vec!["hypixel_skyblock:item/head", "hypixel_skyblock:item/handle"]
        );
    }

    #[test]
    fn resolve_model_refs_never_follows_parent() {
        // The exact real-pack shape that caused the shipped bug: a model
        // with both `parent` (a red herring for the icon) and `layer0`.
        // `resolve_model_refs` only ever sees the *item*-definition node
        // (`{"model": {...}}`), which has no `parent` field at all — this
        // test guards the model-*file*'s `parent` field is never consulted
        // by `resolve_layer0_texture_path` either (see that test below).
        let node: serde_json::Value =
            serde_json::from_str(r#"{"type":"minecraft:model","model":"hypixel_skyblock:item/island_relevant/garden/helianthus"}"#)
                .unwrap();
        assert_eq!(
            resolve_model_refs(&node),
            vec!["hypixel_skyblock:item/island_relevant/garden/helianthus"]
        );
    }

    #[test]
    fn resolve_layer0_texture_path_ignores_parent_field() {
        // Real shape from models/.../helianthus.json: `parent` present
        // alongside `layer0`. Must resolve via layer0, never parent.
        let model_json = br#"{"parent":"item/paper","textures":{"layer0":"hypixel_skyblock:item/island_relevant/garden/helianthus"}}"#;
        let mut pack = build_test_pack(&[(
            "assets/hypixel_skyblock/models/item/island_relevant/garden/helianthus.json",
            model_json,
        )]);
        let path = resolve_layer0_texture_path(
            &mut pack,
            "hypixel_skyblock:item/island_relevant/garden/helianthus",
        )
        .expect("should resolve via layer0");
        assert_eq!(
            path,
            "assets/hypixel_skyblock/textures/item/island_relevant/garden/helianthus.png"
        );
    }

    #[test]
    fn resolve_hypixel_pack_png_walks_the_full_chain_case_insensitively() {
        let item_json = br#"{"model":{"type":"minecraft:model","model":"hypixel_skyblock:item/combat_1/arachnes_calling"}}"#;
        let model_json = br#"{"parent":"item/paper","textures":{"layer0":"hypixel_skyblock:item/combat_1/arachnes_calling"}}"#;
        let texture_bytes = b"\x89PNG\r\n\x1a\nfake-but-distinct-bytes";
        let mut pack = build_test_pack(&[
            ("pack.mcmeta", HYPIXEL_MCMETA),
            (
                "assets/hypixel_skyblock/items/item/combat_1/arachnes_calling.json",
                item_json,
            ),
            (
                "assets/hypixel_skyblock/models/item/combat_1/arachnes_calling.json",
                model_json,
            ),
            (
                "assets/hypixel_skyblock/textures/item/combat_1/arachnes_calling.png",
                texture_bytes,
            ),
        ]);
        let index = build_hypixel_pack_index(&mut pack);

        // NEU ids are uppercase; the pack indexes lowercase basenames.
        let bytes = resolve_hypixel_pack_png(&mut pack, &index, "ARACHNES_CALLING")
            .expect("should resolve through item -> model -> texture");
        assert_eq!(bytes, texture_bytes);
    }

    #[test]
    fn resolve_hypixel_pack_png_returns_none_for_an_item_not_in_the_pack() {
        let mut pack = build_test_pack(&[("pack.mcmeta", HYPIXEL_MCMETA)]);
        let index = build_hypixel_pack_index(&mut pack);
        assert!(resolve_hypixel_pack_png(&mut pack, &index, "NOT_PRESENT").is_none());
    }

    #[test]
    fn resolve_hypixel_pack_png_returns_none_when_model_tree_is_unhandled() {
        // An unrecognized model `type` (e.g. a hypothetical future one)
        // must fall through cleanly rather than panic.
        let item_json = br#"{"model":{"type":"some_future_type","stuff":true}}"#;
        let mut pack = build_test_pack(&[(
            "assets/hypixel_skyblock/items/item/misc/mystery.json",
            item_json,
        )]);
        let index = build_hypixel_pack_index(&mut pack);
        assert!(resolve_hypixel_pack_png(&mut pack, &index, "MYSTERY").is_none());
    }

    #[test]
    fn resolve_hypixel_pack_png_returns_none_for_a_malformed_item_json() {
        // Real pack has exactly one malformed file
        // (island_relevant/safari/safari_belt.json: a string where an
        // object is expected) — must skip it, not panic, per
        // docs/ICON_PIPELINE.md §4.
        let mut pack = build_test_pack(&[(
            "assets/hypixel_skyblock/items/item/safari/safari_belt.json",
            br#""this is a string, not an object""#,
        )]);
        let index = build_hypixel_pack_index(&mut pack);
        assert!(resolve_hypixel_pack_png(&mut pack, &index, "SAFARI_BELT").is_none());
    }

    #[test]
    fn resolve_hypixel_pack_png_composites_every_layer_for_a_composite_item() {
        // Mirrors a real drill: composite of an opaque "head" layer and a
        // "handle" layer with transparent corners, both 2x2 for brevity.
        // Overlaying handle on top of head must show handle's opaque pixel
        // and let its transparent pixel show head through underneath.
        let item_json = br#"{"model":{"type":"composite","models":[
            {"type":"model","model":"hypixel_skyblock:item/drill/head"},
            {"type":"model","model":"hypixel_skyblock:item/drill/handle"}
        ]}}"#;
        let head_model = br#"{"textures":{"layer0":"hypixel_skyblock:item/drill/head"}}"#;
        let handle_model = br#"{"textures":{"layer0":"hypixel_skyblock:item/drill/handle"}}"#;

        fn solid_png(rgba: [u8; 4]) -> Vec<u8> {
            let img = image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba));
            let mut out = Vec::new();
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
                .unwrap();
            out
        }
        let head_png = solid_png([255, 0, 0, 255]); // opaque red
        let handle_png = solid_png([0, 255, 0, 128]); // translucent green

        let mut pack = build_test_pack(&[
            (
                "assets/hypixel_skyblock/items/item/drill/titanium_drill.json",
                item_json,
            ),
            (
                "assets/hypixel_skyblock/models/item/drill/head.json",
                head_model,
            ),
            (
                "assets/hypixel_skyblock/models/item/drill/handle.json",
                handle_model,
            ),
            (
                "assets/hypixel_skyblock/textures/item/drill/head.png",
                &head_png,
            ),
            (
                "assets/hypixel_skyblock/textures/item/drill/handle.png",
                &handle_png,
            ),
        ]);
        let index = build_hypixel_pack_index(&mut pack);

        let bytes = resolve_hypixel_pack_png(&mut pack, &index, "TITANIUM_DRILL")
            .expect("composite should resolve");
        let composited = image::load_from_memory(&bytes).unwrap().to_rgba8();
        // Not byte-identical to either raw layer — proves real compositing
        // happened rather than picking one layer.
        assert_ne!(bytes, head_png);
        assert_ne!(bytes, handle_png);
        // Translucent green over opaque red must not be pure green (alpha
        // blending occurred) and must not be pure red (handle was applied).
        let pixel = composited.get_pixel(0, 0).0;
        assert_ne!(pixel, [255, 0, 0, 255]);
        assert_ne!(pixel, [0, 255, 0, 128]);
        assert!(pixel[1] > 0, "handle's green should show through");
        assert!(
            pixel[0] > 0,
            "head's red should still be visible underneath"
        );
    }

    // --- ItemModel-direct pack resolution (docs/ICON_AUDIT_FINDINGS.md §3) -

    #[test]
    fn extract_item_model_returns_the_raw_value_for_any_namespace() {
        // Unlike extract_vanilla_model_name, this must NOT strip or filter
        // by namespace — resolve_icon is the one that decides what to do
        // with hypixel_skyblock: vs. minecraft: values.
        assert_eq!(
            extract_item_model(r#"{ItemModel:"hypixel_skyblock:item/foo/bar"}"#).as_deref(),
            Some("hypixel_skyblock:item/foo/bar")
        );
        assert_eq!(
            extract_item_model(r#"{ItemModel:"minecraft:sugar_cane"}"#).as_deref(),
            Some("minecraft:sugar_cane")
        );
        assert!(extract_item_model("").is_none());
    }

    #[test]
    fn resolve_hypixel_pack_png_by_item_model_resolves_a_direct_model_path() {
        // The 206-item case: ItemModel points straight at a flat model with
        // its own textures.layer0, no item-definition file in the way at
        // all (real example: TITANIUM_FUEL_TANK's ItemModel is
        // "hypixel_skyblock:item/uncategorized/titanium_infused_fuel_tank",
        // which has no matching items/ entry, only a models/ one).
        let model_json =
            br#"{"parent":"item/paper","textures":{"layer0":"hypixel_skyblock:item/uncategorized/some_gadget"}}"#;
        let texture_bytes = b"\x89PNG\r\n\x1a\ndirect-model-bytes";
        let mut pack = build_test_pack(&[
            (
                "assets/hypixel_skyblock/models/item/uncategorized/some_gadget.json",
                model_json,
            ),
            (
                "assets/hypixel_skyblock/textures/item/uncategorized/some_gadget.png",
                texture_bytes,
            ),
        ]);
        let bytes = resolve_hypixel_pack_png_by_item_model(
            &mut pack,
            "hypixel_skyblock:item/uncategorized/some_gadget",
        )
        .expect("should resolve via the direct model path");
        assert_eq!(bytes, texture_bytes);
    }

    #[test]
    fn resolve_hypixel_pack_png_by_item_model_resolves_via_item_definition_for_composite() {
        // The 16-item case: ItemModel names an item-*definition* basename
        // (a composite drill/dagger), not a flat model — must be tried
        // first, since a direct models/ lookup at that same stem would
        // 404 (real example: TITANIUM_DRILL_3's ItemModel is
        // "hypixel_skyblock:item/uncategorized/titanium_drill_dr_x555",
        // which only exists under items/, not models/).
        let item_json = br#"{"model":{"type":"composite","models":[
            {"type":"model","model":"hypixel_skyblock:item/drill/head"},
            {"type":"model","model":"hypixel_skyblock:item/drill/handle"}
        ]}}"#;
        let head_model = br#"{"textures":{"layer0":"hypixel_skyblock:item/drill/head"}}"#;
        let handle_model = br#"{"textures":{"layer0":"hypixel_skyblock:item/drill/handle"}}"#;
        let head_png = {
            let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
            let mut out = Vec::new();
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
                .unwrap();
            out
        };
        let handle_png = {
            let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 255, 0, 128]));
            let mut out = Vec::new();
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
                .unwrap();
            out
        };
        let mut pack = build_test_pack(&[
            (
                "assets/hypixel_skyblock/items/item/uncategorized/titanium_drill_dr_x555.json",
                item_json,
            ),
            (
                "assets/hypixel_skyblock/models/item/drill/head.json",
                head_model,
            ),
            (
                "assets/hypixel_skyblock/models/item/drill/handle.json",
                handle_model,
            ),
            (
                "assets/hypixel_skyblock/textures/item/drill/head.png",
                &head_png,
            ),
            (
                "assets/hypixel_skyblock/textures/item/drill/handle.png",
                &handle_png,
            ),
        ]);
        let bytes = resolve_hypixel_pack_png_by_item_model(
            &mut pack,
            "hypixel_skyblock:item/uncategorized/titanium_drill_dr_x555",
        )
        .expect("should resolve via the item-definition path and composite both layers");
        // Same compositing assertion as the index-based composite test:
        // must not be either raw layer, proving both were actually blended.
        assert_ne!(bytes, head_png);
        assert_ne!(bytes, handle_png);
    }

    #[test]
    fn resolve_hypixel_pack_png_by_item_model_returns_none_for_a_non_hypixel_namespace() {
        let mut pack = build_test_pack(&[("pack.mcmeta", HYPIXEL_MCMETA)]);
        assert!(
            resolve_hypixel_pack_png_by_item_model(&mut pack, "minecraft:sugar_cane").is_none()
        );
    }

    #[tokio::test]
    async fn resolve_icon_resolves_via_item_model_when_the_basename_index_misses_entirely() {
        // The exact regression docs/ICON_AUDIT_FINDINGS.md §3 found: NEU's
        // item_id ("AMALGAMATED_CRIMSONITE_NEW") has no matching pack
        // basename at all (so the index-based lookup misses entirely), but
        // ItemModel names the real pack path directly. Before this fix,
        // this nbttag shape fell all the way through to itemid ("paper").
        let item_json = br#"{"model":{"type":"model","model":"hypixel_skyblock:item/slayer/blaze/tokens/amalgamated_crimsonite"}}"#;
        let model_json = br#"{"parent":"item/paper","textures":{"layer0":"hypixel_skyblock:item/slayer/blaze/tokens/amalgamated_crimsonite"}}"#;
        let texture_bytes = b"\x89PNG\r\n\x1a\namalgamated-crimsonite-bytes";
        // HypixelPack::archive is concretely `ZipArchive<fs::File>` (matching
        // real usage, see `open_hypixel_pack`), so — unlike the other tests
        // here — this needs a real file on disk, not an in-memory Cursor.
        let dir = temp_test_dir("resolve-icon-item-model-fallback");
        let pack_path = dir.join("pack.zip");
        fs::write(
            &pack_path,
            build_zip_bytes(&[
                ("pack.mcmeta", HYPIXEL_MCMETA),
                // Deliberately indexed under the pack's own unrelated name,
                // NOT "amalgamated_crimsonite_new" — the id/basename
                // mismatch that makes the index-based lookup miss.
                (
                    "assets/hypixel_skyblock/items/item/slayer/blaze/tokens/amalgamated_crimsonite.json",
                    item_json,
                ),
                (
                    "assets/hypixel_skyblock/models/item/slayer/blaze/tokens/amalgamated_crimsonite.json",
                    model_json,
                ),
                (
                    "assets/hypixel_skyblock/textures/item/slayer/blaze/tokens/amalgamated_crimsonite.png",
                    texture_bytes,
                ),
            ]),
        )
        .unwrap();
        let mut pack = open_hypixel_pack(&pack_path).expect("test pack should open");

        let raw_json = r#"{"itemid":"minecraft:paper","nbttag":"{ItemModel:\"hypixel_skyblock:item/slayer/blaze/tokens/amalgamated_crimsonite\"}"}"#;
        let http = reqwest::Client::new();
        let limiter = RateLimiter::direct(Quota::per_second(NonZeroU32::new(3).unwrap()));

        let (bytes, source) = resolve_icon(
            "AMALGAMATED_CRIMSONITE_NEW",
            raw_json,
            Some(&mut pack),
            None,
            &http,
            &limiter,
        )
        .await
        .expect("should resolve via the ItemModel fallback, not fall through to itemid");

        assert_eq!(source, "hypixel_pack");
        assert_eq!(bytes, texture_bytes);
    }

    #[tokio::test]
    async fn resolve_icon_prefers_item_model_over_the_index_when_the_index_hits_the_wrong_collision_entry(
    ) {
        // The opal-gem regression: unlike the case above, the basename
        // index here DOES resolve — `build_hypixel_pack_index` silently
        // kept whichever of two colliding "fine_opal_gem" entries it saw
        // first (docs/ICON_PIPELINE.md §4), and that's the wrong one for
        // this item. Trying the index first would never even reach the
        // ItemModel disambiguation — this guards that ItemModel is tried
        // BEFORE the index, not merely as a fallback when it returns
        // nothing (see docs/ICON_AUDIT_FINDINGS.md §3).
        let wrong_item_json =
            br#"{"model":{"type":"model","model":"hypixel_skyblock:item/collections/gemstone/opal/fine_opal_gem"}}"#;
        let wrong_model_json = br#"{"textures":{"layer0":"hypixel_skyblock:item/collections/gemstone/opal/fine_opal_gem"}}"#;
        let wrong_texture = b"\x89PNG\r\n\x1a\nwrong-collection-side";

        let right_item_json =
            br#"{"model":{"type":"model","model":"hypixel_skyblock:item/slayer/blaze/gemstones/fine_opal_gem"}}"#;
        let right_model_json = br#"{"textures":{"layer0":"hypixel_skyblock:item/slayer/blaze/gemstones/fine_opal_gem"}}"#;
        let right_texture = b"\x89PNG\r\n\x1a\ncorrect-slayer-side";

        let dir = temp_test_dir("resolve-icon-opal-collision");
        let pack_path = dir.join("pack.zip");
        fs::write(
            &pack_path,
            build_zip_bytes(&[
                ("pack.mcmeta", HYPIXEL_MCMETA),
                // Zip central-directory order is what `build_hypixel_pack_index`
                // keeps on collision (first-indexed wins) — putting the
                // "wrong" one first here reproduces the real pack's actual
                // failure mode, not just a hypothetical one.
                (
                    "assets/hypixel_skyblock/items/item/collections/gemstone/opal/fine_opal_gem.json",
                    wrong_item_json,
                ),
                (
                    "assets/hypixel_skyblock/models/item/collections/gemstone/opal/fine_opal_gem.json",
                    wrong_model_json,
                ),
                (
                    "assets/hypixel_skyblock/textures/item/collections/gemstone/opal/fine_opal_gem.png",
                    wrong_texture,
                ),
                (
                    "assets/hypixel_skyblock/items/item/slayer/blaze/gemstones/fine_opal_gem.json",
                    right_item_json,
                ),
                (
                    "assets/hypixel_skyblock/models/item/slayer/blaze/gemstones/fine_opal_gem.json",
                    right_model_json,
                ),
                (
                    "assets/hypixel_skyblock/textures/item/slayer/blaze/gemstones/fine_opal_gem.png",
                    right_texture,
                ),
            ]),
        )
        .unwrap();
        let mut pack = open_hypixel_pack(&pack_path).expect("test pack should open");

        // Sanity check: the index really does keep the wrong one, same as
        // the real pack — otherwise this test wouldn't be exercising the
        // collision at all.
        assert_eq!(
            resolve_hypixel_pack_png(&mut pack.archive, &pack.index, "FINE_OPAL_GEM"),
            Some(wrong_texture.to_vec()),
            "test setup sanity check: the index should collide onto the wrong entry"
        );

        let raw_json = r#"{"itemid":"minecraft:paper","nbttag":"{ItemModel:\"hypixel_skyblock:item/slayer/blaze/gemstones/fine_opal_gem\"}"}"#;
        let http = reqwest::Client::new();
        let limiter = RateLimiter::direct(Quota::per_second(NonZeroU32::new(3).unwrap()));

        let (bytes, source) = resolve_icon(
            "FINE_OPAL_GEM",
            raw_json,
            Some(&mut pack),
            None,
            &http,
            &limiter,
        )
        .await
        .expect("should resolve");

        assert_eq!(source, "hypixel_pack");
        assert_eq!(
            bytes,
            right_texture,
            "ItemModel should have overridden the index's wrong collision pick"
        );
    }

    // --- Pack discovery on a real (temp) filesystem ------------------------

    #[test]
    fn find_matching_pack_in_dir_locates_a_hash_named_file_with_no_extension() {
        let dir = temp_test_dir("flat");
        // Mirrors the real `server-resource-packs` layout: bare-hash
        // filename, no `.zip` extension, plus an unrelated cached pack.
        fs::write(
            dir.join("933396ba1364598c9637834315be551b065dedae"),
            build_zip_bytes(&[("pack.mcmeta", HYPIXEL_MCMETA)]),
        )
        .unwrap();
        fs::write(
            dir.join("2115655392d374789cb815ef608b5aca4ef42684"),
            build_zip_bytes(&[(
                "pack.mcmeta",
                br#"{"pack":{"description":"Vanilla Complex Pack"}}"# as &[u8],
            )]),
        )
        .unwrap();

        let found = find_matching_pack_in_dir(&dir).expect("should find the matching pack");
        assert_eq!(
            found.file_name().unwrap(),
            "933396ba1364598c9637834315be551b065dedae"
        );
    }

    #[test]
    fn find_matching_pack_in_dir_recurses_into_subdirectories() {
        let dir = temp_test_dir("nested");
        let nested = dir.join("242681e6-5e10-3cc8-8a64-451bdbf97e0b");
        fs::create_dir_all(&nested).unwrap();
        fs::write(
            nested.join("933396ba1364598c9637834315be551b065dedae"),
            build_zip_bytes(&[("pack.mcmeta", HYPIXEL_MCMETA)]),
        )
        .unwrap();

        assert!(find_matching_pack_in_dir(&dir).is_some());
    }

    #[test]
    fn find_matching_pack_in_dir_returns_none_when_nothing_matches() {
        let dir = temp_test_dir("empty");
        fs::write(dir.join("not-a-zip-at-all"), b"just some bytes").unwrap();
        assert!(find_matching_pack_in_dir(&dir).is_none());
    }

    #[test]
    fn find_hypixel_pack_via_log_uses_the_most_recent_matching_entry() {
        let dir = temp_test_dir("log");
        let id_old = "58d0162c-e3dd-3d56-b514-2d94d262d9fc";
        let id_new = "242681e6-5e10-3cc8-8a64-451bdbf97e0b";
        let hash = "933396ba1364598c9637834315be551b065dedae";
        fs::create_dir_all(dir.join(id_new)).unwrap();
        fs::write(dir.join(id_new).join(hash), b"pack bytes").unwrap();

        // Real log shape: NDJSON, one line per download, chronological. An
        // earlier non-Hypixel download (shaderpack CDN) must be ignored in
        // favor of the later Hypixel one, even though it appears first.
        let log = format!(
            "{{\"id\":\"{id_old}\",\"url\":\"https://cdn.mc-complex.com/pack.zip\",\"hash\":\"2115655392d374789cb815ef608b5aca4ef42684\"}}\n\
             {{\"id\":\"{id_new}\",\"url\":\"https://resourcepacks.hypixel.net/SkyBlock/x/84.zip\",\"hash\":\"{hash}\"}}\n"
        );
        fs::write(dir.join("log.json"), log).unwrap();

        let found = find_hypixel_pack_via_log(&dir).expect("should resolve via the log");
        assert_eq!(found, dir.join(id_new).join(hash));
    }

    #[test]
    fn find_hypixel_pack_via_log_returns_none_without_a_matching_url() {
        let dir = temp_test_dir("log-no-match");
        fs::write(
            dir.join("log.json"),
            r#"{"id":"x","url":"https://cdn.mc-complex.com/pack.zip","hash":"abc"}"#,
        )
        .unwrap();
        assert!(find_hypixel_pack_via_log(&dir).is_none());
    }

    #[test]
    fn find_hypixel_pack_via_log_returns_none_when_the_log_is_missing() {
        let dir = temp_test_dir("no-log");
        assert!(find_hypixel_pack_via_log(&dir).is_none());
    }

    /// Diagnostic, not an assertion: reports whatever `find_minecraft_jar`
    /// and `find_hypixel_pack` actually find on *this* machine. Needs no
    /// env vars (unlike `coverage_report`) since discovery is exactly what
    /// it's checking — safe to `#[ignore]` permanently and re-run by hand
    /// whenever discovery logic changes, without any machine-specific setup.
    #[test]
    #[ignore = "inspects this machine's real filesystem — informational only"]
    fn real_machine_discovery_report() {
        println!("vanilla jar: {:?}", find_minecraft_jar());
        println!("hypixel pack: {:?}", find_hypixel_pack());
    }

    fn open_real_pack() -> ZipArchive<fs::File> {
        let pack_path = std::env::var("SBC_TEST_HYPIXEL_PACK")
            .expect("set SBC_TEST_HYPIXEL_PACK to a real cached Hypixel pack file");
        ZipArchive::new(fs::File::open(&pack_path).expect("open hypixel pack"))
            .expect("hypixel pack must be a valid zip")
    }

    /// docs/ICON_PIPELINE.md §7.1 + §7.2: the exact regression this rewrite
    /// fixes. Before the fix, both resolved (via the `parent` trap) to
    /// vanilla `paper.png` — predominantly white/cream at any resolution.
    #[test]
    #[ignore = "requires the real, non-committed Hypixel pack — see doc comment"]
    fn real_pack_helianthus_and_fermento_resolve_via_layer0_not_paper() {
        let mut pack = open_real_pack();
        let index = build_hypixel_pack_index(&mut pack);

        for (item_id, expected_path_suffix, expected_rgb) in [
            ("HELIANTHUS", "garden/helianthus.png", (186u8, 139u8, 2u8)),
            ("FERMENTO", "garden/fermento.png", (192u8, 114u8, 121u8)),
        ] {
            let paths = resolve_hypixel_pack_texture_paths(&mut pack, &index, item_id)
                .unwrap_or_else(|| panic!("{item_id} should resolve to a texture path"));
            assert_eq!(paths.len(), 1);
            assert!(
                paths[0].ends_with(expected_path_suffix),
                "{item_id} resolved to {:?}, expected it to end with {expected_path_suffix}",
                paths[0]
            );

            let bytes = resolve_hypixel_pack_png(&mut pack, &index, item_id)
                .unwrap_or_else(|| panic!("{item_id} should resolve to bytes"));
            let image = image::load_from_memory(&bytes)
                .unwrap_or_else(|_| panic!("{item_id}'s resolved bytes should decode as an image"))
                .to_rgba8();

            // Average color over opaque pixels only (many item sprites have
            // transparent padding). Guards specifically against the paper
            // regression (white/cream, near-zero channel spread, high
            // brightness) rather than an exact color match — real sprites
            // have shading/gradient variation, so a naive per-pixel average
            // lands in the same hue family as the values in
            // docs/ICON_PIPELINE.md §7.2 but not necessarily within a tight
            // numeric tolerance of them.
            let mut sum = [0u64, 0, 0];
            let mut count = 0u64;
            for pixel in image.pixels().filter(|p| p.0[3] > 200) {
                sum[0] += pixel.0[0] as u64;
                sum[1] += pixel.0[1] as u64;
                sum[2] += pixel.0[2] as u64;
                count += 1;
            }
            assert!(count > 0, "{item_id}'s texture has no opaque pixels");
            let avg = (
                (sum[0] / count) as i32,
                (sum[1] / count) as i32,
                (sum[2] / count) as i32,
            );
            let spread = (avg.0 - avg.1)
                .abs()
                .max((avg.1 - avg.2).abs())
                .max((avg.0 - avg.2).abs());
            let brightness = (avg.0 + avg.1 + avg.2) / 3;
            assert!(
                spread > 15 && brightness < 230,
                "{item_id}'s average color {avg:?} (spread {spread}, brightness {brightness}) \
                 looks white/cream/greyscale — this is exactly the paper regression"
            );
            // Red as the clearly dominant channel is a robust,
            // shading-independent proxy for hue here: paper (white) has
            // R≈G≈B, so a clear red dominance alone rules it out. Both
            // reference colors share this property even though their G/B
            // ordering differs (gold/brown vs. red/pink).
            let (er, eg, eb) = expected_rgb;
            assert!(
                er > eg && er > eb,
                "test data sanity: expected_rgb should have R as the dominant channel"
            );
            assert!(
                avg.0 > avg.1 && avg.0 > avg.2,
                "{item_id}'s average color {avg:?} doesn't have red as the dominant channel \
                 (reference ~({er},{eg},{eb}))"
            );
        }
    }

    /// docs/ICON_PIPELINE.md §7.4: one real item per branch type must
    /// resolve to the correct inventory-icon variant, not a held-in-hand /
    /// mid-action / wrong-layer one.
    #[test]
    #[ignore = "requires the real, non-committed Hypixel pack — see doc comment"]
    fn real_pack_branch_coverage() {
        let mut pack = open_real_pack();
        let index = build_hypixel_pack_index(&mut pack);

        let cases: &[(&str, &[&str])] = &[
            // select: the "gui" case, not "_in_hand".
            ("GREAT_SPOOK_STAFF", &["great_spook/great_spook_staff.png"]),
            // condition: on_false ("resting"), not "_cast".
            ("BINGO_LAVA_ROD", &["bingo/bingo_lava_rod.png"]),
            // range_dispatch nested in condition/select: fallback branch,
            // not "_ability" or "_in_hand".
            ("ATOMSPLIT_KATANA", &["katanas/atomsplit_katana.png"]),
            // condition wrapping a plain model: on_false, not a pulling stage.
            ("BROKEN_BOW", &["broken/broken_bow.png"]),
            // composite: both layers, head + handle.
            (
                "TITANIUM_DRILL_DR_X555",
                &[
                    "uncategorized/titanium_drill_dr_x555_head.png",
                    "uncategorized/titanium_drill_dr_x555_handle.png",
                ],
            ),
        ];

        for (item_id, expected_suffixes) in cases {
            let paths = resolve_hypixel_pack_texture_paths(&mut pack, &index, item_id)
                .unwrap_or_else(|| panic!("{item_id} should resolve"));
            assert_eq!(
                paths.len(),
                expected_suffixes.len(),
                "{item_id} resolved to {paths:?}, expected {} layer(s)",
                expected_suffixes.len()
            );
            for (path, expected_suffix) in paths.iter().zip(expected_suffixes.iter()) {
                assert!(
                    path.ends_with(expected_suffix),
                    "{item_id}: {path:?} does not end with {expected_suffix:?}"
                );
            }
            // Full end-to-end extraction must also succeed (composite
            // items exercise the actual alpha-compositing code path).
            assert!(
                resolve_hypixel_pack_png(&mut pack, &index, item_id).is_some(),
                "{item_id} resolved a path but byte extraction failed"
            );
        }
    }

    /// Not a normal test: measures real before/after icon coverage against
    /// a real NEU-REPO item set, a real vanilla client jar, and a real
    /// cached Hypixel pack — none of which are committed to this repo (see
    /// the module doc comment). `#[ignore]`d so it never runs in CI or on a
    /// contributor's machine by accident; run manually to reproduce the
    /// numbers cited in SPEC.md §3.6:
    ///
    /// ```sh
    /// SBC_TEST_ITEMS_DB="C:\...\sbc.db" \
    /// SBC_TEST_VANILLA_JAR="C:\...\26.1.2.jar" \
    /// SBC_TEST_HYPIXEL_PACK="D:\...\d3f117a20a2f62f3d577d5c325f559d197a227e3" \
    ///   cargo test --lib ingest::icons::tests::coverage_report -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "requires real, non-committed local files — see doc comment"]
    fn coverage_report() {
        let db_path = std::env::var("SBC_TEST_ITEMS_DB")
            .expect("set SBC_TEST_ITEMS_DB to a copy of the real sbc.db");
        let jar_path = std::env::var("SBC_TEST_VANILLA_JAR")
            .expect("set SBC_TEST_VANILLA_JAR to a real vanilla client jar");
        let pack_path = std::env::var("SBC_TEST_HYPIXEL_PACK")
            .expect("set SBC_TEST_HYPIXEL_PACK to a real cached Hypixel pack file");

        let conn = rusqlite::Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open items db read-only");
        let mut stmt = conn.prepare("SELECT id, raw_json FROM items").unwrap();
        let items: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(!items.is_empty(), "items table is empty — wrong db path?");

        let mut jar = ZipArchive::new(fs::File::open(&jar_path).expect("open vanilla jar"))
            .expect("vanilla jar must be a valid zip");
        let mut pack = ZipArchive::new(fs::File::open(&pack_path).expect("open hypixel pack"))
            .expect("hypixel pack must be a valid zip");
        assert!(
            is_hypixel_pack_archive(&mut pack),
            "SBC_TEST_HYPIXEL_PACK's pack.mcmeta description didn't match {HYPIXEL_PACK_DESCRIPTIONS:?}"
        );
        let pack_index = build_hypixel_pack_index(&mut pack);

        let (mut skull, mut pack_new, mut pack_upgrade, mut vanilla_only, mut none_at_all) =
            (0, 0, 0, 0, 0);

        for (item_id, raw_json) in &items {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(raw_json) else {
                continue;
            };
            let has_skull = value
                .get("nbttag")
                .and_then(|v| v.as_str())
                .and_then(extract_skull_texture_url)
                .is_some();
            if has_skull {
                skull += 1;
                continue;
            }

            let pack_hit = resolve_hypixel_pack_png(&mut pack, &pack_index, item_id).is_some();
            let vanilla_hit = value
                .get("itemid")
                .and_then(|v| v.as_str())
                .and_then(|itemid| resolve_vanilla_png(&mut jar, itemid))
                .is_some();

            match (pack_hit, vanilla_hit) {
                (true, false) => pack_new += 1,
                (true, true) => pack_upgrade += 1,
                (false, true) => vanilla_only += 1,
                (false, false) => none_at_all += 1,
            }
        }

        println!(
            "=== Hypixel-pack coverage report ({} items) ===",
            items.len()
        );
        println!("skull tier (unaffected by this change): {skull}");
        println!("pack resolves, vanilla doesn't (net-new coverage): {pack_new}");
        println!("pack resolves, vanilla also does (texture upgrade): {pack_upgrade}");
        println!("vanilla only (unchanged): {vanilla_only}");
        println!("neither resolves (still unavailable): {none_at_all}");
    }
}
