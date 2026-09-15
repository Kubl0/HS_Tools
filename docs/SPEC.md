# SkyBlock Companion — Build Spec

Handoff document for Claude Code. Read fully before writing code.

Working name: `sbc`. Desktop companion app for Hypixel SkyBlock. Local-first, read-only,
no hosted backend, user supplies their own API keys.

---

## 0. Ground rules

1. **The AI never invents numbers.** Every quantitative claim in chat comes from a tool call
   that reads the local DB. If the DB has no data, the tool returns an explicit "no data"
   result and the model says so.
2. **UI never touches the network.** Pollers write to SQLite; the UI reads SQLite. A user
   clicking around can never trigger a rate limit.
3. **Separation of layers is load-bearing.** `ingest` → `db` → `services` → `surfaces`.
   Services are the single definition of every operation, consumed by both React and the
   AI tool layer. Never let a React component call the Hypixel API directly.
4. **Provenance on everything non-deterministic.** Guide content carries `source_url`,
   `source_date`, `trust_tier`. Displayed in the UI, passed to the model.
5. **Embedded panels are invisible to the AI.** Tool calls cannot reach inside a webview.
   Anything hosted in a `WebviewPanel` (Sky Mutations, etc.) is outside the model's reach
   entirely. The chat must therefore expose `list_external_tools` and be instructed to
   *redirect* — "open the greenhouse planner for that" — rather than answering from memory.
   A model improvising mutation mechanics because it can see a panel exists but not its
   contents is the exact failure this app is built to prevent.
6. **Read-only, ToS-safe.** No automation of gameplay, no interaction with the Minecraft
   client, no credential handling beyond API keys.

---

## 1. Stack

```
Tauri 2                      shell, IPC, keychain, global hotkeys, notifications
├── Rust backend
│   ├── tokio                async pollers
│   ├── reqwest              HTTP, with governor-based rate limiting
│   ├── rusqlite (bundled)   SQLite, WAL mode
│   ├── serde / serde_json   API deserialization
│   ├── fastnbt + flate2     inventory NBT decoding (M4)
│   └── tracing              structured logs to file
└── Frontend (Vite)
    ├── React 19 + TypeScript (strict)
    ├── Tailwind + shadcn/ui
    ├── TanStack Query       all service reads
    ├── Zustand              active section, palette nav-targets, settings UI state
    ├── react-resizable-panels  internal split only: Bazaar's own list/chart,
    │                          and the Recipes+Bazaar / Forge+Bazaar split
    │                          views (M3.5 Stage 2) -- no longer the top-level
    │                          shell, which is a sidebar (§8 M3.5)
    ├── cmdk                 command palette
    ├── Recharts             price history
    └── @anthropic-ai/sdk    chat (M5)
```

Rust edition 2021, MSRV current stable. Node 20+, pnpm.

---

## 2. Repository layout

```
sbc/
├── src-tauri/
│   ├── src/
│   │   ├── main.rs
│   │   ├── db/
│   │   │   ├── mod.rs           pool, WAL setup
│   │   │   ├── migrations/      NNNN_name.sql, embedded via include_str! into an
│   │   │   │                    ordered array in mod.rs and applied in order —
│   │   │   │                    not read from disk at runtime
│   │   │   └── queries.rs
│   │   ├── ingest/
│   │   │   ├── mod.rs           scheduler, shared rate limiter
│   │   │   ├── hypixel.rs       bazaar, auctions, auctions_ended, resources
│   │   │   ├── coflnet.rs       AH history, lowest BIN
│   │   │   ├── neu_repo.rs      git clone/pull + JSON parse
│   │   │   └── wiki.rs          MediaWiki search + parse
│   │   ├── services/            <- the contract. one file per domain.
│   │   │   ├── bazaar.rs
│   │   │   ├── auctions.rs
│   │   │   ├── items.rs
│   │   │   ├── craft.rs
│   │   │   ├── profile.rs
│   │   │   ├── wiki.rs
│   │   │   └── guides.rs
│   │   ├── commands.rs          #[tauri::command] thin wrappers over services
│   │   ├── nbt.rs
│   │   └── settings.rs          keychain-backed
│   └── tauri.conf.json
├── src/
│   ├── main.tsx
│   ├── app/                     Sidebar.tsx + SectionOutlet.tsx (sidebar shell,
│   │                            M3.5 Stage 2 -- one section fills the window;
│   │                            replaced the M0 always-visible panel grid),
│   │                            panelRegistry.tsx, hotkeys
│   ├── panels/                  one folder per panel type
│   │   ├── bazaar/
│   │   ├── auctions/
│   │   ├── craft/
│   │   ├── wiki/
│   │   ├── profile/
│   │   └── chat/
│   ├── palette/                 cmdk commands
│   ├── services/                generated TS bindings -> invoke()
│   ├── ai/
│   │   ├── tools.ts             tool schemas, 1:1 with services
│   │   └── client.ts
│   └── lib/
└── docs/
    └── SPEC.md
```

Use `tauri-specta` (or equivalent) to generate TypeScript types from Rust command
signatures. Hand-maintained duplicate types will drift; do not do that.

---

## 3. Data sources — exact behaviour

### 3.1 Hypixel API (`https://api.hypixel.net`)

**Keyless** (no auth header): `/v2/skyblock/bazaar`, `/v2/skyblock/auctions`,
`/v2/skyblock/auctions_ended`, `/v2/skyblock/firesales`, `/v2/resources/*`.

**Keyed** (Developer Dashboard key): `/v2/skyblock/profiles`, `/v2/player`, `/v2/guild`,
`/v2/skyblock/museum`, `/v2/skyblock/garden`.

Behaviour:
- Bazaar refreshes roughly every 60s server-side and is Cloudflare-cached. Poll at 60s.
  Polling faster returns identical bytes and wastes nothing but goodwill.
- `/skyblock/auctions` is paginated; expect 70+ pages. Page 0 returns `totalPages` and
  `lastUpdated`. Walk pages **sequentially**. Full sweep every 5 minutes; skip the sweep
  entirely if `lastUpdated` is unchanged from the previous sweep.
- `/skyblock/auctions_ended` is a rolling 60s window of completed sales. Poll every 60s
  and append — this is how you build real sale-price history rather than listing prices.
  Missing a poll loses that window permanently.
- Respect `RateLimit-Remaining` / `RateLimit-Reset` response headers on keyed endpoints.
  Back off on 429 with exponential delay, log it, never hammer.
- Profile data depends on the player's in-game API settings. Fields can be absent per
  player. Model every optional field as `Option<T>` and surface "player has this disabled"
  in the UI rather than rendering zeros.

### 3.2 Coflnet (`https://sky.coflnet.com`)

- Rate limits: ~30 requests / 10s **and** ~100 / minute, enforced in parallel — a burst of
  31 inside 10s is rejected even when under the minute budget. Requests must be
  **sequential**, target ~1/s for detailed endpoints. Prefer aggregate/export endpoints
  over walking detailed ones.
- Auth via `Authorization: Bearer <token>` if the user supplies one; some historical
  ranges need a paid tier. Degrade gracefully without a token.
- Use for: AH price history charts, lowest-BIN lookups, item price aggregates.
- Treat as **optional** — the app must be fully functional with Coflnet disabled.

### 3.3 NEU-REPO

`github.com/NotEnoughUpdates/NotEnoughUpdates-REPO` — JSON for items, recipes, NPC prices.
Shallow-clone into app data dir on first run, `git pull` on a daily check. Parse
`items/*.json` into the `items` table. This is the item database; do not scrape it from
elsewhere.

### 3.4 Wiki

Official `wiki.hypixel.net` was shut down in July 2026 and Hypixel declined to endorse a
successor. Use community wikis, both MediaWiki:

- `https://hypixel-skyblock.fandom.com/api.php`
- `https://hypixelskyblock.minecraft.wiki/api.php`

Search: `action=query&list=search&srsearch=<q>&format=json`
Article: `action=parse&page=<title>&prop=text&format=json`

Sanitize returned HTML (DOMPurify), rewrite internal links to open in-panel, strip
Fandom chrome/ads. Cache article HTML in SQLite with a TTL of 7 days.

Set a descriptive `User-Agent` on every outbound request:
`sbc/0.1 (+github.com/<user>/sbc)`.

### 3.5 Sky Mutations (`https://skymutations.eu`)

Community tool by `palmaner` covering the Mutations system: mutation tree calculator,
automated greenhouse layout solver, global growth cycle timer, live bazaar costs.

**Constraint:** it is a client-side SPA. Every route (`/`, `/calculator`, `/greenhouse`)
serves the same shell; there is no JSON API, no documented endpoints, and no stated licence
for the underlying mutation dataset. The site is ad-supported.

**Integration approach — in order of preference:**

1. **Embed as a webview panel (do this).** Tauri can host an external URL in a panel. The
   site loads exactly as intended, ads intact, developer supported, zero maintenance on
   your side when they update. Add deep links from the palette: `mut`, `greenhouse`,
   `mutcalc`. This is a one-day task and gets the goal — one app, no browser tabs.
2. **Ask before extracting.** If you later want the mutation data queryable by the AI,
   contact palmaner (ko-fi link on the site) and ask whether a data dump or endpoint is
   acceptable. Do not scrape a hand-curated dataset out of someone's bundle uninvited.
3. **Build your own solver (optional, later).** Greenhouse layout is a constrained
   placement problem and would be genuinely enjoyable Rust — but it is a *parallel*
   implementation, not a shortcut, and you'd own its correctness forever. Only worth it if
   you want AI tool access to mutation planning badly enough to maintain it.

**Caveat to note:** their External Resources still link `wiki.hypixel.net`, which shut down
in July 2026. Minor, but a hint that not everything on the site is actively maintained —
sanity-check mutation data against the game before acting on large investments.

### 3.6 Item icons

Three tiers, tried in this order, each falling through to the next — all resolved by
`ingest::icons` after NEU-REPO sync, **never polled, never fetched on the UI's behalf** (see
§0 rule 2):

1. **Custom-textured items** (pets, hats, reforge stones, ...): identified by a `SkullOwner`
   player-head texture embedded in the item's `nbttag` SNBT blob. The referenced skin PNG is
   fetched **once** from `https://textures.minecraft.net/texture/<hash>`, cropped to the 8x8
   face (+ hat-layer overlay), and cached — the full skin is never stored. No documented rate
   limit; poll at ~3 req/s regardless, and only for items missing from the cache.
2. **Hypixel's own SkyBlock resource pack** (the one the server pushes on join): covers
   ~1000 items with their actual in-game look, closer to correct than the vanilla fallback for
   anything reskinned via `CustomModelData`/modern item-model components. Read from the
   *user's own* cached copy, identified by matching `pack.mcmeta`'s `description` field against
   known Hypixel naming (confirmed against two real snapshots — see the coverage note below).
   Auto-discovered (`find_hypixel_pack`), checking in order:
   - The standard vanilla `.minecraft/server-resource-packs/<sha1>` (no `.zip` extension —
     confirmed empirically, see the §9 gotcha). **Still unconfirmed populated on real
     hardware** — this is Mojang's documented convention, not something seen working end to
     end here.
   - Lunar Client's per-profile download cache,
     `~/.lunarclient/profiles/<profile>/downloads/<id>/<sha1>` — **confirmed working against a
     real install**: `downloads/log.json` (an NDJSON audit log of every download, with `url`,
     `hash`, and `id`) is checked first for the most recent line whose `url` mentions
     `resourcepacks.hypixel.net`, falling back to opening every cached file as a zip if the log
     is missing or has no match. Untested on macOS/Linux Lunar installs, and untested against
     any other launcher (Prism, MultiMC, CurseForge, ...).
   Resolved by walking the pack's item-definition (`assets/hypixel_skyblock/items/item/**/*.json`)
   → model (`.../models/**/*.json`) → texture (`.../textures/**/*.png`) chain via
   `resolve_model_refs`, which implements the exact algorithm in `docs/ICON_PIPELINE.md` §3 and
   **never reads a model's `parent` field** — only `textures.layer0` (or, for a `composite`
   node, every layer's `layer0`, blended together in order). Branching nodes each pick one
   fixed, deterministic case rather than live render state: `select` checks
   `property == "minecraft:display_context"` before scanning `cases` for a `"gui"` entry (the
   static inventory-icon context), falling back to `fallback` if none matches; `condition`
   always takes `on_false` (every real condition property in the pack — `selected`,
   `using_item`, a bow's `cast` state, `keybind_down` — is false for an item sitting in an
   inventory slot); `range_dispatch` takes `fallback` if present, else the entry with the
   *smallest* threshold (never just the first array element); `composite` resolves and
   composites **every** layer in `models`, not only the first. See `resolve_model_refs`'s doc
   comment for the full branch table and for its read-only cross-check against an independent
   third-party renderer (SkyCryptWebsite's, AGPLv3/unlicensed — never copied or ported, used
   only to confirm this algorithm agrees with real simulated render-context evaluation for
   every branch actually present in the pack, and that `parent` is never used for icon
   selection there either). Re-discovered fresh once per NEU-REPO sync (startup, then
   daily) rather than cached across runs — cheap, since the pack is confirmed stable
   session-to-session (two real copies 3 days apart differed by exactly one new item,
   otherwise byte-identical), and it's what makes this "poll on an interval" without any
   separate scheduling mechanism.
   **Coverage measured against real data** (8818 NEU-REPO items, a real pack snapshot, a real
   vanilla jar; skull-tier items excluded since this tier never reaches them): of the 4087
   non-skull items, 16 newly resolve that the vanilla jar can't, and 820 resolve via *both* —
   for those, the pack now wins, replacing a generic/mismatched vanilla icon with the item's
   actual SkyBlock texture. Worth the complexity. That 836 total held exactly after clearing and
   re-running the backfill against the current `resolve_model_refs` — no regression.
   **On whether the rewrite changed any live item's actual output: not established, and this
   doc previously overclaimed it.** 106 of the pack's item entries have a model that branches
   at all (`select`/`condition`/`range_dispatch`/`composite` — a structural count from
   `docs/ICON_PIPELINE.md`'s own measurement, not a count of items whose resolved texture
   changed). Byte-for-byte, against the real pack, for the three real production items used as
   this algorithm's canonical branch examples (`GREAT_SPOOK_STAFF` — select,
   `BINGO_LAVA_ROD` — condition, `ATOMSPLIT_KATANA` — range_dispatch): the icon cached before
   this fix's own verification pass, and the one freshly produced by the current code after
   clearing and re-backfilling, are identical — and both are an exact byte match for the
   *correct* texture (confirmed by also reading the *incorrect* alternative straight out of the
   pack and confirming it's a different file). All three were already right going into this
   check. There is no surviving pre-rewrite build to diff against (never committed, no git
   history), so it's not possible to confirm the rewrite changed real output for *any* live
   item, as opposed to only changing behavior for hypothetical shapes covered by synthetic unit
   tests. Treat "this fixes real icons, not just synthetic test cases" as unconfirmed, not
   false — `resolve_model_refs` is still independently correct against real pack ground truth
   (see the byte-match above and the SkyCrypt-Backend-Renderer cross-check), it just hasn't been
   shown to have changed anything a user would have seen with the old code.
   **A fourth branch type, `composite`, currently has zero reachable live items at all** — not
   a resolver bug, a separate item-id mismatch: the pack's item-definition files are indexed by
   filename stem (e.g. `titanium_drill_dr_x555`), but NEU-REPO's internal id for that item is
   `TITANIUM_DRILL_3` — an unrelated internal id with no naming relationship to the pack's own
   name, and the lookup (`resolve_hypixel_pack_texture_paths`) is a direct
   `item_id.to_lowercase()` match with no alias table. A from-scratch scan of every id present
   in both the real `items` table and the real pack (846 overlapping ids) found **zero** whose
   model chain reaches a `composite` node — so today, no real SkyBlock item benefits from that
   branch, regardless of how correct its handling is. Composite handling is still verified
   correct against real pack assets: manually resolving and alpha-compositing
   `titanium_drill_dr_x555`'s two real layers (head + handle, by the pack's own name, bypassing
   the id mismatch) produces a coherent combined drill icon, matching what the code's
   `resolve_hypixel_pack_png` does. See the new §9 gotcha on this id-mapping gap.
   **Gap closed** (commit `501a3e7`, pre-M4): items with no `item_icons` row yet are always
   visited (`queries::items_missing_icons`), and rows already resolved at a worse tier
   (`source = 'vanilla'` or `status = 'unavailable'`) are revisited too, via
   `queries::items_below_best_tier` — but only when the Hypixel pack's or vanilla jar's own
   on-disk signature (path+size+mtime, see `resource_signature`) has changed since the last
   backfill, not on every sync (which would re-resolve thousands of permanently-stuck rows
   forever) and not on a per-item retry counter (which would still have to re-run resolution
   to know if anything changed). A code-only change to the resolver itself (no pack/jar file
   changed) does **not** retrigger this gate — an already-`ready` `vanilla`-sourced row stays
   on its cached result until the pack/jar changes for an unrelated reason, or the row is
   manually cleared from `item_icons`.
