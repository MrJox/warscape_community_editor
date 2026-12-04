# Splitting the big tile crates (plan, 2026-12-04)

Not started: some work in progress has to land first (user, 2026-12-04), so the moves don't break it. This plan records the measurements,
the constraints and the order to do it in.

## Why

Release builds are not incremental here (kept off on purpose: disk space), so a change recompiles each affected crate from scratch, and
the biggest crates set the time. They grew fast: `wce_tile_editor` went from 17,800 lines (2026-11-01) to 48,700 (2026-12-04), the
workspace from 331 to 680 source files.

Measured 2026-12-04 (`cargo build --release -p wce_app --timings`, Ryzen 7 5800X3D, 16 threads):

- **Edit loop**: one statement changed in `wce_tile_io` rebuilds 12 crates in 70 s. Critical path: `wce_tile_io` (until its metadata,
  ~8 s), then `wce_tile_editor` (52 s), then the link (~6 s); the rest build beside it.
- **Cold build**: 2 min 50 s after rpfm_lib's optional formats (was 3 min 24 s). Critical path: `rpfm_lib` (63 s) -> `wce_tile` (46 s) ->
  `wce_tile_io` (44 s) -> `wce_tile_editor` (69 s) -> the tool crates -> `wce_app` (link). SDL3's CMake build (~100 s) runs beside it and is
  no longer on the path.

| Crate | Lines (src) | Biggest parts |
| --- | --- | --- |
| `wce_tile_editor` | 48,747 | `tile_document` 46,251 (58 submodules), `radar` 1,199 |
| `wce_tile` | 45,536 | `vegetation` 3,854, `variations` 3,739, `battle_map` 3,152, `shores` 2,427, ... (50 modules) |
| `wce_tile_tool` | 40,424 | `tool.rs` 7,315, `commands` 6,503, `create_panel` 2,460, panels |
| `wce_tile_io` | 16,848 | `attila` 14,611 (`decompile` 2,636, `compile` 2,368, `terrain_mesh` 1,377, ...) |

## Constraints

- **Inherent impls stay with their type**: a crate can only add methods to its own types. 54 of `tile_document`'s 58 submodules have
  `impl TileDocument` blocks (26,085 lines inside them, 18,973 outside), and `wce_tile_tool` has 60 `impl TileTool` blocks (16,924 lines
  inside, 23,289 outside). Moving such code to another crate means an extension trait in a crate downstream of the type
  (`trait RiverEdits { .. } impl RiverEdits for TileDocument`), or turning the code into functions over the data it needs.
- **Fields**: `TileDocument`'s fields are `pub(crate)` or private; feature crates need them public or behind accessors.
- **No cycles between crates**: module cycles have to be broken before a split along them (below).
- **Behaviour unchanged**: every step is a move, checked by the gates and the byte comparisons the workspace already has (the walls'
  generated files, the decompile and round-trip checks), plus `cargo check` of every dependent crate.
- **Docs and paths**: docs, memory notes and AGENTS.md name module paths (`wce_tile_io::attila::terrain_heights`, ...); each move updates
  them.
- **Measure each step**: a cold build in throwaway folders (`CARGO_BUILD_BUILD_DIR`, `CARGO_TARGET_DIR` under `%TEMP%`, deleted after)
  and the edit loop above (a one-statement change in `wce_tile_io`, rebuild `wce_app`), both with `--timings`.

## Steps, in order of value for the effort

### 1. `wce_map_context`: the map context out of `wce_tile_editor`

`tile_document::context` (5,386 lines) has no `impl TileDocument`; it uses only `terrain_bake`, `terrain_material` and `climate_db`
(crate-root modules, ~900 lines), `context::custom_mesh` / `template`, and one item each from `view` and `tile_document`'s root (to move
or pass in). The other crates that depend on `wce_tile_editor` use only these:

| Crate | Uses from `wce_tile_editor` |
| --- | --- |
| `wce_map_view` | `tile_document::context` |
| `wce_terrain_tool` | `tile_document::context` (`Frame`, ...), `terrain_bake::TerrainLook`, `climate_db::effective_climates` |
| `wce_cinematic_tool` | `tile_document::context`, `terrain_bake::TerrainLook` |
| `wce_launch` | `building_effects::VFX_PACK` (a constant) |

Moving `context`, `terrain_bake`, `terrain_material` and `climate_db` into `wce_map_context`, and `building_effects` (383 lines) into a
small crate or `wce_walls`, takes those four crates off `wce_tile_editor`: they then compile beside it instead of after it. Check the
grep above with `cargo tree -i wce_tile_editor` once done (multi-line `use` lists can hide more).

