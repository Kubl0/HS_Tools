# Item icon resolution — corrected spec

Derived from direct analysis of the real Hypixel SkyBlock pack
(`pack.mcmeta`: `{"description":"Hypixel SkyBlock","pack_format":84}`), not inferred.

**This supersedes the current `resolve_model_ref` implementation and the earlier
suggestion to use a 3D renderer (`minecraft-render`). Neither is needed.**

---

## 1. The bug being fixed

`models/.../helianthus.json`:

```json
{"parent":"item/paper","textures":{"layer0":"hypixel_skyblock:item/island_relevant/garden/helianthus"}}
```

**636 of 1278 models in the pack have `parent: "item/paper"`.** Hypixel uses paper as a
base item and overrides the appearance via `layer0`. The `parent` field defines 3D
display transforms for holding the item — it has nothing to do with the inventory icon.

Any resolution path that follows `parent`, or that uses NEU-REPO's `material` field
(commonly `PAPER`) to pick a vanilla texture, returns vanilla `paper.png` for ~50% of
the pack. Rendered at 16×16 upscaled, that is a white/cream diamond — identical for every
affected item. This is the reported symptom.

**Rule: the icon is `textures.layer0`. Never `parent`. Never NEU `material` when a pack
texture exists.**

---

## 2. Pack facts (measured, not assumed)

| Property | Value |
|---|---|
| `items/*.json` entries | 1092 |
| `models/*.json` entries | 1278 |
| `textures/**/*.png` | 1305 |
| Models with `textures.layer0` (flat sprite) | **1271 (99.5%)** |
| Models with `elements` and no `layer0` (true 3D) | **7** |
| Item entries of type `minecraft:model` (trivial) | 985 (90%) |
| Item entries needing branch resolution | 106 (10%) |
| Texture format | 16×16 RGBA PNG |
| Basename collisions across categories | 5 (all opal gem tiers) |

**Implication: no rendering engine is required.** Every icon except 7 items is a PNG
already present in the pack. Do not add three.js, `minecraft-render`, headless Minecraft,
or any renderer.

---

## 3. Resolution algorithm

Type strings appear both bare (`condition`) and namespaced (`minecraft:condition`).
Normalize by stripping a leading `minecraft:` before matching.

```
resolve_item(item_id) -> Option<PathBuf>:
    entry = items index lookup (see §4)
    model_ref = resolve_node(entry.model)
    model = load models/<model_ref>.json
    layer0 = model.textures.layer0          // if absent -> None, fall through to next tier
    return texture path for layer0

resolve_node(node) -> model_ref:
    match normalized node.type:

      "model"          => node.model

      "select"         => if node.property == "minecraft:display_context":
                              pick the case whose `when` array contains "gui"
                              // this IS the inventory icon by definition
                          else:
                              node.fallback
                          // fallback is the in-hand variant — never the icon

      "condition"      => resolve_node(node.on_false)
                          // resting state: rod not cast, bow not pulling, item not selected

      "range_dispatch" => resolve_node(node.fallback) if present
                          else lowest-threshold entry
                          // entries are ability/pull/cooldown states; fallback is at rest

      "composite"      => resolve each entry in node.models[], alpha-composite the
                          resulting PNGs in array order (11 items only — drills etc.)
```

Evidence for the `select` rule — this is declared in the pack data, not guessed:

```json
{"type":"minecraft:select","property":"minecraft:display_context",
 "cases":[{"model":{...great_spook_staff},"when":["gui","ground","fixed","on_shelf"]}],
 "fallback":{"model":{...great_spook_staff_in_hand}}}
```

### The 7 true-3D models

`safari/model_critter_capsule{,_fail,_masterful}`, `decoration/statue/{frog,snake,fly,eagle}`
have `elements` geometry and no `layer0`. Return `None` for these and let them fall
through to the next tier. Do not add a renderer for 7 items.

---

## 4. Index construction and ID matching

Build the index once at load, in memory:

1. Walk `assets/hypixel_skyblock/items/**/*.json`. Key on the **file stem**, lowercased
   (`helianthus.json` -> `helianthus`).
2. Match NEU-REPO item ids by lowercasing (`HELIANTHUS` -> `helianthus`).
3. Texture refs are namespaced: `hypixel_skyblock:item/foo/bar` maps to
   `assets/hypixel_skyblock/textures/item/foo/bar.png`. A ref with no namespace
   (`item/paper`) means the `minecraft` namespace — i.e. vanilla, not in this pack.
4. Model refs resolve the same way against `assets/hypixel_skyblock/models/`.

**Collisions:** only 5 stems collide across categories, all opal gem tiers
(`fine_opal_gem` etc. appear under both `slayer/blaze/gemstones/` and
`collections/gemstone/opal/`). Pick either deterministically; log the collision. Do not
build category-aware matching for 5 items.

**One malformed file:** `items/item/island_relevant/safari/safari_belt.json` has a string
where an object is expected. Skip files that fail to parse; do not panic.

---

## 5. Tier order (unchanged in shape, corrected in behaviour)

