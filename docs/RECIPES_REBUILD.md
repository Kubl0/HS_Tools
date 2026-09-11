# Recipe subsystem — rebuild spec

Supersedes the current `recipe.rs` / `services/craft.rs` / `RecipePanel.tsx` design.

Every number below was measured directly against a fresh clone of NEU-REPO
(8820 item files), not inferred.

---

## 1. Why the current design fails

### Root cause A — the singular `recipe` key has no `type` field

NEU-REPO uses **two different, incompatible shapes**:

```jsonc
// Shape 1: singular "recipe" — 2007 items. NOTE: no "type" field.
"recipe": {
  "A1":"", "A2":"", "A3":"",
  "B1":"", "B2":"ENCHANTED_PAPER:16", "B3":"ENCHANTED_PAPER:16",
  "C1":"", "C2":"ENCHANTED_PAPER:16", "C3":"FINE_AMBER_GEM:16",
  "count": 1                       // optional, present on 159
}

// Shape 2: plural "recipes" — 1387 items, array of typed objects
"recipes": [ { "type":"crafting", "A1":"...", ..., "overrideOutputId":"X" } ]
```

**All 2007 singular-`recipe` items are implicitly crafting recipes and carry no
`type` field at all.** Any parser that keys off `type == "crafting"`, or that only reads
the `recipes` array, silently renders nothing for them. Only 6 items have both keys.

This is the primary cause of "many items show no crafting."

### Root cause B — the data is producer-indexed, not product-indexed

A recipe that produces item X does **not** necessarily live in `items/X.json`.

| Measurement | Count |
|---|---|
| Recipe entries whose output == their own filename | 2970 |
| **Recipe entries whose output != their own filename** | **1097** |
| Distinct items obtainable by some recipe | 4448 |
| Items produced from recipes in more than one file | 671 |

Example: `WHEAT` is obtainable from `FARM_MERCHANT_NPC.json`,
`WINDMILL_OPERATOR_NPC.json`, and `WHEAT.json`. `CARROT_ITEM` additionally from
`ZOMBIE_MONSTER.json` (a mob drop).

Looking up "how do I get X" by reading `items/X.json` misses **1097 recipe entries**.

### Not a bug: 61.6% of items genuinely have no recipe

5432 of 8820 items have neither key. For these, an empty recipe view is **correct** —
they are mob-only drops, event items, or otherwise unobtainable by recipe. The UI must
say so explicitly rather than rendering a blank panel that looks broken.

---

## 2. The five recipe shapes, exactly

Output-field varies per type. This table is the parser contract.

| Type | Where inputs live | Where the output is named | Extra |
|---|---|---|---|
| *(singular `recipe`, no type)* | `A1`–`C3` slots | the file's own stem | `count` |
| `crafting` | `A1`–`C3` slots | `overrideOutputId` else file stem | `count` |
| `forge` | `inputs: ["ID:qty", ...]` | `overrideOutputId` else file stem | `count`, `duration` (secs) |
| `trade` | `cost: "ID:qty"` (string) | `result` | — |
| `npc_shop` | `cost: ["ID:qty", ...]` (array) | `result` (may carry `:qty`) | — |
| `katgrade` | `input`, `items[]`, `coins` | `output` | `time` |
| `drops` | — (not a recipe) | each `drops[].id` | `chance`, mob metadata |

Notes that will bite otherwise:

- `trade.cost` is a **string**; `npc_shop.cost` is an **array**. Different shapes, same concept.
- Ingredient refs are `"ITEM_ID:quantity"`; quantity may be absent (means 1).
- `SKYBLOCK_COIN:7` appears as an ingredient — coins are an item id, handle as currency.
- Pet ids carry a tier suffix: `MOSQUITO;4`. The `;` is part of the id, do not split on it.
- `drops` entries live on `*_MONSTER` files and describe mob loot, with `render` and
  `panorama` fields. They are a *source*, not a recipe — index them for "where do I get
  this", never render them as a craft.

---

## 3. Target architecture

The current design reads `items/<id>.json` on demand and parses inline. That cannot
express root cause B. Replace with a **built index**, constructed once per NEU-REPO sync.

### 3.1 Build phase (in `ingest/neu_repo.rs`, after clone/pull)

Walk all 8820 files **once**. For every recipe entry found, in any file, in either key
shape, emit a normalized row keyed by **what it produces**, not where it was found:

```rust
struct NormalizedRecipe {
    output_id:    String,        // resolved per §2 table
    output_count: i32,
    source_type:  RecipeSource,  // Crafting | Forge | Trade | NpcShop | KatGrade | Drop
    source_file:  String,        // provenance: which NEU file this came from
    grid:         Option<[Option<Ingredient>; 9]>,  // Some only for crafting shapes
    inputs:       Vec<Ingredient>,                  // flat list, all types
    coins_cost:   Option<i64>,
    duration_secs: Option<i32>,
    drop_chance:  Option<String>,                   // Drop only
}

struct Ingredient { item_id: String, qty: i32, slot: Option<&'static str> }
```

Write two tables:

