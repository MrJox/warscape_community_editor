# wce_tile_io

Tiles in and out of the game-neutral model (`wce_tile_model`), one module per game format: Attila's TEd project (tile.ted, maps,
river splines, the tile database entry) and its exported (binary) tile, the compiler between them (a port of BOB's stages) and the
decompiler back, and Rome 2's differences. Normal deps: `wce_tile_model`, `wce_tile`, `wce_formats`, `wce_foundation`, `wce_vfs`.
It must not depend on the editor, scene, render or tool crates (`wce_walls`, `wce_terrain_io`, `wce_map_view` and `wce_tile_tool`
depend on it). Reading and writing never touch the disk: formats work on `TileFiles` (named blobs); only `TileFiles::from_dir` /
`TileFiles::write_to` and `attila/workflow.rs` do I/O.

## Module map (src/)

- `lib.rs` — `TileFiles`, the `TileFormat` trait (`id`, `claims`, `read`, `write`), `formats()` (the registry), `kit_raw_root`.
- `xml/` — TEd's XML family as typed node trees and back; `xml/values.rs` number styles per schema kind.
- `serde_node.rs` — any serde type (rpfm_lib structs: BMD, tile database, lists) as a model node tree and back.
- `conventions.rs` — what one game's exported tiles mean that another's don't, and the versions its TEd writes.
- `attila/ted_project.rs` — `TedProject` (`attila.ted_project`): a kit tile folder <-> `Tile`.
- `attila/tile_binary.rs` — `TileBinary` (`attila.tile_binary`): an exported tile folder <-> `Tile`; `attila/binary.rs` codecs.
- `attila/schema.rs`, `attila/images.rs`, `attila/carry.rs` — attribute kinds, maps as rasters (PNG / TIFF), carried files.
- `attila/compile.rs` — TEd project -> exported tile (entry: `pub fn compile`, `CompileContext`, `CompileNotes`). 2.4k lines.
- `attila/stage_b.rs`, `bob_tile.rs`, `terrain_mesh.rs`, `terrain_outlines.rs`, `tile_links.rs`, `ati_dxt.rs` — BOB stage B ports.
- `attila/stage_c.rs` — stage C: vegetation lists from `wce_tile::vegetation`. `attila/river.rs` — river tessellation.
- `attila/decompile.rs` — exported tile -> TEd project (entry: `pub fn decompile`, `Context`, `Losses`). 2.6k lines.
- `attila/workflow.rs` — open an exported tile for editing / save a project as exported tile or into a pack (`Game`, `open_exported`,
  `save_exported*`, `save_exported_to_pack`).
- `attila/game_data.rs`, `building_list.rs`, `terrain_heights.rs` — what compile/decompile read from the packs.
- `three_kingdoms/` — Three Kingdoms' battle tiles: terrain and river files as its BOB makes them, the scene's edits in its BMDs.
- `rome2/` — Rome 2's tile database (XML in packs) and the kit `_settings.xml` it is written as.

## Common tasks

- New game format: a module with a type implementing `TileFormat`, added to `formats()` in `lib.rs`; ids are `<game>.<format>`.
- A file the model doesn't type yet: keep it carried (bytes untouched) until it is understood; never drop data to pass a gate.
- Compile/decompile changes: read the matching `docs/formats/tile_compile.md` / `tile_decompile.md` section first (grep `^## `).

## Invariants

- Byte-identical round trips are absolute: read + write gives the same bytes, a minimal edit changes only its spans, unknown bytes are
  preserved. BOB equivalence of the compile stages never regresses.
- Formats stay pure (blobs in, blobs out) so tests and the corpus gates run in memory.

## Tests

- `cargo test -p wce_tile_io` — unit tests, `tests/ted_project.rs`, `tests/tile_binary.rs` (synthetic tiles), `tests/kit_samples.rs`
  (needs `WCE_ATTILA_KIT`) and `tests/pack_samples.rs` (needs `WCE_ATTILA_GAME`); without the variable those two say so and pass.
- Corpus gates (examples): `tile_roundtrip_check` (kit projects), `tile_binary_roundtrip_check` (pack tiles), `tile_decompile_check`,
  `tile_workflow_check`, `stage_c_check`, `bob_tile_check`, `terrain_mesh_check`, `rome2_tile_database_check`.
  Run one: `cargo run --release -p wce_tile_io --example tile_roundtrip_check -- <tile folder or game>`; `--filter` limits pack runs.
  `scripts/gates.sh --corpus` runs the whole-kit versions. Test on a few tiles first; whole-corpus runs take minutes.

## Docs

- `docs/formats/tile_model.md` (the model and formats), `tile_ted.md`, `tile_binary.md`, `tile_compile.md` (54 KB: grep headings),
  `tile_decompile.md`, `tile_workflow.md`, `tile_database.md`, `fastbin_tile.md`, `rome2_tiles.md` (all under `docs/formats/`).
- `docs/re/bob.md`, `docs/re/ted_export.md`, `docs/re/vegetation.md`, `docs/re/water.md`, `docs/re/tile_links.md`.
