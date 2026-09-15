# Icon coverage audit — findings (diagnosis only, per `ICON_AUDIT_KICKOFF.md`)

Ran 2026-09-15. Diagnosis pass, nothing fixed. Method: copied the live `sbc.db` (WAL
checkpointed) into a scratch copy for read-only querying, hashed every cached icon PNG
under `<app_data_dir>/icons/`, and cross-checked findings directly against the real
cached Hypixel pack (`ZipArchive` read via Python, same file `find_hypixel_pack`
resolves) and the real vanilla jar (`26.1.2.jar`) — not inferred from code reading alone.
`icons.rs` and `db/queries.rs` were also read in full to confirm the resolver's actual
behavior matches `ICON_PIPELINE.md` §3 (it does — see §3 below).

## 1. Full inventory

```
status       source        count
ready        skull         4733
ready        vanilla       2819
ready        hypixel_pack  836
unavailable  —             439
                            ----
                            8827  (= every row in `items`, no gaps)
```

**"Generic paper look" among `ready` rows** (the part that doesn't show up in the
status/source breakdown):

- **135 of 2819 `vanilla`-sourced icons are byte-identical to the real vanilla
  `paper.png`** (md5 `92f6bee5...`, confirmed by extracting the reference file from the
  jar and hashing every cached vanilla icon against it).
- **0 `hypixel_pack`-sourced icons are paper** — the `item/paper` parent-field trap
  (`ICON_PIPELINE.md` §1) is confirmed fully fixed; no regression.
- Of those 135: **116 are explained by the single resolver bug in §3 below**; the
  remaining **19 are genuine bucket-1** (checked each by name against every item-json
  stem in the real pack — zero plausible matches for any of them: `PAPER`,
  `ENCHANTED_PAPER`, `BINGO_CARD`, `STOCK_OF_STONKS`, `SAULS_RECOMMENDATION`,
  `WILSON_ENGINEERING_PLANS`, `POEM_OF_INFINITE_LOVE`, etc. — cosmetic lore/quest items
  that are, correctly, just plain paper in the real game).

Beyond literal paper, large `vanilla`-tier content-duplicate clusters exist (same PNG
bytes reused across many different item ids) — checked because the kickoff doc is
explicit that "generic-but-present" is the actual complaint, not just paper specifically.
The biggest are enchanted-book variants (769 items → vanilla `enchanted_book.png`),
potion/bottle variants (230 → `potion.png`/`glass_bottle.png`), and full SkyBlock armor
sets collapsing to one generic vanilla piece per slot (boots 140, leggings 135,
chestplate 132, helmet 33 — total 440). All of these were checked against the real pack
and **none of the underlying names exist there at all** (`abyssal`, `adaptive`,
`angler`, etc. — zero matches) — Hypixel genuinely renders this armor family as vanilla
leather armor + a client-side dye color, not a resourcepack reskin. That's correctly
bucket 1, **except** the current pipeline doesn't apply the NBT `color` tint at all, so
every piece in a slot renders identically grey/tan regardless of its real in-game color.
That's a real, separate gap (~440+ items look more generic than they need to) but it's a
new capability (recoloring), not a bug in the sense this audit is scoped to — flagged
here, not counted into any of the 5 buckets, left for a future session to scope
separately.

## 2. Five-bucket classification

| # | Bucket | Count | Examples |
|---|---|---|---|
| 1 | No texture anywhere, correctly | ~3036 of 3258 non-pack rows (the residual after buckets 2–5) | `NECRON_HANDLE` (previously confirmed), `PAPER`, `ENCHANTED_PAPER`, `BINGO_CARD`, `ABYSSAL_BOOTS`/`ADAPTIVE_LEGGINGS`/etc. (440, vanilla leather armor, no pack entry — see dye-tint caveat above), 769 enchanted-book variants, 230 potion/bottle variants |
| 2 | ID mismatch (needs a hardcoded alias table) | **0 remaining** — see correction below | — |
| 3 | Resolver bug | **227**, one shared root cause | `ABIPHONE_XIII_PRO`, `ACCRETION_RING`, `AMALGAMATED_CRIMSONITE_NEW`, `ARACHNE_KEEPER_FRAGMENT`, `TITANIUM_FUEL_TANK`, `MITHRIL_FUEL_TANK`, `TITANIUM_DRILL_3`, `FINE_OPAL_GEM` |
| 4 | Stale cache row (pre-revisit-gate) | **0 observed live** | — |
| 5 | Genuinely unclassified | **0** | — |

