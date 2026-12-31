# wce_tile_editor

The tile as a document of the shared editor: tile.ted (`TedScene`) and the height map of a `TileProject` on the shared command stack,
published into the render scene, plus everything the document answers (index, checks, picking, map context) and the ground of a tile
(baked colour, the terrain material for the game's shaders, the radar). Normal deps: `wce_editor_core`, `wce_scene`, `wce_tile`,
`wce_walls`, `wce_siege`, `wce_formats`, `wce_foundation`, `wce_vfs`. No ImGui and no GPU: it must not depend on `wce_editor`,
`wce_render` or any tool crate (the UI is `wce_tile_tool`); it does not use `wce_tile_io` either. Headless algorithms belong in
`wce_tile`; this crate wires them to undo, selection and the scene.

## Module map (src/)

- `tile_document/mod.rs` — `Tile` (the model the commands edit), `TileDocument` (the undo stack around it), `TileDisplay`,
  `BrushSettings`; `impl Document for TileDocument` (`publish`, at `grep -n 'impl Document'`). 1.7k lines.
- `tile_document/commands.rs` — the undo commands (`impl Command<Tile> for Ted*Command`): attribute edits, splices, brush steps.
- `tile_document/edits/` — each edit as one undo entry: `mod.rs` (dispatch, gizmo), `inspector.rs` (Inspector rows), `new_items.rs`,
  `placement.rs`, `prefabs.rs`, `splines.rs`, `strokes.rs`, `structure.rs`, `save.rs`, `variations.rs`.
- `tile_document/view.rs` — what the document shows (terrain, models, markers, outlines, water, handles); `publish_items`. 2.8k lines.
- `tile_document/index.rs` — element index, building models, marker lists, what the document answers about an element.
- `tile_document/checks.rs` — the check pass: `CheckKind` (Maps, Integrity, Links, Rivers, Trees, Platforms, AiHints), `CheckReport`.
  Check bodies: `ai_hint_checks.rs`, `bridges.rs`, `river_checks.rs`, `river_links.rs`.
- `tile_document/pick.rs` — ray picking; `shift.rs` — element renumbering after adds/removes; `jobs.rs` — off-thread work.
- `tile_document/context/` — the open tile inside its battle map: neighbour templates, streamed chunks, the on-disk cache.
- `tile_document/kit.rs` — where a tile is saved and how it reaches the Assembly Kit (`project_files`); `stage.rs` — prefab stage.
- `tile_document/generated.rs` — what biome areas and shores hold in the scene (only what differs is swapped); `pop_in.rs` — plants just
  placed growing to their size.
- Features in the document: `walls.rs`, `kit_walls.rs`, `columns.rs`, `collapse.rs`, `roads.rs`, `river_*.rs`, `lakes.rs`,
  `shores.rs`, `coast.rs`, `biomes.rs`, `biome_paint.rs`, `texture_rules.rs`, `tile_gen.rs` (the tile generator's layers and record),
  `height_patches.rs`, `vegetation.rs`, `grass.rs`, `siege.rs`, `sight.rs`, `tech.rs`, `areas.rs` (the areas' flat shapes).
- `terrain_material.rs` — the ground for the game's terrain shaders (`tk_ground.rs`: a Three Kingdoms tile's, from its own blend maps;
  `tile_document/carried_ground.rs`: its shading where its heights were edited; `tile_document/ground_cuts.rs`: where its object files
  cut the ground open, and the waters they lay);
  `terrain_bake.rs` — baked ground colour and debug views.
- `radar.rs` — battle minimap generator; `climate_db.rs` — climates from the tile database; `building_effects.rs` — wall torches fix.

## Common tasks

- New edit: a function in the matching `edits/*.rs` that pushes one command; reuse the `Ted*Command`s before adding one.
- New element type: `edits/new_items.rs` (`create`), the undo name of a line / polygon kind in `edits/mod.rs`, drawing in
  `view.rs`, lookups in `index.rs`; the model side is in `wce_tile` (`new_instances.rs`, `properties.rs`).
- New check: a `CheckKind` variant in `checks.rs` and its body module; the Problems panel is `wce_tile_tool/src/problems_panel.rs`.
- New overlay or display option: `TileDisplay` in `mod.rs` and its use in `view.rs`.

## Invariants

- Undo gives the exact bytes back; an edit changes only its spans of tile.ted. Items are element indices + 1 (item 0 is the terrain).
- World space is scene space divided by the unit scale on every axis (see the header of `tile_document/mod.rs`).
- A partial publish must leave the scene as a full publish would (tests check this).
- Data TEd doesn't know: `wce_*` attributes / `Wce*` elements, polyfilled by `wce_tile::project_files::to_ted`.

## Tests

- `cargo test -p wce_tile_editor` — unit tests and `tests/tile_document.rs` (4.9k lines, ~130 tests). Navigate it with
  `grep -n '^fn ' tests/tile_document.rs`: fixtures are `open()`, `open_with_blend()`, `open_with_house()`,
  `open_with_texture_groups()`, `open_with_river_links()`; test names are sentences, so grep a keyword (`river`, `flip`, `publish`).
- Gates (examples, need the game / kit): `terrain_check`, `tech_check`, `placement_check`, `context_check`, `siege_check`,
  `check_tiles`; `cargo run --release -p wce_tile_editor --example <name> -- ...`; `scripts/gates.sh` runs the gated ones.
- `kit_fit_check` (not a gate): every wall of a tile laid as kit walls, how far each strays from its line, its pieces and stretches.

## Docs

- `docs/formats/tile_ted.md`, `docs/formats/tile_wce.md`, `docs/tile_entity_types.md`, `docs/re/terrain.md`, `docs/re/battle_ai.md`,
  `docs/re/siege_ai.md`, `docs/re/buildings.md`, `docs/re/tile_links.md`.
- Tool behaviour: `docs/tools/`. Publication performance: `docs/performance.md`, `docs/investigations/publication_performance.md`.