3. **Vanilla items** (`itemid` like `"minecraft:redstone"`): the texture is extracted from the
   *user's own* Minecraft client jar (`assets/minecraft/textures/item/<name>.png`, falling back
   to `.../block/<name>.png`), found via the default per-OS install location. **Post-M4 fix:**
   the nbttag's `ItemModel` data-component override (`extract_vanilla_model_name`) is tried
   before `itemid` when present — `itemid` frequently names a generic carrier item Hypixel
   reskins client-side (`"paper"` for most cosmetic reskins, occasionally a removed
   pre-flattening name like `ENCHANTED_SUGAR_CANE`'s `"minecraft:reeds"`), while `ItemModel` is
   the field the game itself uses to pick the real look — a scan of the 2,510 items resolved via
   this tier found 76 where the two disagree, the large majority `itemid: "paper"` masking a real
   vanilla item. Falls back to `itemid` when `ItemModel` is absent or its texture isn't found, so
   this is strictly additive. Nothing Mojang-derived is bundled in this repo or fetched from a
   third party — it only ever reads assets the user already holds a license to. No local install
   found → vanilla icons stay unavailable; there's no bundled fallback sprite set (see §10 #11).
   Per the revisit-gate note just above, this fix only self-heals rows that are currently
   `unavailable` (or not yet attempted) on the next backfill — an already-`ready` `vanilla` row
   from before this fix (all 76 found, plus any not yet surfaced) stays on its old, possibly
   wrong icon until the pack/jar signature changes or the row is cleared by hand.

Every outcome — including "no icon available" — is recorded in `item_icons` so a later sync
never re-attempts a permanently-unresolvable item. Known gap: neither the pack nor the vanilla
jar can reproduce *dynamic* model state (a bow mid-draw, an animated drill head) — both
resolve to one representative variant, not the exact live state. A smaller residual gap:
~750 non-skull items resolve via neither tier and just show no icon.

**`ItemModel` prefix bug, found and fixed** (post-audit, `docs/ICON_AUDIT_FINDINGS.md`):
a full-sweep diagnostic (never run before — every prior icon fix was reported-item-driven)
found `extract_vanilla_model_name` was discarding any nbttag `ItemModel` value that wasn't
`minecraft:`-namespaced, including the 1048 real items where it's `hypixel_skyblock:`-
namespaced instead — a direct reference into the very pack tier 2 already reads, and a more
authoritative signal than the `item_id`-basename index whenever the two disagree. For 227
items the index either missed entirely (222 — the §9 `TITANIUM_DRILL_3`/`ARACHNE_KEEPER_FRAGMENT`
id-mismatch gotcha and its siblings, now understood as instances of this one bug, not a
naming problem) or hit the wrong side of a basename collision (5 — the opal-gem tiers, §4).
Fixed by trying `ItemModel` directly against the pack first, when it's
`hypixel_skyblock:`-namespaced — as an item-definition path first (covers `composite`
items, e.g. the drills/daggers among the 222), falling back to a direct model path — before
the `item_id`-basename index, not merely as a fallback when the index returns nothing,
since the opal-gem collision case needs to *override* a wrong index hit, not fill a gap.
**Verified against real data**, not just synthetic tests (`cargo test` still doesn't run on
this machine, §9): re-resolved all 227 affected item ids through the real production
`resolve_icon` against the real cached pack/jar/DB (temporary `src/bin/verify_icon_fix.rs`,
same convention as other temp verify bins here, deleted after use) and confirmed both the
`status`/`source` move and, for a sample including all 5 opal-gem rows, that the resolved
PNG bytes now match the pack's own correct texture file, not just "some `hypixel_pack` row
exists." Coverage moved from 836/2819/439 (`hypixel_pack`/`vanilla`/`unavailable`, §10 #14)
to **1058/2602/434** — exactly +222/−217/−5, matching the audit's prediction with no
surprises. No alias table was needed or built; see the superseded note in
`docs/ICON_PIPELINE.md` §9.

---

## 4. Database schema (starting point)

```sql
-- items (from NEU-REPO)
items(id TEXT PK, name TEXT, tier TEXT, category TEXT,
      npc_sell REAL, recipe_json TEXT, raw_json TEXT, updated_at INTEGER);

-- recipe index (RECIPES_REBUILD.md), keyed by what each entry *produces*
-- rather than which NEU-REPO file it was found in — a recipe's output_id
-- need not match its source_file (RECIPES_REBUILD.md §1 root cause B).
-- Rebuilt from scratch on every NEU-REPO sync.
recipes(id INTEGER PK, output_id TEXT, output_count INTEGER,
      source_type TEXT, source_file TEXT, grid_json TEXT, inputs_json TEXT,
      coins_cost INTEGER, duration_secs INTEGER, drop_chance TEXT);
CREATE INDEX idx_recipes_output ON recipes(output_id);

-- reverse index, derived from inputs_json at insert time: which recipes
-- consume a given ingredient.
recipe_ingredients(recipe_id INTEGER, ingredient_id TEXT,
      PRIMARY KEY(recipe_id, ingredient_id));
CREATE INDEX idx_ringr_ingredient ON recipe_ingredients(ingredient_id);

-- icon cache index (§3.6). icon_path is an absolute filesystem path under
-- <app_data_dir>/icons/, NULL when status = 'unavailable'. The files
-- themselves live on disk, not as DB blobs, so they can be served straight
-- to the frontend via Tauri's asset protocol (convertFileSrc) with no IPC
-- round-trip for the bytes.
item_icons(item_id TEXT PK, status TEXT, source TEXT,
      icon_path TEXT, fetched_at INTEGER);

-- bazaar snapshots, one row per product per poll
bazaar_snapshots(product_id TEXT, ts INTEGER,
      buy_price REAL, sell_price REAL, buy_volume INTEGER, sell_volume INTEGER,
      buy_orders INTEGER, sell_orders INTEGER, buy_moving_week INTEGER,
      sell_moving_week INTEGER,
      PRIMARY KEY(product_id, ts));
CREATE INDEX idx_bz_product_ts ON bazaar_snapshots(product_id, ts DESC);

-- rolled-up candles, computed by a nightly job
bazaar_candles(product_id TEXT, bucket INTEGER, interval TEXT,
      open REAL, high REAL, low REAL, close REAL, volume INTEGER,
      PRIMARY KEY(product_id, interval, bucket));

-- completed sales from auctions_ended
auction_sales(uuid TEXT PK, item_id TEXT, ts INTEGER, price REAL,
      bin INTEGER, count INTEGER, item_name TEXT, tier TEXT, attributes_json TEXT);
CREATE INDEX idx_sales_item_ts ON auction_sales(item_id, ts DESC);

-- current active BIN listings, replaced each sweep
active_bins(uuid TEXT PK, item_id TEXT, price REAL, count INTEGER,
      ends_at INTEGER, item_name TEXT, attributes_json TEXT, swept_at INTEGER);

profiles(profile_id TEXT, player_uuid TEXT, ign TEXT, cute_name TEXT,
      data_json TEXT, networth REAL, fetched_at INTEGER,
      PRIMARY KEY(profile_id, player_uuid));

-- forge recipes: inputs, output, base duration. Structure (inputs/output/
-- count) comes from NEU-REPO's own forge recipes; base_duration_secs and
-- unlock_hotm come from a checked-in config (src-tauri/config/
-- forge_recipes.json), source+verified_at per row -- see docs/FORGE_DATA.md.
-- hotm_note added beyond this sketch: real forge recipes gate on more than
-- a bare HotM level (a collection tier, an NPC/quest requirement).
forge_recipes(id TEXT PK, output_item TEXT, output_count INTEGER,
      inputs_json TEXT, base_duration_secs INTEGER, unlock_hotm INTEGER,
      hotm_note TEXT, source TEXT, verified_at INTEGER);

-- user timers, both manual and forge-slot derived
timers(id INTEGER PK, label TEXT, kind TEXT,
      started_at INTEGER, target_at INTEGER, repeat_secs INTEGER,
      notify INTEGER, active INTEGER, meta_json TEXT);

-- recurring SkyBlock calendar events, rules not instances
calendar_events(id TEXT PK, name TEXT, rule_json TEXT,
      notify_lead_secs INTEGER, enabled INTEGER, verified_at INTEGER);

-- cached per-item valuations, invalidated when the price epoch advances
item_valuations(item_hash TEXT, price_epoch INTEGER,
      base REAL, total REAL, breakdown_json TEXT, unpriced_json TEXT,
      computed_at INTEGER,
      PRIMARY KEY(item_hash, price_epoch));

wiki_cache(source TEXT, title TEXT, html TEXT, fetched_at INTEGER,
      PRIMARY KEY(source, title));

-- guide corpus (M6)
guides(id INTEGER PK, source_url TEXT, title TEXT, source_date INTEGER,
      trust_tier INTEGER, game_version TEXT, ingested_at INTEGER);
guide_chunks(id INTEGER PK, guide_id INTEGER, chunk_index INTEGER,
      text TEXT, embedding BLOB);

notes(id INTEGER PK, title TEXT, body TEXT, tags TEXT,
      created_at INTEGER, updated_at INTEGER, embedding BLOB);

alerts(id INTEGER PK, kind TEXT, target TEXT, condition_json TEXT,
      enabled INTEGER, last_fired_at INTEGER);

meta(key TEXT PK, value TEXT);  -- last sweep timestamps, migration version, etc.
```

**Retention:** `bazaar_snapshots` at 60s × ~1900 products grows fast (~2.7M rows/day).
Keep raw snapshots 7 days, roll into `bazaar_candles` (5m / 1h / 1d) nightly, then prune.
Implement the pruning job in M1, not later — retrofitting it means a 20GB database first.

---

## 5. Service layer contract

Each of these becomes both a `#[tauri::command]` and an AI tool. Signatures are the spec;
adjust types as needed but keep names stable.

```rust
// bazaar
get_bazaar_product(product_id) -> BazaarQuote            // latest snapshot
search_bazaar(query, limit) -> Vec<BazaarQuote>
get_bazaar_history(product_id, interval, from, to) -> Vec<Candle>
get_bazaar_spreads(min_volume, limit) -> Vec<SpreadRow>  // flip candidates

// auctions
get_lowest_bin(item_id) -> Option<PriceQuote>
get_sale_history(item_id, days) -> Vec<Sale>
get_auction_stats(item_id, days) -> AuctionStats         // median, p25, p75, count
// search_active_bins(query, limit) -> Vec<ActiveBinRef> also exists (added
// during M2a, not in this original table) -- the Auction House panel
// (post-M4 §6) reuses it as-is for its own browse/search list. No new
// service was needed for that panel; all four calls above already existed
// and simply had no UI surface before it.

// items
search_items(query, limit) -> Vec<ItemSummary>
get_item(item_id) -> ItemDetail                          // incl. recipe

// craft
get_craft_cost(item_id, depth) -> CraftBreakdown         // recursive, cheapest source
                                                          // per ingredient (bz vs BIN vs npc)
compare_craft_vs_buy(item_id) -> CraftVerdict
get_recipe_tree(item_id, depth) -> RecipeTree             // structure + costs, collapsible
get_recipe_uses(item_id) -> Vec<ItemSummary>             // reverse lookup: what needs this

// forge
list_forge_recipes() -> Vec<ForgeRecipe>
get_forge_profit(recipe_id, quick_forge_level) -> ForgeProfit
rank_forge_profits(quick_forge_level, min_margin) -> Vec<ForgeProfit>  // sorted by coins/hr

// timers & calendar
get_skyblock_time() -> SkyBlockClock                     // year, month, day, hour
list_upcoming_events(within_hours) -> Vec<CalendarEvent>
list_timers() -> Vec<Timer>
create_timer(label, duration_or_target, repeat?, notify?) -> Timer
cancel_timer(id) -> ()

// external tools (see §0 rule 5)
list_external_tools() -> Vec<ExternalTool>               // name, what it does, when to use

// valuation  <- the centrepiece of M4
value_item(item_nbt_or_ref) -> ItemValuation       // base + per-modifier breakdown
value_item_by_uuid(auction_uuid) -> ItemValuation
compare_upgrade(from_item, to_item) -> UpgradeVerdict  // cost delta + stat delta

// profile
get_profile(ign, profile_name?) -> ProfileSummary
list_profiles(ign) -> Vec<ProfileRef>
value_inventory(ign, profile_name?) -> Vec<ItemValuation>   // per-item, sorted by value
get_total_networth(ign, profile_name?) -> NetworthBreakdown  // OPTIONAL, sidecar, M6

// knowledge
search_wiki(query, limit) -> Vec<WikiHit>
get_wiki_article(source, title) -> WikiArticle
search_guides(query, limit) -> Vec<GuideChunk>           // M6, incl. provenance
search_notes(query, limit) -> Vec<Note>
```

Every return type carries a `data_age_seconds` field. The UI shows it as a staleness badge;
the AI is instructed to mention it when data is older than 10 minutes.

---

## 6. AI chat design (M5)

**Multi-provider, local-first by default** — revised mid-M5 from the original single-provider
(Anthropic-only) design; see §10 "AI provider default" for the reasoning. Three providers behind
one `ChatProvider` interface (`src/ai/client.ts`) and one Rust wire-format dispatcher
(`src-tauri/src/ai/provider.rs`, keyed off `ChatConfig.provider`):

- **`ollama`** (default) — local, zero cost, no external network dependency for the chat feature
  itself. Talks to Ollama's own OpenAI-compatible endpoint (`<base_url>/v1/chat/completions`,
  default `base_url` `http://localhost:11434`), no API key. Model is user-chosen from what's
  actually installed (`ollama pull ...`), never assumed — suggest `qwen3-coder:30b` as the most
  reliable local tool-calling model in the UI/docs, `gpt-oss:20b` as a lighter alternative for
  weaker hardware, but the app must work with whatever tool-capable model the user has.
- **`open_ai_compat`** — same OpenAI-compatible wire format as Ollama, but a configurable
  `base_url` and a required API key. Bridge option for a machine without a capable local GPU
  (e.g. OpenRouter, or any other OpenAI-compatible host).
