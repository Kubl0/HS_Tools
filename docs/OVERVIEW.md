# SkyBlock Companion — Overview

Working name: **sbc**. One desktop app replacing: browser wiki tabs + 2 Discord bots + price-check sites.

## Concept

Three layers, strictly separated:

1. **Ingest** — background pollers pull Hypixel/Coflnet/NEU data into a local SQLite DB.
2. **Services** — typed functions over the local DB. Never hit the network on user interaction.
3. **Surfaces** — UI panels, command palette, and an AI chat that calls the *same* service functions as tools.

The AI never guesses numbers. It calls `getBazaar()` and reports what came back.

## Stack

| Layer | Choice | Why |
|---|---|---|
| Shell | Tauri 2 | ~10MB binary, native SQLite, global hotkeys, always-on-top |
| Frontend | React 19 + TypeScript + Vite | Your stack |
| Styling | Tailwind + shadcn/ui | Fast, dark-first |
| State | TanStack Query + Zustand | Query for service data, Zustand for panel layout |
| Charts | Recharts | Price history |
| Palette | cmdk | `Cmd+K` is the primary navigation |
| Backend | Rust (tokio + rusqlite) | Pollers, rate limiting, NBT decoding |
| DB | SQLite (+ sqlite-vec later) | Snapshots, history, guide embeddings |
| AI | Anthropic API, tool use | User-supplied key, stored in OS keychain |

## Data sources

| Source | Auth | Use |
|---|---|---|
| `api.hypixel.net` bazaar / auctions / auctions_ended / resources | none | Live economy |
| `api.hypixel.net` profiles / player / guild | API key | Your stats, networth, gear |
| `sky.coflnet.com` | optional token | AH history, lowest BIN, flips |
| NEU-REPO (GitHub) | none | Item metadata, recipes, NPC prices |
| Fandom + `hypixelskyblock.minecraft.wiki` | none | MediaWiki API — search + article HTML |
| `skymutations.eu` | none | Mutations: tree calculator, greenhouse planner, cycle timer — embedded, no API |

Official `wiki.hypixel.net` shut down July 2026. Do not build against it.

## Feature scope

**Economy**
- Bazaar browser: search, spread, volume, order book depth
- Local price history charts (your own DB — this is the moat)
- Lowest BIN lookup + AH history
- Craft calculator: recursive ingredient cost vs. market price
- Recipe browser: `recipe <item>` tree with live costs, plus reverse lookup (`uses <item>`)
- Forge profits ranked by coins/hour, quick-forge aware
- Flip finder with configurable margin/volume filters
- Price alerts → OS notifications

**Timers & calendar**
- SkyBlock clock with recurring events (Dark Auction, Jacob's, bank interest, festivals)
- Free-form user timers: `timer 45m cookie`
- Forge slot timers created in one click from a recipe
- Persist across restarts, OS notifications, optional always-on-top strip

**Profile & valuation**
- Skills, slayers, dungeons, collections, HOTM
- Per-item valuation with full modifier breakdown (enchants, recomb, stars, gemstones,
  attributes...) — the "what is this actually worth" engine
- Upgrade comparison: cost delta vs. stat delta
- Multi-profile switching, track friends
- Total networth is *optional* and deferred — see SPEC §11

**Knowledge**
- Wiki search panel, articles rendered in-app
- Embedded external tools (Sky Mutations: greenhouse planner, mutation tree, cycle timer)
- Curated guide corpus with RAG (manual ingest, provenance + date badges)
- Personal notes table, queryable alongside guides

**AI chat**
- Tool calls into every service function
- Combines profile + market + guides: "what should I upgrade next"
- Surfaces source dates; says "community disagrees" rather than faking certainty

**Shell**
- Pinnable panel grid, not tabs
- `Cmd+K` palette: `bz enchanted lapis`, `wiki dungeon hub`, `profile <ign>`
- Global hotkey → compact always-on-top overlay

## Phases

| Phase | Deliverable | Rough size |
|---|---|---|
| M0 | Tauri shell, DB, panel layout | 1 weekend |
| M1 | Bazaar poller + browser + charts | 1 weekend |
| M2 | Auctions poller, lowest BIN, craft calc, recipes, forge profits | 4–5 days |
| M3 | Wiki search, embedded external tools, timers & calendar | 3–4 days |
| M4 | Profile panel + NBT decode + valuation engine | ~1 week |
| M5 | AI chat with tools | 2–3 days |
| M6 | Guide RAG, alerts, overlay | ongoing |

Each phase is independently usable. M1 alone already beats a browser tab.

## Non-goals

- No game automation, no packet manipulation, no macros. Read-only.
- Not a mod. In-game HUD work belongs in SkyHanni / Firmament / SkyBlocker.
- No hosted backend. Everything local, user's own API keys.