```
1. skull CIT texture    (existing, working — 4731 items, do not touch)
2. Hypixel pack layer0  (this spec)
3. vanilla jar          (existing fallback)
```

Tier 2 must be **active**, not `Option<HypixelPack> = None`. The current inert state is
why every affected item currently shows the tier-3 vanilla result.

---

## 6. Critical: do not reuse the skull image path

The skull tier crops an 8×8 face region and composites the hat layer. Pack textures are
already complete 16×16 item sprites. Passing them through the skull crop/composite path
produces a garbled fragment. Pack textures need **no image processing at all** beyond
optional nearest-neighbour upscaling for display — copy the PNG as-is.

---

## 7. Verification before calling this done

1. **Unit**: resolve `helianthus` and `fermento` -> assert the resolved texture path ends
   in `garden/helianthus.png` / `garden/fermento.png`, **not** anything paper-related.
2. **Pixel assertion**: load the resolved Helianthus PNG, assert it is not predominantly
   white/greyscale (guards against a paper regression). Helianthus is gold/brown
   (~`(186,139,2)`), Fermento red/pink (~`(192,114,121)`).
3. **Coverage**: report how many of the 4087 non-skull items now resolve via tier 2.
   Expect roughly 1000+ (the pack has 1092 item entries), not the previous 836 "improved".
4. **Branch coverage**: assert at least one item of each complex type resolves —
   `great_spook_staff` (select), `bingo_lava_rod` (condition), `atomsplit_katana`
   (range_dispatch), `titanium_drill_dr_x555` (composite), `broken_bow` (nested).
5. **Visual**: open the Helianthus Chestplate recipe in the app and confirm real coloured
   icons, no white diamonds.

---

## 8. Pack updates

Two snapshots 3 days apart differed by exactly one new item (`anthill`); all other files
byte-identical. The pack is stable between game updates. Re-check on the existing daily
NEU-REPO sync cadence. Do not poll more often.

---

## 9. NEU-id vs. pack-basename mismatches found (post-M4)

Same class of gap as `TITANIUM_DRILL_3` / `titanium_drill_dr_x555` in §1/§4 above, checked
for here as requested (`docs/POST_M4_FIXES.md` §1) against the real cached pack, not
assumed. Both directions of mismatch occur — sometimes NEU's id is the more specific one,
sometimes the pack's basename is:

| NEU-REPO item id | Display name | Pack basename (category) |
|---|---|---|
| `ARACHNE_KEEPER_FRAGMENT` | Arachne's Calling | `arachnes_calling` (`combat_1`) |
| `TITANIUM_FUEL_TANK` | Titanium-Infused Fuel Tank | `titanium_infused_fuel_tank` (`uncategorized`) |
| `MITHRIL_FUEL_TANK` | Mithril-Infused Fuel Tank | `mithril_infused_fuel_tank` (`uncategorized`) |
| `AMALGAMATED_CRIMSONITE_NEW` | Amalgamated Crimsonite | `amalgamated_crimsonite` (`slayer/blaze/tokens`) — the older sibling id `AMALGAMATED_CRIMSONITE` already matches this basename exactly and resolves correctly; `_NEW` doesn't have its own pack entry |

Each of these currently falls through to the vanilla tier (a generic material icon, not the
item's real look). Confirmed directly against the real cached pack
(`ZipArchive` listing + `unzip -l`), not guessed by string similarity: for each row, the
*only* plausible pack entry for that display name was searched for and found under a
different basename/category than the NEU id would predict; no other candidate entry
existed for the same display name. `GEMSTONE_FUEL_TANK` and `PERFECTLY_CUT_FUEL_TANK` were
checked as a control — their NEU ids already match the pack's basename exactly and both
resolve via `hypixel_pack` today, confirming the mismatch is specific to the rows above,
not a systemic naming-convention difference across every fuel tank.

**Superseded.** This section originally concluded a hardcoded per-item alias table was the
only way to act on this — that turned out to be wrong. `docs/ICON_AUDIT_FINDINGS.md` §3
found all four rows above (plus 218 more) share one real root cause: each item's own nbttag
`ItemModel` data-component already names the pack's exact basename directly
(`ItemModel:"hypixel_skyblock:item/combat_1/arachnes_calling"` for `ARACHNE_KEEPER_FRAGMENT`,
etc.) — a general, cheap rule after all, just one the resolver wasn't reading for this
purpose yet. Fixed in `resolve_icon`/`resolve_hypixel_pack_png_by_item_model`: when
`ItemModel` is itself `hypixel_skyblock:`-namespaced, it's resolved directly against the
pack — tried *before* the `item_id`-basename index, not merely as a fallback when the index
misses, since the same signal also disambiguates the §4 opal-gem basename collision (the
index there doesn't miss, it just silently keeps the wrong of two colliding entries). No
alias table exists or is needed; the four rows above now resolve correctly like any other
`hypixel_pack`-tier item. See `docs/SPEC.md` §3.6/§9 and §10 row #19 for the shipped fix.