```sql
recipes(
  id INTEGER PRIMARY KEY,
  output_id TEXT NOT NULL,
  output_count INTEGER NOT NULL DEFAULT 1,
  source_type TEXT NOT NULL,
  source_file TEXT NOT NULL,
  grid_json TEXT,              -- NULL for non-crafting
  inputs_json TEXT NOT NULL,
  coins_cost INTEGER,
  duration_secs INTEGER,
  drop_chance TEXT
);
CREATE INDEX idx_recipes_output ON recipes(output_id);

recipe_ingredients(       -- the reverse index, derived from inputs_json
  recipe_id INTEGER NOT NULL,
  ingredient_id TEXT NOT NULL,
  PRIMARY KEY(recipe_id, ingredient_id)
);
CREATE INDEX idx_ringr_ingredient ON recipe_ingredients(ingredient_id);
```

Both rebuilt from scratch on each sync (same pattern as the existing `recipe_uses`).

**Grid preservation:** for crafting shapes, keep one entry per occupied cell with its
`slot` tag. Never merge duplicate item ids across cells — the grid view needs the actual
layout (5 separate redstone cells, not one row of 160). Enforce with a debug assertion
that a crafting grid never exceeds 9 occupied cells.

### 3.2 Query phase (`services/craft.rs`)

```rust
get_recipes(item_id) -> Vec<NormalizedRecipe>   // ALL ways to obtain it, any source type
get_recipe_tree(item_id, depth) -> RecipeTree   // recursive, cheapest route per node
get_recipe_uses(item_id) -> Vec<ItemSummary>    // reverse: what consumes this
```

`get_recipes` is a single indexed lookup on `recipes.output_id` — it returns routes from
NPC files, mob files, and the item's own file uniformly, which is the whole point.

Route ranking: cheapest first, by resolved input cost
(bazaar → lowest BIN → sale median → NPC), as today. Drops rank last always — a drop
chance is not a purchase cost and must never be compared as one.

---

## 4. UI contract

The panel must distinguish three states explicitly. The current design conflates the
second and third, which is why "nothing shows" reads as broken.

| State | Condition | Render |
|---|---|---|
| **Has crafting route** | ≥1 route with a `grid` | 3x3 grid (per existing spec), route picker if >1 |
| **Obtainable, not craftable** | routes exist, none with a grid | Source list: "Buy from Farm Merchant — 7 coins", "Forge — 20h", "Drops from Glacite Walker (0.5%)" |
| **Not obtainable by recipe** | zero routes | Explicit message: *"No known recipe — this item is obtained through gameplay."* Never a blank panel. |

Grid rules unchanged from the existing M2b spec: grid only for the focused item's own
crafting route; nested ingredients expanded inline stay list-form; non-crafting routes
never get a grid.

Show `source_file` provenance on non-obvious routes (an NPC or mob name) so the user
knows *where* to go, which is the actual question behind "how do I get this".

---

## 5. Migration

1. New migration `000N_recipes_rebuild.sql` — create `recipes` + `recipe_ingredients`.
   Drop the old `recipe_uses` table in the same migration (it is fully superseded).
2. Rewrite `recipe.rs` as a pure normalizer: input = one NEU item JSON + its stem,
   output = `Vec<NormalizedRecipe>`. No DB access, no cost logic — pure and unit-testable.
3. `ingest/neu_repo.rs` calls it across all files and bulk-inserts in one transaction.
4. `services/craft.rs` rewritten against the new tables.
5. Frontend: add the three-state handling from §4.

---

## 6. Acceptance criteria

Do not call this done until all pass:

1. **Coverage**: `SELECT COUNT(DISTINCT output_id) FROM recipes` returns **4448**.
   A materially lower number means recipe shapes are being dropped.
2. **Singular-key regression guard**: `AMBER_POWER_SCROLL` (singular `recipe`, no `type`)
   resolves to a crafting grid. This is the case the old parser missed.
3. **Cross-file lookup**: `get_recipes("WHEAT")` returns routes sourced from
   `FARM_MERCHANT_NPC`, `WINDMILL_OPERATOR_NPC`, **and** `WHEAT` — three distinct files.
4. **Every type renders**: one asserted example each — crafting (`LARGE_FORAGING_SACK`),
   forge (`PERFECT_JADE_GEM`), katgrade (`MOSQUITO;4`), trade (`CROOKED_ARTIFACT`),
   npc_shop (`WHEAT` via merchant), drops (`GLACITE_JEWEL` from `ICE_WALKER_MONSTER`).
5. **Pet id integrity**: `MOSQUITO;4` round-trips with the `;4` intact.
6. **Empty state**: an item with no recipe renders the explicit §4 message, not a blank.
7. **Grid integrity**: an item with a repeated ingredient across cells shows one cell per
   occuprence, not a merged row.
8. **No orphan cost comparison**: a drop route never ranks above a purchasable route.

---

## 7. Explicitly out of scope

- Do not fetch from any third-party API. NEU-REPO is already cloned locally and contains
  everything above.
- Do not touch the icon pipeline (`docs/ICON_PIPELINE.md`) — separate subsystem, working.
- Mob `render`/`panorama` fields are for 3D mob previews; ignore them entirely.
