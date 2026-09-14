# wardrobe_skull_helmet.b64

Real item: `wardrobe[0]` in `github.com/Altpapier/SkyHelper-Networth`'s
`examples/items.json` (MIT license), as of 2026-09-14 — "Ancient Warden
Helmet", `WARDEN_HELMET`, a MYTHIC helmet.

Field values (vanilla `ench`, `ExtraAttributes.rarity_upgrades`/
`hot_potato_count`/`modifier`/`enchantments`, display name/lore tier line,
and a real `SkullOwner` compound — `Id`, `hypixelPopulated`, a
`Properties.textures` list) were transcribed by hand into
`nbt::fixture_gen::wardrobe_skull_helmet_stack()`, then encoded to real NBT
bytes (gzip + base64) via `fastnbt::to_bytes`. Not captured from a live
Hypixel API response — no working API key was available this session
(docs/SPEC.md §10 row 17).

Chosen specifically to carry a nested `SkullOwner` compound `nbt.rs` does
not model at all, proving an entirely unmodeled nested structure is ignored
rather than breaking the decode. It is also itself real-world evidence that
Minecraft numeric id `397` (`SKULL_ITEM`) is *not* a reliable "empty slot"
marker — this is a real, fully valuable MYTHIC helmet using that id (see
`nbt.rs`'s module doc comment and design decision 5 in
`docs/tasks/2026-09-14-m4b-nbt-decode.md`).

Regenerate via `cargo test --lib nbt::fixture_gen::regenerate_fixtures --
--ignored --nocapture` from `src-tauri/` (or, while `cargo test` is broken on
this dev machine per docs/SPEC.md §9, a throwaway `[[bin]]` reproducing the
same logic via `cargo run`).
