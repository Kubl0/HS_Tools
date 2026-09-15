//! Tolerant decode of SkyBlock item NBT (docs/SPEC.md §8 M4b).
//!
//! Hypixel serializes every item stack — inventory, armor, ender chest,
//! wardrobe, accessory bag, personal vault, backpacks, storage — as
//! `item_bytes`: base64 -> gzip -> Minecraft NBT. This module owns that
//! decode. It knows nothing about pricing, modifier credit percentages, or
//! valuation — that is `services::valuation`'s job (M4c), built on top of
//! this rather than re-deriving item identification from scratch (the same
//! instruction docs/SPEC.md's M2a note already gave `ingest::hypixel`'s
//! narrower `extract_item_identity`, which this module's `decode_item_bytes`
//! is now the shared, canonical version of).
//!
//! **Two wire shapes cover all seven named containers:**
//! 1. A flat NBT root `{ i: [stack, stack, ...] }` — one compound per slot,
//!    in order. `inventory`, `armor`, `ender_chest_contents`,
//!    `wardrobe_contents`, `accessory_bag`/`talisman_bag`, and
//!    `personal_vault_contents` all use this shape. Decoded by
//!    [`decode_item_list`].
//! 2. A map of `slot_index -> { type, data }`, where `data` is itself a
//!    shape-1 blob — `backpack_contents` and (presumed, see below) the
//!    Storage feature use this shape. Decoded by [`decode_container_map`].
//!
//! **Deliberately not attempted here: classifying a slot as "empty."** Real
//! samples pulled from a public reference dataset (see the fixture
//! generator below) show inconsistent-looking empty-slot representation
//! across containers — some wire lists appear far shorter than a
//! container's nominal capacity (compacted, empty slots omitted entirely?),
//! others are dominated by items sharing Minecraft numeric id `397`
//! (`SKULL_ITEM`). That second signal turned out to be a red herring on
//! closer inspection, not confirmation: `397` is simply how *any*
//! head-rendered item is encoded (see `wardrobe_skull_helmet.b64`'s fixture
//! and its test — a real, fully valuable MYTHIC helmet, not a placeholder,
//! using that same id), so it is not by itself evidence of emptiness one
//! way or the other. Two real containers already showing incompatible-
//! looking behavior, with the one candidate "tell" disproven on inspection,
//! is exactly the case where a decode-layer heuristic would confidently
//! guess wrong (CLAUDE.md "Data safety": never silently treat a real value
//! as absent). So every wire-list entry is decoded into a real [`ItemStack`]
//! unconditionally; a later layer (M4c, ideally checked against a live
//! Hypixel payload) is the right place to decide what "empty" means.
//!
//! **Unverified against a live Hypixel payload**, same posture as M4a's
//! `services::profile` and M2a's `extract_item_identity`: built and
//! fixture-tested without a working Hypixel API key (docs/SPEC.md §10 row
//! 17). Shape 1 is grounded in a real (if third-party) sample; shape 2's
//! outer `{type, data}` wrapper is reconstructed from well-documented
//! community knowledge of the Hypixel API, not sampled from that dataset —
//! flag this specifically for re-verification once a key is available.

use std::collections::HashMap;
use std::io::Read;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::Deserialize;

use crate::ingest::neu_repo::{extract_tier, strip_color_codes};

/// A single decoded item stack. Every field is best-effort: a missing or
/// unrecognized tag yields `None`/empty rather than failing the whole
/// decode (CLAUDE.md "Data safety").
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ItemStack {
    /// Top-level legacy Minecraft numeric item id (e.g. `397` for
    /// `SKULL_ITEM`). Real SkyBlock item identity lives in `skyblock_id`
    /// instead — this is kept only because it's present on the wire and
    /// distinguishes "a real vanilla-shaped item with no SkyBlock id" from
    /// a decode failure.
    pub id: Option<i16>,
    /// `ExtraAttributes.id` — the actual SkyBlock item identifier
    /// (`"HYPERION"`, `"ASPECT_OF_THE_VOID"`, ...). `None` for a plain
    /// vanilla item or an item whose `ExtraAttributes` couldn't be read.
    pub skyblock_id: Option<String>,
    pub count: i32,
    pub item_name: Option<String>,
    pub lore: Vec<String>,
    pub tier: Option<String>,
    /// Vanilla `tag.ench` — numeric `(enchant_id, level)` pairs, no name
    /// attached. Real SkyBlock gear almost always uses
    /// `skyblock_enchantments` instead; this is kept raw rather than mapped
    /// to names because no id->name table exists in this codebase and
    /// guessing one would be exactly the kind of silent mis-mapping
    /// CLAUDE.md's data-safety rule warns against.
    pub vanilla_enchants: Vec<(i16, i32)>,
    /// `ExtraAttributes.enchantments` — lowercase enchant name -> level.
    /// The dominant real-world shape for SkyBlock gear.
    pub skyblock_enchantments: HashMap<String, i32>,
    /// The raw, uninterpreted `ExtraAttributes` map — reforge, stars, gems,
    /// hot potato books, and every other modifier M4c will need live here,
    /// untouched. 4b does not know what any of these mean.
    pub extra_attributes: HashMap<String, fastnbt::Value>,
}

