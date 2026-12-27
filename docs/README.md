# Docs and code map

Start here. Find the task below, read the one or two files it names, then grep inside them for the section you need: most docs are
long, so read by section, not whole. What each tool does now is in [tools/](tools/); how the game works is in [re/](re/); file formats
are in [formats/](formats/); work in progress and its status is in [plans/](plans/) (each plan opens with a Status block).

## Where to look for a task

| Task | Read | Code |
|---|---|---|
| How the editor shell works (documents, commands, menus, saving, layouts, settings, command line, gates) | [editor.md](editor.md) | `wce_editor_core`, `wce_editor`, `wce_app` |
| Any Tile tool feature | [tools/tile/README.md](tools/tile/README.md) (index of topic files) | `wce_tile_tool`, `wce_tile_editor`, `wce_tile` |
| Tile items, TEd's entity types | [tile_entity_types.md](tile_entity_types.md), [formats/tile_ted.md](formats/tile_ted.md) | `wce_tile::ted_scene` |
| Tile files: open, save, export, round trip | [formats/tile_wce.md](formats/tile_wce.md), [formats/tile_workflow.md](formats/tile_workflow.md), [formats/tile_compile.md](formats/tile_compile.md), [formats/tile_binary.md](formats/tile_binary.md) | `wce_tile_io`, `wce_tile::project_files` |
| Where game and kit data are read from | [vfs.md](vfs.md); root AGENTS.md, "Where data is read from" | `wce_vfs`, `wce_tile::sources` |
| Rendering: a pass, a shader, a visual mismatch | [re/renderer.md](re/renderer.md) (grep `^## `), [re/terrain.md](re/terrain.md), [re/water.md](re/water.md), [re/vegetation.md](re/vegetation.md) | `wce_render` |
| Rome 2 / Thrones differences | [plans/rome2.md](plans/rome2.md), [re/rome2_renderer.md](re/rome2_renderer.md), [re/thrones_renderer.md](re/thrones_renderer.md), [formats/rome2_tiles.md](formats/rome2_tiles.md) | `game.rs` / `rome2/` modules |
| Three Kingdoms: what works, and what differs | [plans/three_kingdoms.md](plans/three_kingdoms.md) | `game.rs` |
| Vegetation, grass, BOB ports | [re/vegetation.md](re/vegetation.md), [re/bob.md](re/bob.md), [tools/tile/vegetation.md](tools/tile/vegetation.md) | `wce_tile::vegetation` |
| Rivers, shores, water | [tools/tile/rivers.md](tools/tile/rivers.md), [tools/tile/shores.md](tools/tile/shores.md), [re/water.md](re/water.md), [re/river_hints.md](re/river_hints.md) | `wce_tile`, `wce_tile_editor` |
| Walls, siege AI, buildings | [plans/procedural_walls.md](plans/procedural_walls.md), [plans/kit_walls.md](plans/kit_walls.md), [re/siege_ai.md](re/siege_ai.md), [re/buildings.md](re/buildings.md), [re/platforms_and_bridges.md](re/platforms_and_bridges.md) | `wce_walls`, `wce_siege` |
| Battle maps, Terrain tool, Terry | [tools/terrain.md](tools/terrain.md), [re/battle_maps.md](re/battle_maps.md), [re/terry.md](re/terry.md), [formats/map_files.md](formats/map_files.md), [plans/terrain_editor.md](plans/terrain_editor.md) | `wce_terrain*`, `wce_map_view` |
| Launch in game | [tools/tile/saving_and_launch.md](tools/tile/saving_and_launch.md), [re/game_command_line.md](re/game_command_line.md), [re/battle_xml.md](re/battle_xml.md), [plans/launch_in_game.md](plans/launch_in_game.md), [plans/launch_in_game_rework.md](plans/launch_in_game_rework.md) | `wce_launch`, `wce_game_lists` |
| Weather, lighting, VFX | [tools/weather.md](tools/weather.md), [tools/vfx.md](tools/vfx.md), [formats/weather_files.md](formats/weather_files.md), [re/environment_to_shader.md](re/environment_to_shader.md), [re/particles.md](re/particles.md), [re/variation_db.md](re/variation_db.md) | `wce_weather*`, `wce_vfx_tool`, `wce_assets` |
| Importing assets (textures, CS2) | [importing.md](importing.md), [plans/asset_import.md](plans/asset_import.md), [re/bob_assets.md](re/bob_assets.md) | `wce_import`, `wce_formats` |
| Units | [tools/unit.md](tools/unit.md), [re/units.md](re/units.md), [re/variant_editor.md](re/variant_editor.md), [formats/portrait_settings.md](formats/portrait_settings.md), [plans/units.md](plans/units.md) | `wce_unit_tool` |
| UI layouts | [tools/ui.md](tools/ui.md), [ui_editor.md](ui_editor.md) | `wce_ui_*` |
| Audio | [tools/audio.md](tools/audio.md), [re/audio.md](re/audio.md), [formats/wwise_bank.md](formats/wwise_bank.md), [formats/wem.md](formats/wem.md) | `wce_audio*` |
| Cinematics | [tools/cinematic.md](tools/cinematic.md), [plans/cinematic.md](plans/cinematic.md) (grep `^## `) | `wce_cinematic*`, `wce_video` |
| Performance | [performance.md](performance.md) | `scripts/perf/` |
| Scripted checks and gates | [editor.md](editor.md) "Command line" and "Gates", [tools/tile/scripting.md](tools/tile/scripting.md) | `scripts/`, the `scripted-run` skill |
| What's left / roadmap | [../PLAN.md](../PLAN.md), [plans/editor_todo.md](plans/editor_todo.md), [plans/ux_todo.md](plans/ux_todo.md) | |

