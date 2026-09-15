# Post-M4 fixes & polish

Handoff for Claude Code. **Do not start any of this until M4 (4a–4d) is fully
implemented, verified, and committed.** This is a separate batch of work queued up
during M4a's kickoff — not part of M4 itself, not to be interleaved with it.

Work through sections in order. Each section is independent — commit each one
separately, verify before moving to the next. Stop after §8 (QA pass) and report
back before touching anything §8 finds, unless a fix is trivial and obviously safe.

---

## 1. Icon gaps — diagnose before fixing

Four items report missing/wrong icons: `ENCHANTED_SUGAR_CANE`, `ARACHNE_CALLING`,
`AMALGAMATED_CRIMSONITE`, `TITANIUM_INFUSED_FUEL_TANK`.

For each: check its current `source`/`status` in `item_icons`, then check directly
against the pack files (not an assumption) whether a texture exists under that id or a
plausibly-related id. Classify each as one of:

- **No texture in the pack at all** — same as `NECRON_HANDLE` et al. from the M3.5
  revisit-gate investigation. `vanilla`/`unavailable` is the correct ceiling; nothing to
  fix in code.
- **ID mismatch** — same pattern as `TITANIUM_DRILL_3` vs `titanium_drill_dr_x555`
  (NEU-REPO id differs from the pack's own naming). Document the mapping if found,
  same as `FORGE_DATA.md` already does for drill tiers.
- **Genuine resolver bug** — the texture exists, is correctly matched, but doesn't
  render or resolves to the wrong file.

Report the classification for all four before writing any fix. Only the third category
needs a code change.

---

## 2. Wiki panel visual regression

Reported as "looks weird" with real article data loaded — not yet diagnosed. Likely
cause: sanitized article HTML from Fandom/minecraft.wiki carries its own inline
styles/classes that collide with the M3.5 theme, and the Wiki panel may not have
gotten the same design pass as the rest of the app in Stage 2.

Load a real article via CDP, screenshot it, compare against the rest of the app's
current visual language. Identify specifically what clashes (typography, spacing, stray
Fandom chrome not stripped, color contrast, etc.) before restyling. This may need
tightening `sanitizeArticleHtml.ts`'s chrome-strip list (already flagged as
unverified-against-a-real-article back in M3) rather than just CSS changes.

---

## 3. Timer notifications — investigate before replacing

Current behavior apparently fires notifications via PowerShell rather than a native
mechanism. Investigate first: find where the notification is actually triggered, and
why it goes through PowerShell — this may be leftover scaffolding from an earlier
verification pass that got left in place rather than a deliberate design choice.
Report what you find before changing it.

Then, replace with three distinct things (name all three explicitly, don't assume one
covers the others):

