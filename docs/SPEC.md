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
    ├── Zustand              panel layout, settings UI state
    ├── react-resizable-panels  panel grid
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
│   ├── app/                     shell, panel grid, hotkeys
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

---

## 4. Database schema (starting point)

```sql
-- items (from NEU-REPO)
items(id TEXT PK, name TEXT, tier TEXT, category TEXT,
      npc_sell REAL, recipe_json TEXT, raw_json TEXT, updated_at INTEGER);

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

-- forge recipes: inputs, output, base duration. Seeded from config, verified in-game.
forge_recipes(id TEXT PK, output_item TEXT, output_count INTEGER,
      inputs_json TEXT, base_duration_secs INTEGER, unlock_hotm INTEGER,
      source TEXT, verified_at INTEGER);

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

// items
search_items(query, limit) -> Vec<ItemSummary>
get_item(item_id) -> ItemDetail                          // incl. recipe

// craft
get_craft_cost(item_id, depth) -> CraftBreakdown         // recursive, cheapest source
                                                          // per ingredient (bz vs BIN vs npc)
compare_craft_vs_buy(item_id) -> CraftVerdict
get_recipe(item_id, depth) -> RecipeTree                 // structure + costs, collapsible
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

- Model: `claude-sonnet-4-6` by default, user-configurable.
- Key stored in OS keychain via Tauri, never in localStorage or a config file.
- Every service function in §5 is exposed as a tool. Tool schemas generated from the same
  Rust types where possible.
- Multi-turn tool loop: send message → model requests tools → execute → append results →
  repeat until a text response. Cap at 8 tool rounds.
- System prompt must state:
  - Numbers come only from tool results; never estimate prices from memory.
  - Always report data age when stale.
  - For subjective/contested questions, present the disagreement rather than one confident
    answer.
  - Guide content is community opinion with a date; flag content predating recent updates.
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
- [ ] `pnpm create tauri-app`, React + TS + Vite, strict mode on
- [ ] Tailwind + shadcn/ui, dark theme
- [ ] SQLite init, WAL, migration runner reading `db/migrations/*.sql`
- [ ] Settings: Hypixel key + optional Coflnet token — keychain-backed; default IGN —
      SQLite `meta` table (not a secret)
- [ ] Panel grid with react-resizable-panels; layout persisted to SQLite
- [ ] `Cmd+K` palette skeleton with a single `settings` command
- [ ] `tracing` to a rotating log file; log viewer panel

### M1 — Bazaar
- [ ] `ingest/hypixel.rs`: bazaar poller, 60s, shared rate limiter
- [ ] Write to `bazaar_snapshots`; upsert `meta.last_bazaar_sweep`
- [ ] NEU-REPO clone + parse into `items`
- [ ] Services: `get_bazaar_product`, `search_bazaar`, `get_bazaar_history`,
      `get_bazaar_spreads`
- [ ] Bazaar panel: fuzzy search, sortable table, spread/volume columns, order book depth
- [ ] Recharts price history with 5m/1h/1d toggle
- [ ] Nightly rollup + prune job
- [ ] Palette command: `bz <item>`

### M2 — Auctions & crafting
- [ ] `auctions_ended` poller, 60s, append to `auction_sales`
- [ ] Full `auctions` sweep every 5m, sequential pages, skip on unchanged `lastUpdated`
- [ ] Replace `active_bins` per sweep (transactional)
- [ ] Services: `get_lowest_bin`, `get_sale_history`, `get_auction_stats`
- [ ] Coflnet client with the §3.2 limiter; feature-flagged off by default
- [ ] `get_craft_cost` — recursive, memoized, picks cheapest of bazaar / lowest BIN / NPC
      per ingredient, guards against recipe cycles, respects a depth cap
- [ ] Craft panel: ingredient tree, cost vs. market, profit margin
- [ ] Palette: `craft <item>`, `bin <item>`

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

**M2b — Recipes**
- [ ] `get_recipe(item_id, depth)` — recipe tree from NEU-REPO, collapsible nodes, each node
      annotated with current cheapest acquisition cost
- [ ] `get_recipe_uses(item_id)` — reverse index built once at NEU-REPO ingest. Answers
      "I have 40 enchanted redstone, what's it good for"
- [ ] Recipe panel: tree view, cost toggle, click-through to any node's own recipe
- [ ] Palette: `recipe <item>`, `uses <item>`
- [ ] Handle recipe cycles and multi-recipe items (some things have several routes — show
      all, rank by cost)

**M2c — Forge profits**
- [ ] `forge_recipes` seed data: inputs, output, base duration, HOTM unlock level.
      NEU-REPO covers some; the rest goes in a checked-in config file with a `source` and
      `verified_at` field per row. **Do not trust any duration you haven't verified against
      the game or the wiki** — forge times get rebalanced and a stale duration silently
      corrupts every profit-per-hour figure below it.
- [ ] Quick Forge perk: reduces forge time by a percentage that scales with HOTM level.
      Store the reduction table in config, user sets their level in settings.
- [ ] `get_forge_profit(recipe_id, quick_forge_level)` returning
      `{ input_cost, output_value, margin, duration_secs, coins_per_hour }`.
      Input cost resolved bazaar → BIN → NPC per ingredient; output valued at instant-sell
      *and* order-sell, both shown, since the difference is often the whole margin.
- [ ] `rank_forge_profits` — sorted by coins/hour, not raw margin. A 3m profit over 4 hours
      beats a 5m profit over 20.
- [ ] Forge panel: ranked table, slot count input, "what should I start now" view
- [ ] Palette: `forge`, `forge <item>`

### M3 — Wiki
- [ ] MediaWiki client for both wikis, 7-day HTML cache
- [ ] Services: `search_wiki`, `get_wiki_article`
- [ ] Wiki panel: search, article render, sanitize, in-panel link navigation, back/forward
- [ ] Palette: `wiki <query>`

**M3b — embedded external tools**
- [ ] Generic `WebviewPanel` component: external URL in a Tauri webview, with back/forward,
      reload, and open-in-browser. Reusable for any community site.
- [ ] Register Sky Mutations routes: `/` (mutation list), `/calculator`, `/greenhouse`
- [ ] Palette commands: `mut`, `mutcalc`, `greenhouse`
- [ ] Panel registry config so adding another external tool is one entry, not a code change

**M3c — Timers & SkyBlock calendar**
- [ ] SkyBlock clock: derive current SB year/month/day/hour from real time and a known
      epoch. **Verify the epoch and the tick ratio against the game before shipping** —
      getting this off by a constant makes every event notification wrong in a way that is
      hard to notice and destroys trust in the whole feature.
- [ ] `calendar_events` seeded as *rules*, not instances: Dark Auction, Jacob's contests,
      bank interest, Traveling Zoo, Spooky Festival, New Year, Election, Jerry's Workshop.
      Each row gets `verified_at`; anything unverified is marked provisional in the UI.
- [ ] `list_upcoming_events(within_hours)` — next occurrence of each enabled event
- [ ] Manual timers: `create_timer(label, duration | target, repeat?, notify?)`.
      Free-form, so the user can time anything — pest spawns, cookie buff, a minion run,
      a break reminder.
- [ ] Forge-slot timers: create from a forge recipe in one click, prefilled with the
      quick-forge-adjusted duration
- [ ] Timers persist across restarts (recompute from `target_at`, never from elapsed
      process time — the app will be closed most of the time)
- [ ] OS notifications on fire, with configurable lead time
- [ ] Timer panel: active list with live countdowns, upcoming calendar events alongside
- [ ] Optional: compact always-on-top timer strip (reuses the M6 overlay window)
- [ ] Palette: `timer 45m cookie`, `timers`, `events`

### M4 — Profile & item valuation

The goal here is **per-item valuation**, not a total networth figure. See §11 for the
reasoning. Total networth is deferred to M6 and is optional.

**4a — plumbing**
- [ ] Mojang IGN→UUID resolution with a local cache
- [ ] Keyed `/skyblock/profiles` fetch, on-demand + 10min TTL
- [ ] Handle disabled API settings per-field; surface "player has this disabled" in the UI
      rather than rendering zeros
- [ ] Profile panel: skills, slayers, dungeons, collections, HOTM
- [ ] Multi-profile switcher; save tracked players

**4b — NBT decode (`nbt.rs`)**
- [ ] base64 → gunzip (`flate2`) → `fastnbt` deserialization
- [ ] Decode inventory, armor, ender chest, backpacks, wardrobe, accessory bag, storage
- [ ] Tolerant parsing: unknown tags ignored, missing tags optional, never panic
- [ ] Snapshot fixtures in `tests/fixtures/` from real profiles; unit tests against them

**4c — valuation engine (`services/valuation.rs`)** — the actual work
- [ ] `value_item(item) -> ItemValuation` returning `{ base, modifiers[], total, unpriced[] }`
- [ ] Price resolution order per component: bazaar → lowest BIN → sale median → NPC
- [ ] Tier 1 modifiers (ship these first, ~90% of real value):
      enchantments, reforge, recombobulator, hot potato books, fuming potato books,
      stars / master stars, gemstones, unlocked gemstone slots, pet level XP, pet items
- [ ] Tier 2 modifiers (add incrementally):
      attributes & attribute shards, wither skull scrolls, art of war, art of peace, dyes,
      runes, enrichments, drill parts, Shen's auction price paid, silex, power scrolls
- [ ] Modifier credit percentages in **one config table**, not scattered constants.
      Follow SkyHelper's published convention as the starting point (enchants 85%,
      recomb 80%, fuming 60%, art of war 60%, essence 75%, dyes 90%, attributes 100%,
      counter-strike 20%). These are community convention and change — make them editable.
- [ ] Anything unrecognized goes into `unpriced[]` with its raw tag. **Never silently
      value an unknown modifier at zero** — that produces confidently wrong numbers.
- [ ] `compare_upgrade(from, to)` — cost delta plus stat delta, the tool the AI actually
      needs for "what should I buy next"
- [ ] `value_inventory` — map `value_item` across a profile, sorted descending
- [ ] Cache valuations in `item_valuations` keyed by item hash + price epoch

**4d — UI**
- [ ] Item inspector panel: paste/select an item, see the modifier breakdown line by line
- [ ] Inventory value list with unpriced components flagged
- [ ] Label everything **"sbc valuation"**, never "networth". Numbers will differ from
      SkyCrypt; the breakdown makes discrepancies inspectable instead of mysterious.
- [ ] Palette: `value <item>`, `inv <ign>`

### M5 — AI chat
- [ ] Anthropic client, keychain key, streaming
- [ ] Tool schemas 1:1 with §5 services
- [ ] `list_external_tools` tool per §0 rule 5 — returns each embedded panel's name, what
      it covers, and when to send the user there. System prompt must instruct redirection
      over improvisation for anything these panels own (mutations, greenhouse layouts).
      Test it: ask the chat a greenhouse question and confirm it points at the panel
      instead of inventing mechanics.
- [ ] Timer creation from chat: "remind me in 40 minutes" → `create_timer`
- [ ] Tool-use loop, 8-round cap, error results surfaced as tool errors not exceptions
- [ ] System prompt per §6
- [ ] Chat panel: streaming, collapsible tool chips, conversation history
- [ ] "Attach my profile" context toggle

### M6 — Knowledge & polish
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

---

## 10. Decisions

Settled:

| # | Question | Decision |
|---|---|---|
| 1 | Tauri vs. Electron | **Tauri 2** |
| 2 | Rust pollers vs. Node sidecar | **Rust** |
| 3 | Raw bazaar snapshot retention | **7 days**, then roll to candles and prune |
| 4 | Valuation approach | **Per-item in Rust; total networth optional via sidecar** |

Still open, defaults apply until you say otherwise:

| # | Question | Default |
|---|---|---|
| 5 | Coflnet from day one? | **No** — optional, M2, off by default |
| 6 | Embedding provider | **Voyage** |
| 7 | Multi-account tracking in v1? | **Tracking yes, alerts single-account** |
| 8 | Ship as installer or run from source? | **Run from source until M4** |
| 9 | Project name | `sbc` placeholder |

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