The biggest crates have their own guide: `crates/<crate>/AGENTS.md` for `wce_tile`, `wce_tile_io`, `wce_tile_editor`, `wce_tile_tool`
and `wce_render`.

## Crates

One line per crate, by layer: what it owns, then its key files (relative to `crates/<crate>/`).

### Foundation, file system, own formats

- `wce_foundation` — math, simulation clock, log, machine settings, jobs, profiler, game ids; no wce deps; `src/lib.rs`, `src/math.rs`,
  `src/settings/`, `src/log.rs`, `src/jobs.rs`
- `wce_formats` — editor's own formats: lossless XmlDoc, PNG/DDS, anims, rigid models, tile entry/index, formats rpfm_lib lacks;
  textures from TGA (`src/texture_convert.rs`, `src/dxt_encode.rs`); `src/xml_doc/`, `src/tile_entry.rs`, `src/rigid_model.rs`,
  `src/wsmodel.rs`
- `wce_vfs` — the game's file system: packs in priority order plus loose overlay folders, mod packs, Steam detection; `src/lib.rs`,
  `src/files.rs`, `src/mod_pack.rs`, `src/uses.rs` (what files name, followed)
- `wce_d3d11` — generated D3D11/DXGI/D3DCompiler bindings; Windows native, DXVK-native + vkd3d-utils on Linux; `src/bindings.rs`,
  `src/safe.rs`, `build.rs`
- `wce_d3d11_bindgen` — regenerates `wce_d3d11/src/bindings.rs` (`cargo run -p wce_d3d11_bindgen`; the API list is in `src/main.rs`);
  a crate of its own so it builds while the bindings don't
- `wce_updater` — self-updater (GitHub releases), rpfm schema download, art-resources git repo sync, changelog, the Blender add-on's
  install; `src/lib.rs`, `src/schemas.rs`, `src/art.rs`, `src/blender.rs`

### Game file formats and game-neutral models

- `wce_tile_model` — game-neutral tile as data: typed node trees, rasters, carried files, format trivia; `src/tile.rs`, `src/node.rs`,
  `src/raster.rs`
- `wce_tile_io` — tiles in/out of wce_tile_model per game format: TEd project, exported binary tile, compile/decompile, Rome 2;
  `src/lib.rs`, `src/attila/`, `src/rome2/`