- **`anthropic`** — native Anthropic Messages API. Opt-in "premium" option, not the default; a
  fully-real implementation (not a stub — CLAUDE.md's no-half-finished-implementations rule), built
  against the `claude-api` skill's live-verified request/streaming shapes rather than recalled from
  training data, just not the path a fresh install steers toward.

Settings: provider choice + `base_url` (defaults to `http://localhost:11434` for `ollama`) +
optional API key, all in the OS keychain like the Hypixel/Coflnet keys (`ai_provider`/
`ai_base_url`/`ai_model` in the `meta` table, `ai_api_key` in the keychain — same write-only
pattern as `get_hypixel_api_key`: `settings::get_ai_api_key` is `pub(crate)`-only, the raw key
never crosses into the frontend, `ollama` never reads it at all).

**All outbound provider HTTP happens in Rust, never in the webview** (CLAUDE.md rule 2) — the
`ChatProvider` implementations in `src/ai/client.ts` only shape a `ChatConfig`/`ChatTurn[]`/
`AiToolDef[]` request and invoke the `stream_ai_chat` Tauri command; Rust performs the real
`fetch`/SSE parsing per wire format (`ai::provider::stream_openai_compat` for both `ollama` and
`open_ai_compat`, `ai::provider::stream_anthropic` for `anthropic`) and emits normalized
`AiStreamEvent`s (`text_delta` / `tool_call_ready` / `done` / `error`) back over Tauri's event
system, the same mechanism `ingest::timers::TimerNotification` already established.

- **Ollama capability detection is mandatory before a chat send, not optional.** `GET
  <base_url>/api/tags` (confirmed live against a real Ollama install and against
  docs.ollama.com before being relied on) returns every installed model's name *and* its
  `capabilities` array in one call — `"tools"` in that array is what `ollama show <model>`'s own
  "Capabilities" section reports, and is the one thing that must be true before this app ever
  hands that model a tool list (CLAUDE.md rule 5's "don't improvise" bar: a model without it will
  not emit real tool calls, only prose that reads like an answer but was never checked against
  real data). If Ollama isn't reachable at all, or the selected model lacks `"tools"`, the UI must
  show an explicit blocked state — never send the request and hope.
- Every service function in §5 is exposed as a tool (`ai::tools::list_ai_tools`, ~29 tools). Tool
  *schemas* are generated via `schemars` on small `Params` structs mirroring each command's real
  parameter list (never hand-typed JSON Schema) — field names `camelCase` to match Tauri's own IPC
  argument convention, confirmed against this project's generated `bindings.ts`, not assumed. Tool
  *execution* has no separate registry: a tool's name is literally the real `#[tauri::command]`'s
  name, so the frontend's tool-use loop just invokes that command directly with the model's raw
  JSON arguments — the same commands every other panel already calls. Arbitrary-JSON fields
  (`ToolCall.arguments_json`, `AiToolDef.input_schema_json`) cross IPC as JSON-encoded strings, not
  `serde_json::Value` directly — specta's own `serde_json::Number` mapping always models an
  `i64`/`u64` arm, which trips its BigInt-export guard (CLAUDE.md's i64-narrowing rule) regardless
  of whether real values ever get that large; same string-blob-crossing-IPC pattern this codebase
  already uses for `attributes_json`/`data_json`/`breakdown_json`.
- Multi-turn tool loop (owned by whatever calls `streamChat` — the chat panel, per-round): send
  message → model requests tools → execute → append results → repeat until a text-only response.
  Cap at 8 tool rounds. `stream_ai_chat` performs exactly one provider round trip and returns —
  it has no loop or cap of its own, and a tool execution failure becomes a `ChatTurn::ToolResult`
  with `is_error: true` fed back to the model, never an exception that aborts the conversation.
- System prompt must state:
  - Numbers come only from tool results; never estimate prices from memory.
  - Always report data age when stale (`data_age_seconds` over 10 minutes).
  - For subjective/contested questions, present the disagreement rather than one confident
    answer.
  - Guide content is community opinion with a date; flag content predating recent updates (M6,
    once `search_guides` exists).
  - **Always call `list_external_tools` before answering anything an embedded panel owns**
    (mutations, greenhouse layouts) and redirect instead of improvising (§0 rule 5). Mandatory
    test: ask the chat a greenhouse/mutation question and confirm it redirects — see the M5
    implementation notes for a real run of this.
- Chat panel renders tool calls as collapsible chips so the user can see what was queried.
- Persist conversations in SQLite; allow "attach current profile as context".

---

## 7. Guide RAG (M6)

- **Manual ingest only**: `ingest <url>` command. No crawler. The open web is full of
  AI-generated Skyblock guides that are confidently wrong (they cite skills that do not
  exist in the game). An automated crawl will poison the corpus with content the model
  cannot detect as false.
- Ingest flow: fetch → extract main content → prompt user for `source_date`, `trust_tier`
  (1 trusted / 2 useful / 3 unverified) → chunk (~800 tokens, 100 overlap) → embed → store.
- Embeddings: Voyage or OpenAI, stored as BLOB, queried with `sqlite-vec`.
- `search_guides` results always include title, url, date, trust tier. The chat UI renders
  a date badge on every guide-sourced claim.
- Notes table shares the same embedding pipeline so personal knowledge is searchable
  alongside guides.

---

## 8. Task plan

### M0 — Shell
- [x] `pnpm create tauri-app`, React + TS + Vite, strict mode on
- [x] Tailwind + shadcn/ui, dark theme
- [x] SQLite init, WAL, migration runner reading `db/migrations/*.sql` (migrations are
      embedded via `include_str!` at compile time rather than read from disk at runtime —
      see §2 — but the substance, applying `db/migrations/*.sql` in order, is unchanged)
- [x] Settings: Hypixel key + optional Coflnet token — keychain-backed; default IGN —
      SQLite `meta` table (not a secret)
- [x] Panel grid with react-resizable-panels; layout persisted to SQLite
- [x] `Cmd+K` palette skeleton with a single `settings` command (since grown to also cover
      `bz`/`recipe`/`uses` — see M1/M2b)
- [x] `tracing` to a rotating log file; log viewer panel

### M1 — Bazaar
- [x] `ingest/hypixel.rs`: bazaar poller, 60s, shared rate limiter
- [x] Write to `bazaar_snapshots`; upsert `meta.last_bazaar_sweep`
- [x] NEU-REPO clone + parse into `items`
- [x] Services: `get_bazaar_product`, `search_bazaar`, `get_bazaar_history`,
      `get_bazaar_spreads`
- [x] Bazaar panel: fuzzy search, sortable table, spread/volume columns, order book depth
      (buy/sell order-count columns as the depth proxy, not a full order-book visualization)
- [x] Recharts price history with 5m/1h/1d toggle
- [x] Nightly rollup + prune job
- [x] Palette command: `bz <item>`

### M2 — Auctions & crafting
- [x] `auctions_ended` poller, 60s, append to `auction_sales`
- [x] Full `auctions` sweep every 5m, sequential pages, skip on unchanged `lastUpdated`
- [x] Replace `active_bins` per sweep (transactional)
- [x] Services: `get_lowest_bin`, `get_sale_history`, `get_auction_stats`
- [ ] Coflnet client with the §3.2 limiter; feature-flagged off by default — not built;
      `settings.rs` only stores the token, no `ingest/coflnet.rs` client exists yet
- [ ] `get_craft_cost` — recursive, memoized, picks cheapest of bazaar / lowest BIN / NPC
      per ingredient, guards against recipe cycles, respects a depth cap — no standalone
      function by this name, but M2b's `get_recipe_tree` (see below) ended up satisfying the
      same properties (recursive per-ingredient cost, bazaar → BIN → sale median → NPC
      resolution, cycle guard, depth cap) as a side effect of the recipe-tree rebuild;
      `compare_craft_vs_buy` from §5 was never built separately either
- [ ] Craft panel: ingredient tree, cost vs. market, profit margin — the tree-with-cost part
      is covered by the Recipe panel (M2b); no profit-margin (cost vs. sell price) view exists
- [ ] Palette: `craft <item>`, `bin <item>` — `craft <item>` is superseded by `recipe <item>`
      (M2b); `bin <item>` (a direct lowest-BIN palette lookup) was never added

**M2a implementation note:** `auction_sales`/`active_bins` need `item_id`, but
neither `/skyblock/auctions` nor `/skyblock/auctions_ended` expose it as plain
JSON — it only lives inside `item_bytes` (base64 + gzip + NBT,
`tag.ExtraAttributes.id`). `auctions_ended` additionally omits `item_name`/
`tier` entirely (the full `auctions` sweep gets those from plain JSON fields
instead). To make `get_lowest_bin`/`get_sale_history`/`get_auction_stats`
real per-item lookups, a narrow identity-only decode —
`ingest::hypixel::extract_item_identity()` — was pulled forward out of M4b's
scope: it extracts only `id`, stack `Count`, `display.Name`/lore-tier, and a
raw uninterpreted dump of `ExtraAttributes` as `attributes_json`. It knows
nothing about modifier percentages, reforges, or valuation. **M4b should
build the full valuation engine and `nbt.rs` on top of this decode, not
re-derive item identification from scratch.**

- [x] **Retroactively added, post-M4 §6**: Auction House panel (checklist item added
      here after the fact since it wasn't in the original M2 plan — the M2 checklist above only
      ever specified the three backend services, not a panel to put them behind). Search/browse
      `active_bins` via `search_active_bins` (added in M2a, reused as-is), a stats + sale-history
      detail pane for a selected item via `get_lowest_bin`/`get_auction_stats`/`get_sale_history`
      (also unchanged), and a `ah <item>` palette command following the `bz`/`recipe`/`forge`
      naming convention. Follows the M3.5 Stage 2 design language: registered under the same
      "Market" sidebar group as Bazaar/Forge with a `Gavel` icon, a search-list +
      resizable-detail-pane split matching `BazaarPanel`'s own layout. Live-CDP-verified: browsing
      300 real active listings sorted by price, searching "Hyperion" and opening its detail pane
      (Lowest BIN, P25/median/P75, sale history), and the `ah hyperion` palette command
      navigating to the same view. One real bug found and fixed during that verification: the
      palette's item-level dedup (multiple reforge/star listings share one `item_id`) kept
      whichever listing's decorated name happened to sort *last* by price — e.g. "Fabled
      Hyperion ✪✪✪✪✪➎" instead of plain "Hyperion" — since results arrive price-ascending, fixed
      by keeping the *first* match per `item_id` instead of the last.

**M2b — Recipes**

Rebuilt per `docs/RECIPES_REBUILD.md` (the original `recipe`/producer-indexed design under-
counted recipes — see that doc §1). **All 8 acceptance criteria in that doc's §6 are met**:
AC1 (coverage = 4448), AC2 (`AMBER_POWER_SCROLL` singular-key regression guard), AC3 (`WHEAT`
resolves across 3 source files), AC4 (one example per source type renders), AC5
(`MOSQUITO;4` pet-id round-trip), AC7 (a repeated ingredient across grid cells stays one entry
per cell, never merged), and AC8 (a drop route never outranks a purchasable one) each have a
dedicated unit test — `recipe.rs`, `craft.rs` (AC7 specifically has one in each), or
`neu_repo.rs`. AC6 (empty state) has no unit test — it's pure UI-rendering behavior, which this
project doesn't require test coverage for. All of AC1-5,7,8 were additionally confirmed live
via CDP screenshots against the running app, alongside AC6: `ENCHANTED_REDSTONE` (grid, 2
routes, 5 duplicate cells shown separately — AC7), `Advent Calendar Display` (explicit
empty-state message, not a blank panel — AC6), `Blaze Powder` (grid wins over a cheaper
non-grid NPC route, picker switches cleanly), and `Abiphone Basic` (source-list state, "Buy
from Alda — 5.0K coins").

- [x] `get_recipe_tree(item_id, depth)` (renamed from `get_recipe` during the UI-states pass
      — frontend bindings/call sites updated, no stale `get_recipe` references remain) —
      recipe tree from NEU-REPO, collapsible nodes, each node annotated with current
      cheapest acquisition cost
- [x] `get_recipe_uses(item_id)` — reverse index built once at NEU-REPO ingest. Answers
      "I have 40 enchanted redstone, what's it good for"
- [x] Recipe panel: tree view, cost toggle, click-through to any node's own recipe
- [x] Top-level view for a `crafting`-type recipe is the literal 3x3 crafting grid, not the
      tree: one cell per grid slot (A1-C3), each showing its ingredient and cost, empty
      cells rendered empty — duplicate items across cells (e.g. redstone in 5 cells) shown
      per-cell, not merged into one summed row. The cost tree expands from a cell for
      multi-step ingredients. Only the currently-focused item's own recipe gets the grid;
      forge/trade/katgrade/npc_shop recipes have no cell geometry and keep the plain list,
      and nested ingredients (reached by expanding rather than navigating) also stay list
      form even when their own recipe is also type `crafting`. Three explicit panel states
      (has a crafting route / obtainable but not craftable / no known recipe) per
      RECIPES_REBUILD.md §4 — verified live: `ENCHANTED_REDSTONE` (grid, 2 routes, 5
      duplicate cells), `Blaze Powder` (grid defaults over a cheaper non-grid NPC route,
      picker switches cleanly between them), `Abiphone Basic` (source-list state, "Buy from
      Alda — 5.0K coins"), `Advent Calendar Display` (empty state, explicit message).
- [x] Palette: `recipe <item>`, `uses <item>`
- [x] Handle recipe cycles and multi-recipe items (some things have several routes — show
      all, rank by cost)
- [x] Grid cells are actual squares (CSS `aspect-ratio: 1/1`), each showing the item's cached
      icon (§3.6) alongside its cost — icon resolution itself is ingest-side infrastructure
      (`ingest::icons`, `item_icons` table, §4), not scoped to M2b; the item inspector (M4)
      reads the same cache.

**M2c — Forge profits**

Sourcing detailed in `docs/FORGE_DATA.md`. NEU-REPO's own 120 forge recipes supply structure
(inputs/output/count); `base_duration_secs`/`unlock_hotm`/`hotm_note` come from the checked-in
`src-tauri/config/forge_recipes.json`, `source` + `verified_at` per row. 119 of 120 cross-checked
duration-for-duration against a fresh raw-wikitext fetch of `The_Forge/Table` (not an
AI-summarized fetch — an earlier attempt at that produced a self-contradictory reading, which is
exactly why the raw wikitext was used instead); the one remainder
(`CRYSTAL_HOLLOWS_TRAVEL_SCROLL`, absent from that wiki page) stays `source: "neu-repo
(unverified)"`, `verified_at: null`. Verified end-to-end against a real NEU-REPO sync
(`forge recipes synced count=120` in a live run) and real bazaar data joining successfully
against forge outputs.

- [x] `forge_recipes` seed data: inputs, output, base duration, HOTM unlock level.
      NEU-REPO covers some; the rest goes in a checked-in config file with a `source` and
      `verified_at` field per row. **Do not trust any duration you haven't verified against
      the game or the wiki** — forge times get rebalanced and a stale duration silently
      corrupts every profit-per-hour figure below it.
- [x] Quick Forge perk: reduces forge time by a percentage that scales with HOTM level.
      Store the reduction table in config, user sets their level in settings. — The wiki's own
      Quick Forge page contradicts itself (a 10.5-30% prose range vs. a per-level table capping
      at 20.5%); `config/quick_forge.json` encodes the more granular per-level table values and
      is marked `provisional: true` throughout the stack (`ForgeProfit.quick_forge_provisional`,
      rendered in the Forge panel) rather than picking one silently — see `docs/FORGE_DATA.md`.
- [x] `get_forge_profit(recipe_id, quick_forge_level)` returning
      `{ input_cost, output_value, margin, duration_secs, coins_per_hour }`. — Shipped with a
      richer shape than this sketch: `output_value`/`margin`/`coins_per_hour` are each split into
      `_instant`/`_order` (bazaar sell_price vs. buy_price; same figure for both once off the
      bazaar — BIN/sale-median/NPC-sell have no separate "patient" price), and every row carries
      `duration_verified` so an unverified duration is never presented as settled fact.
      Input cost resolved bazaar → BIN → NPC per ingredient; output valued at instant-sell
      *and* order-sell, both shown, since the difference is often the whole margin. — reuses
      `craft::resolve_market_price` (widened to `pub(crate)`) for ingredient cost rather than a
      second resolver.
- [x] `rank_forge_profits` — sorted by coins/hour, not raw margin. A 3m profit over 4 hours
      beats a 5m profit over 20. — ranked by `coins_per_hour_instant` (the conservative figure);
      recipes with unresolved economics sort last rather than being dropped.
- [x] Forge panel: ranked table, slot count input, "what should I start now" view — slot count
      persists to `meta` (debounced); the top-`slots` ranked rows are highlighted in the table
      and surfaced as a compact "start now" strip above it.
- [x] Palette: `forge`, `forge <item>`

Live-verified via CDP after the M3 (wiki) merge, since no session had exercised this panel
against the current tree since it was written: ranked table renders real data, setting forge
slots to 4 correctly highlights the top 4 rows and shows the "start now" strip, and the palette's
`forge divan` -> selecting "Divan's Drill" expands that row in the panel with its recipe. No
regressions found; this is a live-behavior spot-check, not a re-run of the cross-checks already
documented above.

**Backlog note (not scheduled):** "Start now" is always the top-`slots` rows by
`coins_per_hour_instant` (`ForgePanel.tsx`'s `startNow`) — there's no way to manually choose what
to start instead. Surfaced during M3.5 Stage 2 verification, where a user asked for "a way to
change forge items"; auto-rank sometimes picks something the player doesn't want to start right
now. Explicitly out of scope for M3.5 (a Forge *behavior* change, not navigation/visual — that
milestone excludes new features) and deferred to its own future milestone rather than sketched
here.

### M3 — Wiki
- [x] MediaWiki client for both wikis, 7-day HTML cache
- [x] Services: `search_wiki`, `get_wiki_article`
- [x] Wiki panel: search, article render, sanitize, in-panel link navigation, back/forward
- [x] Palette: `wiki <query>`

**M3 implementation notes:**
- Article fetch is on-demand + cached (7-day TTL in `wiki_cache`), not a poller — the first
  case of the M4a-style exception SPEC.md already anticipated (§8 M4a: "on-demand + TTL").
  `services::wiki` calls `ingest::wiki` directly for this reason; `ingest::wiki` is still the
  only code that touches the network.
- `search_wiki` queries both wikis in parallel and round-robin interleaves the hits rather
  than picking one wiki or concatenating — keeps a query that's strong on one wiki from
  crowding the other out once truncated to `limit`. A stale cached article is served (with an
  honest `data_age_seconds`) if a live re-fetch fails or the wiki reports the page missing,
  rather than failing the panel over a transient outage.
- `wiki_cache` also stores `source_date` (migration `0009_wiki_cache_source_date`, appended
  rather than editing the already-applied `0008` — CLAUDE.md: migrations are append-only): the
  article's own last-edit date on the wiki (`action=query&prop=revisions&rvprop=timestamp`,
  fetched concurrently with the content), separate from `fetched_at`/`data_age_seconds` (when
  *we* cached it). Mirrors `guides.source_date` vs `guides.ingested_at` (§4 M6) — CLAUDE.md
  rule 4 requires provenance on non-deterministic content; missed on the first pass, added
  after review. Rendered as an "edited Xd ago" badge next to the existing "cached Xd ago" one.
  ISO-8601 parsing is hand-rolled (`ingest::wiki::parse_mediawiki_timestamp`, Howard Hinnant's
  `days_from_civil`) rather than a new datetime-crate dependency, since MediaWiki only ever
  emits one fixed timestamp shape here; tests are checked against real values pulled live from
  both wikis, not just synthetic ones.
- Sanitization is DOMPurify + a chrome-strip selector list (`sanitizeArticleHtml.ts`) run
  before it. **Verified against real fetched articles from both wikis** (an Enchanting-article
  sample from each): no ad-related class appears in either sample — Fandom's ads are injected
  client-side by its page shell, entirely outside what `action=parse` ever returns, so the
  ad-class matchers in the strip list are speculative defensive insurance, not something
  observed. `.mw-editsection` and `.navbox`/`.navbox-styles` are real and confirmed present on
  both wikis. `#catlinks`/Fandom page-chrome classes were checked for and never appear in
  `prop=text` output, so were dropped from the list rather than left in as unverified cruft.
  `.mw-collapsed` tables were suspected to need a force-expand fix (no `mediawiki.collapse` JS
  loaded to toggle them) but turned out not to: the collapse is pure CSS-class-driven, and
  since we never load MediaWiki's own stylesheet, collapsed content already renders fully
  expanded by default — confirmed by finding zero inline `display:none` tied to any
  `mw-collapsible` element in either real sample. No fix needed there.
- Two real bugs found and fixed by testing against live wiki content (not caught by
  type-checking or unit tests, since neither exercises real MediaWiki HTML):
  1. **`extractInternalWikiTitle` only recognized `/wiki/<title>` paths.** Fandom does use
     that path (213/213 internal hrefs sampled), but minecraft.wiki (wiki.gg-based) renders
     internal links as `/w/<title>` exclusively (650/650 sampled, zero `/wiki/`) — every
     internal link on that wiki fell through to "external" and opened the system browser
     instead of navigating in-panel. Fixed by recognizing both prefixes
     (`src/panels/wiki/wikiLinks.ts`).
  2. **Most images on a Fandom article rendered blank**, for two stacked reasons, both fixed
     in `sanitizeArticleHtml.ts`: (a) Fandom lazyloads via the lazysizes.js convention — `src`
     is a 1x1 base64 placeholder GIF, the real URL sits in `data-src` (confirmed: 166/171
     `<img>` on a real article), now promoted before sanitizing; (b) Fandom's image CDN
     (`static.wikia.nocookie.net`) enforces Referer-based hotlink protection — confirmed live
     via curl that the identical URL returns 200 with no Referer or one from fandom.com, and
     404 with a Referer from our own app origin. Every `<img>` now gets
     `referrerpolicy="no-referrer"`. Also added: root-relative image `src`/`data-src`
     (minecraft.wiki emits `/images/...` with no host, confirmed live) are resolved against
     the correct wiki's own origin, per source.
- **Post-M4 §2 revisit**: "looks weird with real article data" turned out to be three
  distinct, unrelated bugs, found by loading real articles via CDP and screenshotting rather
  than guessing from the code — none were visible from the M3 sample, which happened not to
  exercise any of these three shapes:
  1. **Math formulas near-invisible.** MediaWiki's math extension renders formulas as
     `<img class="mwe-math-fallback-image-inline mw-invert skin-invert">` — black-on-transparent
     by design, with `mw-invert`/`skin-invert` present specifically so a dark skin's CSS can
     invert them back to readable. We never load that CSS, so the classes were inert and the
     formula rendered as near-black on our near-black background (Enchanting, Fandom, under
     "Leveling XP"). Fixed: `filter: invert(1)` on those two classes in `wikiArticle.css`.
  2. **Both wikis' infobox widgets fully unstyled.** Fandom's `.portable-infobox` (`<aside>` +
     `pi-*` children) and minecraft.wiki's *differently-shaped* `.infobox` (`div` +
     `infobox-row-container` children) each carry zero layout from MediaWiki's raw
     `action=parse` output — the real look lives entirely in each wiki's own site CSS. Unstyled,
     both rendered as a stack of full-article-width label/value rows hundreds to low-thousands
     of pixels tall (confirmed live: Hyperion, both sources) — nothing like a compact stat box,
     and the single biggest contributor to "looks weird" since infoboxes are the first thing
     shown on any item page. Fixed: both rebuilt in `wikiArticle.css` as a right-floated card
     using this app's own tokens (`--card`, `--border`, `--radius-md`) — not a pixel match of
     either wiki's skin, just recognizable as a stat box. Known remaining gap, not fixed: a
     handful of decorative stat-icon glyphs (Damage/Strength/etc. on minecraft.wiki) are an
     `aria-hidden` `&nbsp;` rendered through a custom icon webfont (`hsw-gamefont`) neither wiki
     ships in `action=parse` output; without that font file they show as tofu boxes. Low
     severity (purely decorative, labels remain readable) and sourcing/bundling a third-party
     wiki font raises the same licensing questions the icon pipeline already avoids — left alone
     rather than chased.
  3. **A `<pre class="machine-metadata ... navigation-not-searchable">` block blew out the
     entire article's width.** minecraft.wiki (wiki.gg) emits one or more of these per article —
     raw JSON arrays of related item names, used by the wiki's own navigation/search tooling and
     hidden by its site CSS, never meant to render. `<pre>` doesn't wrap, so a single-line JSON
     array of dozens of names forced every block-level ancestor up to `.wiki-article` to the
     same ~13,000px `scrollWidth` (confirmed live: Hyperion) — invisible at a glance since the
     panel just clips it, but it silently broke the infobox's `float: right` (floats position
     against their containing block, which was now 13,000px wide, not the visible ~1,000px) and
     would show a horizontal scrollbar on any panel width where the clipping didn't fully hide
     it. Fixed by adding `.machine-metadata` to `sanitizeArticleHtml.ts`'s `CHROME_SELECTORS`
     strip list — exactly the "tighten the chrome-strip list" fix this section's own backlog
     note anticipated, not a CSS change.
  All three verified live via CDP screenshots before and after, on real fetched articles from
  both sources (Enchanting and Hyperion) — not code-reviewed guesses.
- Internal-link rewriting and external-link handling are done via one click-delegation
  handler in `WikiArticleView.tsx` (not per-anchor `onClick`, which DOMPurify would strip
  anyway) — an internal wiki path navigates in-panel; anything else opens via
  `@tauri-apps/plugin-opener`'s `openUrl`, which needed an explicit `opener:allow-open-url`
  permission added to `capabilities/default.json` (only `opener:default` was granted before
  this).
- `bindings.ts` additions were hand-written first (no working `cargo test`, see below), then
  verified byte-for-byte correct against a real regeneration once the app was actually run
  (`cargo run` triggers the same debug-build export `run()` does) — including the later
  `source_date` field addition, regenerated the same way.
- Added the `export_bindings` test in `lib.rs` that a stale comment already referenced but
  that didn't actually exist — `cargo test export_bindings` is meant to regenerate
  `bindings.ts` without launching the GUI. **`cargo test` is genuinely broken in this dev
  environment** (`STATUS_ENTRYPOINT_NOT_FOUND` launching the compiled test-harness .exe) —
  confirmed via real, unsandboxed investigation, not a sandbox artifact: reproduces identically
  in native PowerShell with the harness's sandbox explicitly disabled, reproduces from a fully
  clean build (`cargo clean` first — rules out stale incremental state), and is *not*
  machine-wide (a brand-new trivial `cargo new --lib` project's tests pass fine here). It also
  predates M3 (pre-existing `services::forge::tests` fail identically). Ruled out as causes:
  the `cdylib` crate-type (removing it doesn't fix it) and `tauri-build`'s `STATIC_VCRUNTIME`
  static-CRT linker trick (its gating env var isn't set here). Not pinned to a single root
  cause; the most concrete remaining lead is a toolchain mismatch — `link.exe` on this machine
  resolves to VS2019 Build Tools 14.29.30133 while `rustc`/`cargo` are a bleeding-edge
  2026-09-01 build (1.98.1, LLVM 22.1.8), an unusually old-linker/new-compiler pairing. `cargo
  build`/`cargo run` (the real app) are unaffected either way. Worth updating Build Tools and
  retrying `cargo test` in a normal terminal.
- **Fully interactively verified against the real running app**, not just code review — driven
  via Chrome DevTools Protocol (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`
  at launch, the same mechanism the M2b CDP-screenshot verification used) rather than Win32
  SendInput, which doesn't reliably land clicks/focus in a WebView2 child window. Confirmed
  live, with real network data: search interleaves both wikis correctly with clean plain-text
  snippets; an article opens, sanitizes, and renders with 0 of 171 (Fandom) / 0 of 83
  (minecraft.wiki) images broken once loaded (verified both via `img.complete`/`naturalWidth`
  and via captured `Network.responseReceived` events showing real 200s with the correct
  suppressed referrer); clicking an internal link navigates in-panel on *both* wikis
  (`/wiki/…` and `/w/…`) without leaving the app (`location.href` never changes); back and
  forward each correctly restore the right article and the right button-disabled state; the
  `edited Xd ago` provenance badge renders from the new `source_date` field; and the palette's
  `wiki <query>` mode (opened via a real Ctrl+K key event, not a synthetic DOM event, which
  doesn't reach the listener) returns interleaved debounced results and jumps the panel
  straight to the selected article via `wikiNavTarget`, exactly like the existing
  recipe/forge palette commands.
- `formatAge` (`src/panels/bazaar/format.ts`, shared by every panel) gained a `d`-ago tier —
  every prior caller's data was sub-day-old in practice; the 7-day wiki cache is the first
  case that routinely needs it.

**M3b — embedded external tools**
- [x] Generic `WebviewPanel` component: external URL in a Tauri webview, with back/forward,
      reload, and open-in-browser. Reusable for any community site.
- [x] Register Sky Mutations routes: `/` (mutation list), `/calculator`, `/greenhouse`
- [x] Palette commands: `mut`, `mutcalc`, `greenhouse`
- [x] Panel registry config so adding another external tool is one entry, not a code change

**M3b implementation notes:**
- Embedding is a plain `<iframe>`, not Tauri's native multi-webview API. Checked first, not
  assumed: `curl`'d all three Sky Mutations routes for `X-Frame-Options`/CSP `frame-ancestors`
  (none set) and confirmed this app's own `tauri.conf.json` has `security.csp: null` -- nothing
  on either side blocks framing, so the simple approach was available and is far less work than
  positioning/resizing a second native `Webview` in sync with a resizable panel.
- `externalTools.ts` is the single config point "adding another tool is one entry" refers to:
  one array of `{ id, title, routes: [{ command, url, label }] }`. `panelRegistry.tsx` maps it
  into panel entries and `CommandPalette.tsx` flattens it into palette items automatically --
  neither needs a code change for a new tool, only a new array entry. The palette items use
  cmdk's own fuzzy filter against `value={route.command}` rather than a bespoke regex mode like
  bz/recipe/wiki -- `mut`/`mutcalc`/`greenhouse` are fixed, argument-less deep links, closer in
  kind to the existing "Settings" item than to `bz <item>`.
- **A real bug found and fixed via the CDP live-verification pass, not caught by `tsc`:**
  back/forward were first implemented as `iframe.contentWindow.history.back()/.forward()`, on
  the assumption (the HTML spec's own cross-origin-accessible-members list) that those two
  History methods are allowed cross-origin. Confirmed live that this browser's actual enforcement
  is stricter than that: merely *reading* `contentWindow.history` throws ("Blocked a frame with
  origin ... from accessing a cross-origin frame"), so the original back button would have
  thrown in the real app, not just no-opped. Fixed by dropping cross-origin access entirely:
  `WebviewPanel` now tracks its own stack of URLs it's been asked to show (identical nav-stack
  pattern to the wiki/recipe panels), and back/forward move within that. This only covers
  navigation *we* drove (palette jumps); links the user clicks *inside* the embedded site stay
  invisible to us, same opacity as the rest of it (CLAUDE.md rule 5) -- an inherent limit of a
  cross-origin iframe, not a gap in this implementation. Reload forces a full iframe remount
  (a `key` bump) rather than reassigning `src` to its own value, since same-value `src`
  reassignment reliably re-navigating isn't something to rely on across browsers.
- Verified live via CDP against the real embedded site (not a mock): the panel renders Sky
  Mutations' actual UI (logo, WIKI/CALCULATOR/GREENHOUSE/PROFIT tabs); `mutcalc`/`greenhouse`
  from the palette correctly switch the iframe to those routes and the site's own client-side
  router renders the right view, including its live bazaar-cost widgets in the greenhouse
  planner; back/forward move correctly between three route jumps with accurate
  enabled/disabled state at each end of the stack; reload re-fires a request for the same URL.

**M3c — Timers & SkyBlock calendar**
- [x] SkyBlock clock: derive current SB year/month/day/hour from real time and a known
      epoch. **Verify the epoch and the tick ratio against the game before shipping** —
      getting this off by a constant makes every event notification wrong in a way that is
      hard to notice and destroys trust in the whole feature.
- [x] `calendar_events` seeded as *rules*, not instances: Dark Auction, Jacob's contests,
      bank interest, Traveling Zoo, Spooky Festival, New Year, Election, Jerry's Workshop.
      Each row gets `verified_at`; anything unverified is marked provisional in the UI.
- [x] `list_upcoming_events(within_hours)` — next occurrence of each enabled event
- [x] Manual timers: `create_timer(label, duration | target, repeat?, notify?)`.
      Free-form, so the user can time anything — pest spawns, cookie buff, a minion run,
      a break reminder.
- [x] Forge-slot timers: create from a forge recipe in one click, prefilled with the
      quick-forge-adjusted duration
- [x] Timers persist across restarts (recompute from `target_at`, never from elapsed
      process time — the app will be closed most of the time)
- [x] OS notifications on fire, with configurable lead time
- [x] Timer panel: active list with live countdowns, upcoming calendar events alongside
- [ ] Optional: compact always-on-top timer strip (reuses the M6 overlay window) — skipped,
      genuinely optional and depends on the M6 overlay window, which doesn't exist yet
- [x] Palette: `timer 45m cookie`, `timers`, `events`

**M3c implementation notes:**
- SkyBlock Epoch, day/month/year lengths, and the tick ratio were pulled directly from
  hypixel-skyblock.fandom.com/wiki/Time_Systems (fetched live, not recalled from memory) rather
  than assumed: Epoch = Early Spring 1, Year 1, 00:00 = unix `1560275700`; 1 SkyBlock day = 24
  SkyBlock hours = 1200 real seconds (20 real minutes); 1 SkyBlock month = 31 SkyBlock days; 1
  SkyBlock year = 12 months = 372 SkyBlock days. All in `services/calendar.rs`, called out as
  load-bearing constants in a module-level comment.
- All 8 calendar events' schedules (`src-tauri/config/calendar_events.json`) were derived from a
  direct wikitext read of the Dark Auction, Jacob's Farming Contest, Bank, Traveling Zoo, and
  Mayor Election pages (each has a `{{LiveCountdownBox}}` template encoding its exact cycle) plus
  the Calendar and Events page's event table, not guessed from vague prose. Each row's `note`
  field documents the derivation and cites its source page + `verified_at` date. Modeled as a
  uniform `{anchor_sb_day_of_epoch, interval_sb_days, duration_sb_days}` rule rather than per-event
  special-casing — `services::calendar::next_occurrence` is the one function that turns any rule
  into a concrete start/end time, shared by `list_upcoming_events` and the notification sweep.
  Cross-checked live in the running app: Dark Auction and Jacob's Contest (same 3-SkyBlock-day/
  1-real-hour cadence, offset by 1 day) showed mutually consistent countdowns, and Bank Interest
  (every 93 SkyBlock days) and Traveling Zoo (every 186 SkyBlock days, i.e. every *other* Bank
  Interest cycle) showed identical countdowns at the moment they coincide -- exactly as the
  wiki-derived rule math predicts, not a coincidence or a bug.
- `calendar_events` is upserted from the checked-in config on every startup (`ingest::calendar::
  seed`), preserving each row's `enabled` flag across re-seeds -- a config update (or the app
  just restarting) must never silently re-enable an event the user turned off. A separate
  `list_calendar_events` (all 8 rows, enabled or not) backs the settings/toggle UI;
  `list_upcoming_events` (the SPEC-specified service, also used by the notification sweep)
  deliberately hides disabled rows, which would otherwise make a disabled event's own toggle
  impossible to find again.
- Timers store only `target_at` (never elapsed process time); `ingest::timers`' 15s sweep is the
  only place that compares it against "now", fires an OS notification (`tauri-plugin-notification`,
  looked up via Context7 rather than memory), and either re-arms a repeating timer for its next
  cycle or deactivates a one-shot one. Calendar-event lead-time notifications are deduplicated by
  an in-memory `(event id, occurrence start)` set rather than a DB column -- simpler, at the cost
  of a possible duplicate notification around an app restart, which is an acceptable tradeoff for
  a "heads up" notification (unlike a timer's own notification, which must never be silently
  skipped).
- `create_forge_timer` reuses `services::forge::get_forge_profit`'s already-quick-forge-adjusted
  `duration_secs` rather than recomputing it — the same number the Forge panel shows. Wired into
  the Forge panel as a small timer-icon button per row.
- Verified live via CDP against the real running app (not a mock): the clock showed a real,
  correctly-computed SkyBlock date; all 8 events rendered with correct names and internally
  consistent countdowns (see above); a manual timer created via the panel form counted down and
  correctly disappeared from the active list once it fired (one-shot, no repeat); the cancel
  button removed a timer immediately; toggling a calendar event off showed "—" and hid its
  countdown, and toggling it back on recomputed a fresh occurrence; the Forge panel's new
  timer button created a running forge timer with the right duration; the palette's
  `timer 12s <label>` flow (opened via a real Ctrl+K key event) rendered a
  "Start timer: … (12s)" item that created the timer on select; and the `timers`/`events`
  general palette commands correctly bumped the panel's focus/flash state.
- One real bug found via the CDP pass (not caught by `tsc`): the timer/event row labels used
  `flex-1 truncate` without `min-w-0`, which doesn't reliably constrain a flex child's width in
  Chromium -- long event names rendered as a single truncated letter at some panel widths. Fixed
  by adding `min-w-0` alongside `flex-1` on both label spans.
- **Post-milestone follow-up (verification + a real gap closed):**
  - The `provisional` flag was live-CDP-verified after the fact: temporarily set Dark Auction's
    `verified_at` to `null` in a local, uncommitted copy of `config/calendar_events.json`,
    relaunched, and confirmed the same amber `TriangleAlert` used for an unverified forge duration
    (M2c) renders next to the event name -- then reverted the config back to its committed state
    (confirmed via `git diff` showing no changes) before continuing. All 8 seeded events currently
    have a real `verified_at` (none render as provisional today), but the code path itself is now
    confirmed to work, not just assumed from reading it.
  - Two of the 8 events model a *window* rather than the single moment a player would intuitively
    associate with the name -- Mayor Election covers the whole open-voting period (not just the
    close), and Jerry's Workshop covers the whole Late Winter month it's open (not the 1-hour
    "Defend Jerry's Workshop" boss fight on day 24 specifically). This was previously documented
    only here, invisible in the app itself -- since it changes *when* the notification actually
    fires relative to what "Jerry's Workshop" sounds like it means, that's a real gap, not just a
    docs nicety. Fixed: `calendar_events` gained a `ui_note` column (migration
    `0011_calendar_event_ui_note.sql`, appended rather than editing the already-shipped 0010) --
    a short, plain-language caveat distinct from the existing technical `note` in
    `config/calendar_events.json` (which cites wiki templates/anchor math for developers, not
    written for an end user). Only these two events carry one; the other 6 are `null`. Surfaced
    in the Timers panel as a small `Info` icon with a hover tooltip next to the event name --
    live-CDP-verified showing the icon (and its exact tooltip text via the `title` attribute) on
    exactly `mayor_election` and `jerrys_workshop`, and confirmed absent on the other 6.
  - Also recorded in `CLAUDE.md`: leftover `msedgewebview2.exe` processes (from a prior
    `taskkill /F /IM sbc.exe` that didn't touch the detached WebView2 browser process) silently
    make the *next* launch's `--remote-debugging-port` argument do nothing, since WebView2 only
    honors that argument when it creates a fresh browser process for the app's user-data-folder --
    found and fixed live during this same verification pass when a relaunch's CDP endpoint
    never came up.
- **Post-M4 §3**: `docs/POST_M4_FIXES.md` §3 reported timer notifications "apparently" firing via
  PowerShell rather than a native mechanism, asking for investigation before any change. They
  don't — `ingest::timers::notify` has called `tauri-plugin-notification` since it was written
  (see the M3c implementation note above: "looked up via Context7 rather than memory"), confirmed
  by searching this file's *entire* git history for any PowerShell invocation in `timers.rs` —
  zero hits, at any point. No PowerShell mechanism, leftover or otherwise, has ever existed in
  this codebase; the report's premise didn't hold, so nothing was replaced. What genuinely was
  missing, per the same section's three explicitly-named requirements: an audible sound and an
  in-app visual toast — confirmed absent by searching the whole frontend for any
  toast/sound/notification code before starting, not assumed. Added both, sharing one firing
  point with the already-working OS notification rather than duplicating its lead-time/dedup
  logic:
  - Rust: `ingest::timers::notify` now also emits a `timer-notification` tauri-specta event
    (`TimerNotification { title, body }`) alongside the existing OS notification call — one
    `notify()` call drives all three channels, so the toast/sound can never fire out of step with
    the OS notification's own `notify_lead_secs`/per-timer `notify` gating.
  - Frontend: `useTimerNotifications` (mounted once in `AppShell`) listens for that event, shows a
    `sonner` toast (`src/components/ui/sonner.tsx`, themed to this app's dark-only palette) and
    plays a short two-tone chime synthesized via the Web Audio API — no bundled audio file, same
    licensing reasoning the icon pipeline already applies to not bundling third-party assets.
  - **A real, reproduced-then-resolved bug along the way**: adding the `sonner` dependency
    mid-session (`pnpm add sonner` while `pnpm tauri dev` was already running) hit a genuine Vite
    dev-server race — the newly-discovered dependency got pre-bundled and hot-swapped in a way
    that left the page with two inconsistent React module resolutions for one render, throwing
    `Invalid hook call ... Cannot read properties of null (reading 'useState')` inside `<Toaster>`
    once. A `node_modules/.vite` cache clear plus a full process relaunch (not just a page reload)
    cleared it permanently; not reproduced again afterward. Worth knowing if a future
    mid-session `pnpm add` on a running dev server ever throws the same error.
  - Live-verified end to end via CDP against the real app, not just code review: created a
    real one-shot timer through the Timers panel form, confirmed the toast rendered with the
    correct title/body once the backend's 15s sweep fired it (`section[aria-label^="Notifications"]`
    contained "Timer done" + the label), and confirmed the event also fires correctly for a real
    calendar-event lead-time notification (observed "Upcoming SkyBlock event / Jacob's Farming
    Contest" render unprompted during testing). Did **not** verify the chime is audible on real
    hardware — no way to confirm actual sound output through CDP; only that `AudioContext` runs
    without throwing.
- **Post-post-M4 follow-up: manual timer dismissal.** A fired timer no longer clears itself —
  neither a one-shot deactivating nor a repeat auto-rescheduling. Migration
  `0014_timer_fired_at.sql` adds `timers.fired_at` (`NULL` while counting down); the sweep sets
  it to the fire moment instead of touching `active`/`target_at`, and never re-notifies or acts
  on a row again while it's set — only the new `dismiss_timer` command clears it. Dismissing a
  one-shot timer deactivates it (unchanged end state from before this existed); dismissing a
  repeating one reschedules `target_at = dismiss_time + repeat_secs` — counted from the
  acknowledgement, not the original fire time, so a late dismiss shifts the schedule forward
  rather than queuing up missed cycles (explicit user choice among three options presented,
  the other two being "fixed schedule regardless of dismiss time" and "only one-shot timers need
  dismissal at all"). The Timers panel renders a fired row with a gold highlight, a "Done" badge,
  and a Dismiss button in place of the countdown/Cancel button. `dismiss_timer` on an id that's
  missing, already dismissed, or already cancelled is a deliberate no-op, not an error — mirrors
  `cancel_timer`'s existing tolerance. Live-CDP-verified both paths: a one-shot timer stayed
  showing "Done" through several sweep cycles until Dismiss was clicked (then disappeared), and a
  repeating timer stayed "Done" (confirmed it did *not* silently re-arm on its own) until
  Dismiss was clicked, which rearmed it with a fresh countdown.

### M3.5 — Navigation redesign & visual design pass

Two stages, in order. Do not start Stage 2 without explicit user approval of Stage 1.

**Stage 1 — proposal, no code.**

Every panel shipped so far (bazaar table, recipe grid/tree, wiki article view, timer strip,
palette) was built independently against the M0 shell — a resizable multi-panel grid,
all panels visible side by side via `react-resizable-panels` — and defaults to stock
shadcn styling. Reconsider both before adding more surfaces.

Target navigation shape: sidebar + a single focused view per section (bazaar, recipes,
wiki, timers, etc.), similar to VS Code/Discord — pick a section, it fills the window.

Use the `frontend-design` skill to think through:
- [x] Sidebar organization — what the sections are, how they're grouped/ordered
- [x] What happens to cases where two things visible at once was genuinely useful (e.g.
      a bazaar chart alongside a craft-cost tree). **Confirm with the user which specific
      cases matter before assuming none do** — do not unilaterally decide multi-view has
      no value.
- [x] Whether any in-section split-view capability survives the redesign
- [x] Where the M5 AI chat lives relative to sections — persistent/always-reachable vs.
      its own section. This needs an explicit decision; no good default exists here.
- [x] A real visual direction (not default shadcn) covering color, type, and density

Produce a written proposal and, if useful, a static non-functional mockup for review.
**Do not touch existing panel/routing code in this stage.**

**Stage 2 — implementation, after user approval of Stage 1.**

- [x] Migrate the shell: scope what changes in `app/`, whether `react-resizable-panels`
      still has a role or is removed entirely
- [x] Adapt `panelRegistry.tsx` and the Zustand layout store to the new navigation model
- [x] Apply the approved visual direction across all panels built through M3c (bazaar,
      recipe grid/tree, wiki, external tools, timers)
- [x] Update SPEC.md §1 (stack) and §2 (repo layout) to reflect the new shell — this
      revises decisions M0 made, so it must be explicit in the docs, not a silent drift
- [x] Update CLAUDE.md's Conventions to note panel components should consult the
      `frontend-design` skill for visual/layout work going forward — already present
      (added during Stage 1), confirmed rather than re-added

**Out of scope for this milestone overall:** unrelated new features or new panels beyond
the navigation/visual rework itself.

**Notes:**
- Stage 1 (proposal + a static, non-functional HTML mockup published as an Artifact) went
  through two review rounds before approval: first the split-view scope and chat placement
  were confirmed explicitly with the user (per the checklist's own instruction not to
  assume), landing on Recipes+Bazaar *and* Forge+Bazaar (both "an economy panel + the live
  bazaar price it's computed from") and a persistent docked chat drawer; then a second pass
  added item icons to the Timers mockup after checking the real data model rather than
  assuming parity with Bazaar/Forge/Recipes — forge-origin timers do carry a `recipe_id`
  (unused for display until this milestone), but `CalendarEvent` has no `icon_path` at all,
  so calendar events stay icon-less by design, not oversight.
- Mount strategy (hybrid: webview-backed sections stay mounted and hidden via CSS; every
  other section unmounts on switch-away) was an explicit decision point going into Stage 2,
  since the M0 shell mounted every panel once and never unmounted anything. Live-CDP-
  verified: the Sky Mutations `<iframe>`'s own devtools target id stayed identical across
  Bazaar → Forge → Sky Mutations → Recipes → Timers, confirming it never reloads.
- `PanelGrid.tsx` was renamed to `SectionOutlet.tsx` rather than edited in place — its job
  changed completely (lay out every panel in a resizable grid → mount only the active
  section) so the old name stopped describing it.
- `get_panel_layout`/`set_panel_layout` (Rust commands, `bindings.ts`, `api.ts`) were
  removed outright rather than left dormant: that whole path only ever persisted the
  outer grid's flex weights, and the outer grid no longer exists. No other code read that
  `meta` key.
- The Recipes+Bazaar and Forge+Bazaar splits reuse a single extracted `BazaarDetailPane`
  (pulled out of `BazaarPanel`'s own pre-existing list/chart split, which switched to using
  it too) and call `getBazaarProduct(itemId)` directly — no item_id → bazaar product_id
  normalization layer was built (SPEC.md's "Item ID mismatches" gotcha, §9, is still open;
  building it was out of scope for a navigation/visual milestone). When an item isn't
  bazaar-tradeable (a rare crafted component, a pet, an AH-only drill), the pane shows an
  honest "No bazaar data for this item" rather than guessing. Live-CDP-verified both paths:
  expanding Hyperion's Necron's Blade ingredient (not bazaar-tradeable) showed the empty
  state; searching the Bazaar section for "Enchanted Diamond" and selecting it via the
  palette showed the live buy/sell/chart data through the same component.
  - **Post-M4 §5 fix**: that empty state was misleading for AH-only items -- "no bazaar data"
    read as *missing* data when the real answer is "wrong data source, this was never going
    to have bazaar data." `getBazaarProduct` returning `null` is itself the cheap signal
    (no new state needed, per the section's own suggestion) that gates a fallback to
    `getLowestBin`/`getAuctionStats` (both existed since M2a, never had a caller before this).
    A visually distinct `AuctionDetailPane` (gavel icon, cyan "not bazaar-tradeable" label,
    Lowest BIN + P25/median/P75) renders instead of the bazaar Buy/Sell layout whenever either
    call finds real data; the plain "nothing found" state now only shows once *both* sources
    have been tried and both came back empty. Live-CDP-verified: expanding Hyperion's Necron's
    Blade ingredient now shows Lowest BIN 509.00M and a 7-day median/p25/p75 instead of the old
    empty state, in both the Recipes split (verified directly) and the Forge split (same
    component, confirmed by reading `ForgePanel.tsx`'s own `<BazaarDetailPane>` usage).
- Bazaar rows had no `icon_path` at all before this milestone (Forge and Recipes already
  had it via a separate `item_icons` join). Extended the same join
  (`LATEST_SNAPSHOT_SELECT` in `db/queries.rs`) rather than inventing a second mechanism.
  `bindings.ts` was regenerated live by the running `tauri dev` process (debug builds export
  it on every launch) rather than hand-written, then diffed to confirm the change was
  exactly the `icon_path` addition and nothing else -- `cargo test` (and so
  `cargo test export_bindings`) is still broken on this machine per the existing §9 gotcha,
  so this is the same workaround M3's notes already recorded.
- Live-CDP-verified end to end, not just code-reviewed: every sidebar section renders
  correctly in the new dark theme with zero component-level changes needed beyond the
  global token swap (confirmed on Wiki's search results *and* a real rendered article via
  `wikiArticle.css`'s pre-existing `var(--border)`/`var(--primary)`/`var(--muted-foreground)`
  tokens, and on Logs' monospace output); a palette command (`bz enchanted diamond`)
  correctly switches the active section before the target panel reacts; a forge-created
  timer resolves and shows its recipe's icon (via the same `["forge-recipes"]` cache
  ForgePanel/CommandPalette already populate — no new fetch), while a manual timer and every
  calendar event stay icon-less.

### M4 — Profile & item valuation

The goal here is **per-item valuation**, not a total networth figure. See §11 for the
reasoning. Total networth is deferred to M6 and is optional.

**4a — plumbing**
- [x] Mojang IGN→UUID resolution with a local cache
- [x] Keyed `/skyblock/profiles` fetch, on-demand + 10min TTL
- [x] Handle disabled API settings per-field; surface "player has this disabled" in the UI
      rather than rendering zeros
- [x] Profile panel: skills, slayers, dungeons, collections, HOTM
- [x] Multi-profile switcher; save tracked players

**4a implementation notes:**
- **Built and shipped without a working Hypixel API key.** Before starting, checked whether
  the 31-day account-age gate on generating a key from the Developer Dashboard had cleared —
  it hadn't. This gate isn't recorded anywhere else in this doc (there is no prior §10 #12/#15
  about it; those numbers are the unrelated Minecraft-install-path decisions) — added here as
  the first record of it, since a future session will hit the same question. Consequence:
  `ingest::profile::fetch_profiles` (the keyed `/skyblock/profiles` call) has never been
  exercised against a live response. Everything reachable without a key was built and
  live-verified for real; everything downstream of the key is best-effort and explicitly
  flagged — see below and the new §9 gotcha.
- Two chained on-demand+TTL caches, both following the cache-or-fetch shape `services::wiki`
  established for `wiki_cache` (M3): `mojang_uuid_cache` (IGN→UUID, keyless, 30-day soft
  staleness window — usernames rarely change, but a stale mapping after a rename is a real if
  rare risk a permanent cache would hide) and `profiles` (UUID→SkyBlock profiles, keyed,
  10-minute TTL per this section's spec). `profiles.data_json` stores the *entire* raw member
  object verbatim regardless of what gets parsed out of it — see the next point.
- **Member-section parsing (skills/slayers/dungeons/collections/HOTM) is best-effort, not
  verified against a live payload** — see the new §9 gotcha and `services/profile.rs`'s module
  doc comment for the full reasoning. Concretely: raw XP/amounts/perk-levels are exposed
  as-is; skill/slayer/dungeon *levels* and collection/HOTM-node *tiers* are deliberately **not**
  computed, since each needs its own numeric threshold table that would otherwise have to be
  guessed from memory rather than cross-checked against the game or wiki (CLAUDE.md's standing
  rule for exactly this kind of data, already applied to forge durations and Quick Forge in
  M2c). Every extractor degrades to `None`/zero on a missing or reshaped field rather than
  panicking, and the raw JSON stays in `profiles.data_json` either way, so a wrong field-name
  guess costs nothing permanent to fix.
- `settings::get_hypixel_api_key()` added as an internal-only accessor (never exposed to the
  frontend, unlike `SettingsStatus.hypixel_api_key_set`) — the stored key was previously
  write-only; nothing had ever read it back out.
- `CollectionsSummary.amounts` and `HotmSummary.powder_*` are `f64`, not `i64` — hit
  specta-typescript's BigInt-export guard (CLAUDE.md) on the first `cargo run` bindings
  regeneration attempt, same rule as the existing `i32`/`f64` IPC convention: a lifetime
  collection/powder total is an unbounded count, not a small bounded one.
- Added a `Player` sidebar group (`panelRegistry.tsx`) rather than filing Profile under
  `Crafting` or `Reference` — it's about one specific player's own progress, not a shared
  market or reference material, and M4d's item inspector will likely join it later.
- No palette command added (`player <ign>` or similar) — not in this section's checklist, and
  the sidebar already makes the panel one click away; can be added later if it turns out to be
  wanted.
- **Live-verified against the real running app via CDP** (same mechanism as every prior
  milestone — `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`), against
  this machine's real `sbc.db` and the real Mojang API (no key needed for that half):
  resolving `Notch` returns his real UUID and renders the "resolved, but needs a Hypixel key"
  blocked state with a working Settings-dialog link; a syntactically valid but nonexistent IGN
  (`zzzNoSuchUserzzz`) renders an explicit not-found message; tracking and un-tracking a player
  round-trip through the real `tracked_players` table (chip appears/disappears, survives the
  query cache invalidation). The keyed half (profiles fetch, all five data sections, the
  profile switcher) could not be live-verified this session for the reason above — that
  remains open until a key is available.
- One process-hygiene slip during this milestone's own verification, corrected before it did
  any damage: an early `taskkill /IM msedgewebview2.exe` (following CLAUDE.md's leftover-webview
  cleanup note literally) killed six WebView2 processes system-wide before checking their
  parent process — they turned out to belong to Windows Search/Cortana, not sbc, and simply
  respawned. No lasting effect, but the correct approach (used for the rest of the session) is
  to resolve `sbc.exe`'s own PID first and `taskkill /T` that process tree specifically, never
  the image name alone.
- **Post-implementation review pass (`rules-check` agent) found two real correctness bugs, not
  just schema-uncertainty — both fixed:**
  1. `services::profile` looked up a player's own entry in a fetched profile's `members` map
     using the *dashed* UUID `ingest::mojang` produces everywhere else. Hypixel is widely
     documented (across third-party API clients) to key that map by the **undashed** 32-hex
     UUID instead — if true, every profile lookup would have silently come back "no SkyBlock
     profiles" for every real player, regardless of their actual data. Fixed via a new
     `find_member` helper that tries the undashed form first, dashed as a fallback — like the
     rest of this milestone's member-shape assumptions, not confirmed against a live payload
     yet, but no longer confidently wrong in the one form nothing else in the codebase uses.
  2. `resolve_player`'s `MojangError::NotFound` arm served a stale cached UUID mapping
     unconditionally, with no staleness check at all — worse than the 30-day TTL it sits next
     to, since by construction any cache entry reachable in that branch is already *past* that
     TTL (the fresh-cache check earlier in the function already returns before ever calling
     Mojang otherwise). A definitive Mojang 404 is treated as authoritative now (confirmed live
     against the real API to be a reliable "no such account" signal, not a flaky one) — this
     path now returns "not found" rather than presenting a mapping Mojang just said is no
     longer valid.
  - Also fixed from the same pass: `PlayerRef` and `ProfileRef` were missing
    `data_age_seconds` (§5's "every return type carries" rule, missed on the first pass —
    both can legitimately be cache-served and stale, so this isn't cosmetic); the Slayers
    section's empty state claimed "this player has Slayer API disabled" copying the
    Skills/Collections wording, but no Slayer API toggle is known to exist — changed to a
    neutral "no data for this profile" so an unverified schema guess isn't presented as a
    specific claim about the player; `ProfilePanel.tsx` had no `isError` handling anywhere,
    so a real failure (rate limit, bad key, transient network error) rendered a silently blank
    panel — every query now has an explicit error branch; the profile-switcher and summary
    queries fired in parallel on a cache-miss, doubling a live Hypixel call for no benefit —
    `summary` now waits on `profiles` succeeding first, and skips entirely when a player has
    zero profiles (`services/profile.rs`, `list_profiles`'s own `Some(vec![])` vs `None`
    distinction was also fixed for the same reason: it returns `Some(vec![])` for "resolved
    player, zero profiles," never `None` — the earlier frontend check for `profiles.data ===
    null` in that case was dead code that never matched real data).

**4b — NBT decode (`nbt.rs`)**
- [x] base64 → gunzip (`flate2`) → `fastnbt` deserialization
- [x] Decode inventory, armor, ender chest, backpacks, wardrobe, accessory bag, storage
- [x] Tolerant parsing: unknown tags ignored, missing tags optional, never panic
- [x] Snapshot fixtures in `tests/fixtures/` from real profiles; unit tests against them

**4b implementation notes:**
- **Built and shipped without a working Hypixel API key**, same account-age-gate blocker as 4a
  (§10 row 17, re-checked before starting per that row's own instruction — still not cleared).
  `nbt.rs` decodes exactly two wire shapes that cover all 7 named containers: (a) a flat NBT root
  `{ i: [stack, ...] }` — inventory, armor, ender chest, wardrobe, accessory bag, personal vault —
  decoded by `decode_item_list`; (b) a map of `slot_index -> { type, data: <shape-a-blob> }` —
  backpacks and (presumed) storage — decoded by `decode_container_map`. Two real primitives, not
  seven per-container wrapper functions, since no caller for those exists yet (that's 4c's job
  when it wires this into `ingest::profile`); the module doc comment documents which of the 7
  containers maps to which primitive so 4c doesn't have to re-derive it.
- **`decode_item_bytes` (base64+gunzip) was moved here from `ingest::hypixel`** (its only prior
  caller, added in M2a for `extract_item_identity`) rather than duplicated — this is the "build on
  top of this decode, not re-derive it" instruction M2a's own note left for M4b. `hypixel.rs` now
  imports it; `extract_item_identity` and its auctions-tuned struct parsing were otherwise left
  untouched, and its existing two unit tests still pass unmodified.
- **Fixtures are generated, not captured from a live account** — same posture this codebase (see
  `extract_item_identity_decodes_synthetic_item`, M2a) and the community-standard reference
  project docs/SPEC.md §11 already names (`skyhelper-networth`'s own test suite does the same:
  synthetic-but-real-schema NBT, not raw captured bytes) both already use for this exact decode
  step. Field values for the 4 real fixtures in `tests/fixtures/` (`armor_boots.b64`,
  `weapon_full_enchants.b64`, `wardrobe_skull_helmet.b64`, `item_list_multiple.b64`, each with a
  `.provenance.md`) were hand-transcribed from 3 real items in
  `github.com/Altpapier/SkyHelper-Networth`'s MIT-licensed `examples/items.json` (a real player's
  decoded items, dated 2026-09-14), then re-encoded to genuine NBT bytes via `fastnbt::to_bytes` +
  gzip + base64 (`nbt::fixture_gen::regenerate_fixtures`, an `#[ignore]`d one-time generator).
- **Deliberately does not classify any slot as "empty."** While sourcing fixture values, the real
  `inventory`/`equipment`/`wardrobe`/`accessories` container arrays in that same source JSON
  showed inconsistent-looking empty-slot behavior (some containers far shorter than nominal
  capacity; others dominated by items sharing Minecraft numeric id `397`, `SKULL_ITEM`) — and the
  `397` signal turned out to be a red herring on closer inspection: it's simply how any
  head-rendered item is encoded (the real `wardrobe[0]` item used as the `wardrobe_skull_helmet`
  fixture is a genuine, fully valuable MYTHIC helmet using that same id, not a placeholder). Rather
  than guess a rule that one of those two containers would silently get wrong, `decode_item_list`/
  `decode_container_map` decode every wire entry into a real `ItemStack` unconditionally and leave
  "what counts as empty" to whoever wires this into `ingest::profile` next (4c), ideally against a
  live payload. See `nbt.rs`'s module doc comment and `docs/tasks/2026-09-14-m4b-nbt-decode.md`
  (design decision 5) for the full reasoning.
- **`cargo test` confirmed still broken on this machine**, identically to the existing §9 gotcha
  (`STATUS_ENTRYPOINT_NOT_FOUND`). Verified via `cargo build --lib --tests` (compiles clean) and
  `cargo clippy --all-targets -- -D warnings` (clean, after adding `#[allow(dead_code)] // reason`
  to `nbt.rs`'s not-yet-consumed public surface — same precedent already used in
  `ingest/calendar.rs`, `ingest/wiki.rs`, `services/forge.rs`). Additionally hand-verified the
  actual decode logic (not just that it compiles) via two temporary, immediately-deleted
  `[[bin]]` targets under `src/bin/` — a plain `fn main()` binary links the same way the
  already-working `sbc.exe` does, unlike the broken test-harness shape, so this sidesteps the
  gotcha entirely: one ran the fixture generator, the other called `decode_item_list`/
  `decode_container_map` against the real fixtures and printed the results, which were checked by
  hand against every fixture-based test's assertions before those assertions were written.
- `services/items.rs`, named in this doc's repository-layout tree (§2) but not yet created, is
  not part of 4b's scope — it isn't mentioned anywhere in the 4b/4c/4d checklists either; leaving
  it for whichever milestone actually needs it (likely 4c, alongside `services/valuation.rs`).

**4c — valuation engine (`services/valuation.rs`)** — the actual work
- [x] `value_item(item) -> ItemValuation` returning `{ base, modifiers[], total, unpriced[] }`
- [x] Price resolution order per component: bazaar → lowest BIN → sale median → NPC
- [x] Tier 1 modifiers (ship these first, ~90% of real value):
      enchantments, reforge, recombobulator, hot potato books, fuming potato books,
      stars / master stars, gemstones, ~~unlocked gemstone slots~~, pet level XP, pet items —
      slot-*unlock* cost specifically was **not** shipped this session (deliberate, confirmed
      with the user); occupied gems themselves are fully priced, and the unpriced slot-unlock
      cost always shows up as an explicit `unpriced[]` entry rather than a silent gap. See
      implementation notes.
- [x] Tier 2 modifiers (add incrementally):
      attributes & attribute shards, wither skull scrolls, art of war, art of peace, dyes,
      runes, enrichments, drill parts, Shen's auction price paid, silex, power scrolls
- [x] Modifier credit percentages in **one config table**, not scattered constants.
      Follow SkyHelper's published convention as the starting point (enchants 85%,
      recomb 80%, fuming 60%, art of war 60%, essence 75%, dyes 90%, attributes 100%,
      counter-strike 20%). These are community convention and change — make them editable.
- [x] Anything unrecognized goes into `unpriced[]` with its raw tag. **Never silently
      value an unknown modifier at zero** — that produces confidently wrong numbers.
- [x] `compare_upgrade(from, to)` — cost delta plus stat delta, the tool the AI actually
      needs for "what should I buy next"
- [x] `value_inventory` — map `value_item` across a profile, sorted descending
- [x] Cache valuations in `item_valuations` keyed by item hash + price epoch

**4c implementation notes:**
- **Built and shipped without a working Hypixel API key**, same account-age-gate blocker as
  4a/4b (§10 row 17, re-checked with the user before starting — still not cleared). Everything
  here is exercised against 4b's real-schema fixtures (`weapon_full_enchants.b64`,
  `armor_boots.b64`, themselves transcribed from a real player's real items) and against this
  machine's own real, live-polled bazaar data (`sbc.db`'s `bazaar_snapshots`) — not invented.
  Reuses `services::craft::resolve_market_price` (the same resolver `services::forge` already
  reuses) rather than a second resolver, per the user's explicit instruction.
- **`services/items.rs` (new)** is the ID-normalization layer §9's "Item ID mismatches" gotcha
  called for, built now rather than patched in later per that gotcha's own instruction.
  `enchant_bazaar_id`/`master_star_bazaar_id`/`gem_bazaar_id` were each checked against real
  bazaar product IDs pulled from this machine's own `sbc.db` before being written (not recalled
  from memory): `ENCHANTMENT_<NAME>_<LEVEL>`, ordinal-word master stars
  (`FIRST_MASTER_STAR`..`FIFTH_MASTER_STAR` — **only `FIRST` and `FIFTH` individually confirmed
  present** in this account's real snapshot; `SECOND`/`THIRD`/`FOURTH` are inferred from the
  pattern, not each independently confirmed), and `<QUALITY>_<TYPE>_GEM`.
- **Two deliberate scope trims, confirmed with the user before implementation (not silently
  dropped or silently padded with guesses):**
  1. Gemstone *slot-unlock* cost is not priced. Determining which slots were purchased (vs. the
     base item's own default layout) needs `ingest::neu_repo`'s item definitions cross-
     referenced against the player's item instance — not wired for this purpose — and no
     verified per-slot unlock-cost table exists anywhere in this codebase. Occupied gems
     themselves are fully priced (`price_gemstones`, handles both real slot shapes — see below).
     **The gap itself is always recorded as an `unpriced[]` entry** (`gemstone_slot_unlock_cost`)
     whenever an item has any `gems` at all — including when every individual gem in the same
     item *does* successfully price. Caught after the first implementation pass, prompted by the
     user asking directly whether this trim shows up in `value_item`'s actual return value or
     only in this doc: the first version didn't emit any trace for it at all, which is exactly
     the subtler version of the silent-zero bug this section's own rule exists to prevent — the
     gap was invisible in the one return value a caller (or the AI) would actually look at.
     Fixed with a regression test (`gemstone_slot_unlock_cost_gap_is_always_visible_in_unpriced`)
     specifically covering the case where every gem *does* price successfully, since that's the
     case where the gap would otherwise be most invisible.
  2. `config/reforge_stones.json` is deliberately small: only 4 entries (`hyper`, `jerry`,
     `radioactive`, `suspicious`), each independently confirmed present in real bazaar data this
     session, rather than a confident ~50-entry table recalled from training data. Most reforges
     land in `unpriced[]` with their raw name — a wrong stone-id guess would have silently
     mispriced every item carrying that reforge, worse than an honest gap.
- **Gemstone slot parsing handles two real shapes in the same `ExtraAttributes.gems` compound**
  (confirmed via 4b's own real `armor_boots.b64` fixture, which has both): a *fixed-type* slot
  where the key names the gem type directly (`"SAPPHIRE_0": "FINE"`) and a *universal* slot where
  a companion `"<SLOT>_gem"` key names the chosen type (`"COMBAT_0": "FINE"` +
  `"COMBAT_0_gem": "SAPPHIRE"`). Caught during plan review, before implementation, by checking
  the plan's original one-shape description against this real fixture.
- **`item_hash`** is a hand-written FNV-1a hash (no new dependency — `sha2` was considered and
  rejected; `std`'s `DefaultHasher` was also rejected, since `std` documents it as unstable
  across Rust versions, which would silently orphan cache rows after a toolchain bump) over
  `skyblock_id` + a canonical sort of the item's entire raw `ExtraAttributes` map — hashing the
  whole map rather than an enumerated field list means a future modifier automatically
  participates in cache-key uniqueness with no update needed here.
- **`price_epoch`** (named in this doc's own schema sketch, §3, but never defined until now) is
  the latest bazaar-sweep timestamp (`meta.last_bazaar_sweep`) — confirmed with the user. A
  cached valuation is treated as stale once a newer sweep has completed, regardless of which
  specific price source actually priced any one component.
- **`compare_upgrade`'s stat delta is parsed from each item's own `lore` text** (the numeric
  lines Hypixel already prints, e.g. `"§7Damage: §c+120"`), not computed via an independent stat
  formula — confirmed with the user; no verified stat-calculation table exists in this codebase,
  same category CLAUDE.md's data-safety rule already governs for skill/slayer/dungeon levels
  (4a) and pet XP curves (below).
- **Pet items get no XP→level conversion**, for the same reason 4a declined to compute
  skill/slayer/dungeon levels from raw XP: no verified per-rarity XP curve table exists here.
  `ExtraAttributes.petInfo` (a JSON-*string*, not native NBT — confirmed real structural
  oddity) is parsed for `type`/`tier`; pricing is attempted via a constructed, explicitly
  `provisional: true` candidate id and is expected to land in `unpriced[]` for most real pets —
  that is the correct, honest outcome, not a bug.
- **Tier 2's `ExtraAttributes` key names are unverified against any real sample or live
  payload this session** — unlike several Tier 1 fields (`rarity_upgrades`, `modifier`,
  `hot_potato_count`, `gems`), which came from 4b's real, transcribed fixture data. Each Tier 2
  handler is flagged individually in `services/valuation.rs`'s own module doc comment;
  `attributes` and `runes` specifically are recognized but never priced at all this session (no
  verified pricing convention found for either), always landing in `unpriced[]`.
- **`hot_potato_count`'s split at 10** (0-10 = Hot Potato Books, any amount past 10 up to 15 =
  Fuming Potato Books stacked on top) is documented SkyBlock game mechanics, not independently
  confirmed against a real sample this session — only the field's existence and 0-10 range came
  from 4b's real `armor_boots.b64` fixture (`hot_potato_count: 10`).
- **`cargo test` confirmed still broken on this machine**, identically to the existing §9
  gotcha. Verified via `cargo build --lib --tests` + `cargo clippy --all-targets -- -D warnings`
  (both clean), plus two temporary, immediately-deleted `[[bin]]` targets (one for Tier 1
  scenarios, one for Tier 2) that ran the real `value_item`/`compare_upgrade`/`value_inventory`
  logic against a real temp-file SQLite DB (`db::init`, migrations included) and printed results
  checked by hand against every assertion in `services::valuation`'s own test module before that
  module was trusted — same workaround 4b established, applied a second time.
- Two commits, per CLAUDE.md's "commit per logical unit" rule: Tier 1 + infrastructure
  (`services/items.rs`, the migration, both config files, `value_item`/`compare_upgrade`/
  `value_inventory`, Tier 1 handlers), then Tier 2 handlers separately.

**4d — UI**
- [x] Item inspector panel: paste/select an item, see the modifier breakdown line by line
- [x] Inventory value list with unpriced components flagged
- [x] Label everything **"sbc valuation"**, never "networth". Numbers will differ from
      SkyCrypt; the breakdown makes discrepancies inspectable instead of mysterious.
- [x] Palette: `value <item>`, `inv <ign>`

**4d implementation notes:**
- **Closes M4 (4a-4d) entirely.** Built and shipped without a working Hypixel API key, same
  account-age-gate blocker as every prior M4 sub-milestone (§10 row 17, re-checked with the user
  before starting — still not cleared).
- **Item Inspector's "select a real listing" half is genuinely live, keyless, real data** —
  `active_bins` is polled without a Hypixel key (only `/skyblock/profiles` needs one). A new
  `services::auctions::search_active_bins` (fuzzy-matches currently-active BIN listings, sorted
  cheapest-first) plus `services::valuation::item_stack_from_stored_identity` (reconstructs a
  partial `nbt::ItemStack` from the already-extracted `item_id`/`count`/`item_name`/
  `attributes_json` columns `ingest::hypixel::extract_item_identity`, M2a, already stores) let a
  player select and value a real, currently-live listing end to end — live-CDP-verified against
  this machine's actual real auction data (a real "Heroic Hyperion" listing priced 19 real
  enchantments correctly, its real `heroic` reforge correctly landing in `unpriced[]` since it
  isn't in `config/reforge_stones.json`).
- **Two real bugs caught this session, neither from a fixture — from actually exercising real
  stored/live data before trusting the code:**
  1. `fastnbt::Value`'s `Deserialize` impl has no `visit_u64` override, and serde's own default
     `visit_u64` unconditionally errors; serde_json calls `visit_u64` for every plain non-negative
     JSON number. A naive `serde_json::from_str::<HashMap<String, fastnbt::Value>>` on a real
     `attributes_json` string — which is full of small positive integers
     (`hot_potato_count`, `rarity_upgrades`, enchant levels) — silently failed and
     `.unwrap_or_default()` produced an empty map, losing every modifier on the stored-identity
     path. Caught while writing the first test for `item_stack_from_stored_identity`, before any
     live verification. Fixed with a hand-written `json_value_to_fastnbt` converter (via
     `serde_json::Value` first, which has no such gap) rather than relying on `fastnbt::Value`'s
     own `Deserialize`.
  2. Live CDP verification against a real, heavily-modified Hyperion listing found gem slot
     values can be a nested object (`{"uuid": ..., "quality": "PERFECT"}`), not always the plain
     string 4b's own real fixture happened to show (`"SAPPHIRE_0": "FINE"`) — `price_gemstones`
     silently skipped these (not even to `unpriced[]`). Fixed with a `gem_quality` helper
     accepting both real shapes; regression test added using the real structure found.
- **`ItemValuation` gained `item_label`** (found while planning, before any code was written):
  `value_inventory` sorts its output by `total`, which would otherwise silently break any attempt
  to know which item a given valuation is for. Populated from `item.item_name`, falling back to
  `item.skyblock_id`.
- **`services/profile.rs`'s `extract_inventory_items`** reads the 6 list-shape containers
  (`inv_contents`/`inv_armor`/`ender_chest_contents`/`wardrobe_contents`/
  `personal_vault_contents` under a modern `inventory` wrapper, `talisman_bag` under a separate
  `bag_contents` wrapper) — **field paths are an unverified guess**, same posture as every other
  `profiles.data_json` sub-field this module reads (see its own module doc comment); refined
  during plan review from an initially-flatter guess, but still unconfirmed against a live
  payload. `backpack_contents`/`storage` (map-shape, `nbt::decode_container_map`) are an
  explicitly deferred gap, not built this session, confirmed with the user beforehand.
- **`ProfilePanel.tsx` was refactored**, not just added to: its IGN-resolve/profile-selection
  logic was extracted into a shared `useIgnResolve` hook (`src/panels/inventoryValue/
  useIgnResolve.ts`) so `InventoryValuePanel` doesn't duplicate it. Live-CDP-verified that
  `ProfilePanel` still resolves a real IGN (`Notch`) and shows its own correct "needs a key"
  messaging identically to before the refactor — not just assumed safe because the diff looked
  mechanical.
- **Frontend command verification note**: `pnpm exec tsc --noEmit` is this repo's real type-check
  command (no `type-check`/`lint` script exists in `package.json`, and this repo uses `pnpm` —
  confirmed via `pnpm-lock.yaml` being the only lockfile present — not `yarn`/`npm`). An early
  plan draft referenced `yarn type-check` from a `next/` directory; that was a mistaken
  cross-reference to an unrelated project's conventions, caught and corrected during plan review
  before any code was written.
- **Live CDP verification performed** (per CLAUDE.md's mandated method,
  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`, sbc.exe's own PID
  targeted for relaunches rather than a blanket `taskkill` on `msedgewebview2.exe`): pasting a
  real 4b fixture and seeing its full real breakdown (enchants, recombobulator, hot potato books
  at the correct ×10 quantity, both real gemstone slot shapes, vanilla-enchant-id entries
  correctly unpriced); searching and selecting real live `active_bins` listings end to end
  (confirmed both a bare listing and a heavily-modified one); both palette commands reaching
  their target panel with the right pre-fill; `Inventory Value`'s IGN flow reaching the same
  "resolved, needs a key" state `ProfilePanel` already showed pre-refactor; grepped the diff for
  "networth" — the only occurrence is the sentence explicitly saying this *isn't* one.
- `compare_upgrade` was widened to `pub(crate)` in 4c but **has no command wrapper this
  session** — not in this task's dictated UI scope (SPEC.md's own 4d checklist never mentions
  it), left for M5's AI chat tool layer per the §5 service contract, flagged with
  `#[allow(dead_code)]` rather than silently built ahead of a real caller.

### M5 — AI chat

Split into 5a (backend: provider clients, tool schemas, streaming plumbing), 5b (chat panel UI),
5c (persistence + full live-CDP verification pass), matching the plumbing/engine/UI shape M4
used. 5a closed first; 5b (the panel itself) and 5c (persistence + verification) ended up done
together in one later session rather than as two separate passes — the panel and its persistence
were small enough, and coupled enough (chip rendering needs the same turn shape persistence
stores), that splitting them further wasn't worth it. **M5 is now closed.**

**5a — provider clients, tool schemas, streaming**
- [x] Multi-provider client (revised from the original Anthropic-only design mid-milestone —
      see §10 #18), keychain key, streaming. `src-tauri/src/ai/provider.rs` (Ollama/OpenAI-compat
      wire format + native Anthropic, both over real streaming SSE) + `src/ai/client.ts`
      (`ChatProvider` interface, `OllamaProvider`/`OpenAiCompatProvider`/`AnthropicProvider`)
- [x] Tool schemas 1:1 with §5 services — `ai::tools::list_ai_tools`, 29 tools, schemas derived
      via `schemars` on real param-shaped structs, never hand-typed JSON Schema
- [x] `list_external_tools` tool per §0 rule 5 — returns each embedded panel's name, what
      it covers, and when to send the user there. System prompt instructs redirection
      over improvisation for anything these panels own (mutations, greenhouse layouts).
      **Tested for real**: a 20-question live pass against a real local Ollama model asked two
      greenhouse/mutation questions and both correctly called `list_external_tools` and redirected
      instead of inventing mechanics — see implementation notes below for the full run.
- [x] Ollama capability detection (`ai::provider::check_ollama_status`, `GET /api/tags`) — not in
      the original checklist, added because CLAUDE.md rule 5's "don't improvise" bar demands it:
      a model without the `"tools"` capability will never emit a real tool call. Confirmed live
      against a real Ollama install and against docs.ollama.com before being relied on.
- [x] Timer creation from chat: "remind me in 40 minutes" → `create_timer`. The tool schema exists
      and the reliability pass below shows the model forming a correct `create_timer` call
      (`duration_secs: 2400, notify: true`) unprompted from "Przypomnij mi za 40 minut o farmie" —
      end-to-end execution waited for 5b/5c's real panel; **now live-verified for real** (5c
      notes): "Ustaw timer na 5 minut z etykieta 'test czatu'" from the actual chat drawer created
      a real timer, confirmed counting down in the real Timers panel.
- [x] Tool-use loop, 8-round cap, error results surfaced as tool errors not exceptions —
      `src/ai/chatLoop.ts` (`runChatTurn`), built ahead of the chat panel itself as an
      engine-before-UI pass (this project's own M2-era "plumbing/engine/UI" shape). Owns the
      round loop per §6: call → collect `ToolCallReady` events → execute each against the real
      `commands.*` the tool's name names (`TOOL_DISPATCH`, 29 entries, 1:1 with
      `ai::tools::list_ai_tools`) → append `ToolResult` turns → repeat. A dispatch miss (unknown
      tool name), invalid JSON args, a typed `{status:"error"}` result, or a thrown exception
      (e.g. IPC failure) all become `is_error: true` tool results fed back to the model — nothing
      here can throw out of the loop. Hitting round 8 still under a tool request executes that
      round's tools, then forces one guaranteed closing round with `tools: []` rather than
      cutting the turn off on a raw tool result — an empty tools list makes `ai::provider` omit
      the `tools` field from the wire request entirely, so neither API shape can return a tool
      call when it wasn't offered any, and the model must answer from what it already has. A
      turn is therefore always either a normal no-tool-calls round or 8 tool rounds + that
      forced closing round — never one that ends mid-tool-call with no prose (caught in review:
      the first version of this loop did exactly that, returning `finalText: ""` at the cap
      instead of giving the model a chance to summarize; fixed before this was reported done, so
      5c's UI does not need to special-case a "turn ended without text" state). `hitRoundCap:
      true` on the result marks that the closing round was used, purely informational for the
      UI — `finalText` is still real prose in the normal case. `roundsUsed` can be
      `maxRounds + 1` in that case.
      **5c clarification, decided before that panel was built:** the loop architecture now
      *guarantees* a real answer attempt every turn (the forced closing round above), so an
      empty `finalText` is no longer the expected shape of "hit the round cap" — but the chat
      panel must still render a plain fallback ("model nie zwrócił odpowiedzi, spróbuj ponownie"
      / "the model didn't return a response, try again") whenever `finalText` comes back empty,
      for *any* reason, rather than a blank bubble or a silent drop. This is deliberately **one
      ordinary case, not a special architectural state**: the same empty-text check covers a
      model that produces nothing even under the forced closing round, a provider hiccup that
      isn't already carried as `providerError`, or any other future cause — the panel does not
      branch on *why* `finalText` is empty, only on whether it is. `hitRoundCap` stays a
      separate, orthogonal signal (an informational badge/note — "reached the tool-call limit,
      answered with what was available" — shown whenever true, independent of whether the text
      itself is present or empty), not the trigger for the fallback.
      **Not live-tested end-to-end** — tool execution goes through real Tauri IPC (`commands.*`),
      which needs the actual running app per CLAUDE.md's CDP rule; that verification waits for
      the real chat panel. `tsc --noEmit` passes; loop mechanics were reasoned through by hand,
      not exercised against a live model this round.
- [x] Numeric validator — `src/ai/numericValidator.ts` (`findUngroundedNumbers`), wired into
      `chatLoop.ts` at the same point the `Done` event resolves into a final text answer (not a
      new call site). Soft safety net per CLAUDE.md rule 1, not a blocker: extracts number-like
      tokens (English/Polish magnitude suffixes — k/M/b, tys/mln/mld) from the model's final
      answer and flags any that don't match, within tolerance, a number from this turn's
      successful tool results, the user's own message text, or (once 5c's "attach profile"
      toggle exists) attached profile context — three allowed sources, all additive, none
      consumed by a match. Tolerance is asymmetric on purpose: 5% for a token that looks
      hand-rounded (has a magnitude suffix and ≤3 significant digits, e.g. "5M"), 0.5% for a
      precise comma-grouped figure — a model saying "≈5.2M" for a tool result of 5,234,110 should
      not flag, a model saying "12 milionów" against a 5.1M source should. Bare integers under
      1000 with no suffix/grouping are skipped outright (generic small counts, not economic
      claims), and bare 4-digit numbers in the 1900–2100 range are treated as calendar years, not
      coin amounts — both are stated, deliberate false-positive guards, not coverage gaps.
      Produces structured `NumberFlag[]` (value + text offsets) only — renders nothing; the
      actual UI badge is the real chat panel's job. Verified with 9 synthetic cases (grounded
      exact/rounded/Polish-worded numbers, a fabricated price, a user-repeated number, profile
      context as a source, and the date/percent/small-int/calendar-year false-positive guards)
      run via `node --experimental-strip-types` against the real module — this project's own
      established "prove it works when there's no test runner" pattern (§9), applied to TS since
      there still isn't a JS test runner in `package.json`.
- [x] System prompt per §6 — `src/ai/systemPrompt.ts` (`buildSystemPrompt`), now a real shared
      module (5a's version was inline in a disposable harness, deleted with it). Carries all of
      §6's required points (tool-only numbers, stale-data reporting, show-disagreement, dated
      guide opinion, `list_external_tools` redirection) plus a new paragraph, "FINISH WHAT YOU
      START", added specifically to close the one 5a reliability-test miss: a model that reasoned
      in text about needing to check the market before judging a price, but never emitted the
      tool call. **Re-tested for real**, not assumed fixed: a disposable `[[bin]]`
      (`src/bin/verify_prompt.rs`, same §9 temp-bin convention as 5a — `ai` flipped to `pub mod`
      for its duration, reverted after — deleted after the run) sent the exact failing question
      ("is 200M coins a good price for Necron's Handle") through real local Ollama
      (`qwen2.5:7b`, the same model 5a used) with the new prompt, 4 times in a row. **Result:
      4/4 now emit a real tool call** (`get_sale_history`/`get_bazaar_history`/`search_bazaar`,
      varying — tool *choice* still isn't perfectly consistent, but the announced-and-stopped
      failure mode did not recur once). Not a large-sample guarantee against regressing on other
      questions, but a direct fix confirmed on the exact case that failed.
- [x] Chat panel: streaming, collapsible tool chips, conversation history — deferred to 5c by
      design this round (not an oversight — see the note above each of the three items above
      about producing structured data, not rendering); **built and live-verified in 5c**, see
      that section below.
- [x] "Attach my profile" context toggle — deferred to 5c; `chatLoop.ts`/`numericValidator.ts`
      already accepted `profileContextText` as a third allowed source so the panel work only
      needed to populate and pass it through, not change the engine. **Built in 5c** — see that
      section for what was and wasn't verified live (no Hypixel API key on this dev machine).

**5a implementation notes:**
- **Provider architecture pivot, mid-session.** The milestone started from §6's original
  Anthropic-only design (client scaffolding, tool-schema generation via `schemars`, and streaming
  SSE parsing were built against it first, using the `claude-api` skill's live-verified request/
  event shapes) before being redirected to the multi-provider, local-default design in §10 #18.
  The Anthropic-specific work wasn't wasted — `ai::provider::stream_anthropic` is the real,
  fully-implemented native-format path, just no longer the default.
- **Every outbound provider HTTP call happens in Rust, confirmed deliberately, not by default.**
  Asked directly whether `ai/client.ts`'s providers should call providers' HTTP endpoints straight
  from the webview (simpler, common in Ollama-desktop-app patterns) or proxy through Rust; kept in
  Rust to preserve the existing "secrets are write-only, never read back to the frontend"
  precedent `settings.rs` already established for the Hypixel/Coflnet keys, and to keep rule 2
  literal. Cost: `ai::provider` has to normalize two distinct wire formats (OpenAI-compat and
  Anthropic-native) into one `AiStreamEventKind` stream itself, rather than delegating that to a
  TS-side per-provider class.
- **`serde_json::Value` cannot cross specta's IPC boundary as-is.** `schemars`-generated tool
  schemas and model-produced tool-call arguments are both arbitrary JSON; a first attempt exposing
  them as `serde_json::Value` fields failed bindings export (`AiStreamEventKind` / `AiToolDef` /
  `ToolCall`) with specta's BigInt-export guard (CLAUDE.md's i64-narrowing rule) — specta's own
  built-in `serde_json::Number` mapping always models an `i64`/`u64` arm internally, regardless of
  whether real values ever reach that magnitude. Fixed by carrying them as JSON-encoded `String`
  fields (`arguments_json`/`input_schema_json`) instead — the same string-blob-crossing-IPC pattern
  this codebase already uses for `attributes_json`/`data_json`/`breakdown_json`, not a new one.
- **`stream_chat` takes an `on_event` callback, not an `AppHandle`, by design.** The natural first
  draft had `ai::provider::stream_chat` emit `AiStreamEvent`s directly via a Tauri `AppHandle`
  (mirroring `ingest::timers::TimerNotification`) — but that makes it uncallable outside a running
  Tauri app, unlike every other service function in this codebase. Refactored to take
  `&mut (dyn FnMut(AiStreamEventKind) + Send)` instead; `commands::stream_ai_chat` is now the only
  place that turns those callbacks into real `AiStreamEvent`s. This is what let the mandatory
  reliability test below run as a disposable `[[bin]]` against real Ollama + real `sbc.db` data,
  the same "temp bin exercises real logic when the GUI/`cargo test` aren't available" pattern
  M4b-d already established (docs/SPEC.md §9) — `ai`/`db`/`services` were temporarily flipped to
  `pub mod` for that bin's duration and reverted once it was deleted.
- **§5's `search_items`/`get_item`/`get_craft_cost`/`compare_craft_vs_buy` were never built as
  separate functions** (same gap M2's own notes already recorded) — their AI tools reuse
  `search_recipe_items`/`get_recipe_tree` instead, same precedent, not a new trim.
- **`compare_upgrade` finally got its command wrapper** (flagged as missing since 4d) — plus a new
  `compare_upgrade_active_bins` service wrapper, since the AI (and any real caller) only ever has
  two `ActiveBinRef`s from a prior `search_active_bins` call, never a raw `nbt::ItemStack`.
- **`list_external_tools`'s config is a separate file from `src/panels/external/externalTools.ts`
  (M3b)**, not a shared source — confirmed as the right call rather than an oversight: the
  frontend one needs `url`/`command`/`panelId` for routing, the new
  `src-tauri/config/external_tools.json` needs a model-facing `covers`/`when_to_use` description.
  Kept in sync by hand; noted in both files' doc comments.
- **cargo clean was required mid-session** — the dev machine's D: drive was at 100% full (184MB
  free out of 682GB) partway through, and a build failed on `Za mało miejsca na dysku` (out of
  disk space) while archiving, not a code error. `cargo clean` freed 35GB from a stale `target/`
  (11GB), unblocking the rebuild. The drive being otherwise nearly full is a machine-wide issue
  flagged to the user, not something this session tried to fix beyond its own build cache.
- **Mandatory reliability test, run for real** (not skipped, not simulated): 20 real questions
  (mix of Polish/English, matching how the app's actual user talks to it) against this machine's
  actual installed Ollama (`qwen2.5:7b` — the strongest tool-capable model actually pulled here;
  `qwen3-coder:30b`/`gpt-oss:20b`, this doc's suggested defaults, were not pulled this session,
  flagged rather than silently substituted without saying so), through the real `ai::provider`
  streaming path and real `ai::tools::list_ai_tools` schemas, executing tool calls against a real
  **copy** of this machine's own `sbc.db` (real bazaar/recipe/forge data; a copy, not the live
  file, so nothing in the test could corrupt real app state — `create_timer`/`cancel_timer` calls
  were logged but deliberately not executed by the harness for the same reason). Capability
  confirmed first (`check_ollama_status` reported `model_supports_tools: true`).
  **Result: 18/20 (90%) triggered at least one tool call.** Breakdown: 15 straightforward
  quantitative/factual questions (bazaar prices, recipes, forge profits, auction stats, calendar,
  wiki search) all correctly called a tool, generally the expected one (one used `get_sale_history`
  where `get_auction_stats` would have been the sharper choice for an "average price" question —
  a reasonable-but-imperfect pick, not a miss); both `create_timer`/`cancel_timer` control
  questions formed well-shaped calls; **both mutation/greenhouse questions correctly called
  `list_external_tools` and redirected** (the mandatory M5 test case); a bare arithmetic control
  question ("2+2") correctly triggered no tool call at all, showing the model isn't
  over-triggering. **The one clear miss**: a subjective price-comparison question ("is 200M coins
  a good price for Necron's Handle") — the model reasoned in *text* about needing to check the
  market first but never actually emitted the tool call, despite the system prompt's explicit
  instruction to gather data before judging on exactly this kind of question. This is a real
  reliability gap worth carrying into 5b's prompt tuning, not one this session tried to paper
  over. Full per-question transcript was reviewed by hand before reporting this number; the test
  harness and its DB copy were deleted after the run per the temp-bin convention.

**5c — chat panel, persistence, full live-CDP verification**
- [x] Chat panel: streaming text, collapsible tool-call chips (name + args + truncated result),
      conversation history persisted in SQLite — `src/panels/chat/` (`ChatDrawer.tsx`,
      `useChatSession.ts`, `ToolCallChip.tsx`, `profileContext.ts`), a persistent docked drawer
      per the M3.5 Stage 1 decision (§8 M3.5 notes), toggled from a new bottom-of-sidebar "AI
      Chat" button (`Sidebar.tsx`), not its own section. `chatLoop.runChatTurn` gained an
      additive, optional `liveHandlers` field (`RunChatTurnLiveHandlers`: `onRoundStart`/
      `onTextDelta`/`onToolCallStart`/`onToolCallDone`) so the panel gets live streaming text and
      chip state as a turn runs, not just the aggregated result once it's done — 5a's engine had
      no such hook (by design, "producing structured data, not rendering"), and this was the one
      addition needed to that file rather than a rendering-only change.
      - Persistence: new migration `0015_chat_history.sql` (`chat_conversations`,
        `chat_messages` — one row per `ChatTurn`, verbatim as JSON, same string-crosses-the-
        boundary convention as `arguments_json` et al., applied here to SQLite instead of IPC),
        `services::chat` (create/list/get/append/delete, unit-tested — see below), 5 new
        commands (`create_chat_conversation`/`list_chat_conversations`/`get_chat_conversation`/
        `append_chat_turns`/`delete_chat_conversation`). Conversation/message ids are `i32` at
        every public boundary (service functions and commands alike), narrowed from SQLite's
        native `i64` rowid only inside `queries.rs` — the same pattern `timers.rs` already
        established, followed here rather than re-derived, and required by CLAUDE.md's
        i64-narrowing rule regardless (a first pass leaking `i64` through `services::chat`'s own
        signatures was caught before this was reported done).
      - System prompt turns are **not** persisted — `useChatSession.ts` re-derives
        `buildSystemPrompt()` (and the profile-context turn, when attached) fresh on every send,
        so `chat_messages` only ever holds `User`/`Assistant`/`ToolResult` turns. Reloading a
        conversation (`groupPersistedTurns`) reconstructs one "cycle" (user bubble → tool chips →
        closing assistant bubble) per user turn by walking that stored sequence — verified live to
        round-trip byte-for-byte (see below).
- [x] "Attach my profile as context" toggle — a checkbox in the drawer's footer. When on, the
      current send fetches `get_profile(default_ign, null)` and (a) prepends the compact text
      `profileContext.ts`'s `buildProfileContextText` builds as a second `ChatTurn::System` turn
      (so the model has it without needing to call `get_profile` itself) and (b) passes the same
      text through as `profileContextText`, the validator's third allowed source per 5a. A failed
      profile fetch (no key, player not resolvable, etc.) is swallowed, not fatal — the send goes
      out without the attachment rather than blocking the whole message.
- [x] Empty-`finalText` fallback UI per the 5a note above — `useChatSession.ts` computes one
      `isEmpty = !providerError && finalText.trim() === ""` and `ChatDrawer.tsx`'s `FallbackBubble`
      renders on that alone, with no separate branch for *why* it's empty; `hitRoundCap` renders
      as an independent badge regardless of whether text is present. A genuine `providerError`
      still gets its own distinct error bubble (the real reason is more useful there than the
      generic fallback text) rather than being folded into the same case.
- [x] End-to-end live-CDP verification against the real running app — **all four mandatory cases
      passed for real**, driven via a small reusable CDP harness
      (`cdp.mjs`: `Runtime.evaluate`/real `Input.dispatchMouseEvent`+`Input.insertText`/
      `Page.captureScreenshot`, this session's scratch dir), against real local Ollama
      (`qwen2.5:7b`, the only tool-capable model actually pulled here, same as 5a) and real
      `sbc.db`:
      1. **Normal tool-calling conversation**: "Jaka jest teraz cena sprzedazy Enchanted Diamond
         na bazaarze?" → real `get_bazaar_product` call (chip showed real arguments/result,
         collapsed and expandable), real streamed answer correctly reporting the bazaar sell
         price *and* the ~29s data age per the system prompt's staleness rule.
      2. **Greenhouse/mutation redirect**: a crop-mutation question → real `list_external_tools`
         call, answer correctly pointed at the Sky Mutations panel instead of improvising
         mechanics — the mandatory §6 test case, reconfirmed against the real chat panel (5a only
         had this against a disposable harness).
      3. **Numeric validator trigger**: hit organically, not forced — a question asking for a
         6-months-ago Hyperion price (data no tool provides) made `qwen2.5:7b` fabricate two
         numbers (partly garbled into a non-answer in Chinese, a real small-local-model failure
         mode, not this session's bug); both were correctly flagged and rendered as amber
         "⚠ unverified" badges in the final bubble.
      4. **Timer from chat**: "Ustaw timer na 5 minut z etykieta 'test czatu' i wlacz
         powiadomienie." → real `create_timer` call (chip showed the real new row, id 23), and
         the new timer was independently confirmed counting down in the real Timers panel — a
         different panel than the one driving it, the cross-layer check that matters here.

      Additionally verified: a full app restart round-trip of persistence (new chat → past
      conversation reopened from the history list → identical user bubble/chip/answer re-rendered
      from `chat_messages`, confirmed against `sqlite3` directly, not just the UI); the
      Ollama-capability-check blocked state (`ai_model` unset → explicit banner, no request sent);
      the Settings dialog's new AI section end-to-end (provider/base-URL/model saved, "Check
      Ollama status" reporting real installed models and tool-calling support). Test conversations
      and the test timer were deleted afterward so this didn't leave debris in the user's real
      app state.

      **Not verified live**: the "attach profile" happy path (a model actually answering from
      attached profile numbers) — this dev machine has no Hypixel API key configured (a
      pre-existing gap, same one flagged since M4a's own notes, §9), so `get_profile` always
      returns `"no Hypixel API key configured"` here. What *was* confirmed: the failure is caught
      and doesn't block the send (real error observed, real graceful fallback), and
      `buildProfileContextText` produces correct output against a synthetic-but-real-shaped
      `ProfileSummary` (verified via a direct dynamic-import call into the real compiled module,
      not a reimplementation). The full path needs a real key to close out. The empty-`finalText`
      fallback bubble was also not observed live this session (`qwen2.5:7b` never returned
      literally nothing, even on its worst-quality answer) and wasn't forced synthetically either
      — it rests on the code path being simple, type-checked, and directly following from
      5a's already-verified `hitRoundCap`/`finalText` contract, not on a live repro.

**5c implementation notes:**
- `cargo build --lib` and `cargo clippy --all-targets -- -D warnings` both clean throughout.
  `cargo test` is still broken on this machine (§9) — `services::chat`'s new unit tests were
  instead exercised the established way: a temporary `[[bin]]`
  (`src-tauri/src/bin/verify_chat.rs`, `ai`/`db`/`services` flipped to `pub mod` for its duration
  and reverted after) ran the exact same create/list/append/get/delete sequence against a real
  temp-file SQLite DB via `db::init` (not `open_test_db`, which is `#[cfg(test)]`-gated and so
  invisible to a plain bin) — all assertions passed, then the bin was deleted.
- `npx tsc --noEmit` clean, both against a hand-written `bindings.ts` addition (this project's
  established "hand-write first, verify byte-for-byte after a real regen" pattern, §9) and again
  after a real `pnpm tauri dev` run regenerated it for real — the two matched.
- `RunChatTurnLiveHandlers` is additive-only: every field optional, and `runChatTurn`'s return
  value/behavior is unchanged whether or not it's passed. Chosen over having the panel re-derive
  progress from polling or from a second event channel, since the engine already has exactly the
  right moments (round start, each delta, each tool call ready/done) and threading them through
  one extra parameter is simpler than duplicating that sequencing in the UI layer.
- [ ] `guides` + `guide_chunks`, sqlite-vec, embedding pipeline
- [ ] `ingest <url>` flow with manual date/trust prompts
- [ ] `search_guides` tool + provenance badges in chat
- [ ] Notes panel, same embedding pipeline
- [ ] **Optional:** total networth via Node sidecar running `skyhelper-networth` (npm,
      v2.2.0+). Pass profile JSON + museum data in, get a breakdown out. Do not port it
      to Rust — see §11. Ship the app fully functional without this.
- [ ] Price alerts + OS notifications
- [ ] Global hotkey → compact always-on-top overlay window
- [ ] Auto-update via Tauri updater

---

## 9. Gotchas

- **Bazaar volume vs. row count.** ~1900 products × 1440 polls/day. Batch inserts in a
  single transaction per poll or SQLite will be the bottleneck.
- **Auction sweep cost.** 70+ sequential pages at ~1/s is over a minute per sweep. Run it
  off the UI thread, make it cancellable, and never block startup on it.
- **NBT is not optional.** Enchants, reforges, stars, gemstones, attributes all live in the
  NBT blob. Everything in M4 depends on it. Budget real time.
- **Unknown modifiers must be loud.** A modifier you don't recognize valued at 0 makes the
  whole figure wrong in a way nobody can see. Always return it in `unpriced[]`.
- **Modifier percentages are convention, not fact.** They shift as the community
  re-litigates them. Config table, not constants.
- **Item ID mismatches.** Bazaar product IDs, auction item tags, and NEU-REPO IDs mostly
  agree but not always (enchanted books, pets, runes are the usual offenders). Build a
  normalization layer in `services/items.rs` early rather than patching call sites later.
- **`items.category` is unpopulated (M1).** NEU-REPO's `items/*.json` files have no reliable
  per-item category field to parse — `tier` can be inferred from the lore's rarity line, but
  there's no equivalent source for category. It's `NULL` for every row until a real source
  (NEU's separate constants/category data, or a different heuristic) is wired up. Don't
  assume it's populated when building M2+ features that might want to filter/group by it.
- **Pets and enchanted books** need special handling in both craft cost and networth.
  Ship without them if needed, but leave the seams.
- **Game updates break assumptions.** Skyblock reworks whole systems. Keep parsing tolerant:
  unknown fields ignored, missing fields optional, never panic on a schema surprise.
- **Embedded webviews are invisible to the AI.** Anything in a `WebviewPanel` (Sky
  Mutations, etc.) cannot be reached by tool calls. The chat should know these panels
  exist and be able to say "open the greenhouse planner for that" rather than attempting
  to answer mutation questions from memory. Add a `list_external_tools` tool returning
  names + descriptions so it can redirect instead of hallucinating.
- **Do not fetch on render.** If a panel triggers a network call on mount, that is a bug.
- **Vanilla resource-pack cache location is still unconfirmed, same risk class as the "most
  recently modified jar" heuristic.** `.minecraft/server-resource-packs/` is the standard,
  long-stable Mojang convention and is what `ingest::icons::find_hypixel_pack_in_vanilla_dir`
  checks first, but it has never been seen populated on the development machine — the real
  confirmed location on that machine is Lunar Client's own cache instead (see below). Treat the
  vanilla path as a working assumption, not a confirmed fact, until verified on a machine that
  actually has it. Files under either location are named by bare SHA1 hash with **no `.zip`
  extension**; discovery must try opening every candidate as a zip regardless of name, never
  glob by extension.
- **Lunar Client stores its own data directly under the user's home directory on every OS**
  (`~/.lunarclient`), not an OS-specific app-data location the way vanilla Minecraft does — and
  a server-pushed resource pack lands under a per-profile
  `~/.lunarclient/profiles/<profile>/downloads/<random-id>/<sha1>`, tracked in that same
  `downloads/` folder's `log.json` (NDJSON, one download event per line: `url`, `hash`, `id`).
  Confirmed against a real install; unconfirmed on macOS/Linux Lunar installs, and Lunar's own
  content-addressed `shared/assets` store (a *different* cache, the Mojang launcher-asset
  format) does **not** hold resource packs — only launcher chrome (icons, panoramas). Don't
  confuse the two stores.
- **The item-model "parent-field trap."** Modern Minecraft item-model JSON often carries both a
  `parent` field (a fallback/inheritance reference, typically to a generic template like
  `minecraft:item/generated`) and the real per-item texture under `textures.layer0` reached only
  through a branching node (`select`/`condition`/`range_dispatch`/`composite`). A resolver that
  reads `parent` when it fails to fully resolve a branch — instead of treating "the branch didn't
  resolve" as a hard miss — will silently render the generic template icon and report success. It
  looks like a working icon in a quick check; it's wrong for every item whose real texture lives
  behind a branch the resolver didn't handle. `resolve_model_refs` never reads `parent` at all,
  by design (§3.6) — this is the failure mode that guardrail exists to prevent, not a described
  symptom that was ever observed live in this codebase's shipped icons (its pre-rewrite branch
  handling had other bugs — wrong case/layer selection — but never fell back to `parent`).
- **A branch-selection bug and a stale-cache bug look identical in the UI and are not the same
  fix.** An icon that's visibly wrong in the running app can be wrong because the *resolver*
  picked the wrong texture (fixed by correcting `resolve_model_refs`, §3.6) or because that row
  was resolved and cached via a *worse* tier before a better one existed. `item_icons` **does**
  revisit worse-tier rows since `501a3e7` (§3.6), but only when the pack/jar's own file
  signature changed — a resolver *code* fix (e.g. the post-M4 `ItemModel` vanilla-tier fix, §3.6)
  doesn't retrigger it, so an already-cached wrong `vanilla` row stays wrong until the pack/jar
  changes or the row is cleared by hand. Diagnose which one you're looking at —
  `item_icons.source` for the affected row, and whether a resolver change vs. a resource change
  is what would actually improve it — before assuming a resolver fix alone will self-heal an
  already-cached row.
- **Superseded — see §3.6's "`ItemModel` prefix bug, found and fixed" note.** This gotcha
  originally described the Hypixel-pack tier's item lookup as a bare `item_id.to_lowercase()`
  match against the pack's own filename stems with no alias table, silently failing for any
  item whose NEU-REPO id has no naming relationship to the pack's name (`TITANIUM_DRILL_3`
  vs. `titanium_drill_dr_x555`) and concluded a manual alias table would be needed to fix it.
  That's no longer the whole story: `resolve_icon` now tries the nbttag's own
  `hypixel_skyblock:`-namespaced `ItemModel` value directly, *before* this basename lookup,
  which resolves `TITANIUM_DRILL_3` and 226 other affected items correctly with no alias
  table. The bare `item_id.to_lowercase()` lookup described here still exists and still runs
  — as the fallback for items where `ItemModel` is absent or `minecraft:`-namespaced instead
  — so it can still silently miss an item whose id has no relationship to the pack's naming
  *and* has no usable `ItemModel` hint, but that combination wasn't found to still occur for
  any real item as of the fix (`docs/ICON_AUDIT_FINDINGS.md` found `ItemModel` present and
  `hypixel_skyblock:`-namespaced for every previously-known id-mismatch case).
- **`cargo test` does not run on this dev machine — do not treat green unit tests as proof of
  anything here until this is fixed, and do not assume this note is stale without re-checking
  it yourself.** The compiled test-harness binary fails to even launch:
  `STATUS_ENTRYPOINT_NOT_FOUND` (0xC0000139), on every test in the crate, not just M3's.
  Verified during M3 (docs/SPEC.md §8 M3 notes) via direct investigation, not assumed:
  - Reproduces in real, unsandboxed PowerShell (harness sandbox explicitly disabled) — not a
    sandbox/harness artifact.
  - Reproduces from a fully clean build (`cargo clean` first) — not stale incremental state.
  - Reproduces on pre-existing tests (`services::forge::tests`) that predate M3 — not caused by
    the wiki work.
  - Does **not** reproduce in a brand-new trivial `cargo new --lib` project on the same
    machine — not a machine-wide Rust/Windows issue, something specific to this crate's build
    graph on this toolchain.
  - Ruled out as the cause: the `cdylib` crate-type (temporarily dropping it from `[lib]
    crate-type` in Cargo.toml doesn't fix it) and `tauri-build`'s `STATIC_VCRUNTIME`
    static-CRT-linking trick (its gating env var is unset in this environment, so that code
    path never runs).
  - **Also ruled out, since first written here: linker/toolset version.** Build Tools for
    Visual Studio 2026 (MSVC 14.51.36231, `E:\VS_2026`) is now installed alongside VS2019's
    14.29.30133, with the "Desktop development with C++" workload. Getting cargo to actually
    pick it took a project-scoped `src-tauri/.cargo/config.toml` pinning
    `target.x86_64-pc-windows-msvc.linker` plus explicit `/LIBPATH:` rustflags for the new
    MSVC lib dir and the Windows Kit 10.0.26100.0 `um`/`ucrt` lib dirs — this machine's
    persisted **User-level** `LIB`/`INCLUDE`/`PATH` environment variables turned out to be
    hardcoded to the VS2019 paths from an earlier manual setup (confirmed via
    `[Environment]::GetEnvironmentVariable(..., "User")`), and that pollution survived even
    inside a freshly-run VS2026 `vcvarsall.bat` — `where link.exe`/`where cl.exe` listed the
    2026 tools first, but `LIB`/`INCLUDE` still resolved to the 2019 paths verbatim. With the
    linker correctly pinned (confirmed via `cargo build -v` showing `-C linker=E:/VS_2026/...`
    on every rustc invocation, and via `dumpbin /headers` on the rebuilt test binary showing
    `14.51 linker version` and today's timestamp) and a full `cargo clean` first: **the test
    harness fails identically** — same `STATUS_ENTRYPOINT_NOT_FOUND`, and `dumpbin /dependents`
    shows the exact same small DLL-dependency delta against the working `sbc.exe` as before
    (extra `userenv.dll`; missing `shlwapi.dll`, `VCRUNTIME140_1.dll`,
    `api-ms-win-crt-convert-l1-1-0.dll`) with either linker version. A materially newer linker
    changes nothing, so the toolset-version theory is dead — whatever's wrong is specific to
    how this crate's *test-harness* binary gets linked differently from its `[[bin]]` target,
    independent of which MSVC generation does the linking. The `.cargo/config.toml` is left in
    place (harmless, `cargo build`/`clippy` both still pass with it) since it's still the newer,
    better-supported toolset going forward — it just isn't the fix.
  - `cargo build` and `cargo run` (the actual app) are unaffected — this is specific to the
    `cargo test` harness binary shape.
  - **Not yet tried:** comparing the actual link-time flags/manifest between the `[[bin]]` and
    test-harness builds (e.g. via `cargo build -v`/`cargo test -v` diffed side by side) to find
    *which* flag or embedded resource differs — the DLL-dependency delta above is the same
    concrete, reproducible starting point for that.

  **Until this is fixed, the only real verification methods on this machine are `cargo build` +
  `cargo clippy --all-targets -- -D warnings` for Rust correctness, and live interactive testing
  of the running app (see the CDP note below / CLAUDE.md) for behavior — not `cargo test`.** A
  future session must not report a milestone "tested" on the strength of unit tests alone while
  this gotcha still applies; re-run the exclusion checks above first if there's any doubt it's
  been resolved.
- **The Hypixel `/skyblock/profiles` member-object schema used by `services::profile` (M4a) is
  unverified against a live payload.** Built while this account's Hypixel Developer Dashboard
  key request was still blocked by the 31-day account-age gate (§10 #17) — the field names
  `extract_skills`/`extract_slayers`/`extract_dungeons`/`extract_collections`/`extract_hotm`
  look for (`player_data.experience_skill_*`, `slayer.slayer_bosses.<boss>.xp`,
  `dungeons.dungeon_types.catacombs.experience`, `dungeons.player_classes.<class>.experience`,
  `collection`, `mining_core.*`) are best-effort from long-standing community documentation of
  the API, not confirmed the way this project's other external-data assumptions have been
  (forge durations against the wiki, calendar rules against `{{LiveCountdownBox}}` templates,
  wiki timestamps against real fetched values). Every extractor is defensive by construction —
  a missing/renamed top-level key makes the whole section `None` (renders as "player has this
  disabled" rather than a wrong number), a missing/renamed leaf field inside a present section
  defaults to zero, and the full raw member JSON is kept verbatim in `profiles.data_json`
  regardless — so nothing is lost if a guess turns out wrong, but **do not treat any rendered
  skill/slayer/dungeon/collection/HOTM number as confirmed fact** until this has been
  cross-checked against a real fetch. The first session with a working key should: fetch one
  real profile, diff its member JSON against what each extractor currently expects, and fix any
  mismatch directly against ground truth rather than another guess. Skill/slayer/dungeon
  *level* and collection/HOTM-node *tier* computation was deliberately left unbuilt for the same
  reason (see the M4a implementation notes) — those need their own verified numeric tables, not
  more schema guessing.

---

## 10. Decisions

Settled:

| # | Question | Decision |
|---|---|---|
| 1 | Tauri vs. Electron | **Tauri 2** |
| 2 | Rust pollers vs. Node sidecar | **Rust** |
| 3 | Raw bazaar snapshot retention | **7 days**, then roll to candles and prune |
| 4 | Valuation approach | **Per-item in Rust; total networth optional via sidecar** |
| 10 | Item icon cache storage | **Files on disk** (`<app_data_dir>/icons/`) + a small SQLite index (`item_icons`), not BLOBs — lets the frontend read them via Tauri's asset protocol with no IPC round-trip for bytes |
| 11 | Vanilla item icon source | **Extract from the user's own local Minecraft install** (client jar in the default per-OS location); no bundled Mojang-derived sprite set, no third-party CDN — avoids any redistribution question. No install found → vanilla icons stay unavailable |
| 14 | Is a Hypixel-pack icon tier worth the complexity? | **Yes, confirmed by measurement** — 836 of 4087 non-skull items improve (16 net-new, 820 upgraded from a mismatched vanilla icon to the real one), against real NEU-REPO data, a real pack snapshot, and a real vanilla jar. See §3.6 |
| 13 | Hypixel-pack auto-discovery on a real machine | **Wired**, `find_hypixel_pack`: vanilla `server-resource-packs` first (unconfirmed populated, see §9), then Lunar Client's per-profile `downloads/` cache (confirmed against a real install via its `log.json` audit log). Re-discovered fresh every NEU-REPO sync — no separate polling mechanism needed. An item already resolved via a worse tier before the pack was found **is** revisited once the pack's on-disk signature changes (`501a3e7`) — see §3.6/§9 |
| 16 | M3.5 Stage 2 shell decisions | **Sidebar, one section full-window at a time** (VS Code/Discord-style), replacing the M0 always-visible `react-resizable-panels` grid entirely at the top level. **Mount strategy: hybrid** — every section unmounts on switch-away except webview-backed ones (Sky Mutations et al.), which stay mounted and are merely hidden via CSS so the embedded iframe and its own back/forward stack survive. **Split-view scoped to exactly two pairs**, both "an economy panel + the live bazaar price it's computed from": Recipes+Bazaar and Forge+Bazaar, via a shared `BazaarDetailPane` component, wired through each panel's *existing* expand-toggle interaction rather than a new click target. **Panel-layout persistence removed** (`get_panel_layout`/`set_panel_layout`) — it only ever persisted the outer grid's flex weights, which no longer exists. **Theme: committed dark-only**, gold = coin/value, cyan = data freshness, gain/loss kept as separate semantic tokens, Geist Mono added for tabular numerics. **M5 chat: persistent docked drawer** (not built yet — M5 doesn't exist; this only fixes where it will live) |
| 18 | AI provider default (M5) | **Local Ollama by default, not Anthropic** — revised mid-M5 after the original single-provider design was already scaffolded. Reasoning: rule 2 (local-first) and rule 6 (read-only, ToS-safe, no hosted backend) both lean toward the app's core loop costing the user nothing and depending on no external service by default; an AI chat feature is the one part of this app that *needs* an LLM API, but it doesn't need a *paid cloud* one to be useful, and gating the whole feature behind an API key the user has to pay for undercuts "local-first" for anyone who just wants to try it. Three providers behind one `ChatProvider` interface instead: **`ollama`** (default, zero cost, no key) — Ollama's own OpenAI-compatible endpoint, `qwen3-coder:30b` suggested as the most reliable local tool-calling model, `gpt-oss:20b` for weaker hardware, but the app works with whatever tool-capable model the user has (capability checked live via `GET /api/tags`'s `capabilities` array, never assumed). **`open_ai_compat`** — same wire format, configurable `base_url` + key, a bridge for OpenRouter or any other OpenAI-compatible host on a machine without a capable local GPU. **`anthropic`** — native Messages API, fully implemented (not a stub), kept as an opt-in "premium" path rather than the default. All three still funnel through Rust for the actual HTTP/SSE (rule 2: never from the webview) — only the wire-format-shaping and default `base_url` differ per provider. **Real measurement, not assumed:** a 20-question reliability pass against a real local `qwen2.5:7b` (the strongest tool-capable model actually installed on the dev machine — `qwen3-coder:30b`/`gpt-oss:20b` were not pulled this session) through the real tool-use path scored 18/20 (90%) triggering a tool call, including both mandatory greenhouse/mutation questions correctly redirecting via `list_external_tools`; the one clear miss was a subjective price-comparison question where the model reasoned in text about needing to check the market but never emitted the tool call — see the M5 implementation notes for the full transcript-level breakdown. See §6 for the full design. |
| 19 | Icon audit findings — act on them, or file for later? | **Acted on immediately** (`docs/ICON_FIX_KICKOFF.md`, same session as the diagnostic report): the `ItemModel` prefix bug was one small, well-localized, high-confidence fix (227 items, reuses existing resolution code, verified byte-for-byte against real data) rather than a speculative redesign, so it shipped the same session instead of sitting in a findings doc. See §3.6's "`ItemModel` prefix bug, found and fixed" note and `docs/ICON_AUDIT_FINDINGS.md`/`docs/ICON_FIX_KICKOFF.md` for the full trail. The three items the audit explicitly left out of scope (§10 unaffected: 229 `minecraft:skull` NPC/mob rows, ~81 vanilla color-variant blocks, leather-armor dye tinting) are still open — nothing here resolves those. |

Still open, defaults apply until you say otherwise:

| # | Question | Default |
|---|---|---|
| 5 | Coflnet from day one? | **No** — optional, M2, off by default |
| 6 | Embedding provider | **Voyage** |
| 7 | Multi-account tracking in v1? | **Tracking yes, alerts single-account** |
| 8 | Ship as installer or run from source? | **Run from source until M4** |
| 9 | Project name | `sbc` placeholder |
| 12 | Custom Minecraft install path (not auto-detected) | **Not yet settable** — no settings field exists; a non-default install location means vanilla icons stay unavailable until this is added |
| 15 | Unified "asset sources" settings (manual jar path + manual pack path) | **Not yet built** — a manual override matters most as a fallback for a machine `find_hypixel_pack`/`find_minecraft_jar` can't auto-locate (e.g. an unsupported launcher); worth adding now that auto-discovery (#13) is live and its blind spots are known |
| 17 | Hypixel Developer Dashboard key — 31-day account-age gate on this account | **Still blocked as of M4's close (4d).** Hypixel requires the requesting account to be at least 31 days old before it will issue a key from the dashboard; checked before starting M4a and re-checked with the user directly before 4b, 4c, and 4d — still hadn't cleared each time. Every M4 sub-milestone shipped the same way: as far as possible without a key, with the specific unverified pieces flagged in each one's own implementation notes rather than silently assumed correct. **What's still open when a key does arrive:** (1) `services::profile`'s member-JSON section extractors (skills/slayers/dungeons/collections/HOTM, M4a) and `extract_inventory_items`'s 6 container field paths (M4d) are both schema guesses against the *keyed* `/skyblock/profiles` endpoint specifically — the only parts of M4 that genuinely cannot be exercised without a key, unlike `nbt.rs`'s decode and `services::valuation`'s pricing, both of which *were* live-verified this session against real keyless data (`active_bins`) despite the key gate. (2) 4b's "what counts as an empty slot" question. (3) 4c's two scope trims (gemstone slot-unlock cost, the small reforge table). **Re-check this row before starting M5** — M5's AI chat needs `get_profile`/`get_inventory_value` to actually work for the tool layer to be meaningfully testable end to end, not just schema-plausible |

---

## 11. Why per-item valuation instead of total networth

Recorded so this doesn't get relitigated mid-build.

There is no mature Rust networth library. The community standard is `skyhelper-networth`
(Node, v2.2.0); a Python port exists but is pre-release. So a Rust implementation means
either porting ~2–3 weeks of someone else's ruleset and then chasing their repo forever
after every game update, or shelling out to JS.

More importantly, the total figure doesn't do any work. "Your networth is 847m" is a
leaderboard stat — it changes no decision. The questions this app exists to answer are
per-item: what is this sword worth, is this upgrade worth 340m, what's the cheapest path
to +50 strength. Those need `value_item`, not a grand total. `value_item` is also the tool
the AI chat needs; the total is a number it would mention once and never use again.

So: build the NBT decode and valuation engine in Rust (genuinely worthwhile, and the
interesting part — price resolution across bazaar/BIN/sales/NPC, modifier rules, caching).
Get the vanity total from a sidecar in M6 if it's still wanted. Don't port.

Consequence to accept: sbc's numbers will not match SkyCrypt exactly. Hence the "sbc
valuation" label and the always-visible breakdown.