### 2. `wce_tile_tool`: its widgets that don't touch `TileTool`

Modules that never name `TileTool`: `ref_units` (1,034), `weather_panel` (913), `styled` (531), `reference_image` (404), `settings`
(362), `launch_climate`, `entity_types`, `building_effects_fix`, `units` (~4,000 lines). Into a lower crate (`wce_tile_tool_ui`) that
builds beside `wce_tile_editor`. Then, per panel, the parts outside `impl TileTool` (their own types and drawing) can follow, with the
`impl TileTool` glue staying.

### 3. `wce_tile_editor`: a core crate and feature crates

What stays in the core: `TileDocument` and the shared machinery: `mod.rs` (types), `edits` (6,041), `commands`, `changes`, `view`,
`index`, `shift`, `draft`, `jobs`, `pick`, `preview`, `flip`, `brush`, `measure`, `checks`, `contour_lines`, and `siege` (the river
and AI modules both use it). Feature crates downstream of it, each adding its methods through extension traits, grouped by their imports
of each other:

| Feature crate | Modules (lines) | Needs besides the core |
| --- | --- | --- |
| buildings | `tech`, `columns`, `collapse`, `fire`, `kit`, `building_splines`, `kit_walls`, `walls`, `bridges`, `stage`, `prefab_ground` (~6,600) | - |
| ground | `vegetation`, `grass`, `biomes`, `generated`, `texture_rules`, `layers`, `area_brush` (~3,800) | - |
| ai | `sight`, `cover`, `ai_hint_checks`, `radar`, `minimap` (~3,200) | - |
| water | `river_*` (14 modules), `lakes`, `shores`, `coast`, `water_mask`, `baked_river` (~6,900) | ground (`shores` uses `biomes`, `generated`) |
| roads | `roads` (2,143) | buildings (`kit_walls`), water (`river_beds`) |

So buildings, ground and ai build in parallel, then water, then roads. The tool depends on all of them. Before starting: confirm the
groups with the current imports (they change), make `TileDocument`'s fields the feature crates need public or wrapped, and move the pure
code (18,973 lines outside the impls: `roads` 1,212, `tech` 856, `sight` 765, `cover` 586, ...) with its feature.

### 4. `wce_tile`: break the cycles, then split

Module cycles to break first (shared types into a lower module, or an item moved):
- `ted_scene` <-> `variations` <-> `world_transform`, and `tile_project` <-> `variations`;
- `texture_rules` <-> `shores` <-> `biomes` <-> `layers`;
- `road_layout` <-> `building_spline`.

Then:
- `wce_tile_raster`: `height_field`, `pixel_layer`, `blend_field`, `brush_image`, `falloff`, `smoothing`, `ground_type_field` (no
  dependencies on the rest).
- the scene core: `ted_scene`, `world_transform`, `variations`, `tile_project`, `project_files`, `new_instances`, `properties`, ...
- `battle_map` (3,152; nothing in `wce_tile` uses it) downstream of the core, with `vegetation`.
- the roads group (`roads`, `road_layout`, `road_pieces`, `road_dirt`, `road_fences`, `road_route`, `building_spline`) and the ground
  group (`texture_rules`, `shores`, `biomes`, `layers`, `scatter`, `placing`, `coast`, `river_bed`) as their own crates.
- leaves with no dependencies (`sight`, `roads`, `river_tile_gen`, `instance_templates`, `user_files`, `measure`) go with their users.

`wce_tile` is used by 11 crates, so splitting it also lets those depend on the parts they use.

### 5. `wce_tile_io`: compile and decompile apart from the terrain port

In `attila`, `compile` and `decompile` use each other, and `bob_tile` both uses and is used by them: break that first (their shared types
into a module of their own). Then the BOB terrain port (`terrain_mesh`, `terrain_outlines`, `tile_links`, `bob_tile`, `ati_dxt` (906, no
dependencies), `river` (1,074, none), `terrain_heights`, `stage_b`) can be its own crate beside the logic compile and decompile.

## Expected effect

Steps 1 and 2 shorten the cold build and the edit loop for everything that doesn't touch the tile document (the terrain, map view,
cinematic and launch crates stop waiting on `wce_tile_editor`); step 3 is what shortens the edit loop of the tile tool itself (a change in
one feature recompiles that feature's crate, not 48,000 lines). Measure after each step; stop when the gain no longer pays for the churn.