- `wce_terrain` — game-neutral battle/campaign map model: paged LF heights, cell layers, explicit tiles, .terry, BCA, a campaign's
  start as tables, its characters, settlements and factions, its trees; `src/map.rs`, `src/terry.rs`, `src/cells.rs`,
  `src/campaign_characters.rs`, `src/campaign_settlements.rs`, `src/campaign_founding.rs`, `src/campaign_provinces.rs`,
  `src/campaign_factions.rs`, `src/campaign_families.rs`, `src/forest.rs`, `src/trees_image.rs`
- `wce_terrain_io` — maps in/out of wce_terrain per game format (Attila battle/campaign folders, built maps), byte for byte;
  `src/lib.rs`, `src/attila/`, `src/built/`
- `wce_audio_format` — Wwise .bnk/.wem, event_data.dat, .snd.meta triggers, campaign .amb; read/written byte for byte; `src/bank.rs`,
  `src/hirc/`, `src/wem.rs`
- `wce_ui_format` — Total War UI layout binaries to XML and back byte for byte (etwng ui converter port); `src/reader.rs`,
  `src/writer.rs`

### Rendering and scene

- `wce_scene` — shared render/editor scene: entities, layers, camera, environment parameters, cloud planes; `src/render_scene.rs`,
  `src/environment.rs`, `src/camera.rs`
- `wce_assets` — game assets turned into GPU inputs: vfx definitions, particle emitter constants, weather effects; `src/vfx_def.rs`,
  `src/weather_vfx.rs`
- `wce_render` — the renderer: game's own shaders on D3D11 fed from scene + environment; terrain, water, units, particles;
  `src/renderer/mod.rs`, `src/shader_lib.rs`, `src/model_cache.rs`
- `wce_lod` — makes a rigid model's lower levels of detail: simplifier, silhouette limits, inner faces ([lods.md](tools/lods.md));
  `src/lib.rs`, `src/simplify.rs`, `src/simplify/far.rs`, `src/pictures.rs`, `src/view.rs`, `src/inner.rs`, `src/kind.rs`
- `wce_imgui` — Dear ImGui backends: SDL3 platform port and D3D11 renderer for dear-imgui-rs; `src/platform.rs`, `src/renderer.rs`
- `wce_video` — VP8 encode/decode (vendored libvpx), .ca_vp8 movies via rpfm_lib, I420/RGBA conversion; `src/vp8.rs`, `src/movie.rs`,
  `src/yuv.rs`

### Tile and map domain (headless)

- `wce_tile` — tile model for editing: tile.ted scene on XmlDoc, height/blend fields, tile project, prefabs, roads, rivers, vegetation,
  biomes; `src/ted_scene.rs`, `src/tile_project.rs`, `src/sources.rs`, `src/project_files.rs`
- `wce_tile_editor` — tile as editor document: undoable edits, publishing to the render scene, checks, map context, radar, terrain
  material; `src/tile_document/mod.rs`, `src/tile_document/edits/`
- `wce_walls` — procedural walls: buildings generated from base wall pieces along a spline, their DB rows, logic, mesh and pack;
  `src/scene.rs`, `src/export.rs`, `src/solver.rs`
- `wce_siege` — siege AI layout from walls/no-go/buildings: street graph, wall edges, perimeter, deployment zones; pure geometry;
  `src/generate.rs`, `src/check.rs`
- `wce_terrain_editor` — Terrain tool's document: a battle map open in the editor, its model, placements, locations, trees;
  `src/document.rs`, `src/terry.rs`, `src/forest.rs`, `src/trees_image.rs`
- `wce_map_view` — streams a battle map onto the scene around the camera for Tile/Terrain tools; lists the battle maps; `src/view.rs`,
  `src/maps.rs`

### Editor core and shell

- `wce_editor_core` — editor shell without UI/GPU: undo stacks, documents and scene layers, selection, command registry, camera
  controllers; `src/command_registry.rs`, `src/document.rs`, `src/selection.rs`