- Native OS notification via `tauri-plugin-notification` (already a listed dependency
  in the stack — confirm it's actually wired up, not just installed)
- An audible sound on fire
- A visual in-app toast/indicator, for when the user is focused on the app and might
  miss an OS-level notification

All three should respect the existing configurable lead-time setting from M3c.

---

## 4. Crafting grid size

Increase the crafting grid's cell size by ~40% from the current 56px (`w-14 h-14`)
fixed sizing introduced in the M3.5 follow-up fix. Check both the standalone Recipes
panel and the Recipes split-view pane introduced in Stage 2 — both need the change,
they may not share the same component.

---

## 5. Auction-only items showing "No bazaar data"

`BazaarDetailPane` (used in both the Recipes split and Forge split panes from M3.5
Stage 2) shows "No bazaar data for this item" for items that were never bazaar-tradeable
to begin with — they're auction-house-only. This isn't a missing-data case, it's the
wrong data source being queried.

Add a check: if an item isn't bazaar-tradeable, fall back to `get_lowest_bin` /
`get_auction_stats` (both exist since M2a) instead of showing the bazaar empty state.
Give this a visually distinct "auction data" variant so it's not presented as if it were
a bazaar quote. Needs a way to know an item isn't bazaar-tradeable in the first place —
check whether `items`/bazaar product IDs already give you this cheaply (e.g. absence
from the bazaar product list) before adding new state to track it.

---

## 6. Auction House panel — new section

No dedicated panel currently exists for browsing auctions — the M2a services
(`get_lowest_bin`, `get_sale_history`, `get_auction_stats`) have never had a UI surface
of their own, only consumed indirectly via Recipes/Forge detail panes.

Scope: a proper AH panel — search/browse active `active_bins`, sale history view,
stats (median/p25/p75) for a selected item. Follow the same design language established
in M3.5 Stage 2 (sidebar section, consistent icon usage, split-view pattern if
applicable). Add a palette command (`ah <item>` or similar — pick something consistent
with the existing `bz`/`recipe`/`forge` naming).

This is real new-panel scope, not a small fix — treat it with the same rigor as a
milestone section: plan briefly, implement, verify live via CDP, update
`docs/SPEC.md` §5 (service contract — note if anything new is needed) and §8 (add
this as a proper checklist item, retroactively, since it wasn't in the original plan).

---

## 7. Forge manual item selection — do not build yet

Already deliberately deferred in commit `28b99f7` as out of scope for M3.5, with a
backlog note recorded in `docs/SPEC.md`. **Still not in scope for this batch either.**
Do not design or build the interaction (search-and-pin vs. checkbox vs. drag-reorder)
as part of this pass — it needs its own dedicated scoping conversation given it changes
Forge's actual behavior (auto-rank vs. user choice), not just its appearance. Leave the
backlog note as-is.

---

## 8. Full QA pass — do this last

Once §1–6 are done (§7 stays deferred), do a full CDP-driven walkthrough of the entire
app as a QA tester would: every panel (Bazaar, Recipes, Forge, Wiki, external tools,
Timers, Logs, Profile/valuation from M4), every palette command, every split-view pane,
both populated and empty states.

Look specifically for:
- Empty/error states that render blank instead of an explicit message (the pattern
  already established and required elsewhere in this codebase — e.g. Recipes' three-state
  handling from the M2b rebuild)
- Stale visual inconsistencies from the M3.5 redesign that didn't get fully applied
  everywhere (icon usage, spacing, the theme direction) — Wiki was already one instance
  of this, there may be others
- Dead links, buttons with no handler, palette commands that don't do what their name
  implies
- Data that's wrong, not just missing (mismatched units, stale-looking numbers, a value
  that doesn't update when its source does)

**Do not fix anything found here automatically.** Produce a written, prioritized list —
what's broken, where, how you'd classify severity — and stop. The next session decides
what to act on and in what order.

---

## §8 findings (2026-09-15)

Full CDP walkthrough of every panel (Bazaar, Auction House, Forge, Recipes incl. the
Bazaar split view, Profile, Item Inspector, Inventory Value, Wiki incl. both sources,
Timers, Sky Mutations incl. all four tabs, Logs, Settings), the `bz`/`ah`/`recipe`/`uses`/
`forge`/`wiki`/`timer`/`value`/`inv` palette commands plus the External Tools palette
group, and both populated and empty states throughout. Nothing fixed; ranked by severity.

**Medium — real bug, reproducible**
- `CraftingGridView.tsx:159-167` (Recipes panel, both standalone and the Forge/Recipes
  Bazaar split view): expanding a grid cell calls `onPreviewItem?.(...)` *inside* the
  updater function passed to `setExpandedCell`, i.e. one component's setter is invoked
  from inside a different state's update callback. React logs "Cannot update a component
  (`RecipePanel`) while rendering a different component (`CraftingGridView`)" every time —
  reproduced twice, independently, just by expanding any ingredient cell with a preview
  callback wired up. No visible breakage observed in this pass (the Bazaar preview pane
  did update correctly both times), but it's flagged by React as a real correctness risk
  ("this can lead to lost updates"), not just noise. Fix shape: call `onPreviewItem` in a
  plain click handler before/after `setExpandedCell`, not inside its updater.

**Low — data oddity, unconfirmed**
- Bazaar panel: `Amalgamated Crimsonite (Old)` shows Buy/Sell/Spread all `0.0`. Could be a
  genuinely dead/delisted product (zero real orders) rendering correctly, or a real data
  gap — not investigated further since it wasn't flagged as in-scope for this pass; worth
  a look if it recurs for other items.

**Already known, not new — no action needed here**
- Generic "paper"-style icons on some crafting-grid ingredients (e.g. several ingredients
  under Hyperion): expected residue of §1's fix only self-healing rows that were
  `unavailable`, not already-cached wrong `vanilla` rows — documented in that section and
  in `docs/SPEC.md`'s §3.6 revisit-gate note.
- Tofu-glyph decorative stat icons on minecraft.wiki item infoboxes (Damage/Strength/etc.)
  — documented and deliberately left alone in §2's commit (custom icon webfont neither
  wiki ships in API output).

**Not reproducible — historical, mentioned for completeness**
- A one-time `ReferenceError: AuctionDetailPane is not defined` was logged during this
  session, but only once, at the exact moment `BazaarDetailPane.tsx` was mid-edit during
  §5's own development (a Vite HMR module-boundary artifact, not a shipped bug) — confirmed
  gone in every subsequent load, including this QA pass's own fresh reloads.

**Everything else checked came back clean**: every panel's empty state is an explicit
message, not a blank screen; every tested palette command (including all four Sky
Mutations tabs and the Greenhouse planner route) navigated to the right place and did
what its label said; no dead buttons or unhandled clicks found; Settings correctly
reflects real configured/unconfigured state (Hypixel API key genuinely unset, which is
why Profile/Inventory Value show their "needs a key" message — not a bug).
