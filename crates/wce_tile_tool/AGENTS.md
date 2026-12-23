# wce_tile_tool

The Tile tool and the Prefab tool on the shared editor: viewport input (select, gizmo, G-grab, brushes, polygons), the panels (Tile,
Tiles browser, Scene, Create, Minimap, the biomes / texture rules windows), the menus and dialogs, and every action as a named command
for scripts. Normal deps: `wce_editor`, `wce_editor_core`, `wce_render`, `wce_scene`, `wce_tile`, `wce_tile_editor`, `wce_tile_io`,
`wce_tile_model`, `wce_walls`, `wce_siege`, `wce_map_view`, `wce_launch`, `wce_formats`, `wce_foundation`, `wce_vfs`. Only `wce_app`
depends on it. Keep it UI: document edits, checks and publishing go in `wce_tile_editor`, headless algorithms in `wce_tile`; a panel
calls a `TileDocument` method, never edits tile.ted text itself.

## Module map (src/)

- `tool.rs` — `TileTool` (7.3k lines). Don't read it whole; grep anchors: `pub struct TileTool`, `impl Tool for TileTool` (the
  editor's hooks: `fn update`, `fn draw_panels`, `fn draw_menus`, `fn viewport_input`, `fn viewport_overlay`, `fn open`),
  `fn on_press` / `fn on_drag` / `fn on_click` / `fn on_hover` (mouse), `fn handle_keys`, `fn draw_tile_panel` (calls the Tile panel's
  `draw_*_section`s), `fn draw_browser_panel` (Tiles), `fn open_tile`, `fn save_for_kit`, `fn save_exported`, `fn save_to_pack`.
  Free helpers used everywhere: `document`, `document_id`, `selected`, `primary`, `select_elem`.
- `commands/` — named commands (`c.add(name, usage, help, closure)`), one `register` per area: `files.rs`, `edit.rs`, `terrain.rs`,
  `placement.rs`, `layers.rs`, `view.rs`, `walls.rs`, `mouse.rs`, `prefabs.rs`; `mod.rs` registers them and has the arg helpers.
- `actions.rs` — toolbar terrain brushes, snapping, actions outside panels; `gesture.rs` — the mouse edit under way.
- Panels: `scene_panel.rs` (layer tree), `create_panel.rs` (Create panel + Space quick-add), `minimap_panel.rs`, `prefab_panel.rs`,
  `weather_panel.rs`, `context_panel.rs` (map context), `layers_panel.rs`, `problems_panel.rs`, `changes_ui.rs`, `battle_ui.rs`,
  `tk_variant_ui.rs` (Three Kingdoms' settlement variant).
- Windows: `texture_rules_panel.rs`, `biomes_panel.rs`, `generate_panel.rs` (Generate tile), `batch_generate.rs` (Generate
  variations: the batch), `shore_biome_ui.rs`, `veg_sets.rs`, `key_picker.rs`, `falloff_editor.rs`.
- Inspector extras: `river_ui.rs`, `sight_ui.rs`, `building_spline_ui.rs`, `links_editor.rs`, `tile_properties.rs`.
- Viewport chips: `ground_views.rs`, `tech_chip.rs`, `areas_chip.rs`, `placement_modes.rs`, `veg_brush.rs`; tools: `measure_tool.rs`,
  `flip_tool.rs`, `selection_tools.rs`, `eyedropper.rs`, `area_brush.rs`, `image_brush.rs`, `brush_slots.rs`, `camera_views.rs`.
- Dialogs / prompts: `new_tile_dialog.rs`, `save_tile_as.rs`, `resize_tile.rs`, `tile_database.rs`, `combine_ui.rs`,
  `height_import_dialog.rs`, `*_prompt.rs` (kit, kit copy, extract, share, launch), `launch_dialog.rs` (Tile > Launch in
  game...'s battle setup).
- `prefab_tool.rs` — `PrefabTool` (prefabs edited on a stage); `settings.rs` — the `[tools.tile]` settings table.
- `entity_types.rs` — icon and export label per tile.ted type; `units.rs` — metres in rows; `styled.rs` — re-exports
  `wce_editor::styled` (rows, toggles, segmented, buttons) and adds the texture rules' range bar.

## Common tasks

- New command: add `c.add(...)` in the matching `commands/*.rs`; menus and panels should call the same code.
- New panel section / window: its own module, called from `draw_tile_panel` or `draw_panels` in `tool.rs`.
- New element type: icon in `entity_types.rs`, Create panel entry in `create_panel.rs`; the rest is in `wce_tile_editor` / `wce_tile`.
- New check's UI: `problems_panel.rs` shows `TileDocument`'s check report; the check itself is in `wce_tile_editor`.

## Conventions

- UI style: reuse `wce_editor`'s helpers (`gui.rs` wrappers, `theme.rs` named colours, `icons.rs` Lucide icons, `chips.rs`, `styled.rs`
  rows and controls); look at the neighbouring panel first. No fixed colours.
- Every user action is also a command, so scripted runs (`wce --script`) exercise the same path.
- Saving writes `tile.wce` to the projects folder; Save for Assembly Kit goes through `wce_tile::project_files::to_ted`.

## Tests

- `cargo test -p wce_tile_tool` — the few unit tests (`tool.rs`, `create_panel.rs`, `minimap_panel.rs`, `brush_slots.rs`, ...).
- Examples: `perf_check` (`cargo run --release -p wce_tile_tool --example perf_check -- <tile folder>`), `radar`.
- The tool is mainly tested by scripted app runs: `scripts/tile_check.sh` runs `scripts/tile_*.txt` against a release `wce` build;
  `scripts/tile_open_check.sh` opens one tile per tile set; `scripts/cross_tool_check.sh`, `scripts/app_check.sh`.

## Docs

- Tool behaviour: `docs/tools/`. Element types: `docs/tile_entity_types.md`.
- Files: `docs/formats/tile_wce.md`, `docs/formats/tile_ted.md`.
- App, commands and scripted gates: `docs/rust_port_app_and_gates.md` (grep `^## `).
