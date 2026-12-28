# The editor shell (`wce_editor_core`, `wce_editor`, `wce_app`)

`wce` is one window with one renderer and one shared scene; tools are modes of it, each a document type of its own (one document per
tool, no shared tree of documents). Tools can still share documents (see Cross-tool composition).

## Pieces

| Piece | File | What it does |
|---|---|---|
| `Command`, `CommandStack` | `wce_editor_core::command` | undo/redo per document; a drag gesture pushes many commands with one merge key and ends as one entry (`break_merge` when the gesture ends); the stack's modified state follows the saved position |
| `Document` | `wce_editor_core::document` | one thing a tool edits, with its lossless model inside: `publish` into its scene layer, `outline_items`, `inspect`, `item_transform` / `transform_items` for the gizmo, `save` |
| `DocumentManager` | `wce_editor_core::document_manager` | owns the open documents, one `RenderScene` layer each, re-publishes a document when its stack moved; unsaved documents, saving one or all, layer visibility, the stand-in scene rule |
| `Selection` | `wce_editor_core::selection` | a set of `SourceRef` (document, item); the scene entities that show them come from `RenderScene::entities_of` |
| `Inspector` | `wce_editor_core::inspector` | the documents describe an item through this interface; every property has a `PropertyPath` (document, item, field), the seam the Cinematic editor animates through; `wce_editor::panels` has the ImGui implementation |
| opening what is open | `wce_editor::editor` (`open_path_with`) | a document is not opened twice: a pack file whose `source_key` is open, or a disk path a document says it came from (`Document::opened_from`: a tile's folder, any file in it, its entry, or the kit's folder whose project it is) activates the open document |
| `CommandRegistry`, `ScriptRunner` | `wce_editor_core::command_registry` | every action is a named command; menus, `--cmd`, `--script` and tests all run the same entries |
| `TotalWarCamera`, `TopDownCamera`, `WalkCamera`, `FlyCamera`, `OrbitCamera` | `wce_editor_core::camera_controller` | viewport cameras on the game's battle lens (FOV 65 degrees, near 1, far 13000); the top-down view is orthographic. The ground and the models' bounding boxes they keep out of: `wce_editor::camera_world` |
| `Viewport` | `wce_editor::viewport` | renders the scene into a `RenderTarget`, camera input, click to select (through the renderer's pick), the ImGuizmo gizmo (translate/rotate/scale, snap), offscreen capture |
| panels | `wce_editor::panels` | Inspector, Assets (the VFS tree, filter, only the tool's file types, double-click opens), Log, History (click to jump), Commands (console) |
| `Editor` | `wce_editor::editor` | the host window with menu bar, tool switcher and dockspace; owns VFS, renderer, scene, documents, selection, clock; layouts; first run |
| `Tool` | `wce_editor::tool` | a mode: the file types it opens, panels, menus, viewport input, default layout, commands; `PlaceholderTool` for a tool that has only its plan |

`wce_editor_core` has no ImGui or GPU code and is what the `editor_check` gate tests; `wce_editor` is the UI.

## Tools

Each tool has its own page:

- [Weather tool](tools/weather.md)
- [VFX tool](tools/vfx.md)
- [Prefab tool](tools/prefab.md)
- [Tile tool](tools/tile/README.md)
- [Terrain tool](tools/terrain.md)
- [UI tool](tools/ui.md)
- [Audio tool](tools/audio.md)
- [Unit tool](tools/unit.md)
- [Cinematic tool](tools/cinematic.md)
- [The LODs window](tools/lods.md) (Unit and Tile tools)

Registered by `wce_app::tools::all_tools`, one Cargo feature of `wce_app` per tool, in the switcher's order: Weather, VFX, Prefab,
Tile, Terrain, UI, Audio, Unit, Cinematic (each in [tools/](tools/)). The default build has them all; the `release` feature (the CI
release, nightly and Flatpak builds) has Weather, Prefab, Tile, UI, Audio, Cinematic and Unit: `cargo build --release -p wce_app
--no-default-features --features release`, the build the README gives. `--no-default-features --features tile` builds one tool alone
(`prefab` turns on `tile`; add `unfinished` for a game it is unfinished for, see below); the scripts build with `--all-features`, which adds `placeholders` (the tabs of tools still to come; none at present).
**Ctrl+1..9** switch tools (Settings > Shortcuts).

**Per game**, `GameProfile::tools` (`wce_foundation::game`) lists the tools that work with it, each `Finished` or `Unfinished`; a tool not
listed is hidden for that game. The `unfinished` feature (in the default build, never in `release`) shows the unfinished ones too. A game
with no tool to show is not offered (toolbar, first-run dialog, Settings, `game` command), and a settings file that names one opens the
first game offered. So a tool ships for a game when it is `Finished` there and its feature is in `release`; the test
`a_release_shows_only_finished_editors` (`wce_app::tools`) has the exact list, to change with it, as the README's "Supported games".

To add a tool: list it in the profiles of the games it works with, implement `Tool` (an id and title, the file extensions it opens in `opens`, `open` returning a `Document`, panels in
`draw_panels`, menus in `draw_menus`, commands in `register_commands`), put it behind a feature of `wce_app` and push it in
`wce_app::tools::all_tools`.

## Cross-tool composition (Phase 7)

Every open file is a `Document` in the one `DocumentManager`, whichever tool opened it. **Each tool has one document** (a tool's
stand-in scene aside, the Weather tool's sample map): a tile and an `.environment` are open at once, each with its own history,
modified marker and layer, but opening another tile closes the open one, another weather file the open weather file, and so on. With
unsaved changes the replace prompt asks first: **Save and open**, **Discard changes and open**, **Cancel**; the old document goes only
once the new one is open (if the open fails it stays, with its changes when they were discarded). Scripts: `open <path> [disk]
[save|discard]` (it fails with unsaved changes and no answer, as `close` does; the tools' own open commands too: `close <doc>
save|discard` first), `open_prompt <path>` opens the prompt as the menus would, `answer` answers it (`Editor::clear_to_replace`,
`Editor::replace_document`). Opening a file of another tool switches to that tool (`open_path(..., switch_tool = false)` does not); a
file that is open already is shown in its tool, not opened again. **The active document is the active tool's** (else its stand-in): the
menus, History, `save`, `close` and the default Inspector target follow it, and switching tools switches document. Its title is at the
right of the menu bar, `[Tool] title *` (amber while it has unsaved changes), and in the window's title.

| What | How |
|---|---|
| A tile's weather | `Editor::set_weather_preview(path)` lights the scene of every tool but the weather tool with an `.environment` / `.lighting` file read through the mounted files (the project's saved copy in `loose/` wins over the packs'), so no tool needs the Weather tool for it. While a document of the same file is open (the Weather tool's), the scene is lit by that document instead (`Document::environment`), live while it is edited (`Editor::update_lighting`, after the tool's `update`); closing it goes back to the file as the mounted files have it (a save is read again at once, `Editor::loose_changed`). Without a preview the scene has the default light. The weather tool keeps lighting its own scene with its own weather file (`Tool::lights_scene`). The Tile tool owns the choice (`weather_panel.rs`): the chips over the viewport set the usual filters, and the cloud chip's popup lists the files the kit's environment_map.xml picks under the filters (map, climate, season, ...; a tile outside a kit, like an exported tile decompiled into the workspace, uses the packs' `warscape_asset_variation_db.bin`, the database the game itself reads), searchable by words; a click lights the tile, the context menu opens the file in its tool when one is built in. Each tile remembers its file and filters in `[tools.tile] weathers` (by the tile's folder); a new tile starts with the climate and season of its terrain look, and a tile without a weather file (new, or set back to the default light) is lit by the first dry one without snow the filters allow when it opens. Commands: `tile_weather [file\|none]`, `tile_weather_filter <category> [value]`, `tile_weather_search [words]`, `tile_weather_edit`. |
| Stand-in scene | The weather tool's sample map is `stand_in()`; a tile is `shows_scene()`. The document manager hides the stand-in when a tile opens and shows it again when it closes. The weather tool does not move the camera or make a sample map while a tile is open. |
| Save All | File > Save all (Ctrl+Shift+S; the count of unsaved documents is in the label), `save_all`: every modified document is saved in place by its own `save` (a file of the packs, like the weather file, as a loose file in the project's loose folder; the tile as `tile.wce` and its maps in the project), each only in the edited spans. A failing document is reported and the others are still saved. |
| Dirty markers | `*` after the title and the amber colour in the menu bar's document label, `*` in the window's title, the File menu's Save all count and the unsaved-changes prompt. |
| Close prompts | File > Close document (the active tool's) / Close all documents, File > Quit and the window's close button ask when something is unsaved: **Save** (and close), **Discard** (close without saving), **Cancel**. If a save fails nothing closes and the prompt says why. Scripts: `close [doc] save\|discard`, `close_all save\|discard` (they fail with unsaved changes and no answer), `close_prompt`, `quit_prompt` open the prompt like the menu and `answer save\|discard\|cancel` answers it; `quit` leaves at once, as scripts expect. |
| Visibility | The tools' business, no toggle: the stand-in rule above, the Prefab tool hiding the tile while its stage shows and the Tile tool hiding the stage. |
| Test commands | `expect_fail <command...>`, `documents` (the document lighting the scene says `<weather preview>`), `assert_preview`, `assert_prompt none\|close\|quit\|replace [N]`, `assert_layer_visible`, `assert_modified 0\|1 [doc]`, `assert_history size position [doc]`. |

Gate: `scripts/cross_tool_check.sh` (`cross_tool_check`): a copy of a vanilla kit tile (`dense_forest_rugged/1x1/aa`, in a scratch kit)
and `med_sp_land_day_dry.environment` open at once, the tile lit by the file of the packs, then by the open document (the capture
differs, follows an edit, equals the default light again with `tile_weather none`, and the saved file lights it after the document
closed), one edit in each, the prompts (close and quit, cancel, discard), Save All (into the project: `tile.wce`, the weather file in
`loose/`; the kit untouched), File > Export > For Assembly Kit into the scratch kit, Revert to game's version; then
`scripts/span_diff.py` shows that the saved `.environment` differs from the pack file in exactly the one value, the exported `tile.ted`
from the original in exactly one span inside one tag, every other file of the tile is untouched and the `.bak` is the original; two
runs write the same bytes and captures.

## Menus

Reviewed 2026-11-14 (UX pass). **File**: Open file..., then the tool's opens (`Tool::file_menu(FileMenu::Open)`: the Tile tool's New
tile..., Open tile..., Open exported tile...; the UI tool's New skin...; the Cinematic tool's New cinematic scene..., Open the sample
cinematic scene, Open cinematic scene); Save, Save as..., the tool's saves (`FileMenu::Save`: Save tile as...), Save all; **Revert** >
*To saved* (`Editor::revert_active`: the tool's `Tool::revert`, the Prefab tool reading its prefab again, else `Document::revert`: by
default the history back to its saved point, `History::saved_position`, so Redo brings the edits back; the weather file's text as
saved, not undoable; the UI layout's reset, undoable; a tile with changes outside its history, painted terrain layers or its conversion
on open, refuses), *To the game's version...*, and the tool's (`FileMenu::Revert`: the Tile tool's *To the Assembly Kit's version*,
formerly Import from Assembly Kit); **Reload** (`Editor::reload_active`, `reload [save|discard]`: the document closed and opened again
from where it was opened, asking Save / Discard / Cancel first when it has unsaved changes as an open over it does; by its tool's
`Tool::reload` when it has one: the Tile tool's by the tile's entry and variation, or its folder, the same copy, kit or project; the
Prefab tool's by the prefab's key, the libraries scanned again; the Terrain tool's by the map's name, read on a worker; the Cinematic
tool's by its project.json; else by the path `Editor::open_path` opened it from, its `Document::file_path` or its `source_key` in the
packs; disabled for a document opened from no file, as the Audio tool's edits); Export; the Tile tool's Share / Import shared project,
the Prefab tool's Share / Import shared prefab; Close document, Close all; Settings...; Quit. **Edit**: Undo, Redo, Select none, the
tool's (`Tool::edit_menu`: the Tile tool's selection menu, the UI tool's layout edits). **View**: the panels (Commands among them),
Focus selection (F; `Tool::focus` where the tool has its own, the Unit tool's), Grid, Compass, Coordinates, Fog, Gizmo size, the tool's
(`Tool::view_menu`: the Weather tool's Weather database and Weather definitions), Save layout, Reset layout. **Tile** (the Tile tool's
only): Tile database..., Resize tile..., Import height map... (a picture's brightness as the heights, its top edge the tile's north as
Gaea and World Machine draw theirs; *Gaea / World Machine height map (top = north)*, on by default; off for a tile's own map, whose
rows run from the south edge; `import_heights <picture> <black>
<white> [add] [stored]`), Variations (Combine..., Separate, Tidy, Show), Launch in game (a combined project's: which variation),
Screenshot, Generate Siege AI, then its display toggles. **Cinematic** (the Cinematic tool's only): Launch in game. **Help**: the
version, Update Manager, Changelog (`changelog.rs`: the repository's `CHANGELOG.md` built in, its versions' sections drawn as headings
and lists, also from the Update Manager's Changelog button; a start with a version newer than `[updates] changelog_seen` opens it once
on the sections in between, a first run only records the version). The toolbar's **game list** holds the games, then Mod packs...,
Remount packs and the game's fixes (each opens its window; ticked when installed). Gone: the Prefab menu (File's Save, Revert and Close
document do it), the Weather tool's Settings (Settings > Game, *Graphics*), Selection (View) and Weather menus (the Weather scene
panel's *Weather effects* section), the UI menu (Edit, File), File > Open from the game packs (View > Assets), View > Frame rate cap
(Settings > General), Tile > Tile browser and Tile > Migrate old extracted projects (the `migrate_extracted` command), the Weather
tool's Properties panel (its Inspector edits everything). The UI tool's toolbar has the same *Revert to saved*.

**Prefabs panel** (the Prefab tool's library, `prefab_tool.rs`): by folder as the Create panel lists it, a search, and as the Create
panel a **list or a grid of pictures** (`TileSettings::prefab_grid`, `prefab_tool_grid on|off`): each prefab's thumbnail (the Create
panel's, one cache: `prefab|<key>`, `TileTool::prefab_thumbnail`) over its name, green for the projects', lit while on the stage; a
double click opens it, a right click has Open, Duplicate..., Rename..., Delete.... One toolbar row above it: **New prefab...** and
**Port Assembly Kit prefabs...** (icons; each asks in a modal dialog, as Duplicate, Rename and Delete do), the list / grid switch and
the search; the stage's prefab is saved (Ctrl+S), reverted, saved as a new one (File > Save prefab as...) and exported (File > Export >
For Assembly Kit) from the File menu, and with no prefab on the stage the viewport says so. Missing thumbnails are made while a prefab
is on the stage (drawing one needs a tile document); the ones made before show either way. **Port Assembly Kit prefabs...**
(`prefab_port_kits [--dry-run]`, `PrefabLibrary::port_kits`) moves the kits' prefabs to the editor's system so they can be shared with
the art resources: each kit prefab the projects have no `.wce` of gets one in the projects' `art/prefabs` (the art resources' working
tree), at its kit folder, as the first save of an edit makes it; the groups in it that are exact copies of another prefab (TEd saves
them as plain groups) become references to it, as opening a tile from the kit does; each one is scanned again and must give the same
items as the kit's file (else its `.wce` is removed and the failure listed); the kit's files are not touched, a prefab the projects
have is left as it is, a key in two kits is the first one's. Attila's kit (2026-11-16): 331 prefabs, 8 of them with references, 12 MB;
a second run ports nothing.

**The window** (2026-11-14, UX pass): the menu bar; the **toolbar**, only the tools' tabs and, at its right, the game list (the game,
Mod packs..., Remount packs, the fixes); the dockspace; the **status bar** at the bottom (`Editor::draw_status_bar`, a window of its
own along the viewport's edge, `gui::begin_bottom_bar`, so no docked panel covers it): the last message (red for an error; a click
opens the Log), the active document (amber with unsaved changes) and the frame rate at the right. What the left mouse does in the
viewport is its **mode strip** (`chips::draw_mode_strip`, a vertical pill on the image's left edge, not in the game view): Select,
Move, Rotate, Scale (1 to 4), Global / Local (L), then the tool's modes (`Tool::viewport_modes`; a gizmo button calls
`Tool::leave_mode`): the Tile and Prefab tools' Sculpt and Paint. A tool whose things aren't moved has neither the strip nor the
snapping chip (`Tool::uses_gizmo`: the Unit tool).

## Saving and exporting

The user's work has one home, the game's **projects folder** (`Settings::projects_dir`; [plans/save_system.md](plans/save_system.md)).
**Save** always writes into it: tiles, maps and prefabs into `assembly_kit/` (the kit's layout), files opened from the game's packs (a
weather file, the weather database, a UI layout) into `loose/<their path in the packs>`. `loose/` is mounted before every pack, so a
save is what every tool reads from then on, the weather preview and Launch in game included: after each save the mounted files index
the path again (`Vfs::refresh_loose`, `Editor::loose_changed`, from `DocumentManager::take_saved`), no remount needed. **File > Revert
to game's version...** (`revert_to_game [doc]`) asks, deletes the project's copy (and the folders it leaves empty) and opens the packs'
file in its place. A file opened from disk saves in place. Each tool has its folder in the project (`Tool::project_folder`: the Tile
tool `assembly_kit/raw_data/terrain/tiles/battle`, the Prefab tool `.../art/prefabs`, the Terrain tool `.../terrain/battles`, the
Weather tool `loose/weather`, the UI tool `loose/ui`, the Unit tool `loose/variantmeshes/variantmeshdefinitions`), made with `loose/`
whenever the game's files are mounted (`Editor::make_project_folders`); File > Open file starts in the active tool's, Save as in the
document's own file's folder, a file of the packs' place in `loose/`, else its tool's folder (`Editor::save_as_start`). Save as is off
for a tile and a prefab stage (`Document::save_as_blocked`: a tile is its folder and its tile database entry, a copy elsewhere opens
without its height range, size and colour; File > Save tile as... and File > Export instead). A save marks a document saved only when
it wrote the document's own file: a game file's copy outside its place in `loose/`, or a map's outside its projects folder, leaves it
unsaved, as its own file lacks the edits.

Everything written for the game or for TEd is under **File > Export**, from the active tool (`Tool::export_menu`); each entry asks for
its destination and remembers the last one per game (`Editor::export_dir`, `pick_export_folder`, `pick_export_file`; `[games.<id>]
export_dirs`), and its script command takes the destination as an argument:

| Tool | Export entries |
|---|---|
| Tile | For Assembly Kit (`save_for_kit [raw_data]`, the kit prompt when several fit), As exported tile... (`save_exported [folder]`), To mod pack... (a dialog, `pack_export.rs`, `save_to_pack_dialog`; `save_to_pack <pack> [--map <key> [--type land\|siege\|naval] [--name <name>]] [--async]`): the pack, kept per tile (`[games.<id>.tools.tile] pack_exports`), and for a tile in no tile map of the mounted packs (`tile_maps.rs`, scanned on a thread when the dialog opens, kept for the mount; `tile_in_tile_maps`; a tile is in one when any of its variations is placed; custom battle maps do not count) a custom battle map of it, ticked by default, its key, name and type: the pack then gets the tile's entry as XML in `terrain/tiles/battle/_ak_bf_tile_database/tiles/`, no `tile_database.bin` (unless other tiles of the pack have entries in it), and per exported variation `terrain/battles/<key>/` (`map_info.xml` and `wce_terrain_io::attila::custom_map`'s built map: the tile at the centre, the other cells empty, its sea at 0 m when it has one, Has sea), the folder replaced whole, the first trial's battles rows taken out ([formats/tile_workflow.md](formats/tile_workflow.md), [re/custom_battle_maps.md](re/custom_battle_maps.md)); a tile in a tile map gets the tile and the `tile_database.bin` as before. The export runs on a thread behind a progress window (the step, what the compile is doing; `--async` runs so); a combined project's variations ticked in the menu, or `--variations a,b` |
| Prefab | For Assembly Kit (`prefab_save_kit`) |
| Terrain | Built files... (`terrain_export [folder] [--wait]`; also the Export section's button) |
| UI | Layout into a mod pack..., XML... (`ui_export <pack>`: every file of the loose folder, unchecked) |
| Unit | To mod pack... (`unit_export <pack>`): the project's definitions and the tool's DB files, with what they use of the project |
| every tool | Project to mod pack... (`project_pack`): [importing.md](importing.md), "The project as a mod pack" |

**Sharing projects** (File menu, after Export, from the active tool: `Tool::share_menu`; the Tile tool's in `share_prompt.rs`, the
format in `wce_tile::share`). *Share project...* (`share_project <zip>`) writes the open tile's project into one zip: every variation
of its location folder (no `.bak` or dot files), its database entry, and the projects' prefabs its references use, followed into those
they use, with the road pieces (`roads_proc/<type>`) of its roads' types; the tile has to be saved. Prefabs of the Assembly Kit are not
copied: the manifest (`wce_share.txt`) names them, and those found nowhere. *Import shared project...* (`import_shared <zip>
[overwrite]`) puts it into `<projects>/assembly_kit/raw_data` and opens its tile: new files are written, identical ones skipped; when a
file differs, or the tile's folder holds files the zip lacks, a prompt lists them and Overwrite moves each aside to `.bak` first
(Cancel writes nothing). Another game's zip, and paths that would land outside the projects folder, are refused; the tile open in the
editor is not replaced under it. Before writing anything the import checks what the shared scenes (its tiles and the prefabs in the
zip) use against this setup: the kit prefabs the prefab library does not find, and the game assets the mounted files lack
(`share::lacking_assets`, found as the editor draws them: a `BUILDING_INSTANCE`'s models in `rigidmodels/buildings/<key>/`, a
`SIMPLE_MESH_INSTANCE`'s or a `ProjectedDecalInstance`'s model path, a `VEGETATION_INSTANCE`'s tree in
`battleterrain/vegetation/shrubs|trees`, a `VFXInstance`'s `vfx/<effect>.xml`); when something is lacking the prompt lists it by kind,
with Import anyway / Cancel (a script imports and names them in its message and the log; without mounted packs the assets are not
checked, and the prompt says so). Of a Three Kingdoms tile it is the tile's own folder that is shared and replaced, without other tiles
in it (`GameFeatures::tile_variations`).

The Prefab tool's *Share prefab...* (`prefab_tool_share <zip>`) writes the prefab on the stage (saved: its file, with its ground) and
the projects' prefabs and road pieces it uses, followed as a tile's are; an Assembly Kit's prefab is not shared (a save makes the
projects' copy). Its manifest says `kind prefab` and `prefab <key>`, as format 2 (a tile's is still written as format 1, which older
editors read). *Import shared prefab...* (`prefab_tool_import_shared <zip> [overwrite]`) puts it into the projects' `art/prefabs` with
the same prompt, and opens it on the stage; it refuses to replace the stage's prefab while that has unsaved changes. Each tool's import
refuses the other kind's zip.

Throw-away build files (the launch staging folders, dry runs, the export a terrain launch makes, a combined project's variations
written for its exports and the loaders in `build/variations`) go to `<projects>/build` (`Editor::build_dir`), which nothing reads back
between runs. Combine and Separate keep what they replace in `<projects>/backup/combine/` and `backup/separate/`, by date and time.

Imported assets ([importing.md](importing.md)) are kept as their sources and settings in `<projects>/assembly_kit` and as game files in
`<projects>/loose`; the commands are `import`, `reimport`, `delete_import` and `imports`.

### Autosave

[plans/autosave.md](plans/autosave.md). Every few minutes (Settings > General: **Autosave**, on by default, every 5 minutes, 3 copies
kept per document; `[autosave] enabled, interval_minutes, keep`) an interactive session copies each document with unsaved changes into
`<projects>/autosave/`, never over its files (`wce_editor/src/autosave.rs`; the folder's layout, the rotation and the session lock in
`wce_editor_core::autosave`). A copy is made only when the document changed since its last one (`Document::autosave_stamp`), and never
while a gesture, a mouse button, a prompt or a write is under way. What a copy holds is the document's (`Document::autosave_meta`,
`Document::autosave`), written by the same code as its Save:

| Document | Copy | Taken back (`Tool::restore`) |
|---|---|---|
| Weather file | the file as Save writes it | the file opened again, the copy's text over it as one undoable edit (`XmlDoc::parse_over`) |
| UI layout | the layout as Save writes it | the layout opened again, the copy over it as one undoable edit |
| Tile | its folder in the kit's layout (`raw_data/terrain/tiles/...`) with its entry and `_settings.xml`, as a Save into another folder writes it | opened from the copy; its first Save writes every file into the tile's own folder (or the project a kit tile's first save makes), so a file that did not change gets a `.bak` too |
| Battle map | the files its edits made again, and `refs.txt` naming the others (a map's LF is large, most files are not edited) | the copy made whole (`MapDocument::complete_autosave`) and read on a worker as the map; its first Save writes every file into the map's projects folder |
| Weather database | `warscape_asset_variation_db.xml` (`Tool::autosave_work`: not a document) | the Weather database window's working copy, edited |

A prefab stage is not autosaved. A document saved, or closed with Discard, loses its copies at once; a clean quit deletes the session's
folder (`Editor::finish_autosave`, from the app's main loop: a lost graphics device keeps them). Each editor process has its own
session folder, held by a lock on `session.lock` while it runs: a session whose lock can be taken ended without cleaning up. The next
interactive start (and the first frame after a game switch) looks for such sessions and opens **Recover autosaved work**: per document,
its copies (the newest by default), a warning when its file was written after the copy, **Restore** (opened modified, Save writes it
into the project; Undo goes back to the file for a weather file or a layout; File > Revert is refused for a restored tile or map: close
it without saving; the copy is kept as its own copies are) and **Discard**; **Later** keeps them for **File >
Recover autosaves...**. Commands: `autosave_now`, `autosave_status`, `autosave_found`, `autosave_restore <n> [copy]`,
`autosave_discard <n>`, and for tests `autosave_abandon` (leave the copies as a crash would).

## File dialogs

Open, save and folder dialogs are the platform's own, through SDL (`wce_editor::file_dialogs`, `SDL_ShowFileDialogWithProperties`):
the Common Item Dialog on Windows, the XDG Desktop Portal on Linux (zenity when there is no portal), the native panel on macOS. They
are asynchronous: `Editor::file_dialog`, `pick_folder`, `pick_export_file` and `pick_export_folder` return at once, and the callback
they take runs with the chosen path at the start of a later frame (`poll_file_dialog`); nothing runs on cancel, and an SDL error goes
to the log and the status bar. A widget drawn without the `Editor` (the settings' folder fields) uses `file_dialogs::ask_file` /
`ask_folder` with a key and takes the path with `answer(key)`. One dialog is open at a time. While it is, the editor keeps drawing
but takes no input (`wce_app` drops presses, motion, wheel and typing; releases pass so nothing stays held), and a card over the
window, on the foreground draw list so it does not close a popup the dialog was asked from, says what it waits for. Filters are
written as `*.png *.dds` or whole names (`tile.wce`); SDL takes extensions only, so each becomes its extension (`png;dds`, `wce`), and
`*.*` any file. Script commands take paths and never open a dialog.

## Layouts

ImGui runs with docking and no ini file. Each tool has its own layout file `<config folder>/layouts/<tool id>.ini` (see the folders
below). Switching tools saves the leaving tool's layout and loads the entering one's; without a file the tool's `default_layout`
(DockBuilder calls; `wce_editor::tool::default_layout` builds the standard one: inspector right, assets/log/history below, viewport in
the centre) is built. `layout save`, `layout reset`, View > Save layout / Reset layout and saving on exit (not in batch runs) manage
the files. A layout that was never loaded (a switch before the first frame) is not saved over the tool's file.

When what the Inspector shows changes to something (the selection, or the active tool's part of it: `Tool::inspector_subject`, the Tile
tool's mode, brush settings, flip panel, what it places; the Weather tool's environment file) and the Inspector is a tab behind another
in its dock, its tab is selected (`Editor::raise_inspector`, `gui::select_dock_tab`), without taking the keyboard's focus. Not while
the focus is in another tab of that same dock (`gui::shares_dock_with_focus`): a click in a Structure or Scene panel docked with the
Inspector leaves that panel in front. Only on a change: a tab picked over it stays in front while nothing it shows changes; a tool
switch only takes the new tool's as the start.

A plain interactive start opens the tool the last interactive session was in (`last_tool` in the settings, kept on every switch,
`Editor::restore_last_tool`). `--tool <id>` starts in that tool instead and leaves `last_tool` alone, and so does any scripted run
(`--script`, `--cmd`, `--open`, `--tile`, `--shot`, `--capture`), so that scripts start where they expect.

## Settings and first run

`wce_foundation::settings`. The editor keeps its files in the system's folders for an app called `wce`:

| | Linux | Windows | macOS |
|---|---|---|---|
| config (`settings.toml`, `layouts/`) | `~/.config/wce` | `%LOCALAPPDATA%\wce\config` | `~/Library/Application Support/wce` |
| data, the user's files (`projects/<game>/`) | `~/.local/share/wce` | `%LOCALAPPDATA%\wce\data` | `~/Library/Application Support/wce` |
| cache (`map_context/`, `tile_index/`) | `~/.cache/wce` | `%LOCALAPPDATA%\wce\cache` | `~/Library/Caches/wce` |
| log (`last_run.log`) | `~/.local/state/wce` | `%LOCALAPPDATA%\wce\data` | `~/Library/Application Support/wce` |

`$WCE_SETTINGS_DIR` puts everything in one folder instead (settings, data and log in it, caches in its `cache` folder): the scripts run
with a throw-away copy that way. `$WCE_CACHE_DIR` moves the caches alone. The Flatpak keeps them in its own folder,
`~/.var/app/io.github.mrjox.WarscapeCommunityEditor` (`config/wce`, `data/wce`, `cache/wce`, `.local/state/wce`): a source build's
settings are not shared with it.

`settings.toml` is typed (`Settings`, every field has a default, so a missing key is never an error). Top level: `frame_cap`, `game`
(the game being edited), `[appearance]` and `[autosave]` ([Autosave](#autosave)); `[games.<id>]` holds a game's `dir`, `assembly_kits`
(the folders with `raw_data`, the first one winning; none: the kit found in the game folder), `projects` (none:
`<data>/projects/<game>`: `assembly_kit/` holds the editor's tiles in the kit's layout, `loose/` the loose files read before every
pack, the UI tool's skins, layouts and pictures), `mod_packs`, `overlay_folders` and `export_dirs` (each File > Export entry's last
destination); `[tools.<id>]` is a tool's own table, which the tool reads and writes with its own serde type (`Editor::tool_settings`,
`Editor::update_tool_settings`), so the shell knows nothing of it. The fields a tool declares as about the game's files
(`Tool::game_settings_fields`: the Tile tool's recent and favourite tiles, weathers, Create lists, sea state and packs written; the UI
tool's packs) live in `[games.<id>.tools.<id>]` instead, one set per game (a field written before they were per game is kept by each
game once). A game folder that isn't that game's (no `Attila.exe`, `Rome2.exe`, ...: the data folders look alike) is not mounted
(`GameProfile::folder_problem`); the first-run dialog then offers the folder found in the Steam libraries. Saves write a temporary file
and rename it over the old one. A file that does not read is kept as `settings.toml.bad` and the defaults are used. An environment
variable wins over the file and is never written back:

| Setting | Environment |
|---|---|
| the game folder | `WCE_GAME` |
| mod packs | `WCE_MOD_PACKS` (`;` separated) |
| loose folders | `WCE_OVERLAY` (`;` separated) |
| frame cap | `WCE_FRAME_CAP` |
| the Assembly Kits | `WCE_ASSEMBLY_KIT` (`;` separated) |
| the projects folder | `WCE_PROJECTS` |
| the audio language (Three Kingdoms: `english`, `chinese`; not set: the game's) | `WCE_AUDIO_LANGUAGE` |
| Tile: the kits the Tiles panel lists (tests) | `WCE_TILE_KITS` (`;` separated) |
| Tile: the projects in the kit's layout (tests) | `WCE_TILE_WORKSPACE` |

**File > Settings...** (command `settings open [page] | close | apply`, `settings_window.rs`) edits every setting on pages (General,
Game, Appearance, Shortcuts, one per tool with settings, Integrations, Folders) on a copy of the settings: OK and Apply put it in
place, write the file and pass on what changed (the frame cap at once; other mod packs or loose folders remount the packs; a new game folder is used
from the next start; another game switches to it, below); Cancel drops it. A field an environment variable overrides says so. A tool
adds its page with `Tool::has_settings` / `draw_settings` (on the copy, its own table) and hears of applied settings in
`settings_applied`.

**Integrations** has the other programs the editor works with: Blender with its add-on (below) and FFmpeg (found, downloaded or picked;
the same as in the Cinematic tool's video export). A tool adds its own with `Tool::draw_integrations`. These act at once.

### The Blender add-on

The Total War add-on for Blender ([blender-cs2-toolkit](https://github.com/MrJox/blender-cs2-toolkit): models, skeletons and clips
exported as CS2) can be installed from the editor (`blender_addon.rs`; the work in `wce_updater::blender`). **Settings >
Integrations**, *Blender*, has a row per Blender found with its add-on's version, and *Install add-on...* or *Update...*; *Pick...* adds one that was
not found (`[blender] program`). These act at once, not with the window's OK. A dialog asks first, then shows the outcome. An
interactive start with a Blender 4.2 or newer and no add-on in any shows a **notice** in the window's corner, once
(`[blender] notice_seen`; not on the first run). Command: `blender_addon status | notice | ask | install`.

- **Finding Blender** starts none where it can: the usual install folders, Steam's libraries and the `PATH` (on Linux the host's, with
  Flathub's). The version comes from the folder of Blender's scripts (`5.2/scripts`), else from `blender --version`; the add-on from
  the profile's `extensions/*/total_war_cs2_addon` or `scripts/addons`. The Microsoft Store's Blender may keep its profile elsewhere:
  its add-on is then not seen.
- **Installing** is done by Blender in the background (`--background --online-mode`, a script given on the command line): it adds the
  add-on's extension repository, installs from it, switches the add-on on and saves its preferences. Blender's own *Allow Online
  Access* is left as it is; with it on, Blender looks for the add-on's updates itself.
- **Another copy** (from the zip, or in `scripts/addons`) is switched off, not deleted: two at once register the same classes.
- **An open Blender** stops the install: on closing it could write its old preferences back.
- Blender's operators say *finished* after a failed download too, so its `FATAL_ERROR` lines are read.

`BLENDER_USER_RESOURCES` (Blender's own variable) and `WCE_BLENDER_REPOSITORY` point a test at a throwaway profile and a local
repository: `scripts/blender_addon_check.sh <the add-on's zip>` does, by hand, not in `gates.sh`.

### Games

The supported games are `wce_foundation::game::GameProfile`s (`ATTILA`, `ROME_2`, `THRONES_OF_BRITANNIA`, `THREE_KINGDOMS`,
`WARHAMMER_3`; docs/plans/rome2.md, docs/plans/three_kingdoms.md, docs/plans/warhammer_3.md, docs/re/thrones_renderer.md): what the
editor needs to know of each (Steam folder, preferences file, rpfm schema, campaign battle map, default environment, where its packs come
from, whether its kit has the tiles). `game` in the settings names the current one
(`Editor::game`). The toolbar's game list (at its right) and the Settings window's Game page switch it live (`Editor::switch_game`;
command `game [key]`): the documents close (the unsaved-changes prompt asks first), each tool drops what was the old game's
(`Tool::game_changed`), and the game's packs and the renderer are made again; a game not set up yet opens the first-run dialog, which
has the same choice of game and **Back to <the game before>** (mounted again as it was) to back out. Each game keeps its own
`[games.<id>]` table and projects folder. The db tables (the buildings' data, the weather's climate phases, the procedural walls' rows)
are read with rpfm's schema of the game (`wce_foundation::settings::rpfm_schema_path`): `$WCE_RPFM_SCHEMA`, else the game's file
(`GameProfile::rpfm_schema`) in the **DB schemas** folder (Settings > General, `db_schemas`, `$WCE_DB_SCHEMAS`; every game's), else in
rpfm's own schemas folder. **Graphics** (Settings > Game, per game; docs/re/graphics_options.md): the game's own options (its
`preferences.script.txt`, the default), or the editor's copy (`[games.<id>.graphics]`: `use_game = false`, `options`), never written to
the game's file; the game's options as its options screen has them (`GameProfile::graphics`), its presets (the values its engine sets,
the texture quality by the card's video memory), each option marked when the renderer does not apply it yet. Editor only: the render
scale (50 .. 100 %, `render_scale`, `sharpness`): the scene drawn smaller and enlarged with NVIDIA Image Scaling.

### Appearance

`theme.rs`: the UI font is Inter with Lucide's icons merged in (`icons.rs` names them; the private use area is taken out of Inter,
which has glyphs of its own there), and Dear ImGui's vector font is the monospace one (the log). Themes: `dark` (the default: neutral
greys, one blue accent, soft corners), `light`, and `imgui` (Dear ImGui's own dark style); `[appearance] theme` and `font_size` pick
them. The style is built again between frames when the appearance changes, so the Settings window shows a change at once. Panels take
the colours with a meaning (error, warning, modified, success, highlight, the dim text) from `theme` instead of fixed values, so that
every theme keeps them readable; what is drawn over the 3D view keeps its own colours. Appearance > "Dear ImGui's style editor" edits
the live style, to work on a theme.

### Shortcuts

`shortcuts.rs`: every key the editor and its tools react to is an action (id, scope, group, label, up to two default keys): the
editor's (`shortcuts::EDITOR`: save, undo / redo, the tools 1..9, the gizmo, focus, global / local, the camera's held keys) and each
tool's (`Tool::shortcuts`: the Tile tool's grab, box select, delete, duplicate, turn, group, copy / paste, quick add, rename, placing
and grabbing keys; the UI tool's delete, duplicate and nudges). Code reads `shortcuts::pressed(id)` / `down(id)` and menus show
`shortcuts::label(id)`. A chord matches when its key is pressed and Ctrl, Shift and Alt are exactly its own; a held action ignores
Shift unless its chord has it, and a modifier key bound alone (the camera's *faster*, Left / Right Shift) matches whatever else is
held. A key may be a mouse button too, the middle, Back or Forward one (`MouseMiddle`, `MouseX1`, `MouseX2`; not the left and right
buttons, which pick and turn the camera): Back and Forward count when they go down, the middle one when clicked, released within 4
pixels of where it went down (a middle drag still pans), and a viewport's action reads it over the viewport only
(`shortcuts::pressed_here`). Variants are actions of their own (*Turn back*, *Paste in place*). Dialog keys (Esc cancels, Enter
confirms) and text editing are not actions. **Settings > Shortcuts** lists them by group with a filter: a click on a key reads the next
key pressed with its modifiers (no action fires meanwhile; a click again stops), the cross clears it, the arrow puts the defaults back,
*Reset all*. Two actions whose keys are read at the same time (the same scope; the editor's with any; the viewport's with a tool's) may
not share a key: such keys are red, the tooltip names the other action, and OK / Apply wait until it is changed. `[shortcuts]` in
settings.toml keeps only the changed actions (`undo = ["Ctrl+K", ""]`). Commands `shortcut <id> [key 1 | -] [key 2 | -]`, test
`assert_shortcut_clashes <n>`.

When the game folder is not set or does not exist the editor starts without the game and shows the first-run dialog: it picks the game,
fills in the Steam library's folder of it (registry `SteamPath` + `libraryfolders.vdf`), lets you browse, and **Save and continue**
(command `setup`) writes the settings, mounts and starts the active tool; **Quit** leaves the editor. Its mod pack list (also the
toolbar's game list > Mod packs... and the Settings window's Game page) has a search field and drops the chosen packs that are no
longer found (named above the list; saving the settings removes them). It lists the packs of the data folder and the Steam Workshop's
([vfs.md](vfs.md), "Where the mods are"; a Workshop pack with its item's number), the chosen ones first in their order: the first wins
where two have the same file. Packs ticked later come after them, or, while the choice is in name order, at their name's place. A
movie-type pack in the data folder says that the game loads it, ticked or not; the editor reads it only when ticked. **Use the
launcher's list** ticks the mods enabled in the game's launcher (`used_mods.txt`), in its order, and no others.

**Enable non-vanilla features** (Settings > Game, under the mod packs; `non_vanilla_features` of the game's table, off by default)
turns on, for that game, the features the game does not support by itself and the selected mod packs must bring (twdll's hooks).
Today: a building's own scale (docs/plans/building_scale.md), drawn, edited (Inspector, Scale gizmo), generated (biome rocks' sizes)
and exported only with it. Off, the editor shows and exports what the vanilla game does; the values stay in the files, unused, and
come back when it is on.

`frame_cap` (Settings > General, *Performance*, command `frame_cap`, environment `WCE_FRAME_CAP`; default 60, 0 = none) holds an
interactive session to that many frames per second: rendering the scene as fast as a fast laptop display refreshes kept the GPU at 100
% until it throttled itself (to 180 MHz of 3090 on the RTX 5070 Ti laptop, 10x slower frames). Shots, captures and frames while a
script runs are not capped (perf measurements stay the real cost of a frame).

## Command line

```
wce [--tool <id>] [--open <path> | --open-disk <file> | --tile <target>] [--cam yaw pitch dist [target_y]] [--cmd "<command>"]...
    [--script <file>] [--frames N] [--shot <file.png>] [--capture WxH <file.png>] [--fixed-step <seconds>] [--live] [--window <WxH>] [--background | --foreground]
```

`--shot`, `--capture` and `--script` runs are unattended: their window is created non-activating, kept out of the taskbar and Alt-Tab
and put behind the other windows, so a test run never takes the focus from a game or an editor in use. `--foreground` (or
`WCE_FOREGROUND=1`) brings back the normal window, `--background` (`WCE_FOREGROUND=0`) makes an interactive run quiet too.

Everything becomes a script: `--tool` and `--open` first, then `--cmd` / `--script` in order, then `frames N` + `shot` (the whole
window after N rendered frames) or `capture` (the scene offscreen, no window involved), then `quit`. Shots, captures and scripts run on
the fixed-step clock (1/60 s per rendered frame), so the same script gives the same pixels. Exit code 1 when a script line fails.

Script format: one command per line, `#` comments, double quotes group, a leading `-` lets a line fail, `frames N` waits N rendered
frames. `help` in the Log's command line (or as a command) lists them all; any other `--name args` on the command line runs the command
`name args`. Test commands (`assert_*`) fail the script when they do not hold; `key Ctrl+2`, `click_item 13`, `move 3 5 0 2` drive the
same code paths as the keyboard, mouse and gizmo.

## Gizmo and ImGuizmo

ImGuizmo wants row-vector matrices (v * M, row-major); the engine's are column-vector (M * v), so the viewport passes transposes
(`to_gizmo` / `from_gizmo` in `wce_editor::viewport`). The gizmo moves the first selected item's pivot (`Document::item_transform`);
the change since the last frame, `new * inverse(old)`, goes to `Document::transform_items` for every selected item with a gesture id,
so a whole drag is one undo entry. Scale is accepted by the gizmo but a document may ignore it (the sample map does).

## Selection outline

The selection is drawn as an outline around its silhouette (`Renderer::pass_outline`, an editor pass like picking, not a game
shader): the selected meshes and terrain (through the draw sets, as the id pass draws them) and the selected overlays go into a mask at
the viewport's size, once whole and once against the scene's depth; a full-screen pass colours the pixels within `selection_outline_px`
of the mask, solid next to the visible parts and faint (35 %) next to the hidden ones. Colour and width come from the editor
(`Editor::selection_outline_style`: the theme's highlight, 2 px times the display's scale; 2 px in scripted runs). An item without a
mesh of its own is outlined from an overlay that is drawn only into the mask (`Overlay::selection_mask`): the Tile document puts the
selected markers' shapes there (`set_highlight`), and keeps only a selected polygon's point handles in its visible highlight. A
selected light keeps its reach box. With 672 wall pieces of the Ravenna tile selected a frame takes about 0.3 ms more (it took 7.6 ms
more when the selection's entities were looked up item by item).

What belongs with the selection is outlined the same way in a colour of its own, under the selection's (`Document::linked_items`): the Tile
document's capture locations with their buildings (`capture_links.rs`). Selecting a capture location, its boundary or one of its buildings
outlines the others in light blue, with a line along the ground from the location to each building. Hidden ones are left out: a hidden
location's buildings still show each other, without its boundary and lines.

## Gates

`scripts/gates.sh` runs them all (its `--render` and `--corpus` groups included; [baseline.md](baseline.md)). The editor's:

- `editor_check` (a test of `wce_editor_core`, `tests/editor_check.rs`, run by the `tests` gate): command stack, documents and layers,
  selection, registry and script runner, cameras, inspector gestures, property paths. No GPU.
- `scripts/app_check.sh` (render, `app_check`): `wce` runs `scripts/app_smoke.txt` twice in throw-away settings folders (tools,
  documents, selection by click, gizmo edit and undo, shortcuts, layouts, two documents, the asset browser, a whole-window shot and an
  offscreen capture; the shot and the capture must be identical between the runs) and `scripts/app_firstrun.txt` once without any
  settings.
- `scripts/weather_check.sh` (render, `weather_tool_check` in `gates.sh`): `scripts/weather_smoke.txt` twice in throw-away folders:
  open, attribute edit with undo and redo, structural edits, save (exactly one line differs from the pack file, both runs save the same
  bytes), another environment in the open one's place (the replace prompt: cancel, discard), view modes, the battle conditions, a database
  edit saved as XML and FASTBIN (they convert into each other byte for byte), an offscreen capture.
- `scripts/tile_check.sh` (render, `tile_tool_check` in `gates.sh`): `scripts/tile_smoke.txt` twice (select / move / rotate / duplicate
  / delete / polygons / layers / brush, each with undo and redo, then a save; the saved files and the capture must be identical between
  the runs), `tile_mouse.txt` (click select, G grab, brush drag, polygon drawing with Enter, point handle drag, through the scripted
  mouse), `tile_roundtrip.txt` (every kind of edit, undo all, save: the files equal the originals byte for byte) and `tile_save.txt`
  (save in place keeps a `.bak`; undo and save again restores the bytes); and the saved tile.ted differs from the original in exactly
  the edited line, the saved height map only inside the brush. Also `tile_tech.txt` and `tile_walls.txt` (procedural walls drawn,
  attached to a fort building's ends, undone, saved). A part whose tile is missing (`WCE_TILE_*`) is skipped and counted, not failed.
- `tile_entry_check` (fast; `--all` in the corpus run, `scripts/gates.sh --corpus`): every `TILES/*.xml` of both kits round-trips
  through `TileEntry` byte for byte with no unknown name, the `TileIndex` (plain, cold cache, warm cache) agrees with itself and
  resolves every variation folder, a few kit tiles (all of them with `--all`) open identically by folder, by `tile.ted` and by entry, a
  `tile.ted` outside a kit opens with a warning and no entry. `scripts/tile_entry_run.sh` (render, `tile_entry_script`):
  `scripts/tile_entry.txt` opens tiles by name, entry file, folder and `tile.ted` and asserts the entry's fields. `placement_check`
  (`--corpus`): the tool's building positions and rotations against TEd's `building_list.xml` over the kit (Phase 0 of
  `docs/plans/tile_ted_parity.md`); `scripts/tile_repro.sh` runs the Phase 0 repro scripts.
- `tile_check.sh` also runs `scripts/tile_water.txt` (the ford's river, off / on, a stroke, a lake plane) and `scripts/tile_links.txt`
  (osgiliath minor: 2 targets, 2 rules, the cell rows measured above, links off / on / off), each twice with identical captures, the on
  capture differing from the off one.
- `tile_check.sh` also runs `scripts/tile_terrain.txt` twice on `tdd_custom_lothlorien/1x1/aa` (blended ground with 12 layers, another
  climate and season, flat, back to blended, a height stroke that leaves the ground alone, the three debug views): every capture is
  identical between the two runs, blended again equals the first capture, the other looks differ from it. `terrain_check` (a fast gate
  of `gates.sh`) tests the DXT decoder on hand-made blocks, the kit's climates and the texture path fallbacks, and bakes the tile
  against the real packs (all layers found, 4 texels per metre, not flat, two bakes byte-identical, another climate gives another
  image, an unknown climate falls back to `default`).
- `tile_check.sh` also runs `scripts/tile_placement.txt` on the CA tile `terrain_rugged_hills_desert/1x1/aa` (5 landscape and 2
  freeform instances: typed x / z and y, mode switches, batch and snap-all, a stroke that carries the landscape instances, a duplicate;
  all undone and saved equals the original `tile.ted` and height map byte for byte). `placement_check` (the oracle: our world matrix
  against TEd's `building_list.xml`, 73 tiles) is a `--corpus` gate of `gates.sh`.
- `tile_check.sh` also runs `scripts/tile_gizmo.txt` (a drag on each axis moves the building, one undo entry per drag, the camera does
  not move; a drag that misses does not orbit while a gizmo is shown), `scripts/tile_layers.txt` (flags, hide and lock against picking
  with the mouse, every structure command with undo and redo, moving keeps world positions, undo all and save equals the original
  `tile.ted` on the 55 MB osgiliath_test) and `scripts/tile_scene_ui.txt` (the Scene panel with the scripted mouse: eye, cursor arrow,
  drag and drop, F2, Del).
- `scripts/cross_tool_check.sh` (render, `cross_tool_check` in `gates.sh`): see Cross-tool composition. `editor_check` also covers the
  document manager's unsaved list, saving one document and the stand-in scene rule.
- `scripts/cinematic_check.sh` (render, `cinematic_tool_check`): the Cinematic tool scripted (movies opened, seeks, playback on the
  fixed clock, subtitles), two runs identical.
- `scripts/ui_check.sh` (not in `gates.sh`, run by hand): the UI tool end to end ([ui_editor.md](ui_editor.md)), `scripts/ui_smoke.txt`
  in `wce`.
- `perf_check` (fast, no window): thread pool, frustum / LOD / size culling of the draw set, the DDS mip stream plan, the tile
  document's element index against the plain transform walk on three tiles (77 633 instances on the biggest), the pick grid against a
  brute-force ray test. `xml_splice_check` (fast): the in-place structural edits of `XmlDoc` against the functional ones, undo and redo
  of their records exact.
- `scripts/shots.sh`: four weather and two tile `wce --capture` references (identical, or within one level in under 0.05 % of the
  pixels; `build/gates_base_perf`).

Scripted runs (`--fixed-step` / `--shot` / `--capture` / `--script`) ignore the real mouse and keys never auto-repeat, and an offscreen
capture restarts the renderer's temporal state (auto exposure, frame counter), so a capture is a function of the scene only.

## Performance

How the editor stays fast on a 100 000 instance tile (instanced draws and culling, LODs, terrain patches, background loading, mip
streaming, in-place structural edits), the measurements and the tools (`perf`, `profile`, `gfx`, `wce --live --script`,
`scripts/perf/run.sh`) are in [performance.md](performance.md).

## GPU

`wce_render::gpu_adapter` chooses the D3D11 adapter: `WCE_GPU=<part of the adapter name>`, otherwise the high-performance GPU, and the
renderer logs `GPU: <name>` when it starts. Two GPUs do not round float math the same way, so reference pixels only compare on one
adapter (the gate scripts default `WCE_GPU` to `AMD Radeon`, see `docs/baseline.md`).

`WCE_D3D_NO_DRIVER_THREADS=1` creates the device without the driver's internal threads (slower): the access violations in `amdxx64.dll`
happen on the driver's worker thread, after the call that caused them, and with this one happens in that call, with the editor's stack
in the dump. `WCE_D3D_DEBUG=1` is the debug layer, whose messages only reach a debugger.

A colour target and a depth view must have the same sample count: with MSAA the particles' distortion buffer (one sample) takes the
read-only one-sample depth, not the scene's. Paired with the scene's, the runtime let it through and `amdxx64.dll` crashed on its
worker thread some time later; only the debug layer turns such a pair down. Its messages go to the debugger, not to the log: run
`WCE_D3D_DEBUG=1` under `cdb` and search the output for `D3D11 ERROR`.