**Bucket 2 correction:** `ICON_PIPELINE.md` §9 documents `ARACHNE_KEEPER_FRAGMENT`,
`TITANIUM_FUEL_TANK`, `MITHRIL_FUEL_TANK`, and (implicitly, via §1/§4)
`TITANIUM_DRILL_3` as needing "a hardcoded per-item alias table... deliberately left for
a future pass." That conclusion is now shown to be wrong: all four are actually instances
of the single bucket-3 bug below, not a naming problem needing a lookup table. §9's
alias-table framing should be considered superseded, not just "not yet built."

**Bucket 4 confirmation:** the most recent full backfill ran today at `19:10:33 UTC`,
~1 hour after the Hypixel-pack signature changed (`18:10:47 UTC`, recorded in
`meta.icon_tier_signature`) — so `items_below_best_tier`'s gate did fire, and it fired
*after* the last shipped code change to this module (`3f54843`, "prefer nbttag
`ItemModel` over stale `itemid`", committed `07:09:52 UTC` the same day). Every
`vanilla`/`unavailable` row's `fetched_at` falls inside that one narrow window, confirmed
by querying `MIN`/`MAX(fetched_at)` per `(status, source)`. So none of the 3258
`vanilla`/`unavailable` rows are stale relative to currently-shipped code — they reflect
today's resolver, not a pre-fix cache. (They do, necessarily, predate this session's new
finding in §3, since that fix doesn't exist in code yet.)

One structural note that *does* belong under "stale cache," for the next session:
`items_below_best_tier`'s query (`db/queries.rs:289`) is `WHERE source = 'vanilla' OR
status = 'unavailable'` — a `hypixel_pack`-sourced row is treated as permanently final
and is **never** re-examined by this gate, even after a resolver code change. That's why
the 5 opal-gem mismatches in bucket 3 won't self-heal on the next backfill the way the
other 222 will — they need either a manual `DELETE FROM item_icons WHERE item_id IN
(...)` or the gate extended to cover `hypixel_pack` rows too.

## 3. Shared root cause (bucket 3, 227 items)

**One function, one bad assumption:** `extract_vanilla_model_name`
(`src-tauri/src/ingest/icons.rs:344`) pulls the nbttag's `ItemModel` data-component value
and does:

```rust
nbttag[key_start..key_end]
    .strip_prefix("minecraft:")
    .map(str::to_string)
```

— silently returning `None` for any `ItemModel` value that isn't `minecraft:`-prefixed.
**1048 items in the real dataset carry an `ItemModel` value prefixed `hypixel_skyblock:`
instead** — a direct reference into the very same pack `resolve_hypixel_pack_texture_paths`
already knows how to read, e.g. `ItemModel:"hypixel_skyblock:item/slayer/blaze/tokens/amalgamated_crimsonite"`.
821 of those 1048 happen to already resolve correctly via tier 2's separate
`item_id.to_lowercase()` index lookup (item id and pack basename happen to agree), so the
bug is invisible for those. For the other **227, the id and basename disagree, tier 2's
index lookup fails, and the code falls through to tier 3 — where the *correct* pack path
was sitting right there in `ItemModel` and got thrown away by the `strip_prefix` above.**
Confirmed by extracting and hashing the real texture bytes for a sample, not guessed:

- **206 items**: `ItemModel`'s `hypixel_skyblock:` value points directly at a flat
  `models/*.json` with a real `textures.layer0` — resolvable with the *existing*
  `resolve_layer0_texture_path` function, called one level earlier than it currently is.
  No new resolution logic needed, just an additional entry point into code that already
  exists and is already correct.
- **16 items**: `ItemModel`'s value isn't a flat model but matches an item-*definition*
  basename instead (all composite drills/daggers: `TITANIUM_DRILL_1`–`4`,
  `MITHRIL_DRILL_1`–`2`, `GEMSTONE_DRILL_1`–`4`, `DIVAN_DRILL`, and 5 slayer daggers).
  Confirmed each has a real `assets/hypixel_skyblock/items/item/...json` at that stem —
  resolvable by running `ItemModel`'s value through the *same* item→model→texture chain
  tier 2 already uses for `item_id`, just entered from `ItemModel`'s stem instead. This is
  exactly the composite-drill handling `ICON_PIPELINE.md` §9 already verified correct by
  hand for `TITANIUM_DRILL_3` — same code path, just needs a second way in.
- **5 items** (`FINE_OPAL_GEM`, `FLAWED_OPAL_GEM`, `FLAWLESS_OPAL_GEM`,
  `PERFECT_OPAL_GEM`, `ROUGH_OPAL_GEM`): already `hypixel_pack`-sourced today, but
  resolving to the *wrong* one of the two colliding pack entries
  (`ICON_PIPELINE.md` §4's "5 stems collide" case, materializing for real here). Verified
  the two candidate textures are genuinely different image bytes, not a harmless
  duplicate — `collections/gemstone/opal/fine_opal_gem.png` (md5 `41404f35...`) vs.
  `slayer/blaze/gemstones/fine_opal_gem.png` (md5 `a5d60fe0...`). `ItemModel` names the
  `slayer/blaze/gemstones/` one as correct for all 5; the index currently keeps whichever
  the zip's central directory lists first, which for these 5 is the wrong one.

**Net: one small, well-localized fix — recognize a `hypixel_skyblock:`-prefixed
`ItemModel` value and resolve it directly against the already-open pack archive (try the
item-definition path first to cover the 16 composite cases via existing code, fall back to
a direct model lookup for the other 206) — fixes 222 currently-stuck items outright and
gives the tooling to fix the 5 collision mismatches, matching the "one fix generalizes
across dozens/hundreds of items" pattern the `item/paper`-trap and `ItemModel`-preference
fixes already established for this module.**

Two smaller, unrelated patterns surfaced in the `unavailable` set while tracing this —
noted for prioritization, not folded into bucket 3 since neither shares its root cause:

- **229 of the 439 `unavailable` rows have `itemid: "minecraft:skull"`** with no
  `SkullOwner` texture — sampled a dozen: all are miniboss/NPC/mob entries
  (`ARACHNE_BOSS`, `ALCHEMIST_NPC`, `AUTOMATON_MONSTER`, `ATONED_CHAMPION_MINIBOSS`, ...),
  not real player-held items. Plausibly correct-and-out-of-scope (bucket 1), but worth a
  next session confirming a sample really are non-holdable before writing them off.
- **~81 `unavailable` rows are vanilla color/variant blocks** (`carpet` ×19,
  `stained_glass_pane` ×16, `banner` ×15, `double_plant` ×15, slabs ×13, ...) —
  `resolve_vanilla_png_by_name`'s own doc comment already calls this out as a deliberate
  scope cut ("doesn't attempt legacy numeric damage-value variants... out of scope for
  now"), not a bug. Real, bounded, and already documented as deferred.

## 4. Priority list (affected count × fixability)

1. **Fix `extract_vanilla_model_name`/`resolve_icon` to resolve `hypixel_skyblock:`-namespaced
   `ItemModel` values directly (§3).** 227 items, entirely reuses existing, already-correct
   resolution code (`resolve_layer0_texture_path`, the item→model→texture chain), no new
   texture-handling logic. Highest ROI by a wide margin. Also retires the "needs a
   hardcoded alias table" conclusion in `ICON_PIPELINE.md` §9 — update that doc alongside
   the fix.
2. **Extend `items_below_best_tier` to also revisit `hypixel_pack`-sourced rows**
   (`db/queries.rs:289`), or at minimum manually clear the 5 opal-gem rows after #1 ships.
   Small in count today (5) but structural — without it, no future resolver fix can ever
   reach an already-`hypixel_pack` row automatically, silently.
3. **Document the opal-gem collision mapping** (5 stems, `slayer/blaze/gemstones/` is
   correct, `collections/gemstone/opal/` is the stale/wrong pick) — same style as
   `FORGE_DATA.md`'s drill-tier table. Trivial, 5 items.
4. **Vanilla color/variant block names** (carpet/glass_pane/banner/double_plant/slabs,
   ~81 items) — real, bounded, already flagged in code as deferred scope. Moderate effort
   (needs a color-name lookup), isolated to decorative/uncommon items.
5. **Leather-armor NBT `color` tinting** (~440+ items visually generic within their slot,
   not wrong) — a new capability, not a bug fix; worth its own scoping decision, not a
   priority-ordered item here.
6. **229 `minecraft:skull` NPC/mob `unavailable` rows** — likely correctly out of scope;
   confirm before spending effort.

---

Nothing in this session was fixed. Next session decides what to act on, per the kickoff
doc's instruction.
