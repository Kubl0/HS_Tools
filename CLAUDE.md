# HS_Tools (`sbc`) — project context

Desktop companion app for Hypixel SkyBlock. Tauri 2 + Rust backend + React/TS frontend.
Local-first, read-only, no hosted backend, user supplies their own API keys.

**Read `docs/SPEC.md` before starting any task.** It holds the architecture, data source
behaviour, database schema, service contract, and the milestone task list. `docs/OVERVIEW.md`
is the short version for humans.

## Non-negotiable rules

1. **The AI chat never invents numbers.** Every quantitative claim comes from a tool call
   reading the local DB. No data → explicit "no data" result.
2. **UI never touches the network.** Pollers write to SQLite; the UI reads SQLite.
   A component that fetches on mount is a bug.
3. **Layer separation:** `ingest` → `db` → `services` → `surfaces`. Services are the single
   definition of every operation, consumed by both React and the AI tool layer. A React
   component calling the Hypixel API directly is a bug.
4. **Provenance on non-deterministic content.** Guides carry `source_url`, `source_date`,
   `trust_tier`, shown in the UI and passed to the model.
5. **Embedded webview panels are invisible to the AI.** Expose `list_external_tools` so the
   chat redirects to them instead of improvising.
6. **Read-only, ToS-safe.** No gameplay automation, no Minecraft client interaction.

## Conventions

- Rust edition 2021, stable toolchain. `cargo fmt` + `cargo clippy -- -D warnings` clean.
- TypeScript strict. No `any` without a comment justifying it.
- TS types for Tauri commands are **generated** (tauri-specta), never hand-written.
- specta-typescript forbids exporting `i64`/`u64`/`isize`/`usize`/`i128`/`u128` to TS (a
  BigInt precision-loss guard) — any `#[tauri::command]` or specta-derived struct field of
  those types fails the bindings export at startup. Size wire-facing numeric fields as `i32`
  for bounded counts (order counts, volumes, durations) and `f64` for timestamps (JS numbers
  are exact integers well past any realistic unix-timestamp magnitude, and it sidesteps the
  Y2038 ceiling an `i32` would hit). `i64` stays fine internally in the `db` layer — only the
  types crossing IPC need to narrow.
- One service module per domain in `src-tauri/src/services/`. Every `#[tauri::command]` is a
  thin wrapper over a service function — no logic in `commands.rs`.
- Every service return type carries `data_age_seconds`.
- Migrations are append-only files in `src-tauri/src/db/migrations/NNNN_name.sql`.
  Never edit an applied migration.
- Errors: `thiserror` in Rust, typed results across IPC. Never `unwrap()` on anything
  touching network or user data.
- Outbound requests set `User-Agent: sbc/0.1 (+github.com/Kubl0/HS_Tools)`.
- Panel components consult the `frontend-design` skill for typography and layout decisions —
  on any visual/layout work, not only when scaffolding new UI.

## Data safety

- Parsing external JSON/NBT must be tolerant: unknown fields ignored, missing fields
  `Option<T>`, never panic. Hypixel changes shapes without warning.
- Unrecognized item modifiers go into `unpriced[]`. **Never value an unknown modifier at
  zero** — that makes the total wrong invisibly.
- Any value with a `verified_at` field (forge durations, calendar event rules, modifier
  percentages) is provisional until checked against the game. Render provisional data as
  such; do not present it as fact.

## Working style

- Work one milestone sub-section at a time from `docs/SPEC.md` §8. Do not jump ahead.
- Tests: unit tests for valuation, craft cost, forge profit, and NBT decode against
  fixtures in `src-tauri/tests/fixtures/`. UI does not need test coverage yet.
- **Live UI verification: drive the real app over Chrome DevTools Protocol, not ad-hoc Win32
  input.** Launch with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` set
  in the environment, then drive the page directly over CDP (`Runtime.evaluate` for state/DOM
  queries, `Input.dispatchMouseEvent`/`Input.dispatchKeyEvent` for input, `Page.captureScreenshot`
  for visual confirmation, `Network.*` events when you need to know what a request actually did,
  not just guess from `img.complete`). This is the same mechanism the M2b CDP-screenshot
  verification used. Synthetic Win32 `SendInput`/`mouse_event` against window coordinates does
  **not** reliably land clicks or focus in a WebView2 child window — it was tried and abandoned
  during M3 (see `docs/SPEC.md` §8 M3 notes) after several failed attempts before CDP was used
  instead and worked immediately. Reach for CDP first, not last.
- **Kill leftover `msedgewebview2.exe` processes before relaunching for a CDP session.** WebView2
  shares one browser process per app user-data-folder; `taskkill /F /IM sbc.exe` kills the Tauri
  process but not its detached WebView2 browser process(es), which keep running. The *next*
  launch silently reuses that already-running browser process instead of spawning a fresh one —
  and `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` (the `--remote-debugging-port` flag) only takes
  effect when the browser process is first created, so a reused process ignores it and
  `localhost:9222` never comes up, with no error anywhere. If the CDP endpoint doesn't appear
  after a relaunch, `tasklist | findstr msedgewebview2` and kill every instance, then relaunch.
- **`cargo test` may not work on this machine — check `docs/SPEC.md` §9 before trusting a green
  test run, and before reporting anything as "tested" on that basis alone.** If that gotcha still
  applies, fall back to `cargo build` + `cargo clippy --all-targets -- -D warnings` for Rust
  correctness and live CDP-driven testing (above) for behavior.
- When the spec is ambiguous or looks wrong, say so and ask — do not silently improvise a
  design decision. Settled decisions are in §10; the open ones are listed there too.
- Commit per logical unit with a conventional-commit message. Do not bundle a milestone
  into one commit.
