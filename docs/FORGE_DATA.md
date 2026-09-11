# Forge recipe data — sourcing notes (M2c)

How `src-tauri/config/forge_recipes.json` and `quick_forge.json` were built,
so the provenance behind `forge_recipes.source`/`verified_at` is inspectable
rather than just a date stamp. Written the same session the config was
generated (2026-09-11).

## Why a separate config file at all

NEU-REPO's `items/*.json` already carries a `duration` field on every `forge`
recipe (120 of them, one per file with `"type":"forge"`). That's real,
structured game data — but per CLAUDE.md's data-safety rule, a duration is
"provisional until checked against the game," and forge times are exactly
the kind of number Hypixel rebalances without notice. `unlock_hotm` isn't in
NEU-REPO's item JSON at all; it only exists on the community wiki. So the
config file's only job is verification metadata (`base_duration_secs` as a
*confirmed* override, `unlock_hotm`, `hotm_note`, `source`, `verified_at`)
keyed by NEU-REPO's `output_id` — the actual recipe structure (inputs,
output count) is still sourced from NEU-REPO via the `recipes` table, same as
every other recipe type, since that part isn't the kind of value that
silently drifts.

## Method

Fetched the raw wikitext of `The_Forge/Table` via the MediaWiki API
(`action=parse&prop=wikitext`) directly with `curl`, **not** through an
AI-summarizing fetch tool — an earlier attempt via a summarizing fetch on the
Quick Forge perk page produced a self-contradictory, garbled percentage
table (see below), which is exactly the failure mode CLAUDE.md warns about
for guide content. Reading the literal wikitext avoids a second layer of
paraphrase on top of a wiki that already needs a skeptical read.

Every one of NEU-REPO's 120 forge recipes was matched against the wiki
table's rows (by display name) and its `duration` field compared against the
wiki's stated duration. **119 of 120 matched exactly**, across every section
of the table (Refining, Forging, Tools, Gear, Reforge Stones, Drill Parts,
Perfect Gemstones, Pets, Other) — not a spot-check, a full cross-reference.
Those 119 got `source` = the wiki table URL and `verified_at` = the date this
check was run. The one unmatched recipe, `CRYSTAL_HOLLOWS_TRAVEL_SCROLL`,
doesn't appear on this wiki page at all (possibly newer than the page's last
edit); it keeps NEU-REPO's raw `duration` as a value but with
`source: "neu-repo (unverified)"` and `verified_at: null`, so
`get_forge_profit` can flag it as provisional rather than presenting it as
confirmed.

This is a *duration* cross-check only. `unlock_hotm` and `hotm_note` have no
NEU-REPO counterpart to cross-validate against — they're transcribed once
from the wiki table's HotM column (including rowspan-merged cells, which the
raw wikitext expresses as `rowspan="N"` on the first row of a span; every
multi-row span was expanded by hand against the underlying wikitext, not
guessed from the rendered look of the table).

## Output-id vs. display-name mismatches found

Same class of gap as `docs/ICON_PIPELINE.md`'s `TITANIUM_DRILL_3` /
`titanium_drill_dr_x555` finding, checked for here as requested. The forge
config is keyed by NEU-REPO's `output_id` (matching how `recipes.output_id`
and `items.id` already work everywhere else in this app), and several of
those ids have **no naming relationship** to the item's real display name on
the wiki:

| NEU-REPO `output_id` | Display name (wiki) |
|---|---|
| `TITANIUM_DRILL_1` | Titanium Drill DR-X355 |
| `TITANIUM_DRILL_2` | Titanium Drill DR-X455 |
| `TITANIUM_DRILL_3` | Titanium Drill DR-X555 |
| `TITANIUM_DRILL_4` | Titanium Drill DR-X655 |
| `GEMSTONE_DRILL_1` | Ruby Drill TX-15 |
| `GEMSTONE_DRILL_2` | Gemstone Drill LT-522 |
| `GEMSTONE_DRILL_3` | Topaz Drill KGR-12 |
| `GEMSTONE_DRILL_4` | Jasper Drill X |
| `HOT_STUFF` | Scorched Topaz |
| `ROCK_GEMSTONE` | Dwarven Geode |
| `TUNGSTEN_KEYCHAIN` | Tungsten Regulator |
| `DWARVEN_METAL` | Dwarven Metal Talisman |
| `FUEL_TANK` | Fuel Canister |
| `DRILL_ENGINE` | Drill Motor |
| `POLISHED_TOPAZ_ROD` | Topaz Rod |

**These were not guessed by string similarity.** Each mapping was confirmed
two independent ways before being trusted: (1) the recipe *chain* — e.g.
`TITANIUM_DRILL_2`'s own `inputs` list `TITANIUM_DRILL_1` as an ingredient,
`TITANIUM_DRILL_3` lists `TITANIUM_DRILL_2`, `TITANIUM_DRILL_4` lists
`TITANIUM_DRILL_3`, which only lines up with the wiki's stated DR-X355 →
DR-X455 → DR-X555 → DR-X655 upgrade order one way; and (2) every one of
these ids' `duration_secs` matched its supposed wiki row exactly (e.g. all
four Titanium Drill tiers: 4h, 30s, 30s, 30s — matches NEU-REPO precisely).
A wrong mapping would have to coincidentally match on both the dependency
chain *and* the duration, which is not plausible for 15 separate items.

This is a display-name mismatch only, not an id-resolution bug like the icon
pipeline's: `forge_recipes` is keyed by the same NEU-REPO id used everywhere
else in this app (`items.id`, `recipes.output_id`), so nothing here needs an
alias table the way `ingest::icons`' pack-texture lookup did. It's recorded
here only because the identical-looking id/name drift was worth confirming
wasn't silently mismatched again, per the same concern.

## Quick Forge perk — unresolved contradiction

`quick_forge.json`'s per-level reduction table is marked `provisional: true`
and `verified_at: null` deliberately. The wiki's own
`Template:Heart_of_the_Mountain/List/Tier_3` page contains two disagreeing
statements about the same perk:

- The prose bullet: "Decreases the time it takes to forge by **10.5-30%**."
- The printed formula: `min(30, 10 + Level*0.5 + floor(Level/20)*10)`, which
  reaches 30% by level 20.
- The perk's own **per-level reward table** (the more granular, explicitly
  itemized data on the same page): levels 2-10 → 15%, levels 11-20 → 20%,
  level 21 (max, requires the Blue Cheese Goblin Omelette drill upgrade) →
  **20.5%** — never reaching 30% at all.

Per the user's direction, the config encodes the per-level table's literal
values (the most granular, explicitly-tabulated number available) rather
than the prose bullet or the formula, exactly as a flat step function over
the stated level ranges — not a linear interpolation, since no source states
one. `get_forge_profit`/`rank_forge_profits` must treat this table as
provisional in the same way as an unverified forge duration: usable, but
never presented as settled fact. This needs in-game confirmation before the
`provisional` flag can come off.

## Known gap

`CRYSTAL_HOLLOWS_TRAVEL_SCROLL` has no verified duration or HOTM level —
same treatment as any other not-yet-confirmed row (§ above). Nothing else
from NEU-REPO's 120 forge recipes is missing.
