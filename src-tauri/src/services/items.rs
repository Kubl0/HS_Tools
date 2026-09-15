//! Item ID normalization (docs/SPEC.md §9 "Item ID mismatches" gotcha,
//! built as part of M4c per that gotcha's own instruction: "build a
//! normalization layer in `services/items.rs` early rather than patching
//! call sites later").
//!
//! `resolve_market_price` (`services::craft`) takes SkyBlock item ids, but
//! `nbt::ItemStack`'s modifier data doesn't come pre-shaped as one — an
//! enchant is a `(name, level)` pair, a master star is a
//! `dungeon_item_level` integer, a gemstone is a `(quality, type)` pair.
//! These three functions bridge that gap for exactly the Tier 1 modifiers
//! `services::valuation` needs (docs/SPEC.md §8 M4c) — not a speculative
//! general-purpose normalizer for item shapes nothing calls yet.
//!
//! Every pattern here was checked against this machine's own real bazaar
//! data (`sbc.db`'s `bazaar_snapshots`, collected by live polling during
//! earlier milestones) before being written, not recalled from training
//! data — see each function's doc comment and the unit tests below, which
//! assert against real product ID strings pulled that way.

/// `ExtraAttributes.enchantments`' key (lowercase snake_case, e.g.
/// `"ultimate_wisdom"`) plus its level -> the real bazaar product id.
/// Confirmed pattern: `ENCHANTMENT_SHARPNESS_5`, `ENCHANTMENT_ULTIMATE_WISDOM_5`,
/// `ENCHANTMENT_ULTIMATE_WISE_5` (a distinct, separate real enchant — not a
/// typo of the former), `ENCHANTMENT_COUNTER_STRIKE_5`,
/// `ENCHANTMENT_SCAVENGER_5`, and 100+ others, all uppercase name + level,
/// no other transformation.
pub(crate) fn enchant_bazaar_id(name: &str, level: i32) -> String {
    format!("ENCHANTMENT_{}_{}", name.to_uppercase(), level)
}

/// `ExtraAttributes.dungeon_item_level` 6-10 (Master Stars — 1-5 are regular
/// dungeon stars, purchased with Essence, which isn't a coin-priced bazaar
/// item at all, so callers must not pass those through this function) -> the
/// real bazaar product id. **Not** `MASTER_STAR_<N>` — real ids are ordinal
/// words. Confirmed present in real bazaar data: `FIRST_MASTER_STAR` (6) and
/// `FIFTH_MASTER_STAR` (10); `SECOND`/`THIRD`/`FOURTH` (7/8/9) are inferred
/// from that pattern, not individually confirmed present in this account's
/// snapshot — flagged in docs/SPEC.md's 4c implementation notes.
pub(crate) fn master_star_bazaar_id(dungeon_item_level: i32) -> Option<String> {
    let ordinal = match dungeon_item_level {
        6 => "FIRST",
        7 => "SECOND",
        8 => "THIRD",
        9 => "FOURTH",
        10 => "FIFTH",
        _ => return None,
    };
    Some(format!("{ordinal}_MASTER_STAR"))
}

/// A gemstone slot's quality (e.g. `"FINE"`, `"FLAWED"`) and gem type (e.g.
/// `"SAPPHIRE"`, `"AMBER"`) -> the real bazaar product id. Confirmed pattern
/// across all 8 real gem types (amber, amethyst, aquamarine, citrine, jade,
/// jasper, onyx, opal, peridot, ruby, sapphire, topaz) at multiple quality
/// tiers: `FINE_SAPPHIRE_GEM`, `FLAWED_AMBER_GEM`, etc.
pub(crate) fn gem_bazaar_id(quality: &str, gem_type: &str) -> String {
    format!("{}_{}_GEM", quality.to_uppercase(), gem_type.to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enchant_bazaar_id_matches_real_products() {
        assert_eq!(enchant_bazaar_id("sharpness", 5), "ENCHANTMENT_SHARPNESS_5");
        assert_eq!(
            enchant_bazaar_id("ultimate_wisdom", 5),
            "ENCHANTMENT_ULTIMATE_WISDOM_5"
        );
        assert_eq!(
            enchant_bazaar_id("ultimate_wise", 5),
            "ENCHANTMENT_ULTIMATE_WISE_5"
        );
        assert_eq!(
            enchant_bazaar_id("counter_strike", 5),
            "ENCHANTMENT_COUNTER_STRIKE_5"
        );
        assert_eq!(enchant_bazaar_id("scavenger", 5), "ENCHANTMENT_SCAVENGER_5");
    }

    #[test]
    fn master_star_bazaar_id_matches_real_products_and_rejects_non_master_levels() {
        assert_eq!(
            master_star_bazaar_id(6).as_deref(),
            Some("FIRST_MASTER_STAR")
        );
        assert_eq!(
            master_star_bazaar_id(10).as_deref(),
            Some("FIFTH_MASTER_STAR")
        );
        assert_eq!(master_star_bazaar_id(0), None);
        assert_eq!(master_star_bazaar_id(5), None);
        assert_eq!(master_star_bazaar_id(11), None);
    }

    #[test]
    fn gem_bazaar_id_matches_real_products() {
        assert_eq!(gem_bazaar_id("FINE", "SAPPHIRE"), "FINE_SAPPHIRE_GEM");
        assert_eq!(gem_bazaar_id("flawed", "amber"), "FLAWED_AMBER_GEM");
    }
}
