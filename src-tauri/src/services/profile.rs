//! Player profile lookup (docs/SPEC.md §5, §8 M4a).
//!
//! Two on-demand, TTL-cached network calls chained together, both following
//! the same "cache-or-fetch" shape `services::wiki` established for
//! `wiki_cache` (see that module's doc comment for the general rationale):
//!
//! 1. `ign` -> UUID via `ingest::mojang` (keyless), cached in
//!    `mojang_uuid_cache` with a soft 30-day staleness window (usernames
//!    are rarely renamed, but a stale mapping after a rename is a real
//!    risk a permanent cache would hide).
//! 2. UUID -> SkyBlock profiles via `ingest::profile` (keyed, needs a
//!    Hypixel Developer Dashboard API key), cached in `profiles` with the
//!    10-minute TTL docs/SPEC.md §8 M4a specifies.
//!
//! **The member-data parsing below is unverified against a live payload.**
//! This module was built without a working Hypixel API key — the
//! Developer Dashboard's 31-day account-age requirement (docs/SPEC.md §10)
//! hadn't cleared on this account as of this writing. `extract_skills`,
//! `extract_slayers`, `extract_dungeons`, `extract_collections`, and
//! `extract_hotm` below are best-effort against long-stable community
//! documentation of the Hypixel SkyBlock API's member-object shape, not
//! independently confirmed the way this project's other data (forge
//! durations, calendar rules, wiki timestamps) has been. Two things follow
//! from that:
//!
//! - Every extractor is written defensively: a completely missing/renamed
//!   top-level key (e.g. no `player_data` at all) makes the whole section
//!   `None`, and a missing/renamed *leaf* field inside a present section
//!   defaults to `0.0`/empty rather than failing the section. Nothing here
//!   panics on an unexpected shape (CLAUDE.md "Data safety").
//! - The full, untouched member JSON is always stored verbatim in
//!   `profiles.data_json` (see the migration's comment) regardless of what
//!   the extractors manage to pull out — so a wrong field-name guess loses
//!   nothing permanently and can be fixed by adjusting the extractor alone,
//!   with no re-fetch needed.
//!
//! Deliberately **not** attempted here: computing skill/slayer/dungeon
//! *levels* from XP, or collection/HOTM-node *tiers* from raw amounts.
//! Each needs its own numeric threshold table (per-skill level curves,
//! per-collection tier lists, the HOTM perk tree), and CLAUDE.md's data
//! rule for exactly this kind of thing is "provisional until checked
//! against the game" (see the Quick Forge / forge-duration precedent in
//! `services::forge`) — building those tables from memory instead of a
//! wiki cross-check would risk shipping confidently wrong levels, which is
//! worse than showing raw XP with no level. Raw XP/amounts are exposed
//! as-is; level/tier computation is left for a follow-up once either a key
//! or a verified reference table is available.
//!
//! Cross-check this whole module against a real fetch the first time a key
//! becomes available, before trusting any parsed section as fact.

use std::collections::HashMap;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::db::{now_unix, queries, Db};
use crate::ingest::mojang::{self as ingest_mojang, MojangError};
use crate::ingest::profile as ingest_profile;
use crate::nbt;
use crate::services::valuation;
use crate::settings;

/// Soft staleness window for a resolved IGN->UUID mapping. Usernames change
/// rarely, so this is far looser than the 10-minute profile-data TTL — a
/// design choice, not a documented Mojang guarantee, since a stale mapping
/// (the name reassigned to a different account after a rename) is possible
/// but rare enough that re-resolving on every lookup would be wasteful.
const MOJANG_CACHE_TTL_SECONDS: i64 = 30 * 24 * 60 * 60;

/// On-demand + 10-minute TTL, per docs/SPEC.md §8 M4a.
const PROFILE_CACHE_TTL_SECONDS: i64 = 10 * 60;