#[derive(Deserialize)]
struct ItemListRoot {
    #[serde(default)]
    i: Vec<RawNbtItem>,
}

#[derive(Deserialize)]
struct RawNbtItem {
    id: Option<i16>,
    #[serde(rename = "Count", default = "default_count")]
    count: i8,
    tag: Option<RawNbtTag>,
}

fn default_count() -> i8 {
    1
}

#[derive(Deserialize)]
struct RawNbtTag {
    #[serde(rename = "ExtraAttributes", default)]
    extra_attributes: Option<HashMap<String, fastnbt::Value>>,
    display: Option<RawNbtDisplay>,
    #[serde(default)]
    ench: Vec<RawVanillaEnchant>,
}

#[derive(Deserialize)]
struct RawNbtDisplay {
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "Lore", default)]
    lore: Vec<String>,
}

#[derive(Deserialize)]
struct RawVanillaEnchant {
    id: i16,
    lvl: i32,
}

/// base64 -> gunzip. The shared low-level step every `item_bytes` decode in
/// this codebase goes through — moved here from `ingest::hypixel` (its only
/// prior caller) so it has exactly one implementation, per docs/SPEC.md's
/// M2a note that M4b should build on that decode, not re-derive it.
pub(crate) fn decode_item_bytes(b64: &str) -> Option<Vec<u8>> {
    let compressed = BASE64.decode(b64).ok()?;
    let mut decoder = flate2::read::GzDecoder::new(&compressed[..]);
    let mut buf = Vec::new();
    decoder.read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Pulls `ExtraAttributes.id` (the real SkyBlock item id) and
/// `ExtraAttributes.enchantments` (name -> level) out of an already-decoded
/// `ExtraAttributes` map. Extracted out of `decode_raw_item` so a second
/// call site — reconstructing an `ItemStack` from an `ExtraAttributes` map
/// that was *stored* separately (e.g. `services::valuation`'s
/// `item_stack_from_stored_identity`, M4d) rather than freshly decoded from
/// `item_bytes` — doesn't duplicate this parsing.
pub(crate) fn identity_from_extra_attributes(
    extra: &HashMap<String, fastnbt::Value>,
) -> (Option<String>, HashMap<String, i32>) {
    let skyblock_id = extra.get("id").and_then(|v| match v {
        fastnbt::Value::String(s) => Some(s.clone()),
        _ => None,
    });

    let skyblock_enchantments = extra
        .get("enchantments")
        .and_then(|v| match v {
            fastnbt::Value::Compound(c) => Some(
                c.iter()
                    .filter_map(|(k, v)| match v {
                        fastnbt::Value::Int(n) => Some((k.clone(), *n)),
                        fastnbt::Value::Short(n) => Some((k.clone(), *n as i32)),
                        fastnbt::Value::Byte(n) => Some((k.clone(), *n as i32)),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default();

    (skyblock_id, skyblock_enchantments)
}

fn decode_raw_item(item: RawNbtItem) -> ItemStack {
    let count = item.count.max(1) as i32;
    let extra = item.tag.as_ref().and_then(|t| t.extra_attributes.clone());

    let (skyblock_id, skyblock_enchantments) = match extra.as_ref() {
        Some(extra) => identity_from_extra_attributes(extra),
        None => (None, HashMap::new()),
    };

    let vanilla_enchants = item
        .tag
        .as_ref()
        .map(|t| t.ench.iter().map(|e| (e.id, e.lvl)).collect())
        .unwrap_or_default();

    let display = item.tag.and_then(|t| t.display);
    let item_name = display
        .as_ref()
        .and_then(|d| d.name.as_deref())
        .map(strip_color_codes);
    let lore = display.as_ref().map(|d| d.lore.clone()).unwrap_or_default();
    let tier = display.as_ref().and_then(|d| extract_tier(&d.lore));

    ItemStack {
        id: item.id,
        skyblock_id,
        count,
        item_name,
        lore,
        tier,
        vanilla_enchants,
        skyblock_enchantments,
        extra_attributes: extra.unwrap_or_default(),
    }
}

/// Decodes a shape-1 `item_bytes` blob (inventory, armor, ender chest,
/// wardrobe, accessory bag, personal vault) into one [`ItemStack`] per wire
/// entry, in order. No entry is dropped or reinterpreted as "empty" — see
/// the module doc comment. A totally undecodable blob (bad base64, bad
/// gzip, or an NBT root that isn't `{ i: [...] }`) returns an empty `Vec`
/// rather than failing.
#[allow(dead_code)] // consumed by services::valuation, M4c — not wired up yet by design (Scope guard)
pub(crate) fn decode_item_list(item_bytes_b64: &str) -> Vec<ItemStack> {
    let Some(raw) = decode_item_bytes(item_bytes_b64) else {
        return Vec::new();
    };
    let Ok(root) = fastnbt::from_bytes::<ItemListRoot>(&raw) else {
        return Vec::new();
    };
    root.i.into_iter().map(decode_raw_item).collect()
}

/// One entry of a shape-2 container map (`backpack_contents`, presumed also
/// `storage` — see the module doc comment's unverified flag). `data` is
/// itself a shape-1 blob.
#[allow(dead_code)] // consumed by services::valuation, M4c — not wired up yet by design (Scope guard)
#[derive(Debug, Deserialize)]
pub(crate) struct ContainerMapEntry {
    #[serde(rename = "type", default)]
    pub kind: i32,
    pub data: String,
}

/// Decodes a shape-2 container map: each entry's `data` is a shape-1 blob,
/// decoded via [`decode_item_list`]. Keys are the slot index as a string
/// (Hypixel's own encoding); a key that doesn't parse as `u32` is skipped
/// rather than failing the whole container.
#[allow(dead_code)] // consumed by services::valuation, M4c — not wired up yet by design (Scope guard)
pub(crate) fn decode_container_map(
    raw: &HashMap<String, ContainerMapEntry>,
) -> Vec<(u32, Vec<ItemStack>)> {
    let mut out: Vec<(u32, Vec<ItemStack>)> = raw
        .iter()
        .filter_map(|(k, entry)| {
            let index: u32 = k.parse().ok()?;
            Some((index, decode_item_list(&entry.data)))
        })
        .collect();
    out.sort_by_key(|(index, _)| *index);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_item_list_tolerates_garbage() {
        assert_eq!(decode_item_list("not valid base64 nbt at all"), vec![]);
    }

    #[test]
    fn decode_item_list_tolerates_valid_base64_non_gzip() {
        let b64 = BASE64.encode(b"just some plain bytes, not gzip at all");
        assert_eq!(decode_item_list(&b64), vec![]);
    }

    #[test]
    fn decode_item_list_tolerates_gzip_of_non_nbt_garbage() {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        use std::io::Write;

        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(b"not nbt at all").expect("gzip garbage");
        let gzipped = encoder.finish().expect("finish gzip");
        let b64 = BASE64.encode(gzipped);

        assert_eq!(decode_item_list(&b64), vec![]);
    }

    #[test]
    fn decode_container_map_skips_non_numeric_keys() {
        let mut raw = HashMap::new();
        raw.insert(
            "not-a-number".to_string(),
            ContainerMapEntry {
                kind: 0,
                data: String::new(),
            },
        );
        assert_eq!(decode_container_map(&raw), vec![]);
    }

    // --- fixture-based tests --------------------------------------------
    //
    // Fixtures in `../tests/fixtures/*.b64` are real item NBT, generated
    // (not hand-invented — see `fixture_gen` below) from field values
    // transcribed from a real player's items, sourced from
    // `github.com/Altpapier/SkyHelper-Networth`'s MIT-licensed
    // `examples/items.json` (the community-standard networth project
    // docs/SPEC.md §11 already names), as of 2026-09-14. Each fixture has a
    // matching `.provenance.md` naming the specific real item it came from.

    const ARMOR_BOOTS: &str = include_str!("../tests/fixtures/armor_boots.b64");
    const WEAPON_FULL_ENCHANTS: &str = include_str!("../tests/fixtures/weapon_full_enchants.b64");
    const WARDROBE_SKULL_HELMET: &str = include_str!("../tests/fixtures/wardrobe_skull_helmet.b64");
    const ITEM_LIST_MULTIPLE: &str = include_str!("../tests/fixtures/item_list_multiple.b64");

    /// Real item: WISE_WITHER_BOOTS ("Necrotic Storm's Boots", MYTHIC dungeon
    /// armor). Both enchant shapes present at once: vanilla `ench`
    /// (Depth Strider III) and `ExtraAttributes.enchantments` (6 entries) —
    /// exercises that `decode_raw_item` reads both without either clobbering
    /// the other, plus a nested `gems` compound this module doesn't model.
    #[test]
    fn decode_item_list_armor_boots() {
        let items = decode_item_list(ARMOR_BOOTS);
        assert_eq!(items.len(), 1);
        let item = &items[0];

        assert_eq!(item.id, Some(301));
        assert_eq!(item.skyblock_id.as_deref(), Some("WISE_WITHER_BOOTS"));
        assert_eq!(item.count, 1);
        assert_eq!(item.tier.as_deref(), Some("MYTHIC"));
        assert_eq!(item.vanilla_enchants, vec![(8, 3)]);
        assert_eq!(
            item.skyblock_enchantments.get("protection").copied(),
            Some(5)
        );
        assert_eq!(item.skyblock_enchantments.len(), 6);
        assert!(matches!(
            item.extra_attributes.get("hot_potato_count"),
            Some(fastnbt::Value::Byte(10))
        ));
        assert!(item.extra_attributes.contains_key("gems"));
    }

    /// Real item: ASPECT_OF_THE_VOID ("Heroic Aspect of the Void", EPIC
    /// sword). No vanilla `ench` at all — `ExtraAttributes.enchantments` is
    /// the *only* enchant source, the dominant real-world shape for
    /// SkyBlock gear.
    #[test]
    fn decode_item_list_weapon_full_enchants() {
        let items = decode_item_list(WEAPON_FULL_ENCHANTS);
        assert_eq!(items.len(), 1);
        let item = &items[0];

        assert_eq!(item.skyblock_id.as_deref(), Some("ASPECT_OF_THE_VOID"));
        assert_eq!(item.tier.as_deref(), Some("EPIC"));
        assert!(item.vanilla_enchants.is_empty());
        assert_eq!(item.skyblock_enchantments.len(), 19);
        assert_eq!(
            item.skyblock_enchantments.get("sharpness").copied(),
            Some(5)
        );
        assert!(item.extra_attributes.contains_key("runes"));
    }

    /// Real item: WARDEN_HELMET ("Ancient Warden Helmet", MYTHIC helmet)
    /// rendered client-side as a player skull (numeric id 397) with a
    /// `SkullOwner` compound (texture UUID/signature) this module does not
    /// model at all. Proves an entirely unmodeled nested compound is
    /// ignored rather than breaking the rest of the parse — and, since this
    /// is a real, fully valuable item using id 397, is itself evidence that
    /// id 397 is not a reliable "empty slot" signal (see the module doc
    /// comment).
    #[test]
    fn decode_item_list_wardrobe_skull_helmet_tolerates_unmodeled_skull_owner() {
        let items = decode_item_list(WARDROBE_SKULL_HELMET);
        assert_eq!(items.len(), 1);
        let item = &items[0];

        assert_eq!(item.id, Some(397));
        assert_eq!(item.skyblock_id.as_deref(), Some("WARDEN_HELMET"));
        assert_eq!(item.tier.as_deref(), Some("MYTHIC"));
        assert_eq!(
            item.skyblock_enchantments.get("aqua_affinity").copied(),
            Some(1)
        );
    }

    /// The same three real items above, combined into one wire list —
    /// proves list length and per-entry decoding are both preserved when a
    /// blob holds more than one item, with no entry dropped or
    /// reinterpreted.
    #[test]
    fn decode_item_list_multiple_preserves_all_entries() {
        let items = decode_item_list(ITEM_LIST_MULTIPLE);
        assert_eq!(items.len(), 3);
        let ids: Vec<Option<String>> = items.iter().map(|i| i.skyblock_id.clone()).collect();
        assert_eq!(
            ids,
            vec![
                Some("WISE_WITHER_BOOTS".to_string()),
                Some("ASPECT_OF_THE_VOID".to_string()),
                Some("WARDEN_HELMET".to_string()),
            ]
        );
    }

    /// `decode_container_map`'s outer `{index -> {type, data}}` shape is
    /// plain Rust/JSON, not NBT — only each entry's `data` is. So this
    /// reuses the `item_list_multiple` fixture as one entry's `data` rather
    /// than needing its own NBT-encoded fixture file.
    #[test]
    fn decode_container_map_decodes_single_entry() {
        let mut raw = HashMap::new();
        raw.insert(
            "0".to_string(),
            ContainerMapEntry {
                kind: 0,
                data: ITEM_LIST_MULTIPLE.trim().to_string(),
            },
        );

        let decoded = decode_container_map(&raw);
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].0, 0);
        assert_eq!(decoded[0].1.len(), 3);
    }
}

/// One-time fixture generator (`cargo test --lib -p sbc nbt::fixture_gen::regenerate_fixtures
/// -- --ignored --nocapture`, run from `src-tauri/`), not part of the normal
/// suite. Builds real-value-seeded NBT (same encode-then-decode pattern as
/// `ingest::hypixel`'s existing `extract_item_identity_decodes_synthetic_item`
/// test) and writes it to `tests/fixtures/*.b64`. See the `tests` module
/// above for what actually exercises these files, and each fixture's
/// `.provenance.md` for exactly which real item it came from.
#[cfg(test)]
mod fixture_gen {
    use super::*;
    use std::collections::HashMap as Map;

    #[derive(serde::Serialize)]
    struct GenRoot {
        i: Vec<GenStack>,
    }

    #[derive(serde::Serialize)]
    struct GenStack {
        id: i16,
        #[serde(rename = "Count")]
        count: i8,
        tag: GenTag,
    }

    #[derive(serde::Serialize)]
    struct GenTag {
        #[serde(rename = "ExtraAttributes")]
        extra_attributes: Map<String, fastnbt::Value>,
        display: GenDisplay,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ench: Vec<GenEnchant>,
        #[serde(
            rename = "SkullOwner",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        skull_owner: Option<Map<String, fastnbt::Value>>,
    }

    #[derive(serde::Serialize)]
    struct GenDisplay {
        #[serde(rename = "Name")]
        name: String,
        #[serde(rename = "Lore")]
        lore: Vec<String>,
    }

    #[derive(serde::Serialize)]
    struct GenEnchant {
        id: i16,
        lvl: i16,
    }

    fn to_b64(root: &GenRoot) -> String {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        use std::io::Write;

        let nbt_bytes = fastnbt::to_bytes(root).expect("encode fixture nbt");
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&nbt_bytes).expect("gzip fixture nbt");
        let gzipped = encoder.finish().expect("finish gzip");
        BASE64.encode(gzipped)
    }

    /// Real item: `armor[0]` in SkyHelper-Networth's `examples/items.json` —
    /// "Necrotic Storm's Boots", WISE_WITHER_BOOTS.
    fn armor_boots_stack() -> GenStack {
        let mut extra_attributes: Map<String, fastnbt::Value> = Map::new();
        extra_attributes.insert(
            "id".to_string(),
            fastnbt::Value::String("WISE_WITHER_BOOTS".to_string()),
        );
        extra_attributes.insert("rarity_upgrades".to_string(), fastnbt::Value::Byte(1));
        extra_attributes.insert("hot_potato_count".to_string(), fastnbt::Value::Byte(10));
        extra_attributes.insert("dungeon_item_level".to_string(), fastnbt::Value::Byte(5));
        extra_attributes.insert(
            "modifier".to_string(),
            fastnbt::Value::String("necrotic".to_string()),
        );
        extra_attributes.insert(
            "color".to_string(),
            fastnbt::Value::String("28:212:228".to_string()),
        );
        let mut gems: Map<String, fastnbt::Value> = Map::new();
        gems.insert(
            "COMBAT_0".to_string(),
            fastnbt::Value::String("FINE".to_string()),
        );
        gems.insert(
            "COMBAT_0_gem".to_string(),
            fastnbt::Value::String("SAPPHIRE".to_string()),
        );
        gems.insert(
            "SAPPHIRE_0".to_string(),
            fastnbt::Value::String("FINE".to_string()),
        );
        extra_attributes.insert("gems".to_string(), fastnbt::Value::Compound(gems));
        let mut enchantments: Map<String, fastnbt::Value> = Map::new();
        for (name, lvl) in [
            ("depth_strider", 3),
            ("ultimate_wisdom", 5),
            ("feather_falling", 10),
            ("rejuvenate", 5),
            ("growth", 5),
            ("protection", 5),
        ] {
            enchantments.insert(name.to_string(), fastnbt::Value::Int(lvl));
        }
        extra_attributes.insert(
            "enchantments".to_string(),
            fastnbt::Value::Compound(enchantments),
        );

        GenStack {
            id: 301,
            count: 1,
            tag: GenTag {
                extra_attributes,
                display: GenDisplay {
                    name: "\u{a7}dNecrotic Storm's Boots \u{a7}6\u{2726}\u{2726}\u{2726}\u{2726}\u{2726}".to_string(),
                    lore: vec![
                        "\u{a7}7Gear Score: \u{a7}d794".to_string(),
                        "\u{a7}d\u{a7}l\u{a7}d\u{a7}lWisdom V\u{a7}9, \u{a7}9Depth Strider III".to_string(),
                        "\u{a7}d\u{a7}l\u{a7}ka\u{a7}r \u{a7}d\u{a7}lMYTHIC DUNGEON BOOTS \u{a7}d\u{a7}l\u{a7}ka".to_string(),
                    ],
                },
                ench: vec![GenEnchant { id: 8, lvl: 3 }],
                skull_owner: None,
            },
        }
    }

    /// Real item: `inventory[0]` in the same source — "Heroic Aspect of the
    /// Void", ASPECT_OF_THE_VOID.
    fn weapon_full_enchants_stack() -> GenStack {
        let mut extra_attributes: Map<String, fastnbt::Value> = Map::new();
        extra_attributes.insert(
            "id".to_string(),
            fastnbt::Value::String("ASPECT_OF_THE_VOID".to_string()),
        );
        extra_attributes.insert("tuned_transmission".to_string(), fastnbt::Value::Byte(4));
        extra_attributes.insert(
            "modifier".to_string(),
            fastnbt::Value::String("heroic".to_string()),
        );
        extra_attributes.insert("anvil_uses".to_string(), fastnbt::Value::Int(6));
        extra_attributes.insert("donated_museum".to_string(), fastnbt::Value::Byte(1));
        let mut runes: Map<String, fastnbt::Value> = Map::new();
        runes.insert("BLOOD_2".to_string(), fastnbt::Value::Int(2));
        extra_attributes.insert("runes".to_string(), fastnbt::Value::Compound(runes));
        let mut enchantments: Map<String, fastnbt::Value> = Map::new();
        for (name, lvl) in [
            ("luck", 6),
            ("critical", 5),
            ("thunderbolt", 5),
            ("looting", 4),
            ("scavenger", 4),
            ("ender_slayer", 5),
            ("telekinesis", 1),
            ("knockback", 2),
            ("experience", 3),
            ("fire_aspect", 2),
            ("execute", 5),
            ("life_steal", 3),
            ("giant_killer", 5),
            ("first_strike", 4),
            ("venomous", 3),
            ("ultimate_wise", 5),
            ("sharpness", 5),
            ("cubism", 5),
            ("lethality", 5),
        ] {
            enchantments.insert(name.to_string(), fastnbt::Value::Int(lvl));
        }
        extra_attributes.insert(
            "enchantments".to_string(),
            fastnbt::Value::Compound(enchantments),
        );

        GenStack {
            id: 277,
            count: 1,
            tag: GenTag {
                extra_attributes,
                display: GenDisplay {
                    name: "\u{a7}5Heroic Aspect of the Void".to_string(),
                    lore: vec![
                        "\u{a7}7Damage: \u{a7}c+120".to_string(),
                        "\u{a7}8\u{a7}l* \u{a7}8Co-op Soulbound \u{a7}8\u{a7}l*".to_string(),
                        "\u{a7}5\u{a7}lEPIC SWORD".to_string(),
                    ],
                },
                ench: vec![],
                skull_owner: None,
            },
        }
    }

    /// Real item: `wardrobe[0]` in the same source — "Ancient Warden
    /// Helmet", WARDEN_HELMET, rendered as a player skull (id 397) with a
    /// real `SkullOwner` texture compound.
    fn wardrobe_skull_helmet_stack() -> GenStack {
        let mut extra_attributes: Map<String, fastnbt::Value> = Map::new();
        extra_attributes.insert(
            "id".to_string(),
            fastnbt::Value::String("WARDEN_HELMET".to_string()),
        );
        extra_attributes.insert("rarity_upgrades".to_string(), fastnbt::Value::Byte(1));
        extra_attributes.insert("hot_potato_count".to_string(), fastnbt::Value::Byte(10));
        extra_attributes.insert(
            "modifier".to_string(),
            fastnbt::Value::String("ancient".to_string()),
        );
        let mut enchantments: Map<String, fastnbt::Value> = Map::new();
        for (name, lvl) in [
            ("growth", 5),
            ("respiration", 3),
            ("protection", 5),
            ("aqua_affinity", 1),
        ] {
            enchantments.insert(name.to_string(), fastnbt::Value::Int(lvl));
        }
        extra_attributes.insert(
            "enchantments".to_string(),
            fastnbt::Value::Compound(enchantments),
        );

        let mut skull_owner: Map<String, fastnbt::Value> = Map::new();
        skull_owner.insert(
            "Id".to_string(),
            fastnbt::Value::String("2bb90fe9-9f49-36e4-acf5-8499236d15e9".to_string()),
        );
        skull_owner.insert("hypixelPopulated".to_string(), fastnbt::Value::Byte(1));
        let mut texture_entry: Map<String, fastnbt::Value> = Map::new();
        texture_entry.insert(
            "Value".to_string(),
            fastnbt::Value::String("eyJ0aW1lc3RhbXAiOjE1ODc4NTE2MTE5NDl9".to_string()),
        );
        let mut properties: Map<String, fastnbt::Value> = Map::new();
        properties.insert(
            "textures".to_string(),
            fastnbt::Value::List(vec![fastnbt::Value::Compound(texture_entry)]),
        );
        skull_owner.insert(
            "Properties".to_string(),
            fastnbt::Value::Compound(properties),
        );

        GenStack {
            id: 397,
            count: 1,
            tag: GenTag {
                extra_attributes,
                display: GenDisplay {
                    name: "\u{a7}dAncient Warden Helmet".to_string(),
                    lore: vec![
                        "\u{a7}9Aqua Affinity I".to_string(),
                        "\u{a7}d\u{a7}l\u{a7}ka\u{a7}r \u{a7}d\u{a7}lMYTHIC HELMET \u{a7}d\u{a7}l\u{a7}ka".to_string(),
                    ],
                },
                ench: vec![
                    GenEnchant { id: 5, lvl: 3 },
                    GenEnchant { id: 6, lvl: 1 },
                ],
                skull_owner: Some(skull_owner),
            },
        }
    }

    #[test]
    #[ignore = "one-time fixture generator; run explicitly with --ignored to regenerate tests/fixtures/*.b64"]
    fn regenerate_fixtures() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        std::fs::create_dir_all(&dir).expect("create fixtures dir");

        let armor_boots = armor_boots_stack();
        let weapon = weapon_full_enchants_stack();
        let wardrobe = wardrobe_skull_helmet_stack();

        std::fs::write(
            dir.join("armor_boots.b64"),
            to_b64(&GenRoot {
                i: vec![armor_boots_stack()],
            }),
        )
        .expect("write armor_boots.b64");

        std::fs::write(
            dir.join("weapon_full_enchants.b64"),
            to_b64(&GenRoot {
                i: vec![weapon_full_enchants_stack()],
            }),
        )
        .expect("write weapon_full_enchants.b64");

        std::fs::write(
            dir.join("wardrobe_skull_helmet.b64"),
            to_b64(&GenRoot {
                i: vec![wardrobe_skull_helmet_stack()],
            }),
        )
        .expect("write wardrobe_skull_helmet.b64");

        std::fs::write(
            dir.join("item_list_multiple.b64"),
            to_b64(&GenRoot {
                i: vec![armor_boots, weapon, wardrobe],
            }),
        )
        .expect("write item_list_multiple.b64");

        println!("fixtures written to {}", dir.display());
    }
}
