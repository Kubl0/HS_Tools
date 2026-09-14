# armor_boots.b64

Real item: `armor[0]` in `github.com/Altpapier/SkyHelper-Networth`'s
`examples/items.json` (MIT license), as of 2026-09-14 — "Necrotic Storm's
Boots", `WISE_WITHER_BOOTS`, a MYTHIC dungeon armor piece.

Field values (vanilla `ench`, `ExtraAttributes.rarity_upgrades`/
`hot_potato_count`/`dungeon_item_level`/`modifier`/`color`/`gems`/
`enchantments`, display name/lore tier line) were transcribed by hand from
that real item into `nbt::fixture_gen::armor_boots_stack()`, then encoded to
real NBT bytes (gzip + base64) via `fastnbt::to_bytes`. Not captured from a
live Hypixel API response — no working API key was available this session
(docs/SPEC.md §10 row 17).

Regenerate via `cargo test --lib nbt::fixture_gen::regenerate_fixtures --
--ignored --nocapture` from `src-tauri/` (or, while `cargo test` is broken on
this dev machine per docs/SPEC.md §9, a throwaway `[[bin]]` reproducing the
same logic via `cargo run`).
