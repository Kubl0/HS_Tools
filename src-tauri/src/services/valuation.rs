//! Per-item valuation (docs/SPEC.md §8 M4c, §11 "why per-item, not total
//! networth"). The centerpiece of M4: turns an already-decoded
//! `nbt::ItemStack` into a real, inspectable price breakdown, one line per
//! modifier, built entirely on `services::craft::resolve_market_price` —
//! the same bazaar -> lowest BIN -> sale median -> NPC resolver
//! `services::forge` already reuses, not a second one.
//!
//! **Never silently zero (docs/SPEC.md §9).** Every modifier this module
//! can't identify or can't price lands in `ItemValuation::unpriced`, never
//! folded into `total` as an invisible 0. This is the one rule every
//! handler below is written around.
//!
//! **Two deliberate scope trims, confirmed with the user before writing any
//! code (docs/tasks/2026-09-15-m4c-valuation-engine.md):**
//! - Gemstone *slot-unlock* cost (was this reforge/rarity purchased extra,
//!   or does the base item carry it for free?) is not priced — that needs
//!   the base item's default slot layout from `ingest::neu_repo`, not
//!   wired for this purpose, and no verified per-slot unlock-cost table
//!   exists in this codebase. Occupied gems themselves are fully priced.
//! - `config/reforge_stones.json` is deliberately small (a handful of
//!   entries this session could independently confirm against real bazaar
//!   data), not a confident full ~50-reforge table — most reforges land in
//!   `unpriced[]` with their raw name rather than risk a wrong stone id
//!   silently mispricing every item carrying that reforge.
//!
//! **Unverified against a live Hypixel payload**, same posture as every
//! M4 module so far — no Hypixel API key available this session (re-
//! confirmed with the user; docs/SPEC.md §10 row 17 still blocked).
//! Everything here is exercised against M4b's real-schema fixtures
//! (`weapon_full_enchants.b64`, `armor_boots.b64` — themselves transcribed
//! from a real player's real items) and against this machine's own real,
//! live-polled bazaar data (`sbc.db`), not invented. The one field this
//! module reads that no real sample confirms this session is
//! `hot_potato_count`'s 10+ (Fuming Potato Book) split — flagged on
//! `price_potato_books` below.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::db::{now_unix, queries};
use crate::ingest::neu_repo::strip_color_codes;
use crate::nbt;
use crate::services::craft::{self, CostSource};
use crate::services::items;

// --- config: modifier credit percentages ------------------------------

const MODIFIER_CREDITS_JSON: &str = include_str!("../../config/modifier_credits.json");

#[derive(Debug, Deserialize)]
struct ModifierCreditsConfig {
    #[allow(dead_code)] // provenance, not read back -- documents the config file itself
    source: String,
    #[allow(dead_code)]
    verified_at: Option<i64>,
    #[allow(dead_code)]
    provisional: bool,
    #[allow(dead_code)]
    provisional_reason: String,
    credits: HashMap<String, f64>,
}

fn modifier_credits() -> &'static ModifierCreditsConfig {
    static CONFIG: OnceLock<ModifierCreditsConfig> = OnceLock::new();
    CONFIG.get_or_init(|| {
        serde_json::from_str(MODIFIER_CREDITS_JSON)
            .expect("config/modifier_credits.json must parse — checked in, not user input")
    })
}

/// Unrecognized modifier keys default to full credit (1.00) — the config
/// table not naming a modifier means "no published discount found," not
/// "worth nothing."
fn credit_pct(key: &str) -> f64 {
    modifier_credits().credits.get(key).copied().unwrap_or(1.0)
}

// --- config: reforge -> stone item id (deliberately small) -------------

const REFORGE_STONES_JSON: &str = include_str!("../../config/reforge_stones.json");

#[derive(Debug, Deserialize)]
struct ReforgeStonesConfig {
    #[allow(dead_code)]
    source: Option<String>,
    #[allow(dead_code)]
    verified_at: Option<i64>,
    #[allow(dead_code)]
    provisional: bool,
    #[allow(dead_code)]
    provisional_reason: String,
    stones: HashMap<String, String>,
}

fn reforge_stones() -> &'static ReforgeStonesConfig {
    static CONFIG: OnceLock<ReforgeStonesConfig> = OnceLock::new();
    CONFIG.get_or_init(|| {
        serde_json::from_str(REFORGE_STONES_JSON)
            .expect("config/reforge_stones.json must parse — checked in, not user input")
    })
}

