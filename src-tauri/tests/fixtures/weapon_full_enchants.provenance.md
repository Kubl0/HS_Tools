# weapon_full_enchants.b64

Real item: `inventory[0]` in `github.com/Altpapier/SkyHelper-Networth`'s
`examples/items.json` (MIT license), as of 2026-09-14 — "Heroic Aspect of
the Void", `ASPECT_OF_THE_VOID`, an EPIC sword.

Field values (empty vanilla `ench`, `ExtraAttributes.tuned_transmission`/
`modifier`/`anvil_uses`/`donated_museum`/`runes`/`enchantments` — 19 real
enchant entries, display name/lore tier line) were transcribed by hand into
`nbt::fixture_gen::weapon_full_enchants_stack()`, then encoded to real NBT
bytes (gzip + base64) via `fastnbt::to_bytes`. Not captured from a live
Hypixel API response — no working API key was available this session
(docs/SPEC.md §10 row 17). Chosen specifically because it has no vanilla
`ench` list at all — `ExtraAttributes.enchantments` is the only enchant
source, the dominant real-world shape for SkyBlock gear.

Regenerate via `cargo test --lib nbt::fixture_gen::regenerate_fixtures --
--ignored --nocapture` from `src-tauri/` (or, while `cargo test` is broken on
this dev machine per docs/SPEC.md §9, a throwaway `[[bin]]` reproducing the
same logic via `cargo run`).
