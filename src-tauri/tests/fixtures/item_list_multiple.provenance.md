# item_list_multiple.b64

Not a new real item — combines the three real items from `armor_boots.b64`,
`weapon_full_enchants.b64`, and `wardrobe_skull_helmet.b64` (see their own
`.provenance.md` files) into a single `{ i: [...] }` wire list, in that
order, via `nbt::fixture_gen::regenerate_fixtures`.

Proves `decode_item_list` preserves both the count and the per-entry
decoding of a multi-item blob without dropping or reordering anything, and
(reused as one `ContainerMapEntry.data` value in `nbt.rs`'s
`decode_container_map_decodes_single_entry` test) that `decode_container_map`
correctly delegates to the same per-entry decode.

Regenerate via `cargo test --lib nbt::fixture_gen::regenerate_fixtures --
--ignored --nocapture` from `src-tauri/` (or, while `cargo test` is broken on
this dev machine per docs/SPEC.md §9, a throwaway `[[bin]]` reproducing the
same logic via `cargo run`).