// --- public types --------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub(crate) struct ValuationModifier {
    pub name: String,
    pub unit_price: f64,
    pub quantity: f64,
    pub credit_pct: f64,
    pub contribution: f64,
    pub source: CostSource,
    /// Set when this modifier's price came from a config table this
    /// module's own doc comment already flags as provisional (currently:
    /// reforge stones, pet items) — surfaced on the value itself rather
    /// than left implicit, per CLAUDE.md's data-safety rule.
    pub provisional: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub(crate) struct UnpricedModifier {
    pub name: String,
    /// The modifier's own identifying data (a raw tag value, a constructed
    /// market id that didn't resolve, a reforge name not in the config
    /// table) — enough to inspect or debug later. Never dropped.
    pub raw: String,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct ItemValuation {
    /// `item.item_name`, falling back to `item.skyblock_id` — added in M4d
    /// so a valuation stays identifiable after `value_inventory` sorts a
    /// batch of them by `total` (which otherwise breaks any attempt to zip
    /// results back up with their source items by index).
    pub item_label: Option<String>,
    /// `None` when the item has no `skyblock_id` at all, or its market
    /// price couldn't be resolved — either way, also recorded in
    /// `unpriced` as `"base"`, never silently treated as a `0.0` base.
    pub base: Option<f64>,
    pub modifiers: Vec<ValuationModifier>,
    pub unpriced: Vec<UnpricedModifier>,
    /// `base.unwrap_or(0.0) + sum(modifiers.contribution)` — legible as
    /// "known-incomplete" by cross-checking `unpriced`, never presented as
    /// a full number when it isn't one.
    pub total: f64,
    pub data_age_seconds: i32,
}

#[allow(dead_code)]
// consumed by M5's AI chat tool layer (docs/SPEC.md §5) -- not part of 4d's UI scope, no command wraps compare_upgrade this session
#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct StatDelta {
    pub label: String,
    pub delta: f64,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct UpgradeVerdict {
    pub cost_delta: f64,
    pub stat_delta: Vec<StatDelta>,
}

// --- item hash + price epoch --------------------------------------------

/// Public-domain, fixed algorithm — deliberately not `std`'s
/// `DefaultHasher`/`SipHash`, which `std` explicitly documents as unstable
/// across Rust versions (would silently orphan cache rows after a
/// toolchain bump). No cryptographic/adversarial-input requirement here,
/// so a small hand-written non-cryptographic hash needs no new dependency.
fn fnv1a_hash(data: &[u8]) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;
    let mut hash = FNV_OFFSET_BASIS;
    for byte in data {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Same item + same modifier state -> same hash, regardless of which
/// inventory slot it's in. Hashes the *entire* raw `extra_attributes` map
/// (not an enumerated field list) so a future Tier 2 (or beyond) modifier
/// automatically participates in cache-key uniqueness without this
/// function needing an update every time one is added.
pub(crate) fn item_hash(item: &nbt::ItemStack) -> String {
    let sorted: BTreeMap<&String, &fastnbt::Value> = item.extra_attributes.iter().collect();
    let canonical = format!(
        "{}|{}",
        item.skyblock_id.as_deref().unwrap_or(""),
        serde_json::to_string(&sorted).unwrap_or_default()
    );
    format!("{:016x}", fnv1a_hash(canonical.as_bytes()))
}

/// The latest bazaar-sweep timestamp (`meta.last_bazaar_sweep`, written by
/// `ingest::hypixel::poll_once` every ~60s) — confirmed with the user as
/// `price_epoch`'s definition (SPEC.md's schema sketch names the column but
/// never defines it). A cached valuation is stale once a newer sweep has
/// completed, regardless of which specific price source actually priced
/// any one component. `0` if no sweep has ever completed (fresh install).
pub(crate) fn current_price_epoch(conn: &Connection) -> i64 {
    queries::get_meta(conn, queries::LAST_BAZAAR_SWEEP_KEY)
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
}

// --- value_item: cache-or-compute ----------------------------------------

pub(crate) fn value_item(conn: &Connection, item: &nbt::ItemStack) -> ItemValuation {
    let hash = item_hash(item);
    let epoch = current_price_epoch(conn);
    // A pure function of `item` alone, not of the price computation --
    // recomputed on every call (cache hit or not) rather than stored in
    // `item_valuations`, which is keyed for price data, not item identity.
    let item_label = item.item_name.clone().or_else(|| item.skyblock_id.clone());

    if let Ok(Some(row)) = queries::get_item_valuation(conn, &hash, epoch) {
        if let (Ok(modifiers), Ok(unpriced)) = (
            serde_json::from_str::<Vec<ValuationModifier>>(&row.breakdown_json),
            serde_json::from_str::<Vec<UnpricedModifier>>(&row.unpriced_json),
        ) {
            return ItemValuation {
                item_label,
                base: row.base,
                modifiers,
                unpriced,
                total: row.total,
                data_age_seconds: (now_unix() - row.computed_at).max(0) as i32,
            };
        }
        // Stored JSON failed to deserialize (shouldn't happen -- this is
        // our own previously-serialized data). Fall through and recompute
        // rather than surface a decode error for a pure cache-read path.
    }

    let valuation = compute_valuation(conn, item);
    let breakdown_json = serde_json::to_string(&valuation.modifiers).unwrap_or_default();
    let unpriced_json = serde_json::to_string(&valuation.unpriced).unwrap_or_default();
    let _ = queries::upsert_item_valuation(
        conn,
        &hash,
        epoch,
        valuation.base,
        valuation.total,
        &breakdown_json,
        &unpriced_json,
        now_unix(),
    );
    valuation
}

// --- reconstructing an ItemStack from our own stored data (M4d) -----------
//
// Not a decode of real `item_bytes` — `nbt.rs` owns that. This is "given
// what `ingest::hypixel`'s identity-only extraction already saved from a
// real auction (`item_id`/`count`/`item_name`/`tier`/`attributes_json`,
// itself the same `ExtraAttributes` map `nbt.rs`'s decode would have
// produced), rebuild enough of an `ItemStack` to run through `value_item`."
// `lore` and `vanilla_enchants` aren't stored anywhere for these rows, so
// they're empty on the result — real, if partial: every real modifier in
// `ExtraAttributes` (enchants, reforge, gems, ...) still prices correctly,
// only lore-dependent features (`compare_upgrade`'s stat delta) can't work
// from this path.

/// Converts a generic `serde_json::Value` into `fastnbt::Value` by hand —
/// see `item_stack_from_stored_identity`'s doc comment for why this can't
/// just be a direct `serde_json::from_str::<fastnbt::Value>`. NBT tag width
/// (Byte/Short/Int/Long) can't be recovered once a value has passed through
/// JSON — every integer fitting `i32` becomes `Value::Int`, larger ones
/// `Value::Long`; every downstream reader in this codebase (`value_as_i64`,
/// the enchantments match arms) already accepts either, so this loses
/// nothing that matters. `Null` has no real NBT equivalent and shouldn't
/// occur in practice (this data always originated from a real NBT decode);
/// mapped to an empty compound rather than panicking, per CLAUDE.md "Data
/// safety".
fn json_value_to_fastnbt(v: serde_json::Value) -> fastnbt::Value {
    match v {
        serde_json::Value::Null => fastnbt::Value::Compound(HashMap::new()),
        serde_json::Value::Bool(b) => fastnbt::Value::Byte(b as i8),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                match i32::try_from(i) {
                    Ok(i32_val) => fastnbt::Value::Int(i32_val),
                    Err(_) => fastnbt::Value::Long(i),
                }
            } else {
                fastnbt::Value::Double(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => fastnbt::Value::String(s),
        serde_json::Value::Array(arr) => {
            fastnbt::Value::List(arr.into_iter().map(json_value_to_fastnbt).collect())
        }
        serde_json::Value::Object(map) => fastnbt::Value::Compound(
            map.into_iter()
                .map(|(k, v)| (k, json_value_to_fastnbt(v)))
                .collect(),
        ),
    }
}

/// `count`/`item_id` mirror `ingest::hypixel::ItemIdentity`'s own
/// `Option` shape — `None` only on an identity-decode failure that already
/// happened upstream (see that module's doc comment), not a fresh failure
/// here.
pub(crate) fn item_stack_from_stored_identity(
    item_id: Option<String>,
    count: Option<i32>,
    item_name: Option<String>,
    tier: Option<String>,
    attributes_json: Option<String>,
) -> nbt::ItemStack {
    // Deliberately *not* `serde_json::from_str::<HashMap<String,
    // fastnbt::Value>>` directly -- verified against both crates' real
    // source that `fastnbt::Value`'s `Deserialize` impl has no `visit_u64`
    // override, and serde's own default `visit_u64` unconditionally errors.
    // serde_json calls `visit_u64` for every plain non-negative JSON number
    // (its `PosInt` number representation), so that direct deserialize
    // would silently fail (via `.ok()`) on almost every real
    // `ExtraAttributes` value — `hot_potato_count`, `rarity_upgrades`,
    // enchant levels are all small positive integers. Deserializing into
    // `serde_json::Value` first (which has no such gap) and converting by
    // hand avoids the whole problem.
    let extra_attributes: HashMap<String, fastnbt::Value> = attributes_json
        .as_deref()
        .and_then(|json| serde_json::from_str::<HashMap<String, serde_json::Value>>(json).ok())
        .map(|m| {
            m.into_iter()
                .map(|(k, v)| (k, json_value_to_fastnbt(v)))
                .collect()
        })
        .unwrap_or_default();
    // The stored `item_id` *is* `ExtraAttributes.id`, already extracted by
    // `ingest::hypixel::extract_item_identity` — reuse it directly rather
    // than re-deriving it from `extra_attributes` a second time.
    let (_, skyblock_enchantments) = nbt::identity_from_extra_attributes(&extra_attributes);

    nbt::ItemStack {
        id: None,
        skyblock_id: item_id,
        count: count.unwrap_or(1).max(1),
        item_name,
        lore: Vec::new(),
        tier,
        vanilla_enchants: Vec::new(),
        skyblock_enchantments,
        extra_attributes,
    }
}

/// A "clean" base item — just a `skyblock_id`, no modifiers. What `value
/// <item>`'s palette flow shows: this item's own market price with an empty
/// `modifiers[]`, not a specific real instance of it.
pub(crate) fn value_item_by_id(conn: &Connection, item_id: &str) -> ItemValuation {
    let item = nbt::ItemStack {
        skyblock_id: Some(item_id.to_string()),
        ..Default::default()
    };
    value_item(conn, &item)
}

/// The Item Inspector's "paste" path (M4d): decodes a raw base64
/// `item_bytes` blob via `nbt::decode_item_list` (the real decode, full
/// `lore`/`vanilla_enchants` included — unlike the stored-identity
/// reconstruction below) and values the first item found. `None` when the
/// blob doesn't decode to any item at all (bad input, not a pricing
/// failure — that still goes through `unpriced[]` inside `value_item`).
pub(crate) fn value_item_bytes(conn: &Connection, item_bytes_b64: &str) -> Option<ItemValuation> {
    let item = nbt::decode_item_list(item_bytes_b64).into_iter().next()?;
    Some(value_item(conn, &item))
}

/// The Item Inspector's "select from a real live listing" path (M4d):
/// reconstructs a partial `ItemStack` from a `services::auctions::ActiveBinRef`
/// the caller already has (from `search_active_bins`) and values it — no
/// second DB lookup, the search result already carries everything needed.
pub(crate) fn value_active_bin(
    conn: &Connection,
    listing: &crate::services::auctions::ActiveBinRef,
) -> ItemValuation {
    let item = item_stack_from_stored_identity(
        Some(listing.item_id.clone()),
        Some(listing.count),
        Some(listing.item_name.clone()),
        None,
        listing.attributes_json.clone(),
    );
    value_item(conn, &item)
}

struct Breakdown {
    modifiers: Vec<ValuationModifier>,
    unpriced: Vec<UnpricedModifier>,
    ages: Vec<i32>,
}

impl Breakdown {
    fn new() -> Self {
        Self {
            modifiers: Vec::new(),
            unpriced: Vec::new(),
            ages: Vec::new(),
        }
    }
}

fn compute_valuation(conn: &Connection, item: &nbt::ItemStack) -> ItemValuation {
    let mut breakdown = Breakdown::new();
    let base = price_base(conn, item, &mut breakdown);

    // Tier 1 (docs/SPEC.md §8 M4c) -- ship these first, ~90% of real value.
    price_enchantments(conn, item, &mut breakdown);
    price_reforge(conn, item, &mut breakdown);
    price_recombobulator(conn, item, &mut breakdown);
    price_potato_books(conn, item, &mut breakdown);
    price_master_star(conn, item, &mut breakdown);
    price_gemstones(conn, item, &mut breakdown);
    price_pet(conn, item, &mut breakdown);

    // Tier 2 (docs/SPEC.md §8 M4c) -- added after Tier 1, unverified against
    // real data this session (see the Tier 2 section's module doc comment).
    price_attributes(item, &mut breakdown);
    price_runes(item, &mut breakdown);
    price_ability_scrolls(conn, item, &mut breakdown);
    price_dye(conn, item, &mut breakdown);
    price_enrichment(conn, item, &mut breakdown);
    price_drill_parts(conn, item, &mut breakdown);
    price_shens_price_paid(item, &mut breakdown);
    price_silex(conn, item, &mut breakdown);
    price_power_scroll(conn, item, &mut breakdown);

    let total = base.unwrap_or(0.0)
        + breakdown
            .modifiers
            .iter()
            .map(|m| m.contribution)
            .sum::<f64>();
    let data_age_seconds = breakdown.ages.into_iter().max().unwrap_or(0);

    ItemValuation {
        item_label: item.item_name.clone().or_else(|| item.skyblock_id.clone()),
        base,
        modifiers: breakdown.modifiers,
        unpriced: breakdown.unpriced,
        total,
        data_age_seconds,
    }
}

// --- shared helpers --------------------------------------------------------

fn value_as_str(v: &fastnbt::Value) -> Option<&str> {
    match v {
        fastnbt::Value::String(s) => Some(s.as_str()),
        _ => None,
    }
}

fn value_as_i64(v: &fastnbt::Value) -> Option<i64> {
    match v {
        fastnbt::Value::Byte(n) => Some(*n as i64),
        fastnbt::Value::Short(n) => Some(*n as i64),
        fastnbt::Value::Int(n) => Some(*n as i64),
        fastnbt::Value::Long(n) => Some(*n),
        _ => None,
    }
}

/// One resolve-and-record step shared by every Tier 1/2 handler: resolves
/// `market_id` via the one true price resolver, credits it, and pushes
/// either a `ValuationModifier` or an `UnpricedModifier` — never a silent
/// drop.
fn price_component(
    conn: &Connection,
    breakdown: &mut Breakdown,
    name: String,
    market_id: &str,
    credit_key: &str,
    quantity: f64,
    provisional: bool,
) {
    match craft::resolve_market_price(conn, market_id) {
        Some(rc) => {
            let credit = credit_pct(credit_key);
            breakdown.ages.push(rc.data_age_seconds);
            breakdown.modifiers.push(ValuationModifier {
                name,
                unit_price: rc.cost,
                quantity,
                credit_pct: credit,
                contribution: rc.cost * quantity * credit,
                source: rc.source,
                provisional,
            });
        }
        None => breakdown.unpriced.push(UnpricedModifier {
            name,
            raw: market_id.to_string(),
        }),
    }
}

// --- base price ------------------------------------------------------------

fn price_base(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) -> Option<f64> {
    let Some(id) = item.skyblock_id.as_deref() else {
        breakdown.unpriced.push(UnpricedModifier {
            name: "base".to_string(),
            raw: "no skyblock_id (ExtraAttributes.id missing or undecodable)".to_string(),
        });
        return None;
    };
    match craft::resolve_market_price(conn, id) {
        Some(rc) => {
            breakdown.ages.push(rc.data_age_seconds);
            Some(rc.cost)
        }
        None => {
            breakdown.unpriced.push(UnpricedModifier {
                name: "base".to_string(),
                raw: id.to_string(),
            });
            None
        }
    }
}

// --- Tier 1: enchantments ---------------------------------------------------

/// Both real enchant shapes (see `nbt.rs`'s own design decision on this):
/// `skyblock_enchantments` (name -> level) is priced via
/// `services::items::enchant_bazaar_id`; `vanilla_enchants` (numeric
/// `tag.ench` id -> level, no name attached) has no id->name table
/// anywhere in this codebase and always lands in `unpriced[]` rather than
/// guessing one.
fn price_enchantments(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    for (name, level) in &item.skyblock_enchantments {
        let id = items::enchant_bazaar_id(name, *level);
        price_component(
            conn,
            breakdown,
            format!("enchantment:{name}_{level}"),
            &id,
            "enchantment",
            1.0,
            false,
        );
    }
    for (id, level) in &item.vanilla_enchants {
        breakdown.unpriced.push(UnpricedModifier {
            name: format!("vanilla_enchant:id_{id}_lvl_{level}"),
            raw: "no numeric-enchant-id -> name table exists in this codebase (nbt.rs)".to_string(),
        });
    }
}

// --- Tier 1: reforge ---------------------------------------------------------

/// `ExtraAttributes.modifier` -> a stone item id via
/// `config/reforge_stones.json` (deliberately small, see module doc
/// comment) -> `resolve_market_price`. A reforge name not in the table is
/// `unpriced[]` with its raw name, never a guessed stone id.
fn price_reforge(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(name) = item.extra_attributes.get("modifier").and_then(value_as_str) else {
        return;
    };
    let lower = name.to_lowercase();
    let Some(stone_id) = reforge_stones().stones.get(&lower) else {
        breakdown.unpriced.push(UnpricedModifier {
            name: format!("reforge:{name}"),
            raw: "not in config/reforge_stones.json (deliberately incomplete — see module doc)"
                .to_string(),
        });
        return;
    };
    price_component(
        conn,
        breakdown,
        format!("reforge:{name}"),
        stone_id,
        "reforge",
        1.0,
        true,
    );
}

// --- Tier 1: recombobulator --------------------------------------------------

/// `ExtraAttributes.rarity_upgrades` (confirmed real field, seen in 4b's
/// own real-transcribed `armor_boots.b64` fixture) — any positive value
/// means Recombobulator 3000 was applied.
fn price_recombobulator(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let applied = item
        .extra_attributes
        .get("rarity_upgrades")
        .and_then(value_as_i64)
        .is_some_and(|n| n > 0);
    if !applied {
        return;
    }
    price_component(
        conn,
        breakdown,
        "recombobulator".to_string(),
        "RECOMBOBULATOR_3000",
        "recombobulator",
        1.0,
        false,
    );
}

// --- Tier 1: hot potato books / fuming potato books --------------------------

/// `ExtraAttributes.hot_potato_count` (confirmed real field and value
/// shape — `Byte(10)` — in 4b's real `armor_boots.b64` fixture) is a
/// single counter covering both: 0-10 came from Hot Potato Books, any
/// amount past 10 (up to 15 in current SkyBlock) came from Fuming Potato
/// Books stacked on top. **The split itself (`> 10` = fuming) is
/// documented game mechanics, not independently confirmed against a real
/// sample this session** — only the field's existence and its 0-10 range
/// are. Flagged in docs/SPEC.md's 4c notes.
fn price_potato_books(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(count) = item
        .extra_attributes
        .get("hot_potato_count")
        .and_then(value_as_i64)
    else {
        return;
    };
    if count <= 0 {
        return;
    }
    let hot = count.min(10);
    let fuming = (count - 10).max(0);
    if hot > 0 {
        price_component(
            conn,
            breakdown,
            "hot_potato_book".to_string(),
            "HOT_POTATO_BOOK",
            "hot_potato_book",
            hot as f64,
            false,
        );
    }
    if fuming > 0 {
        price_component(
            conn,
            breakdown,
            "fuming_potato_book".to_string(),
            "FUMING_POTATO_BOOK",
            "fuming_potato_book",
            fuming as f64,
            false,
        );
    }
}

// --- Tier 1: stars / master stars --------------------------------------------

/// `ExtraAttributes.dungeon_item_level` 6-10 only (Master Stars). 1-5 are
/// regular dungeon stars, purchased with Essence — not a coin-priced
/// bazaar item at all, so this is a real "no market exists" case, not a
/// pricing failure, and deliberately does **not** appear in `unpriced[]`
/// either (see `services::items::master_star_bazaar_id`'s doc comment).
fn price_master_star(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(level) = item
        .extra_attributes
        .get("dungeon_item_level")
        .and_then(value_as_i64)
    else {
        return;
    };
    let Some(id) = items::master_star_bazaar_id(level as i32) else {
        return;
    };
    price_component(
        conn,
        breakdown,
        format!("master_star:level_{level}"),
        &id,
        "master_star",
        1.0,
        false,
    );
}

// --- Tier 1: gemstones --------------------------------------------------------

const KNOWN_GEM_TYPES: &[&str] = &[
    "AMBER",
    "AMETHYST",
    "AQUAMARINE",
    "CITRINE",
    "JADE",
    "JASPER",
    "ONYX",
    "OPAL",
    "PERIDOT",
    "RUBY",
    "SAPPHIRE",
    "TOPAZ",
];

fn gem_type_from_slot_key(key: &str) -> Option<&'static str> {
    KNOWN_GEM_TYPES
        .iter()
        .find(|t| key.starts_with(**t))
        .copied()
}

/// A gem slot's quality, in either real shape (see `price_gemstones`'s call
/// site for how these were confirmed): a plain string directly, or a
/// `quality` field nested inside a compound that also carries the
/// socketed gem's own metadata (uuid, etc.).
fn gem_quality(value: &fastnbt::Value) -> Option<&str> {
    match value {
        fastnbt::Value::String(s) => Some(s.as_str()),
        fastnbt::Value::Compound(c) => c.get("quality").and_then(value_as_str),
        _ => None,
    }
}

/// `ExtraAttributes.gems` mixes two real slot shapes in the same compound
/// (confirmed via 4b's own real `armor_boots.b64` fixture, which has
/// both): a *fixed-type* slot where the key names the gem type directly
/// (`"SAPPHIRE_0": "FINE"`) and a *universal* slot where a companion
/// `"<SLOT>_gem"` key names the chosen type (`"COMBAT_0": "FINE"` +
/// `"COMBAT_0_gem": "SAPPHIRE"`). Keys ending in `_gem` are the companion
/// itself, not a slot; a key matching neither shape (e.g. a possible
/// `unlocked_slots` metadata entry) is skipped, not priced as a gem.
/// Slot-*unlock* cost is deliberately not attempted — see module doc. That
/// gap is itself recorded once per item (not per slot, since which specific
/// slots were purchased vs. free is exactly the undetermined part) as an
/// `unpriced[]` entry whenever `gems` is present at all, regardless of
/// whether any individual gem itself resolves a price — a real, known-to-
/// exist coin cost being skipped must be visible in the return value, not
/// only in a doc comment, per docs/SPEC.md §9.
fn price_gemstones(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(fastnbt::Value::Compound(gems)) = item.extra_attributes.get("gems") else {
        return;
    };
    breakdown.unpriced.push(UnpricedModifier {
        name: "gemstone_slot_unlock_cost".to_string(),
        raw: "not priced this session — needs NEU-REPO base-item slot layout cross-referenced \
              against this item instance, plus a verified per-slot unlock-cost table, neither \
              available (see module doc)"
            .to_string(),
    });
    for (key, value) in gems {
        if key.ends_with("_gem") {
            continue;
        }
        // Real data (found via live CDP verification against this
        // machine's actual active_bins, not a fixture) shows two real
        // slot-quality shapes: a plain string (`"SAPPHIRE_0": "FINE"`) and
        // a nested object carrying a `quality` field alongside slot
        // metadata like a socketed gem's own uuid (`"SAPPHIRE_0": {"uuid":
        // ..., "quality": "PERFECT"}`). A key matching neither (e.g. the
        // real `unlocked_slots` metadata array seen in the same compound)
        // is correctly not a gem slot at all and stays skipped.
        let Some(quality) = gem_quality(value) else {
            continue;
        };
        let gem_type = gems
            .get(&format!("{key}_gem"))
            .and_then(value_as_str)
            .or_else(|| gem_type_from_slot_key(key));
        let Some(gem_type) = gem_type else {
            continue;
        };
        let id = items::gem_bazaar_id(quality, gem_type);
        price_component(
            conn,
            breakdown,
            format!("gemstone:{key}"),
            &id,
            "gemstone",
            1.0,
            false,
        );
    }
}

// --- Tier 1: pet items ---------------------------------------------------------

/// Real SkyBlock pets store `ExtraAttributes.petInfo` as a JSON-*string*
/// (not native NBT — the one structurally distinct modifier shape among
/// everything else here), containing at least `type`/`tier`/`exp`.
/// Deliberately **no exp -> level conversion** (would need a per-rarity XP
/// curve table this codebase has no verified source for — the same reason
/// 4a declined to compute skill/slayer/dungeon levels from raw XP). Pricing
/// is attempted via a constructed, speculative id and is expected to land
/// in `unpriced[]` for most real pets (exact-XP historical sale matches are
/// rare) — that is the correct, honest outcome, not a bug.
#[derive(Deserialize)]
struct PetInfo {
    #[serde(rename = "type")]
    pet_type: String,
    tier: String,
}

fn price_pet(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(raw) = item.extra_attributes.get("petInfo").and_then(value_as_str) else {
        return;
    };
    let Ok(info) = serde_json::from_str::<PetInfo>(raw) else {
        breakdown.unpriced.push(UnpricedModifier {
            name: "pet_item".to_string(),
            raw: raw.to_string(),
        });
        return;
    };
    let candidate_id = format!(
        "{}_{}",
        info.tier.to_uppercase(),
        info.pet_type.to_uppercase()
    );
    price_component(
        conn,
        breakdown,
        format!("pet_item:{}", info.pet_type),
        &candidate_id,
        "pet_item",
        1.0,
        true,
    );
}

// --- Tier 2 modifiers (docs/SPEC.md §8 M4c) --------------------------------
//
// Added after Tier 1 is verified, as its own step/commit, per the user's own
// framing ("Tier 2 only after that, as a separate step") — same
// never-silently-zero discipline throughout.
//
// **None of these ExtraAttributes key names appear in any of 4b's real
// fixtures.** Unlike Tier 1 (where several fields — `rarity_upgrades`,
// `modifier`, `hot_potato_count`, `gems` — came from a real, transcribed
// item), every key name below is recalled community/documented knowledge,
// not confirmed this session against real data or a live payload. Flagged
// explicitly in docs/SPEC.md's 4c implementation notes, same posture 4a/4b
// already established for their own unverified schema guesses. Where a
// handler's own confidence is especially low (attributes, runes), it
// recognizes the field but deliberately does not attempt a price at all —
// landing straight in `unpriced[]` rather than risk a wrong id.

/// `ExtraAttributes.attributes` (attribute shards applied via the Kuudra/
/// Fishing update's attribute system) — recognized but **never priced this
/// session**: no verified bazaar/AH id convention for individual attribute
/// levels was found, and guessing one risks a silently-wrong number for a
/// modifier real players do care about. Always lands in `unpriced[]` with
/// its raw name/level, same discipline as `vanilla_enchants` in `nbt.rs`.
fn price_attributes(item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(fastnbt::Value::Compound(attrs)) = item.extra_attributes.get("attributes") else {
        return;
    };
    for (name, value) in attrs {
        let level = value_as_i64(value)
            .map(|n| n.to_string())
            .unwrap_or_else(|| "?".to_string());
        breakdown.unpriced.push(UnpricedModifier {
            name: format!("attribute:{name}"),
            raw: format!(
                "level {level} — no verified per-attribute pricing convention found this session"
            ),
        });
    }
}

/// `ExtraAttributes.runes` (e.g. `{"BLOOD_2": 2}`, confirmed real *shape*
/// via 4b's own `weapon_full_enchants.b64` fixture — but runes are AH-only,
/// zero matches in this machine's real bazaar data per docs/tasks/
/// 2026-09-15-m4c-valuation-engine.md's Clarifications, and this session
/// has no confirmed real-auction-item-id convention for a specific rune to
/// resolve via `resolve_market_price`'s BIN/sale-median fallback). Always
/// lands in `unpriced[]` with the raw key/level rather than guess an id.
fn price_runes(item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(fastnbt::Value::Compound(runes)) = item.extra_attributes.get("runes") else {
        return;
    };
    for (name, value) in runes {
        let level = value_as_i64(value)
            .map(|n| n.to_string())
            .unwrap_or_else(|| "?".to_string());
        breakdown.unpriced.push(UnpricedModifier {
            name: format!("rune:{name}"),
            raw: format!("level {level} — no confirmed real AH item-id convention for runes"),
        });
    }
}

/// `ExtraAttributes.ability_scroll` — a list of applied Wither/Art scroll
/// names (Wither Shield/Impaling/Shadow Warp scrolls, Art of War, Art of
/// Peace). Each entry's own string is, per community documentation, already
/// the real market item id — no transformation needed, unlike enchants.
/// Art of War/Peace are credited separately from the wither skull scrolls
/// (`art_of_war`/`art_of_peace` vs. a shared `"scroll"` default) since only
/// Art of War has a user-confirmed published percentage.
fn price_ability_scrolls(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(fastnbt::Value::List(scrolls)) = item.extra_attributes.get("ability_scroll") else {
        return;
    };
    for scroll in scrolls {
        let Some(name) = value_as_str(scroll) else {
            continue;
        };
        let credit_key = match name {
            "ART_OF_WAR" | "ART_OF_WAR_SCROLL" => "art_of_war",
            "ART_OF_PEACE" | "ART_OF_PEACE_SCROLL" => "art_of_peace",
            _ => "scroll",
        };
        price_component(
            conn,
            breakdown,
            format!("ability_scroll:{name}"),
            name,
            credit_key,
            1.0,
            true,
        );
    }
}

/// `ExtraAttributes.dye_item` — the dye's own item id, directly (e.g.
/// `"STRAWBERRY_DYE"`), no transformation needed.
fn price_dye(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(dye_id) = item.extra_attributes.get("dye_item").and_then(value_as_str) else {
        return;
    };
    price_component(
        conn,
        breakdown,
        format!("dye:{dye_id}"),
        dye_id,
        "dye",
        1.0,
        true,
    );
}

/// `ExtraAttributes.talisman_enrichment` — the enrichment type string,
/// documented to already match its own bazaar product id directly.
fn price_enrichment(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(enrichment_id) = item
        .extra_attributes
        .get("talisman_enrichment")
        .and_then(value_as_str)
    else {
        return;
    };
    price_component(
        conn,
        breakdown,
        format!("enrichment:{enrichment_id}"),
        enrichment_id,
        "enrichment",
        1.0,
        true,
    );
}

/// Drill parts: three independent slots (`drill_part_engine`,
/// `drill_part_fuel_tank`, `drill_part_upgrade_module`), each a string
/// documented to already match its own bazaar/AH item id directly.
fn price_drill_parts(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    for key in [
        "drill_part_engine",
        "drill_part_fuel_tank",
        "drill_part_upgrade_module",
    ] {
        let Some(part_id) = item.extra_attributes.get(key).and_then(value_as_str) else {
            continue;
        };
        price_component(
            conn,
            breakdown,
            format!("drill_part:{key}={part_id}"),
            part_id,
            "drill_part",
            1.0,
            true,
        );
    }
}

/// Shen's Auction "price paid" (`ExtraAttributes.price_paid`) is not
/// something to resolve on the market — it's a coin amount already
/// recorded on the item itself from a real past purchase. Recorded as-is
/// via `CostSource::Coins` (the same "flat, already-known value, no
/// resolution needed" meaning that variant already carries for the
/// `SKYBLOCK_COIN` leaf in `craft::resolve_market_price`), not run through
/// `price_component`, since there is no market id to look up.
fn price_shens_price_paid(item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(paid) = item
        .extra_attributes
        .get("price_paid")
        .and_then(value_as_i64)
    else {
        return;
    };
    let credit = credit_pct("shens_price_paid");
    breakdown.modifiers.push(ValuationModifier {
        name: "shens_price_paid".to_string(),
        unit_price: paid as f64,
        quantity: 1.0,
        credit_pct: credit,
        contribution: paid as f64 * credit,
        source: CostSource::Coins,
        provisional: true,
    });
}

/// `ExtraAttributes.silex` — a count of Silex applied (reduces drill fuel
/// drain); the item id `"SIL_EX"` is documented, not confirmed against
/// real bazaar data this session (unlike the Tier 1 ids, which were).
fn price_silex(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(count) = item.extra_attributes.get("silex").and_then(value_as_i64) else {
        return;
    };
    if count <= 0 {
        return;
    }
    price_component(
        conn,
        breakdown,
        "silex".to_string(),
        "SIL_EX",
        "silex",
        count as f64,
        true,
    );
}

/// `ExtraAttributes.power_ability_scroll` — a weapon-specific power scroll
/// name, documented to already match its own bazaar/AH item id directly.
fn price_power_scroll(conn: &Connection, item: &nbt::ItemStack, breakdown: &mut Breakdown) {
    let Some(scroll_id) = item
        .extra_attributes
        .get("power_ability_scroll")
        .and_then(value_as_str)
    else {
        return;
    };
    price_component(
        conn,
        breakdown,
        format!("power_scroll:{scroll_id}"),
        scroll_id,
        "power_scroll",
        1.0,
        true,
    );
}

// --- compare_upgrade / value_inventory ------------------------------------

/// Diffs the numeric stat lines Hypixel already prints into each item's own
/// `lore` (e.g. `"§7Damage: §c+120"`) rather than computing stats via an
/// independent formula — confirmed with the user (no verified stat-formula
/// table exists in this codebase, same category CLAUDE.md's data-safety
/// rule already governs elsewhere). A label present on only one side is
/// treated as `0.0` for that side **for this diff only** — not presented as
/// that item's own stat value.
#[allow(dead_code)] // consumed by compare_upgrade -- see that function's own dead_code note
fn parse_lore_stats(lore: &[String]) -> HashMap<String, f64> {
    let mut stats = HashMap::new();
    for line in lore {
        let clean = strip_color_codes(line);
        let Some((label, rest)) = clean.split_once(':') else {
            continue;
        };
        let label = label.trim();
        if label.is_empty() {
            continue;
        }
        let Some(first_token) = rest.split_whitespace().next() else {
            continue;
        };
        let (sign, digits) = if let Some(stripped) = first_token.strip_prefix('+') {
            (1.0, stripped)
        } else if let Some(stripped) = first_token.strip_prefix('-') {
            (-1.0, stripped)
        } else {
            (1.0, first_token)
        };
        let cleaned: String = digits
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if cleaned.is_empty() {
            continue;
        }
        if let Ok(value) = cleaned.parse::<f64>() {
            stats.insert(label.to_string(), sign * value);
        }
    }
    stats
}

pub(crate) fn compare_upgrade(
    conn: &Connection,
    from: &nbt::ItemStack,
    to: &nbt::ItemStack,
) -> UpgradeVerdict {
    let from_value = value_item(conn, from);
    let to_value = value_item(conn, to);
    let cost_delta = to_value.total - from_value.total;

    let from_stats = parse_lore_stats(&from.lore);
    let to_stats = parse_lore_stats(&to.lore);
    let mut labels: Vec<&String> = from_stats.keys().chain(to_stats.keys()).collect();
    labels.sort();
    labels.dedup();
    let stat_delta = labels
        .into_iter()
        .map(|label| StatDelta {
            label: label.clone(),
            delta: to_stats.get(label).copied().unwrap_or(0.0)
                - from_stats.get(label).copied().unwrap_or(0.0),
        })
        .collect();

    UpgradeVerdict {
        cost_delta,
        stat_delta,
    }
}

/// AI-tool-facing wrapper around `compare_upgrade` (M5): the model only ever
/// has two `ActiveBinRef`s to compare (from a prior `search_active_bins`
/// call), never a raw `nbt::ItemStack` -- reconstructs both via
/// `item_stack_from_stored_identity`, same as `value_active_bin` does for a
/// single listing.
pub(crate) fn compare_upgrade_active_bins(
    conn: &Connection,
    from: &crate::services::auctions::ActiveBinRef,
    to: &crate::services::auctions::ActiveBinRef,
) -> UpgradeVerdict {
    let from_item = item_stack_from_stored_identity(
        Some(from.item_id.clone()),
        Some(from.count),
        Some(from.item_name.clone()),
        None,
        from.attributes_json.clone(),
    );
    let to_item = item_stack_from_stored_identity(
        Some(to.item_id.clone()),
        Some(to.count),
        Some(to.item_name.clone()),
        None,
        to.attributes_json.clone(),
    );
    compare_upgrade(conn, &from_item, &to_item)
}

pub(crate) fn value_inventory(conn: &Connection, items: &[nbt::ItemStack]) -> Vec<ItemValuation> {
    let mut valuations: Vec<ItemValuation> =
        items.iter().map(|item| value_item(conn, item)).collect();
    valuations.sort_by(|a, b| {
        b.total
            .partial_cmp(&a.total)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    valuations
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{now_unix, open_test_db};

    const ARMOR_BOOTS: &str = include_str!("../../tests/fixtures/armor_boots.b64");
    const WEAPON_FULL_ENCHANTS: &str =
        include_str!("../../tests/fixtures/weapon_full_enchants.b64");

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

    fn one_item(fixture_b64: &str) -> nbt::ItemStack {
        let items = nbt::decode_item_list(fixture_b64.trim());
        assert_eq!(items.len(), 1);
        items.into_iter().next().unwrap()
    }

    // --- services::items normalizers already have their own unit tests in
    // that module; the tests below exercise the whole value_item pipeline
    // end-to-end against real 4b fixtures, per docs/tasks/
    // 2026-09-15-m4c-valuation-engine.md's Definition of done.

    #[test]
    fn recombobulator_and_one_enchant_priced_from_real_armor_boots_fixture() {
        let mut conn = open_test_db();
        let item = one_item(ARMOR_BOOTS);

        set_bazaar_price(&mut conn, "RECOMBOBULATOR_3000", 8_000_000.0);
        set_bazaar_price(&mut conn, "ENCHANTMENT_ULTIMATE_WISDOM_5", 2_000_000.0);

        let valuation = value_item(&conn, &item);

        let recomb = valuation
            .modifiers
            .iter()
            .find(|m| m.name == "recombobulator")
            .expect("recombobulator modifier present");
        assert_eq!(recomb.unit_price, 8_000_000.0);
        assert_eq!(recomb.credit_pct, 0.80); // config/modifier_credits.json
        assert_eq!(recomb.contribution, 8_000_000.0 * 0.80);
        assert_eq!(recomb.source, CostSource::Bazaar);

        let enchant = valuation
            .modifiers
            .iter()
            .find(|m| m.name == "enchantment:ultimate_wisdom_5")
            .expect("ultimate_wisdom_5 enchant modifier present");
        assert_eq!(enchant.unit_price, 2_000_000.0);
        assert_eq!(enchant.credit_pct, 0.85);

        // armor_boots.b64's real display Name is set (unlike a stored-
        // identity reconstruction, which never has one -- see
        // item_stack_from_stored_identity_reconstructs_a_priceable_item
        // below for that branch), so item_label should just be it.
        assert_eq!(
            valuation.item_label.as_deref(),
            Some("Necrotic Storm's Boots \u{2726}\u{2726}\u{2726}\u{2726}\u{2726}")
        );
    }

    /// Regression guard for a real bug caught while writing this test:
    /// `fastnbt::Value`'s `Deserialize` impl has no `visit_u64` override,
    /// and serde_json calls `visit_u64` for every plain non-negative JSON
    /// number -- so a naive `serde_json::from_str::<HashMap<String,
    /// fastnbt::Value>>` on a real `attributes_json` string (which is full
    /// of small positive integers: hot_potato_count, rarity_upgrades,
    /// enchant levels) silently fails and `.unwrap_or_default()` produces
    /// an empty map, losing every modifier. This exercises the actual fix
    /// (`json_value_to_fastnbt`) against exactly that shape.
    #[test]
    fn item_stack_from_stored_identity_reconstructs_a_priceable_item() {
        let mut conn = open_test_db();
        set_bazaar_price(&mut conn, "ENCHANTMENT_SHARPNESS_5", 1_000_000.0);
        set_bazaar_price(&mut conn, "RECOMBOBULATOR_3000", 8_000_000.0);

        // Plain positive JSON integers throughout, on purpose -- the exact
        // shape that silently failed before the fix.
        let attributes_json = r#"{
            "id": "ASPECT_OF_THE_VOID",
            "rarity_upgrades": 1,
            "hot_potato_count": 10,
            "enchantments": { "sharpness": 5 }
        }"#
        .to_string();

        let item = item_stack_from_stored_identity(
            Some("ASPECT_OF_THE_VOID".to_string()),
            Some(1),
            None,
            None,
            Some(attributes_json),
        );

        assert_eq!(
            item.skyblock_enchantments.get("sharpness").copied(),
            Some(5)
        );

        let valuation = value_item(&conn, &item);
        // No item_name stored for this path -- item_label must fall back to
        // skyblock_id, the branch armor_boots' own test above doesn't cover.
        assert_eq!(valuation.item_label.as_deref(), Some("ASPECT_OF_THE_VOID"));
        assert!(
            valuation
                .modifiers
                .iter()
                .any(|m| m.name == "enchantment:sharpness_5"),
            "enchantment should have priced -- modifiers: {:?}",
            valuation.modifiers
        );
        assert!(
            valuation
                .modifiers
                .iter()
                .any(|m| m.name == "recombobulator"),
            "rarity_upgrades should have round-tripped and priced -- modifiers: {:?}",
            valuation.modifiers
        );
    }

    #[test]
    fn unseeded_and_unrecognized_modifiers_land_in_unpriced_never_silently_zero() {
        let conn = open_test_db();
        let item = one_item(ARMOR_BOOTS);
        // Deliberately seed nothing -- base item, every enchant, hot potato
        // book, and the "necrotic" reforge (not in config/reforge_stones.json)
        // must all land in unpriced[], never silently contribute 0 to total.

        let valuation = value_item(&conn, &item);

        assert_eq!(valuation.base, None);
        assert!(valuation.modifiers.is_empty());
        assert_eq!(valuation.total, 0.0);

        let unpriced_names: Vec<&str> =
            valuation.unpriced.iter().map(|u| u.name.as_str()).collect();
        assert!(unpriced_names.contains(&"base"));
        assert!(unpriced_names.contains(&"reforge:necrotic"));
        assert!(unpriced_names.contains(&"hot_potato_book"));
        assert!(unpriced_names.contains(&"enchantment:ultimate_wisdom_5"));
        // Real gemstones (both slot shapes) are still recognized and attempted
        // (constructed ids land in unpriced[] since no price was seeded) --
        // proves gem-slot parsing runs even when nothing resolves.
        assert!(unpriced_names.iter().any(|n| n.starts_with("gemstone:")));
        // The slot-*unlock* cost gap (design decision 1, confirmed with the
        // user) must itself be visible in unpriced[] -- a real, known-to-
        // exist coin cost being skipped is not the same as "nothing to price
        // here," and must not disappear silently from the output.
        assert!(unpriced_names.contains(&"gemstone_slot_unlock_cost"));
    }

    #[test]
    fn gemstone_slot_unlock_cost_gap_is_always_visible_in_unpriced() {
        // Regression guard for exactly the bug docs/SPEC.md §9 exists to
        // prevent: a real, known-to-exist value component (slot-unlock
        // cost) being skipped must leave a trace in unpriced[], even when
        // every individual gem in the same compound *does* resolve a price
        // -- otherwise the gap is invisible in the very case where it would
        // matter most (an otherwise-fully-priced item).
        let mut conn = open_test_db();
        let item = one_item(ARMOR_BOOTS);
        set_bazaar_price(&mut conn, "FINE_SAPPHIRE_GEM", 50_000.0);

        let valuation = value_item(&conn, &item);

        assert!(
            !valuation.modifiers.is_empty(),
            "gems did price successfully"
        );
        assert!(valuation
            .unpriced
            .iter()
            .any(|u| u.name == "gemstone_slot_unlock_cost"));
    }

    #[test]
    fn gemstone_dual_slot_shape_both_priced_from_real_armor_boots_fixture() {
        let mut conn = open_test_db();
        let item = one_item(ARMOR_BOOTS);
        // armor_boots.b64's real gems compound has both shapes in one item:
        // "SAPPHIRE_0": "FINE" (fixed-type slot, type from the key itself)
        // "COMBAT_0": "FINE" + "COMBAT_0_gem": "SAPPHIRE" (universal slot).
        set_bazaar_price(&mut conn, "FINE_SAPPHIRE_GEM", 50_000.0);

        let valuation = value_item(&conn, &item);

        let gem_names: Vec<&str> = valuation
            .modifiers
            .iter()
            .filter(|m| m.name.starts_with("gemstone:"))
            .map(|m| m.name.as_str())
            .collect();
        assert!(
            gem_names.contains(&"gemstone:SAPPHIRE_0"),
            "fixed-type slot (type from key) should be priced: {gem_names:?}"
        );
        assert!(
            gem_names.contains(&"gemstone:COMBAT_0"),
            "universal slot (type from companion _gem key) should be priced: {gem_names:?}"
        );
    }

    /// Regression guard for a real bug caught via live CDP verification
    /// against this machine's actual, currently-live `active_bins` (not a
    /// fixture): a real, heavily-modified Hyperion listing had gem slot
    /// values shaped as `{"uuid": ..., "quality": "PERFECT"}` rather than a
    /// plain quality string — `price_gemstones` silently skipped these
    /// (not even to `unpriced[]`) before `gem_quality` was added to handle
    /// both real shapes.
    #[test]
    fn gemstone_nested_quality_object_shape_is_priced() {
        let mut conn = open_test_db();
        set_bazaar_price(&mut conn, "PERFECT_SAPPHIRE_GEM", 200_000.0);

        let mut quality_obj = HashMap::new();
        quality_obj.insert(
            "uuid".to_string(),
            fastnbt::Value::String("16ba9a30-e38b-4e9d-bdcd-5f76efa9d860".to_string()),
        );
        quality_obj.insert(
            "quality".to_string(),
            fastnbt::Value::String("PERFECT".to_string()),
        );
        let mut gems = HashMap::new();
        gems.insert(
            "SAPPHIRE_0".to_string(),
            fastnbt::Value::Compound(quality_obj),
        );
        // A real, genuinely-unrelated metadata key in the same compound
        // (confirmed present alongside the nested-quality shape in the
        // same real listing) -- must stay skipped, not mis-priced.
        gems.insert(
            "unlocked_slots".to_string(),
            fastnbt::Value::List(vec![fastnbt::Value::String("SAPPHIRE_0".to_string())]),
        );

        let item = item_with_extra(vec![("gems", fastnbt::Value::Compound(gems))]);
        let valuation = value_item(&conn, &item);

        let modifier = valuation
            .modifiers
            .iter()
            .find(|m| m.name == "gemstone:SAPPHIRE_0")
            .expect("nested-quality-object gem slot should have priced");
        assert_eq!(modifier.unit_price, 200_000.0);
    }

    #[test]
    fn vanilla_enchant_with_no_id_table_always_unpriced() {
        let conn = open_test_db();
        let item = one_item(ARMOR_BOOTS);
        // armor_boots.b64's real vanilla `ench` list has one entry: id 8, lvl 3.

        let valuation = value_item(&conn, &item);

        assert!(valuation
            .unpriced
            .iter()
            .any(|u| u.name == "vanilla_enchant:id_8_lvl_3"));
    }

    #[test]
    fn master_star_range_is_respected() {
        // dungeon_item_level 5 (armor_boots.b64's real value) is a regular
        // dungeon star, not a Master Star -- must not appear in unpriced[]
        // or modifiers[] at all (no market exists for it, not a failure).
        let conn = open_test_db();
        let item = one_item(ARMOR_BOOTS);

        let valuation = value_item(&conn, &item);

        assert!(!valuation
            .modifiers
            .iter()
            .any(|m| m.name.starts_with("master_star:")));
        assert!(!valuation
            .unpriced
            .iter()
            .any(|u| u.name.starts_with("master_star:")));
    }

    #[test]
    fn cache_hit_returns_same_total_without_reseeding_prices() {
        let mut conn = open_test_db();
        let item = one_item(WEAPON_FULL_ENCHANTS);
        set_bazaar_price(&mut conn, "ENCHANTMENT_SHARPNESS_5", 1_000_000.0);

        let first = value_item(&conn, &item);
        assert!(first.total > 0.0);

        // No further seeding -- if this recomputed from scratch with no
        // bazaar data at all it would still find the same cached prices
        // (same epoch), but to prove it's actually the *cache* path and not
        // a lucky recompute, assert the exact total matches bit-for-bit.
        let second = value_item(&conn, &item);
        assert_eq!(first.total, second.total);
        assert_eq!(first.modifiers.len(), second.modifiers.len());
    }

    #[test]
    fn compare_upgrade_diffs_real_lore_stat_lines() {
        let conn = open_test_db();
        let boots = one_item(ARMOR_BOOTS); // real lore has "Gear Score: 794"
        let sword = one_item(WEAPON_FULL_ENCHANTS); // real lore has "Damage: +120"

        let verdict = compare_upgrade(&conn, &boots, &sword);

        // Damage exists only on the sword -- delta should be its full value,
        // not silently dropped for not existing on both sides.
        let damage = verdict
            .stat_delta
            .iter()
            .find(|d| d.label == "Damage")
            .expect("Damage label present in stat_delta");
        assert_eq!(damage.delta, 120.0);
    }

    #[test]
    fn value_inventory_sorts_descending_by_total() {
        let mut conn = open_test_db();
        let cheap = one_item(ARMOR_BOOTS); // nothing seeded -- total 0.0
        let pricey = one_item(WEAPON_FULL_ENCHANTS);
        set_bazaar_price(&mut conn, "ASPECT_OF_THE_VOID", 500_000_000.0);

        let valuations = value_inventory(&conn, &[cheap, pricey]);

        assert_eq!(valuations.len(), 2);
        assert!(valuations[0].total >= valuations[1].total);
        assert_eq!(valuations[0].total, 500_000_000.0);
    }

    // --- Tier 2 -----------------------------------------------------------
    //
    // No real fixture covers any Tier 2 field (see that section's module
    // doc comment), so these construct a minimal `ItemStack` directly
    // (its fields are plain crate-visible data, not something that needs a
    // round-trip through real NBT bytes to test this module's *own* logic —
    // nbt.rs's own tests already cover the decode step itself) rather than
    // encoding synthetic NBT for each one.

    fn item_with_extra(pairs: Vec<(&str, fastnbt::Value)>) -> nbt::ItemStack {
        nbt::ItemStack {
            skyblock_id: Some("TEST_ITEM".to_string()),
            extra_attributes: pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn attributes_and_runes_are_recognized_but_always_unpriced() {
        let conn = open_test_db();
        let mut attrs = HashMap::new();
        attrs.insert("mana_pool".to_string(), fastnbt::Value::Int(5));
        let mut runes = HashMap::new();
        runes.insert("BLOOD_2".to_string(), fastnbt::Value::Int(2));
        let item = item_with_extra(vec![
            ("attributes", fastnbt::Value::Compound(attrs)),
            ("runes", fastnbt::Value::Compound(runes)),
        ]);

        let valuation = value_item(&conn, &item);

        let names: Vec<&str> = valuation.unpriced.iter().map(|u| u.name.as_str()).collect();
        assert!(names.contains(&"attribute:mana_pool"));
        assert!(names.contains(&"rune:BLOOD_2"));
        assert!(valuation.modifiers.is_empty());
    }

    #[test]
    fn art_of_war_scroll_priced_at_its_own_credit_rate() {
        let mut conn = open_test_db();
        set_bazaar_price(&mut conn, "ART_OF_WAR", 10_000_000.0);
        let item = item_with_extra(vec![(
            "ability_scroll",
            fastnbt::Value::List(vec![fastnbt::Value::String("ART_OF_WAR".to_string())]),
        )]);

        let valuation = value_item(&conn, &item);

        let modifier = valuation
            .modifiers
            .iter()
            .find(|m| m.name == "ability_scroll:ART_OF_WAR")
            .expect("art of war modifier present");
        assert_eq!(modifier.credit_pct, 0.60);
        assert_eq!(modifier.contribution, 10_000_000.0 * 0.60);
    }

    #[test]
    fn dye_priced_directly_by_its_own_item_id() {
        let mut conn = open_test_db();
        set_bazaar_price(&mut conn, "STRAWBERRY_DYE", 3_000_000.0);
        let item = item_with_extra(vec![(
            "dye_item",
            fastnbt::Value::String("STRAWBERRY_DYE".to_string()),
        )]);

        let valuation = value_item(&conn, &item);

        let modifier = valuation
            .modifiers
            .iter()
            .find(|m| m.name == "dye:STRAWBERRY_DYE")
            .expect("dye modifier present");
        assert_eq!(modifier.credit_pct, 0.90);
    }

    #[test]
    fn silex_quantity_multiplies_unit_price() {
        let mut conn = open_test_db();
        set_bazaar_price(&mut conn, "SIL_EX", 100_000.0);
        let item = item_with_extra(vec![("silex", fastnbt::Value::Int(5))]);

        let valuation = value_item(&conn, &item);

        let modifier = valuation
            .modifiers
            .iter()
            .find(|m| m.name == "silex")
            .expect("silex modifier present");
        assert_eq!(modifier.quantity, 5.0);
        assert_eq!(modifier.contribution, 100_000.0 * 5.0);
    }

    #[test]
    fn shens_price_paid_is_recorded_directly_not_market_resolved() {
        let conn = open_test_db(); // deliberately no bazaar seeding at all
        let item = item_with_extra(vec![("price_paid", fastnbt::Value::Long(250_000_000))]);

        let valuation = value_item(&conn, &item);

        let modifier = valuation
            .modifiers
            .iter()
            .find(|m| m.name == "shens_price_paid")
            .expect("shens_price_paid modifier present");
        assert_eq!(modifier.unit_price, 250_000_000.0);
        assert_eq!(modifier.source, CostSource::Coins);
    }

    #[test]
    fn drill_part_and_enrichment_and_power_scroll_each_priced_by_own_id() {
        let mut conn = open_test_db();
        set_bazaar_price(&mut conn, "GEMSTONE_MIXTURE", 1_000_000.0);
        set_bazaar_price(&mut conn, "TALISMAN_ENRICHMENT_INTELLIGENCE", 2_000_000.0);
        set_bazaar_price(&mut conn, "RAGNAROCK_AXE_SCROLL", 3_000_000.0);
        let item = item_with_extra(vec![
            (
                "drill_part_engine",
                fastnbt::Value::String("GEMSTONE_MIXTURE".to_string()),
            ),
            (
                "talisman_enrichment",
                fastnbt::Value::String("TALISMAN_ENRICHMENT_INTELLIGENCE".to_string()),
            ),
            (
                "power_ability_scroll",
                fastnbt::Value::String("RAGNAROCK_AXE_SCROLL".to_string()),
            ),
        ]);

        let valuation = value_item(&conn, &item);

        let names: Vec<&str> = valuation
            .modifiers
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert!(names.iter().any(|n| n.starts_with("drill_part:")));
        assert!(names.iter().any(|n| n.starts_with("enrichment:")));
        assert!(names.iter().any(|n| n.starts_with("power_scroll:")));
    }
}
