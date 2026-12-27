# wce_tile

The Tile tool's model without the editor: the tile.ted scene graph on the lossless `XmlDoc`, the height / blend / ground type fields,
a tile opened for editing (`TileProject`) and the headless generators (prefabs, roads, rivers, shores, biomes, texture rules, BOB's
vegetation and tile-map fill). Normal deps: `wce_formats` and `wce_foundation` only (`wce_vfs` is a dev-dependency). It must not
depend on the editor, scene, render or IO crates: `wce_tile_io`, `wce_tile_editor`, `wce_walls`, `wce_terrain` and the tools depend
on it. No UI, no GPU, no undo stack (that is `wce_tile_editor`); data from packs or kits comes in as paths or byte callbacks.

## Module map (src/)

- `ted_scene.rs` — `TedScene`: tile.ted as elements over `XmlDoc`; attribute edits and splices, everything else byte-identical.
- `tile_project.rs` — `TileProject`: one tile opened from its tile database entry (maps, heights, prefab sources, final heights).
- `project_files.rs` — `tile.wce` vs `tile.ted`: `to_wce`, `to_ted` (Save for Assembly Kit polyfills), prefab expand/strip.
- `sources.rs` — where kit-layout data is read from (projects, then kits in settings order, then packs); `tile_dir`.
- `new_instances.rs` — the `Wce*` element names (walls, roads, measures, sight points, refs) and new-instance text per type.
- `instance_templates.rs`, `decal_sizes.rs`, `property_enums.rs` — generated tables (see their headers); regenerate, don't hand-edit.
- `properties.rs` — the Property Editor rows per instance type and how a value reads / writes; `parents.rs` holder types.
- `height_field.rs`, `blend_field.rs`, `ground_type_field.rs`, `pixel_layer.rs` — the editable maps; `smoothing.rs`, `falloff.rs`.
- `world_transform.rs`, `splines.rs`, `layers.rs`, `measure.rs` — transforms, river/road splines, biome layers, tape measures.
- `prefabs.rs`, `prefab_refs.rs`, `prefab_terrain.rs`, `prefab_stage.rs` — TEd prefabs, references, their height layer, the stage.
- `roads.rs`, `road_*.rs` — procedural roads (terrain effect, pieces, layout, route, fences, dirt).
- `river_bed.rs`, `river_files.rs`, `river_tile_gen.rs`, `shores.rs`, `coast.rs` — rivers, river_spline xml, shores, sea coast.
- `biomes.rs`, `biome_mask.rs` (a painted area's strength), `texture_rules.rs`, `scatter.rs`, `placing.rs`,
  `vegetation_sets.rs` — generated detail.
- `tile_gen/` — the tile generator: profiles (`tables/<game>/tile_gen.toml`), stages, claims, the record, the shared noise;
  `height_patch.rs` — a `WceHeightPatch`'s shapes and heights.
- `vegetation/` — BOB's procedural vegetation port (trees, grass, static cover, MSVC sort); `battle_map/` — BOB's tile-map fill.
- `variations/` — one project for all variations of a tile (combine, merge, materialize, edit).
- `terrain_layers.rs` — composed height/blend/ground layers (`terrain_layers.wcl`).
- `changes.rs`, `link_checks.rs`, `sight.rs`, `contours.rs`, `resize.rs`, `new_tile.rs`, `share.rs`, `user_files.rs` — the rest.

## Common tasks

- New element type (TEd's or `Wce*`): name in `new_instances.rs`, rows in `properties.rs`, kind handling in `ted_scene.rs`; then
  `wce_tile_editor` (`tile_document/edits/new_items.rs`, `index.rs`, `view.rs`) and `wce_tile_tool` (`entity_types.rs`, a UI module).
  Data TEd doesn't know: `wce_*` attributes / `Wce*` elements plus a polyfill in `project_files::to_ted`.
- New loader of kit-layout data: go through `sources.rs`, keep its order.

## Invariants

- Byte-identical round trips: a `TedScene` edit changes only the edited spans; unknown bytes stay. Never re-serialise the document.
- TEd number formatting lives in `ted_scene.rs` (`format_ted_number`, `format_number`) and `project_files::ted_number_text`.
- Generated detail that ports BOB (vegetation, battle_map fill) must stay equal to BOB's output; the gates compare with it.
- Units: tile.ted's frame is TEd's; world transforms are double precision, not the exporter's float32 path.

## Tests

- `cargo test -p wce_tile` — unit tests (`#[cfg(test)]` in most modules), `tests/tile_checks.rs`, `tests/shore_reference.rs`
  (shore placement hashes: a difference is a bug, not a new look).
- Gates (Cargo examples, need the game / kit): `examples/scene_check.rs`, `examples/tile_entry_check.rs`, `examples/tile_map_check.rs`,
  `examples/veg_check.rs` and others; `cargo run --release -p wce_tile --example <name> -- ...`. `scripts/gates.sh` runs them with
  fixed inputs (`--corpus` for whole-kit runs).

## Docs

- `docs/formats/tile_ted.md`, `docs/formats/tile_wce.md`, `docs/formats/tile_database.md`, `docs/tile_entity_types.md`.
- `docs/re/vegetation.md`, `docs/re/battle_maps.md`, `docs/re/bob.md`, `docs/re/tile_links.md`, `docs/re/terrain.md`.
- Tool behaviour: `docs/tools/`. Feature designs: the `docs/plans/` file a module's header names.