- `wce_editor` — editor shell UI: dockspace, menus, toolbar, Tool trait, viewport + gizmos, shared panels, theme/gui/icons helpers, the
  file dialogs; `src/editor.rs`, `src/tool.rs`, `src/gui.rs`, `src/theme.rs`, `src/icons.rs`, `src/file_dialogs.rs`

### Headless layers of other tools

- `wce_weather` — weather tool without window: sample map, .environment/.lighting/weather_definitions/vfx XML documents, variation
  rules; `src/sample_map.rs`, `src/xml_file_document.rs`
- `wce_audio` — headless audio: WEM decode/encode, sound names, bank library, event resolution; `src/library.rs`, `src/decode.rs`,
  `src/names.rs`, events mixed to one sound `src/mix.rs`
- `wce_cinematic` — cinematic headless layer: movies with audio/subtitles, keyed scene model, evaluation, movie and battle export;
  `src/scene.rs`, `src/eval.rs`, `src/movie_export.rs`
- `wce_ui_model` — editable UI layout model: round-tripping XML tree, entries with rects, edit ops, draw list; `src/model.rs`,
  `src/dom.rs`, `src/draw.rs`, `src/twui.rs`

### Tools (UI on the shared editor)

- `wce_tool_ui` — what the Tile and Terrain tools share: the sculpt brushes' chip, Inspector rows, falloff curve, images and saved
  settings, the placing of things (Alt to turn and size, the placement chips), the viewport's pills of chips, and Launch in game's
  dialog; `src/brushes.rs`, `src/sculpt.rs`, `src/placing.rs`, `src/pills.rs`, `src/launch_dialog.rs`
- `wce_tile_tool` — Tile and Prefab tools: tile viewport input, panels (Tile, Tiles, Scene, Create, Minimap), named commands;
  `src/tool.rs`, `src/commands/`, `src/prefab_tool.rs`
- `wce_terrain_tool` — Terrain tool (Terry replacement): battle/campaign maps as documents, streamed with game terrain shaders, cell
  paint, a campaign's armies, settlements, props and trees; `src/tool.rs`, `src/map_panel.rs`, `src/armies.rs`, `src/settlements.rs`,
  `src/scene_panel.rs`, `src/create_panel.rs`, `src/outline.rs`, `src/trees.rs`
- `wce_weather_tool` — Weather/Lighting tool: environment files as documents, live preview with cross-fades, variation DB editor;
  `src/tool.rs`, `src/commands.rs`