#[derive(Debug, Error)]
pub enum ProfileServiceError {
    #[error("hypixel fetch failed: {0}")]
    Hypixel(#[from] ingest_profile::ProfileFetchError),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("db mutex poisoned")]
    Poisoned,
    #[error("settings error: {0}")]
    Settings(#[from] settings::SettingsError),
    #[error("no Hypixel API key configured — add one in Settings")]
    NoApiKey,
    #[error("mojang lookup failed: {0}")]
    Mojang(MojangError),
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct PlayerRef {
    pub uuid: String,
    pub ign: String,
    /// Age of the cached IGN->UUID mapping (`0` when freshly resolved this
    /// call) — SPEC.md §5's "every return type carries `data_age_seconds`"
    /// rule matters here specifically: this mapping can legitimately be
    /// weeks old (see `MOJANG_CACHE_TTL_SECONDS`).
    pub data_age_seconds: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct TrackedPlayer {
    pub uuid: String,
    pub ign: String,
    /// Unix seconds, `f64` per project IPC convention for timestamps.
    pub added_at: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ProfileRef {
    pub profile_id: String,
    pub cute_name: Option<String>,
    pub game_mode: Option<String>,
    pub selected: bool,
    pub data_age_seconds: i32,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, specta::Type)]
pub struct SkillXp {
    pub xp: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
pub struct SkillsSummary {
    pub farming: SkillXp,
    pub mining: SkillXp,
    pub combat: SkillXp,
    pub foraging: SkillXp,
    pub fishing: SkillXp,
    pub enchanting: SkillXp,
    pub alchemy: SkillXp,
    pub taming: SkillXp,
    pub carpentry: SkillXp,
    pub runecrafting: SkillXp,
    pub social: SkillXp,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, specta::Type)]
pub struct SlayerXp {
    pub xp: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
pub struct SlayersSummary {
    pub zombie: SlayerXp,
    pub spider: SlayerXp,
    pub wolf: SlayerXp,
    pub enderman: SlayerXp,
    pub blaze: SlayerXp,
    /// Added to Hypixel's slayer roster more recently than the other four —
    /// defaults to zero XP for any member data that predates it or omits
    /// it, same as any other unrecognized/missing field here.
    pub vampire: SlayerXp,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
pub struct DungeonClassesXp {
    pub healer: f64,
    pub mage: f64,
    pub berserk: f64,
    pub archer: f64,
    pub tank: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
pub struct DungeonsSummary {
    pub catacombs_xp: f64,
    pub classes_xp: DungeonClassesXp,
    pub selected_class: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
pub struct CollectionsSummary {
    /// Raw `item_id -> total collected amount`, exactly as Hypixel reports
    /// it — no tier interpretation (see module doc comment). `f64`, not
    /// `i64`: specta-typescript forbids exporting `i64` to TS (BigInt
    /// precision-loss guard, CLAUDE.md), and a lifetime collection total is
    /// an unbounded count in the same way a timestamp is, not a small
    /// bounded one — `f64` stays an exact integer well past any realistic
    /// collection amount.
    pub amounts: HashMap<String, f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
pub struct HotmSummary {
    pub experience: f64,
    pub tokens_available: Option<i32>,
    /// `f64`, not `i64` — same BigInt-export reasoning as
    /// `CollectionsSummary.amounts` above; lifetime powder earned is
    /// unbounded, not a small bounded count.
    pub powder_mithril: Option<f64>,
    pub powder_gemstone: Option<f64>,
    pub powder_glacite: Option<f64>,
    /// Raw `node_id -> invested level`, exactly as Hypixel reports it — no
    /// HOTM-tree interpretation (node names/effects are a large static
    /// reference table, out of scope here; see module doc comment).
    pub nodes: HashMap<String, i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ProfileSummary {
    pub profile_id: String,
    pub cute_name: Option<String>,
    pub game_mode: Option<String>,
    pub player_uuid: String,
    pub ign: String,
    /// `None` means the player has the Skills API setting disabled — CLAUDE.md
    /// rule ("player has this disabled" in the UI, never zeros).
    pub skills: Option<SkillsSummary>,
    pub slayers: Option<SlayersSummary>,
    pub dungeons: Option<DungeonsSummary>,
    /// `None` means the player has the Collections API setting disabled.
    pub collections: Option<CollectionsSummary>,
    pub hotm: Option<HotmSummary>,
    pub data_age_seconds: i32,
}

/// M4d — a profile's items, valued. `data_age_seconds` reflects the
/// *profile fetch*'s own staleness (same meaning as `ProfileSummary`'s
/// field, from the same `fetched_at`) — a different concept from each
/// individual `ItemValuation.data_age_seconds`, which reflects *price*
/// staleness for that one item. Both are real and both matter; neither
/// substitutes for the other.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct InventoryValueSummary {
    pub profile_id: String,
    pub cute_name: Option<String>,
    pub ign: String,
    pub valuations: Vec<valuation::ItemValuation>,
    pub data_age_seconds: i32,
}

// --- ign -> uuid resolution ---------------------------------------------

/// `Ok(None)` means Mojang has no account with this username — a
/// legitimate "no such player" result (typo, never-existed, or a very
/// recently freed name), not a failure. Any other Mojang/transport failure
/// is `Err`, except when a cached mapping exists to fall back on (a
/// transient outage doesn't need to break a lookup that already succeeded
/// once before).
pub async fn resolve_player(db: &Db, ign: &str) -> Result<Option<PlayerRef>, ProfileServiceError> {
    let ign_lower = ign.to_lowercase();
    let now = now_unix();

    let cached = {
        let conn = db.0.lock().map_err(|_| ProfileServiceError::Poisoned)?;
        queries::get_mojang_cache(&conn, &ign_lower)?
    };
    if let Some(row) = &cached {
        if now - row.resolved_at < MOJANG_CACHE_TTL_SECONDS {
            return Ok(Some(PlayerRef {
                uuid: row.uuid.clone(),
                ign: row.ign.clone(),
                data_age_seconds: (now - row.resolved_at).max(0) as i32,
            }));
        }
    }

    match ingest_mojang::resolve(ign).await {
        Ok(resolved) => {
            let conn = db.0.lock().map_err(|_| ProfileServiceError::Poisoned)?;
            queries::upsert_mojang_cache(&conn, &ign_lower, &resolved.uuid, &resolved.ign, now)?;
            Ok(Some(PlayerRef {
                uuid: resolved.uuid,
                ign: resolved.ign,
                data_age_seconds: 0,
            }))
        }
        // Mojang's 404 is a definitive, authoritative "no such account"
        // (confirmed live: reliable, not a flaky signal, unlike a generic
        // transport error) -- by the time we're in this arm `cached` (if
        // any) is already past `MOJANG_CACHE_TTL_SECONDS` (the fresh-cache
        // check above already returned otherwise), so serving it here would
        // mean presenting a mapping Mojang just told us is no longer valid
        // (the exact rename/reassignment risk this cache's TTL exists to
        // bound, per the module doc comment) as if it still were. Report
        // "not found," full stop.
        Err(MojangError::NotFound) => Ok(None),
        Err(e @ MojangError::Http(_)) => match cached {
            Some(row) => {
                tracing::warn!(error = %e, ign, "mojang lookup failed, serving stale cache");
                Ok(Some(PlayerRef {
                    uuid: row.uuid,
                    ign: row.ign,
                    data_age_seconds: (now - row.resolved_at).max(0) as i32,
                }))
            }
            None => Err(ProfileServiceError::Mojang(e)),
        },
    }
}

// --- uuid -> skyblock profiles -------------------------------------------

/// Cache-or-fetch for one player's profiles, mirroring
/// `services::wiki::get_wiki_article`'s shape. Returns the effective
/// `fetched_at` of the rows now in the DB (freshly fetched, or the still-
/// valid/stale-but-served-anyway cached value).
async fn ensure_profiles_cached(db: &Db, player: &PlayerRef) -> Result<i64, ProfileServiceError> {
    let now = now_unix();

    let cached_rows = {
        let conn = db.0.lock().map_err(|_| ProfileServiceError::Poisoned)?;
        queries::get_profiles_for_player(&conn, &player.uuid)?
    };
    let freshest = cached_rows.iter().map(|r| r.fetched_at).max();
    if let Some(fetched_at) = freshest {
        if now - fetched_at < PROFILE_CACHE_TTL_SECONDS {
            return Ok(fetched_at);
        }
    }

    let api_key = settings::get_hypixel_api_key()?.ok_or(ProfileServiceError::NoApiKey)?;

    match ingest_profile::fetch_profiles(&api_key, &player.uuid).await {
        Ok(raw_profiles) => {
            let rows: Vec<queries::ProfileRow> = raw_profiles
                .into_iter()
                .filter_map(|p| {
                    let member = find_member(&p.members, &player.uuid)?;
                    Some(queries::ProfileRow {
                        profile_id: p.profile_id,
                        player_uuid: player.uuid.clone(),
                        ign: player.ign.clone(),
                        cute_name: p.cute_name,
                        game_mode: p.game_mode,
                        selected: p.selected,
                        data_json: serde_json::to_string(member).unwrap_or_default(),
                        fetched_at: now,
                    })
                })
                .collect();
            let mut conn = db.0.lock().map_err(|_| ProfileServiceError::Poisoned)?;
            queries::replace_profiles_for_player(&mut conn, &player.uuid, &rows)?;
            Ok(now)
        }
        Err(e) => match freshest {
            Some(fetched_at) => {
                tracing::warn!(error = %e, uuid = %player.uuid, "profile fetch failed, serving stale cache");
                Ok(fetched_at)
            }
            None => Err(e.into()),
        },
    }
}

/// `Ok(None)`: no such player (see `resolve_player`). `Err`: a real
/// failure, including `NoApiKey` — the frontend should generally avoid
/// calling this without a key (check `SettingsStatus.hypixel_api_key_set`
/// first), but this is the honest result if it does anyway.
pub async fn list_profiles(
    db: &Db,
    ign: &str,
) -> Result<Option<Vec<ProfileRef>>, ProfileServiceError> {
    let Some(player) = resolve_player(db, ign).await? else {
        return Ok(None);
    };
    let fetched_at = ensure_profiles_cached(db, &player).await?;
    let now = now_unix();

    let rows = {
        let conn = db.0.lock().map_err(|_| ProfileServiceError::Poisoned)?;
        queries::get_profiles_for_player(&conn, &player.uuid)?
    };
    Ok(Some(
        rows.into_iter()
            .map(|r| ProfileRef {
                profile_id: r.profile_id,
                cute_name: r.cute_name,
                game_mode: r.game_mode,
                selected: r.selected,
                data_age_seconds: (now - fetched_at).max(0) as i32,
            })
            .collect(),
    ))
}

/// `Ok(None)` covers: no such player, the player has no SkyBlock profiles,
/// or (when `profile_name` is given) no profile with that name. These
/// collapse into one "no data" result rather than distinct variants,
/// matching `get_wiki_article`'s convention — `Err` is reserved for actual
/// failures (including `NoApiKey`).
pub async fn get_profile(
    db: &Db,
    ign: &str,
    profile_name: Option<&str>,
) -> Result<Option<ProfileSummary>, ProfileServiceError> {
    let Some(player) = resolve_player(db, ign).await? else {
        return Ok(None);
    };
    let fetched_at = ensure_profiles_cached(db, &player).await?;

    let rows = {
        let conn = db.0.lock().map_err(|_| ProfileServiceError::Poisoned)?;
        queries::get_profiles_for_player(&conn, &player.uuid)?
    };
    if rows.is_empty() {
        return Ok(None);
    }

    let row = match profile_name {
        Some(name) => rows.iter().find(|r| r.cute_name.as_deref() == Some(name)),
        None => rows.iter().find(|r| r.selected).or_else(|| rows.first()),
    };
    let Some(row) = row else {
        return Ok(None);
    };

    let member: Value = serde_json::from_str(&row.data_json).unwrap_or(Value::Null);
    let now = now_unix();

    Ok(Some(ProfileSummary {
        profile_id: row.profile_id.clone(),
        cute_name: row.cute_name.clone(),
        game_mode: row.game_mode.clone(),
        player_uuid: player.uuid.clone(),
        ign: player.ign.clone(),
        skills: extract_skills(&member),
        slayers: extract_slayers(&member),
        dungeons: extract_dungeons(&member),
        collections: extract_collections(&member),
        hotm: extract_hotm(&member),
        data_age_seconds: (now - fetched_at).max(0) as i32,
    }))
}

/// Same shape as `get_profile` (resolve -> ensure cached -> pick row), a
/// second, independent implementation of that preamble rather than a
/// shared helper — one other caller doesn't earn the abstraction yet
/// (CLAUDE.md: no premature abstraction); revisit if a third caller needs
/// it. `Ok(None)` for the same reasons `get_profile` returns it.
pub async fn get_inventory_value(
    db: &Db,
    ign: &str,
    profile_name: Option<&str>,
) -> Result<Option<InventoryValueSummary>, ProfileServiceError> {
    let Some(player) = resolve_player(db, ign).await? else {
        return Ok(None);
    };
    let fetched_at = ensure_profiles_cached(db, &player).await?;

    let rows = {
        let conn = db.0.lock().map_err(|_| ProfileServiceError::Poisoned)?;
        queries::get_profiles_for_player(&conn, &player.uuid)?
    };
    if rows.is_empty() {
        return Ok(None);
    }

    let row = match profile_name {
        Some(name) => rows.iter().find(|r| r.cute_name.as_deref() == Some(name)),
        None => rows.iter().find(|r| r.selected).or_else(|| rows.first()),
    };
    let Some(row) = row else {
        return Ok(None);
    };

    let member: Value = serde_json::from_str(&row.data_json).unwrap_or(Value::Null);
    let now = now_unix();
    let items = extract_inventory_items(&member);

    let valuations = {
        let conn = db.0.lock().map_err(|_| ProfileServiceError::Poisoned)?;
        valuation::value_inventory(&conn, &items)
    };

    Ok(Some(InventoryValueSummary {
        profile_id: row.profile_id.clone(),
        cute_name: row.cute_name.clone(),
        ign: player.ign.clone(),
        valuations,
        data_age_seconds: (now - fetched_at).max(0) as i32,
    }))
}

// --- tracked players (§8 M4a "save tracked players") --------------------

pub fn list_tracked_players(conn: &Connection) -> Result<Vec<TrackedPlayer>, ProfileServiceError> {
    Ok(queries::list_tracked_players(conn)?
        .into_iter()
        .map(|r| TrackedPlayer {
            uuid: r.uuid,
            ign: r.ign,
            added_at: r.added_at as f64,
        })
        .collect())
}

/// `Ok(None)`: `ign` doesn't resolve to a real Mojang account, so nothing
/// was tracked.
pub async fn track_player(
    db: &Db,
    ign: &str,
) -> Result<Option<TrackedPlayer>, ProfileServiceError> {
    let Some(player) = resolve_player(db, ign).await? else {
        return Ok(None);
    };
    let now = now_unix();
    let conn = db.0.lock().map_err(|_| ProfileServiceError::Poisoned)?;
    queries::add_tracked_player(&conn, &player.uuid, &player.ign, now)?;
    Ok(Some(TrackedPlayer {
        uuid: player.uuid,
        ign: player.ign,
        added_at: now as f64,
    }))
}

pub fn untrack_player(conn: &Connection, uuid: &str) -> Result<(), ProfileServiceError> {
    queries::remove_tracked_player(conn, uuid)?;
    Ok(())
}

// --- member-data extraction (see module doc comment: unverified) --------

/// Looks up a player's own entry in a profile's `members` map. Hypixel is
/// widely documented (across third-party API clients) to key this map by
/// the **undashed** 32-hex UUID, not the dashed form `ingest::mojang`
/// produces everywhere else in this module -- tried first here. The dashed
/// form is tried as a fallback rather than assumed wrong, since this
/// specific convention (like the rest of the member shape) hasn't been
/// confirmed against a live response from this codebase; whichever form
/// actually matches, this function finds it instead of hardcoding one.
fn find_member<'a>(members: &'a HashMap<String, Value>, uuid: &str) -> Option<&'a Value> {
    let undashed: String = uuid.chars().filter(|c| *c != '-').collect();
    members.get(&undashed).or_else(|| members.get(uuid))
}

fn extract_skills(member: &Value) -> Option<SkillsSummary> {
    let pd = member.get("player_data")?.as_object()?;
    let xp = |key: &str| -> f64 { pd.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0) };
    Some(SkillsSummary {
        farming: SkillXp {
            xp: xp("experience_skill_farming"),
        },
        mining: SkillXp {
            xp: xp("experience_skill_mining"),
        },
        combat: SkillXp {
            xp: xp("experience_skill_combat"),
        },
        foraging: SkillXp {
            xp: xp("experience_skill_foraging"),
        },
        fishing: SkillXp {
            xp: xp("experience_skill_fishing"),
        },
        enchanting: SkillXp {
            xp: xp("experience_skill_enchanting"),
        },
        alchemy: SkillXp {
            xp: xp("experience_skill_alchemy"),
        },
        taming: SkillXp {
            xp: xp("experience_skill_taming"),
        },
        carpentry: SkillXp {
            xp: xp("experience_skill_carpentry"),
        },
        runecrafting: SkillXp {
            xp: xp("experience_skill_runecrafting"),
        },
        social: SkillXp {
            xp: xp("experience_skill_social2"),
        },
    })
}

fn extract_slayers(member: &Value) -> Option<SlayersSummary> {
    let bosses = member.get("slayer")?.get("slayer_bosses")?.as_object()?;
    let xp = |name: &str| -> f64 {
        bosses
            .get(name)
            .and_then(|b| b.get("xp"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    };
    Some(SlayersSummary {
        zombie: SlayerXp { xp: xp("zombie") },
        spider: SlayerXp { xp: xp("spider") },
        wolf: SlayerXp { xp: xp("wolf") },
        enderman: SlayerXp { xp: xp("enderman") },
        blaze: SlayerXp { xp: xp("blaze") },
        vampire: SlayerXp { xp: xp("vampire") },
    })
}

fn extract_dungeons(member: &Value) -> Option<DungeonsSummary> {
    let dungeons = member.get("dungeons")?.as_object()?;
    let catacombs_xp = dungeons
        .get("dungeon_types")
        .and_then(|dt| dt.get("catacombs"))
        .and_then(|c| c.get("experience"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let class_xp = |name: &str| -> f64 {
        dungeons
            .get("player_classes")
            .and_then(|pc| pc.get(name))
            .and_then(|c| c.get("experience"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    };
    let selected_class = dungeons
        .get("selected_dungeon_class")
        .and_then(|v| v.as_str())
        .map(String::from);

    Some(DungeonsSummary {
        catacombs_xp,
        classes_xp: DungeonClassesXp {
            healer: class_xp("healer"),
            mage: class_xp("mage"),
            berserk: class_xp("berserk"),
            archer: class_xp("archer"),
            tank: class_xp("tank"),
        },
        selected_class,
    })
}

fn extract_collections(member: &Value) -> Option<CollectionsSummary> {
    let collection = member.get("collection")?.as_object()?;
    let amounts: HashMap<String, f64> = collection
        .iter()
        .filter_map(|(k, v)| v.as_f64().map(|n| (k.clone(), n)))
        .collect();
    let dropped = collection.len() - amounts.len();
    if dropped > 0 {
        // Not a valuation number (CLAUDE.md's "never value an unknown
        // modifier at zero" is about that, not this) -- nothing here feeds a
        // total, and the raw JSON stays in `profiles.data_json` either way.
        // Still worth a trace: a nonzero count here is a signal the guessed
        // `collection` shape doesn't match every entry's real value type.
        tracing::debug!(
            dropped,
            "collection entries with a non-numeric value skipped"
        );
    }
    Some(CollectionsSummary { amounts })
}

fn extract_hotm(member: &Value) -> Option<HotmSummary> {
    let core = member.get("mining_core")?.as_object()?;
    let nodes: HashMap<String, i32> = core
        .get("nodes")
        .and_then(|v| v.as_object())
        .map(|n| {
            let parsed: HashMap<String, i32> = n
                .iter()
                .filter_map(|(k, v)| v.as_i64().map(|lv| (k.clone(), lv as i32)))
                .collect();
            let dropped = n.len() - parsed.len();
            if dropped > 0 {
                // Same reasoning as `extract_collections`'s drop count --
                // not a valuation figure, just a signal the guessed
                // `mining_core.nodes` shape doesn't match every entry.
                tracing::debug!(
                    dropped,
                    "HotM node entries with a non-integer level skipped"
                );
            }
            parsed
        })
        .unwrap_or_default();

    Some(HotmSummary {
        experience: core
            .get("experience")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        tokens_available: core
            .get("tokens_available")
            .and_then(|v| v.as_i64())
            .map(|v| v as i32),
        powder_mithril: core.get("powder_mithril").and_then(|v| v.as_f64()),
        powder_gemstone: core.get("powder_gemstone").and_then(|v| v.as_f64()),
        powder_glacite: core.get("powder_glacite").and_then(|v| v.as_f64()),
        nodes,
    })
}

/// The 6 list-shape inventory containers (docs/SPEC.md §8 M4d — the map-
/// shape ones, `backpack_contents`/`storage`, are an explicitly deferred
/// gap, not attempted here). **Field paths are an unverified guess**, same
/// posture as every other extractor in this module (see the module doc
/// comment): `inv_contents`/`inv_armor`/`ender_chest_contents`/
/// `wardrobe_contents`/`personal_vault_contents` nested under a top-level
/// `inventory` wrapper, but `talisman_bag` under a *separate* `bag_contents`
/// wrapper — both per the modern (post-restructure) Hypixel member schema,
/// not the older flat layout. A missing/wrong-shaped field yields no items
/// for that container rather than failing the whole extraction (CLAUDE.md
/// "Data safety") — cross-check against a real fetch the first time a key
/// is available, per this module's own standing instruction.
fn extract_inventory_items(member: &Value) -> Vec<nbt::ItemStack> {
    fn container_b64<'a>(root: &'a Value, path: &[&str]) -> Option<&'a str> {
        let mut current = root;
        for key in path {
            current = current.get(key)?;
        }
        current.as_str()
    }

    let paths: &[&[&str]] = &[
        &["inventory", "inv_contents", "data"],
        &["inventory", "inv_armor", "data"],
        &["inventory", "ender_chest_contents", "data"],
        &["inventory", "wardrobe_contents", "data"],
        &["inventory", "personal_vault_contents", "data"],
        &["bag_contents", "talisman_bag", "data"],
    ];

    paths
        .iter()
        .filter_map(|path| container_b64(member, path))
        .flat_map(nbt::decode_item_list)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// These are synthetic fixtures matching this module's *best-guess*
    /// schema, not a real payload — see the module doc comment. They prove
    /// the extractors are internally consistent (tolerant of missing keys,
    /// correct when the guessed shape is present) — not that the guess is
    /// right.
    fn sample_member() -> Value {
        serde_json::json!({
            "player_data": {
                "experience_skill_farming": 1000.0,
                "experience_skill_mining": 2000.0
            },
            "slayer": {
                "slayer_bosses": {
                    "zombie": { "xp": 5000.0 },
                    "wolf": { "xp": 100.0 }
                }
            },
            "dungeons": {
                "dungeon_types": { "catacombs": { "experience": 12345.0 } },
                "player_classes": { "mage": { "experience": 999.0 } },
                "selected_dungeon_class": "mage"
            },
            "collection": { "LOG": 500 },
            "mining_core": {
                "experience": 42.0,
                "tokens_available": 3,
                "powder_mithril": 10,
                "nodes": { "mining_speed": 5 }
            }
        })
    }

    #[test]
    fn extract_skills_reads_present_fields_and_defaults_missing_ones() {
        let skills = extract_skills(&sample_member()).unwrap();
        assert_eq!(skills.farming.xp, 1000.0);
        assert_eq!(skills.mining.xp, 2000.0);
        assert_eq!(skills.combat.xp, 0.0);
    }

    #[test]
    fn extract_skills_is_none_when_player_data_absent() {
        assert!(extract_skills(&serde_json::json!({})).is_none());
    }

    #[test]
    fn extract_slayers_reads_present_bosses_and_defaults_missing_ones() {
        let slayers = extract_slayers(&sample_member()).unwrap();
        assert_eq!(slayers.zombie.xp, 5000.0);
        assert_eq!(slayers.wolf.xp, 100.0);
        assert_eq!(slayers.blaze.xp, 0.0);
    }

    #[test]
    fn extract_dungeons_reads_catacombs_and_class_xp() {
        let dungeons = extract_dungeons(&sample_member()).unwrap();
        assert_eq!(dungeons.catacombs_xp, 12345.0);
        assert_eq!(dungeons.classes_xp.mage, 999.0);
        assert_eq!(dungeons.classes_xp.healer, 0.0);
        assert_eq!(dungeons.selected_class.as_deref(), Some("mage"));
    }

    #[test]
    fn extract_collections_reads_raw_amounts() {
        let collections = extract_collections(&sample_member()).unwrap();
        assert_eq!(collections.amounts.get("LOG"), Some(&500.0));
    }

    #[test]
    fn extract_collections_is_none_when_disabled() {
        assert!(extract_collections(&serde_json::json!({})).is_none());
    }

    #[test]
    fn extract_hotm_reads_present_fields() {
        let hotm = extract_hotm(&sample_member()).unwrap();
        assert_eq!(hotm.experience, 42.0);
        assert_eq!(hotm.tokens_available, Some(3));
        assert_eq!(hotm.powder_mithril, Some(10.0));
        assert_eq!(hotm.powder_gemstone, None);
        assert_eq!(hotm.nodes.get("mining_speed"), Some(&5));
    }

    // --- extract_inventory_items (M4d) --------------------------------
    //
    // Real 4b fixtures (themselves transcribed from a real player's real
    // items), placed at the field paths this module's own doc comment
    // flags as an unverified guess at the modern Hypixel schema.

    const ARMOR_BOOTS: &str = include_str!("../../tests/fixtures/armor_boots.b64");
    const WEAPON_FULL_ENCHANTS: &str =
        include_str!("../../tests/fixtures/weapon_full_enchants.b64");

    #[test]
    fn extract_inventory_items_reads_all_six_list_containers_at_the_guessed_paths() {
        let member = serde_json::json!({
            "inventory": {
                "inv_contents": { "data": WEAPON_FULL_ENCHANTS.trim() },
                "inv_armor": { "data": ARMOR_BOOTS.trim() },
                "ender_chest_contents": { "data": ARMOR_BOOTS.trim() },
                "wardrobe_contents": { "data": ARMOR_BOOTS.trim() },
                "personal_vault_contents": { "data": ARMOR_BOOTS.trim() },
            },
            "bag_contents": {
                "talisman_bag": { "data": ARMOR_BOOTS.trim() },
            },
        });

        let items = extract_inventory_items(&member);

        // 1 from inv_contents (weapon) + 5 x 1 from the ARMOR_BOOTS-seeded
        // containers = 6 total, proving every one of the 6 paths was read.
        assert_eq!(items.len(), 6);
        assert_eq!(
            items
                .iter()
                .filter(|i| i.skyblock_id.as_deref() == Some("ASPECT_OF_THE_VOID"))
                .count(),
            1
        );
        assert_eq!(
            items
                .iter()
                .filter(|i| i.skyblock_id.as_deref() == Some("WISE_WITHER_BOOTS"))
                .count(),
            5
        );
    }

    #[test]
    fn extract_inventory_items_tolerates_missing_fields() {
        assert_eq!(extract_inventory_items(&serde_json::json!({})).len(), 0);
        assert_eq!(
            extract_inventory_items(&serde_json::json!({ "inventory": {} })).len(),
            0
        );
        // Wrong-shaped (not a string) `data` -- must not panic.
        assert_eq!(
            extract_inventory_items(&serde_json::json!({
                "inventory": { "inv_contents": { "data": 12345 } }
            }))
            .len(),
            0
        );
    }
}