- `wce_vfx_tool` — VFX tool: vfx/*.xml edited visually, played on the sample map, curves, viewport handles; `src/tool.rs`,
  `src/model.rs`, `src/ops.rs`
- `wce_unit_tool` — Unit tool: variant mesh definitions as documents, unit rendered wearing them, unit-look DB rows, the events
  of its animations on a timeline; `src/tool.rs`, `src/document.rs`, `src/db.rs`, `src/timeline.rs`
- `wce_audio_tool` — Audio tool: sound banks as named trees, cross-bank search, playback; `src/tool.rs`, `src/tool/`, `src/player.rs`
- `wce_cinematic_tool` — Cinematic tool: movie viewer, keyed scene editor with timeline, exports and launch; `src/tool.rs`,
  `src/timeline.rs`, `src/scene_doc.rs`
- `wce_ui_tool` — UI tool: UI layouts as documents, visual canvas, raw XML pane, component fields; `src/tool.rs`, `src/document.rs`,
  `src/twui_document.rs`

### App, launch, CLI

- `wce_app` — the `wce` binary: window, D3D11 device, ImGui, tool registry (feature-gated), frame loop, command line; `src/main.rs`,
  `src/tools.rs`
- `wce_launch` — launch the game on a tile or battle map: launch configurations, army presets, battle XML, launch pack, Proton on
  Linux, process watch; `src/config.rs`, `src/presets.rs`, `src/launch.rs`, `src/proton.rs`, `tests/golden/` (the battle XML of each
  type)
- `wce_import` — asset import without BOB, no UI: what a file is, `rules.bob`, settings files, checks, all-or-none writing, reimport,
  delete, undo, a team's imports rebuilt; the project as a mod pack (`src/pack.rs`); `src/look.rs`, `src/import.rs`, `src/reimport.rs`,
  `src/settings.rs`; CS2 to models `src/model.rs`, buildings `src/building/`, unit parts and weapons `src/part.rs`, their skeletons
  `src/skeleton.rs`; animations `src/clip.rs`, their events `src/events.rs`, skeletons `src/rig.rs`
- `wce_game_lists` — the game's data the tools choose from: units, factions, cards, generals, assault equipment, wall artillery, a
  settlement tile's walls (`tile_upgrades.xml` groups, escalations); `src/lib.rs`, `src/tile_upgrades.rs`; its pickers are
  `wce_editor::pickers`, its cards `wce_editor::unit_cards`
- `wce_ui_cli` — `wce-ui` binary: UI layout command line and MCP server over one Session; `src/main.rs`, `src/tools.rs`, `src/mcp.rs`

### Dependency notes

- Normal wce deps only (dev-deps excluded). `wce_formats`, `wce_foundation`, `wce_siege`, `wce_tile_model`, `wce_audio_format`,
  `wce_ui_format`, `wce_video`, `wce_d3d11` have no normal wce deps.
- `wce_tile_io` depends on `wce_tile` (the editing model), and `wce_terrain` / `wce_terrain_io` / `wce_walls` depend on `wce_tile` and
  `wce_tile_io`; `wce_tile_editor` depends on `wce_walls` and `wce_siege` but not on `wce_tile_io`.
- `wce_cinematic` (headless) writes its packs with `wce_vfs::mod_pack`, not through `wce_walls`: it builds without the tile crates.
- `wce_map_view` and `wce_launch` sit between domain and tools (map_view needs `wce_editor`; launch needs `wce_tile_editor`).
- `wce_render` dev-depends on `wce_terrain_io` and `wce_weather` (examples only).
- `wce_import` depends on `wce_formats`, `wce_vfs` and `wce_foundation` only; `wce_editor` depends on it.
- `wce_game_lists` depends on `wce_vfs` (its `db` module reads the tables and loc) and `wce_foundation` only; `wce_editor` depends on it.

## How the games work (reverse engineering) (`re/`)

- [audio.md](re/audio.md) (6 KB): Sound in the game: the files and what mods can change (Attila, Rome 2; 2026-11-19 / 20)
- [battle_ai.md](re/battle_ai.md) (18 KB): Battle AI and the map (ATTILA)
- [battle_maps.md](re/battle_maps.md) (48 KB): Battle maps
- [bob.md](re/bob.md) (7 KB): BOB headless: Phase 0 spike results
- [bob_assets.md](re/bob_assets.md) (16 KB): BOB on models, buildings, clips and textures: what it does to a CS2
- [buildings.md](re/buildings.md) (47 KB): Buildings: pieces, animations, attachments and effects
- [cloth.md](re/cloth.md) (44 KB): Ship sails and ropes: cloth and rope simulation
- [environment_to_shader.md](re/environment_to_shader.md) (6 KB): Environment XML → shader constants
- [game_command_line.md](re/game_command_line.md) (12 KB): The game's command line (Attila, 2026-10-27)
- [battle_xml.md](re/battle_xml.md) (3 KB): Battle XML in game: the launch gates (vanilla siege, one change at a time)
- [graphics_options.md](re/graphics_options.md) (29 KB): The games' graphics options and presets
- [particles.md](re/particles.md) (26 KB): VFX particles (precipitation and effects)
- [platforms_and_bridges.md](re/platforms_and_bridges.md) (24 KB): Building platforms and bridges in the game
- [renderer.md](re/renderer.md) (78 KB): Battle renderer: passes, shaders and findings
- [river_hints.md](re/river_hints.md) (12 KB): River AI hints in the game
- [rome2_renderer.md](re/rome2_renderer.md) (19 KB): Rome 2's battle renderer: what differs from Attila's
- [rome2_vfx.md](re/rome2_vfx.md) (8 KB): Rome 2's effects (VFX)
- [settlement_zones.md](re/settlement_zones.md) (3 KB): Settlement zones: when a town's slots are put to use on the campaign map
- [siege_ai.md](re/siege_ai.md) (8 KB): Siege AI graph (ATTILA)
- [ted_camera.md](re/ted_camera.md) (1 KB): TEd's cameras
- [ted_export.md](re/ted_export.md) (6 KB): TEd's export of the logic (stage A)
- [terrain.md](re/terrain.md) (49 KB): Battle terrain: how the game draws it
- [terry.md](re/terry.md) (56 KB): Terry: the kit's terrain tool
- [tile_upgrades.md](re/tile_upgrades.md) (4 KB): Which tile a battle is fought on: `tile_upgrades.xml`
- [thrones_renderer.md](re/thrones_renderer.md) (5 KB): Thrones of Britannia's battle renderer: what differs from Attila's
- [three_kingdoms_renderer.md](re/three_kingdoms_renderer.md) (47 KB): Three Kingdoms' battle renderer: what differs from Attila's
- [tile_links.md](re/tile_links.md) (7 KB): Tile links
- [units.md](re/units.md) (13 KB): Units: skinning, meshes, shaders, animations and assembly (Attila, Rome 2; 2026-11-06 / 07)
- [variant_editor.md](re/variant_editor.md) (1 KB): The Variant Editor's field of view; unit cards
- [variant_mesh_slots.md](re/variant_mesh_slots.md) (3 KB): Variant mesh definitions: slot names
- [variation_db.md](re/variation_db.md) (11 KB): Battle weather selection (warscape_asset_variation_db)
- [vegetation.md](re/vegetation.md) (42 KB): Battle vegetation: how the game places and draws it
- [water.md](re/water.md) (37 KB): Battle water: rivers and sea

## File formats (`formats/`)

- [anim_three_kingdoms.md](formats/anim_three_kingdoms.md) (2 KB): Three Kingdoms' unit animations
- [campaign_map_source.md](formats/campaign_map_source.md) (3 KB): A campaign map's source (`map.hex`) and the files made from it (Attila)
- [campaign_borders.md](formats/campaign_borders.md) (13 KB): Campaign borders and trade routes (Attila, Rome 2)
- [campaign_shroud.md](formats/campaign_shroud.md) (4 KB): Campaign shroud (Attila)
- [compressed_map.md](formats/compressed_map.md) (2 KB): `.compressed_map` (Three Kingdoms)
- [fastbin_tile.md](formats/fastbin_tile.md) (5 KB): FASTBIN0 tile files
- [image_encoders.md](formats/image_encoders.md) (3 KB): Image encoders: what reproduces the kit's bytes
- [map_files.md](formats/map_files.md) (4 KB): Map files: the Terrain tool's model and formats
- [models_naval.md](formats/models_naval.md) (14 KB): `models_naval` (ship logic table)
- [portrait_settings.md](formats/portrait_settings.md) (3 KB): Campaign portraits: pictures, masks, `portrait_settings.bin`
- [rome2_tiles.md](formats/rome2_tiles.md) (14 KB): Rome 2's tiles
- [sound_data.md](formats/sound_data.md) (4 KB): The game's other sound data
- [three_kingdoms_terrain.md](formats/three_kingdoms_terrain.md) (5 KB): Three Kingdoms' terrain mesh and height map
- [three_kingdoms_tile_database.md](formats/three_kingdoms_tile_database.md) (3 KB): Three Kingdoms' tile database
- [three_kingdoms_tiles.md](formats/three_kingdoms_tiles.md) (12 KB): Three Kingdoms' battle tiles
- [tile_binary.md](formats/tile_binary.md) (15 KB): Exported (binary) tiles
- [tile_compile.md](formats/tile_compile.md) (53 KB): Compiling a TEd project into an exported tile
- [tile_database.md](formats/tile_database.md) (6 KB): tile_database.bin (FASTBIN0)
- [tile_decompile.md](formats/tile_decompile.md) (15 KB): Decompiling an exported tile into a TEd project
- [tile_model.md](formats/tile_model.md) (7 KB): The tile model and its formats
- [tile_ted.md](formats/tile_ted.md) (36 KB): tile.ted (scene graph of a tile)
- [tile_wce.md](formats/tile_wce.md) (7 KB): tile.wce and terrain_layers.wcl (the editor's tile project)
- [tile_workflow.md](formats/tile_workflow.md) (5 KB): Opening and saving exported tiles in the editor
- [twui_layout.md](formats/twui_layout.md) (2 KB): Drawing `.twui.xml` layouts: placement, expressions
- [twui_xml.md](formats/twui_xml.md) (5 KB): `.twui.xml` layouts (Three Kingdoms, Warhammer III)
- [ui_three_kingdoms.md](formats/ui_three_kingdoms.md) (3 KB): Three Kingdoms' UI layouts
- [weather_files.md](formats/weather_files.md) (6 KB): Weather, lighting, VFX and shader files
- [wem.md](formats/wem.md) (5 KB): Wwise sound files (`.wem`)
- [wwise_bank.md](formats/wwise_bank.md) (6 KB): Wwise sound banks (`.bnk`)
- [wwise_bank_three_kingdoms.md](formats/wwise_bank_three_kingdoms.md) (4 KB): Three Kingdoms' sound banks (bank version 129)

## Plans and status (`plans/`)

- [asset_import.md](plans/asset_import.md) (24 KB): Asset import: CS2, textures and clips without BOB
- [audio.md](plans/audio.md) (12 KB): Audio: the Audio tool and the shared audio layer
- [audio_thrones.md](plans/audio_thrones.md) (4 KB): Audio: Thrones of Britannia support
- [auto_detail.md](plans/auto_detail.md) (12 KB): Tile editor: automatic detail
- [auto_detail_2.md](plans/auto_detail_2.md) (5 KB): Tile editor: automatic detail, second round
- [autosave.md](plans/autosave.md) (8 KB): Autosave
- [biome_painting.md](plans/biome_painting.md) (2 KB): Tile editor: painting biomes with a soft brush
- [building_splines.md](plans/building_splines.md) (3 KB): Tile editor: building splines
- [campaign_environment.md](plans/campaign_environment.md) (10 KB): Campaign environment: plan
- [campaign_tilemap.md](plans/campaign_tilemap.md) (20 KB): Campaign tilemap rendering: plan
- [campaign_tilemap_rome2.md](plans/campaign_tilemap_rome2.md) (35 KB): Rome 2's campaign tilemap rendering: plan
- [cinematic.md](plans/cinematic.md) (52 KB): Cinematic: scenes, movies and historical battles
- [crate_split.md](plans/crate_split.md) (8 KB): Splitting the big tile crates
- [editor_frame_rates.md](plans/editor_frame_rates.md) (2 KB): Every editor at 144 fps
- [editor_todo.md](plans/editor_todo.md) (6 KB): Editor: to do later
- [ground_coverage.md](plans/ground_coverage.md) (5 KB): Experimental: automatic ground coverage (shelved)
- [kit_walls.md](plans/kit_walls.md) (11 KB): Tile editor: walls of kit pieces
- [launch_in_game.md](plans/launch_in_game.md) (6 KB): Launch in game (one click)
- [launch_in_game_rework.md](plans/launch_in_game_rework.md) (19 KB): Launch in game rework: battle setup dialog, armies, presets, Quick
- [lf_region_png.md](plans/lf_region_png.md) (4 KB): Exact land LF region PNG interchange
- [map_context_todo.md](plans/map_context_todo.md) (3 KB): Map context: to do
- [msaa.md](plans/msaa.md) (6 KB): MSAA (gfx_aa 2..4)
- [outliner_removal.md](plans/outliner_removal.md) (8 KB): One document per tool, no Outliner
- [prefab_tool.md](plans/prefab_tool.md) (10 KB): The Prefab tool
- [procedural_roads.md](plans/procedural_roads.md) (29 KB): Tile editor: terrain layers and procedural roads
- [procedural_walls.md](plans/procedural_walls.md) (21 KB): Tile editor: procedural walls
- [radar.md](plans/radar.md) (6 KB): Radar generator (battle minimap)
- [rendering_remaining.md](plans/rendering_remaining.md) (7 KB): Rendering: what's left
- [river_bridges.md](plans/river_bridges.md) (14 KB): River bridges in TDD's campaign battles
- [rivers.md](plans/rivers.md) (19 KB): Tile editor: rivers and water
- [rome2.md](plans/rome2.md) (9 KB): Rome 2 support (and other games)
- [save_system.md](plans/save_system.md) (6 KB): One home for saves: the projects folder
- [shore_biomes.md](plans/shore_biomes.md) (28 KB): Tile editor: shore biomes, lakes, sea coasts and waterfalls
- [siege_ai.md](plans/siege_ai.md) (6 KB): Generate SiegeAI (one click)
- [startpos_editing.md](plans/startpos_editing.md) (9 KB): Startpos editing: armies, agents and settlements on the campaign map
- [terrain_battle_finish.md](plans/terrain_battle_finish.md) (11 KB): Terrain tool: finishing it for battle maps
- [tile_upgrades.md](plans/tile_upgrades.md) (2 KB): The battle `tile_upgrades.xml`: checked, edited, filled
- [terrain_editor.md](plans/terrain_editor.md) (31 KB): Terrain tool: Terry's replacement
- [terrain_finish.md](plans/terrain_finish.md) (14 KB): Terrain tool: finishing it for Attila (heights, tiles, start, provinces)
- [terrain_thrones.md](plans/terrain_thrones.md) (4 KB): Terrain tool: Thrones of Britannia's campaign and its start
- [terrain_save_export.md](plans/terrain_save_export.md) (12 KB): Reliable Terrain Save and Export
- [three_kingdoms.md](plans/three_kingdoms.md) (3 KB): Three Kingdoms support
- [tile_editor_tools.md](plans/tile_editor_tools.md) (8 KB): Tile editor tools
- [tile_generator.md](plans/tile_generator.md) (50 KB): Tile generator: alternative battle tiles with features (plan)
- [tile_roundtrip.md](plans/tile_roundtrip.md) (6 KB): Tile round trip: a game-neutral tile model with per-game readers and writers
- [tile_ted_parity.md](plans/tile_ted_parity.md) (14 KB): Tile tool: TEd feature parity
- [tile_variations.md](plans/tile_variations.md) (31 KB): One project for all of a tile's variations
- [unit_editor.md](plans/unit_editor.md) (12 KB): The Unit tool
- [units.md](plans/units.md) (17 KB): Units: rendering and animation
- [ux_todo.md](plans/ux_todo.md) (2 KB): UX pass: to do later
- [vegetation_remaining.md](plans/vegetation_remaining.md) (1 KB): Vegetation: what's left
- [vfx_tool.md](plans/vfx_tool.md) (4 KB): The VFX tool
- [warhammer_3.md](plans/warhammer_3.md) (3 KB): Warhammer III support
- [weather.md](plans/weather.md) (3 KB): Weather tool: plan
- [weather_current_state.md](plans/weather_current_state.md) (2 KB): Weather and particle engine: what is still approximate
- [weather_definitions_panel.md](plans/weather_definitions_panel.md) (4 KB): Weather definitions panel: plan
- [weather_properties_panel.md](plans/weather_properties_panel.md) (4 KB): Weather tool: retiring the Properties panel
- [weather_files_panel.md](plans/weather_files_panel.md) (2 KB): Weather tool: Files, gallery and picker merged into one Weather files panel
- [workflow_review.md](plans/workflow_review.md) (9 KB): Workflow review: TEd's workflows in wce (started 2026-10-26)

## Investigations (`investigations/`)

- [publication_performance.md](investigations/publication_performance.md) (5 KB): Save and Export publication performance
- [save_review_corrections.md](investigations/save_review_corrections.md) (5 KB): Save/Export: prompted and emergency Save contracts
