# Tile tool: Saving, Assembly Kits, launch in game, changes since saved

## Where tiles are saved

(`wce_tile::project_files`, `tile_document/kit.rs`; the files: [formats/tile_wce.md](../../formats/tile_wce.md)): a tile is saved as
**`tile.wce`** in the game's projects folder (`<projects>/assembly_kit`, laid out like a kit's `raw_data`: the tile at
`raw_data/terrain/tiles/...` and its entry in `_tile_database/TILES`), never in the Assembly Kit. A tile's variations can be one
project instead (**Tile variations** below): `tile.wce` in the tile's folder, no variation folder of its own. `tile.wce` is a superset
of `tile.ted`: the same XML, the root `<project>` marked `wce_version="1"`, where the editor may keep what TEd does not know, named so
that the conversion finds it: an attribute `wce_...`, an element `Wce...`. Numbers are kept at full precision (`format_number`:
positions, orientations, points, handles, areas); TEd's precision is applied only by the conversion (`ted_number_text`: `%.6f` of the
float32 trimmed, `%g` for points, handles and `lf_offset`, integers as they are, only where that is shorter, so what TEd wrote stays
byte for byte: 2 of the kit's 39.9 million values would differ, `examples/ted_numbers_check.rs`). A placed prefab is a **reference**:
an instance group with `wce_prefab="<key>"`, kept in tile.wce without its contents; the editor fills them in from the prefab when it
opens the tile (`expand_prefabs`, prefabs placed in prefabs too) and leaves them out when it saves (`strip_prefab_contents`), so an
edit of the prefab reaches every tile that places it. The conversion for TEd (and for the game export, which compiles the editor's
scene) writes the group with its contents: TEd's copy. The first save of a tile opened from the kit makes its project (the tile's
folder and its entry copied, `tile.wce` written) and the document goes on from there; opening a kit's tile that has a project opens the
project. A project's entry lists every variation, but a variation is in the project only once it was saved: one that is not opens from
the kit's copy (an extracted tile's is extracted from the packs, the entry keeping the other variations' numbers), and its first save
brings it in, leaving the project's entry as it is (a save changes only its own variation's `min_height` / `scale` in the entry file).
Save writes only what changed (the edited spans, the kit-exact PNG encoder for the height map, the river files of rivers that changed;
of a Three Kingdoms tile's painted ground the painted blocks of `blend0.dds` and `blend1.dds`: DXT5 loses a little each time);
`save_to <folder>` writes the tile elsewhere. **File > Export > For Assembly Kit** (`save_for_kit [raw_data]`) writes a tile TEd reads
into the kit that has the tile's kind: `tile.ted` (`project_files::to_ted`: the polyfills of the editor's features, then what TEd lacks
dropped, all in the log), every river file, the height map, the other files and the entry; files with other bytes keep a `.bak`,
identical ones are left alone. **File > Revert > To the Assembly Kit's version** (`import_from_kit`) opens the kit's copy of the
project, whose next save replaces the project. A tile **extracted** from the packs (`open_exported`) is decompiled into the projects at
its own folder, the kit's tile of that name and it sharing the project, and its `tile.wce` is marked `wce_extracted_tile="true"`
(`project_files::EXTRACTED_ATTR`, dropped silently for TEd and the game; the Tiles panel shows a package on its row). Extracting a tile
whose variation folder has a project already asks first (`extract_prompt.rs`): **Open the project**, **Overwrite** (the variation
folder replaced; the entry keeps the other variations' numbers) or **Cancel**; `open_exported <folder>` opens the project, `--fresh`
extracts over it. **To the Assembly Kit's version** on an extracted tile extracts it again from the game. Projects of older versions
kept extracted tiles at `<tile>_extracted` folders and locations: the `migrate_extracted` command moves them to their own names and
marks them, leaving any whose place has a project, or that is open, as it is (listed in the log).

## Three Kingdoms' tiles

A Three Kingdoms tile is extracted from the packs ([formats/three_kingdoms_tiles.md](../../formats/three_kingdoms_tiles.md)), saved as
`tile.wce` and exported into a mod pack or a folder. The export writes the edits into the files of the game's tile, so a tile can't be
made new yet: *New tile*, *Save tile as*, *Save as variation*, *Resize tile*, the tile generator and *New tile set* are greyed out and
their commands refuse (`GameFeatures::new_tiles`). Nor can the editor start its battles yet (`GameFeatures::launch`). Every tile is
one folder with an entry of its own, also where it lies in another tile's folder: there are no variations to combine.

The game's files hold a settlement's buildings and props once per variant: density, building and tower level, state, siege escalation,
season, climate. An extracted tile has those of one, chosen in the Tile panel's *Settlement variant* section (`tk_variant_ui.rs`; the
`tile_tk_variant` command; kept in the settings) with what stands on the building slots and whether the wall pieces are there. It
applies when a tile is extracted: *Extract again...* extracts the open one anew, asking first (above). The export leaves the other
variants' objects as they are.

A house, a gate or a camp of the game's tile is an instance of a prefab: a group with the prefab's name. A click in the viewport
selects it whole, to be moved, turned or removed; a second click selects the object in it, as in a prefab's copy
([prefabs.md](prefabs.md)). The export writes these instances whole: one edited in part stays as the game has it, and the export's note
counts them. What stands on the building slots is a group a slot and shown only.

A drawn river is the water and its bed, a drawn road its strip in the ground. The pieces the editor lays by itself in Attila's tiles
are Attila's (*Tables in files* below), so in this game's a river has no shore, a road no fences and no bridges (it fords the water),
and lakes, walls and the built-in biomes aren't offered (`GameFeatures::piece_tables`).

## Several Assembly Kits

(Settings > Game, `GameSettings::assembly_kits`; `WCE_ASSEMBLY_KIT` is a `;` list): one list is the single place that says where the
kits are, `Settings::assembly_kit_dirs` / `assembly_kit_raw_dirs` (a development install's battle tile map kit brings the campaign one;
with no list the kit in the game folder is used). The Tiles panel lists each kit's tiles (a kit whose folder name another shares is
named by its whole path), the prefab library reads every kit's `art/prefabs`, and where a tile or prefab is in several kits the first
of the list wins (To the Assembly Kit's version, opening a variation the project does not have yet). "Save for Assembly Kit" asks which
kit when several fit (`kit_prompt.rs`; the `save_for_kit` and `prefab_save_kit` commands take the first, or a raw_data folder). The old
single `assembly_kit` setting is moved into the list when the file loads.

## Launch in game

(the `wce_launch` crate, shared with the Terrain tool; `launch_prompt.rs`; [plans/launch_in_game.md](../../plans/launch_in_game.md),
the command line in [re/game_command_line.md](../../re/game_command_line.md)): **Tile > Launch in game (Quick)** (F5, `launch_dialog
quick
[--dry-run]`; a combined project's: a submenu of its variations, F5 the one launched last) launches the variation's last configuration
again; with none, or with an error in it now (a mod not loaded, a unit gone), it opens Launch in game... instead, its checks showing
why; its tooltip says what that configuration is and when it was launched (`launch_dialog summary`). The launch (`tile_launch_game
[--dry-run]
[--ignore-movie-packs] [--async] [--variation <v>] [--map tile|context] [--config <file> | --quick]`) exports the open battle tile,
writes a battle XML
(`script/wce/wce_launch.xml`) and starts the game with `show_frontend_movies false; game_startup_mode battle
script/wce/wce_launch.xml;`: the game goes straight into a battle on the tile; `used_mods.txt` is not touched. The work runs on a
thread behind a progress window: the steps (the game's tile data the first time, the compile, the packs the tile needs, the launch's
files, the start), what the step going on is doing (`wce_foundation::activity`: each compile stage, each climate's trees and props, the
grass, the dependency scans, with their times), the time taken and the time left from the last launch's steps (`[tools.tile]
launch.step_seconds`), Cancel. **Delivery** (Settings > Tile, *Launch in game*): *launch pack* (default, below) or *loose files*,
written under the launch's folder (`<projects>/build/launch/<id>/game`, `Editor::build_dir`) and given as `add_working_directory`, with
only the mod packs chosen in the editor that the tile needs (`launch::needs`: the buildings' `rigidmodels/buildings/<key>/` files,
every asset path in the shipped files and in turn in the models and definitions they name, the climate's ground textures and grass, the
weather file, the pack each is read from; the mod packs whose `models_building`, `main_units`, `land_units` or `factions` tables hold a
key the release's tables lack); the game's packs win over loose files (the release's too: `tiles.pack` has the tile database), so a
pack that loads with a path the tile ships, a tile with procedural walls (their database rows) or no mounted files make that launch use
the pack, with the reason in the log: in practice every tile. *Launch pack*: `data\wce_launch.pack` (a mod pack with a marker) named
first, then every mod pack chosen in the editor (one from the Steam Workshop with its folder, `add_working_directory`, as the launcher
gives it). Files the tile uses from the editor's loose folders (an edited weather file, [imported](../../importing.md) buildings with
their textures and database rows) go along
either way. **The battle's setup** is a launch configuration (`wce_launch::config::LaunchConfig`, TOML;
[plans/launch_in_game_rework.md](../../plans/launch_in_game_rework.md)): its battle type (the battle XML's `<type>`: every one the
engine has, from `land_normal` to `naval_breakout`, each fought on one map type, `land`, `siege` or `naval`), the walls (`tile_upgrade`
keys), a siege's defences, weather overrides, and both sides' armies (one to four each: a faction, units with experience, a siege's
assault equipment and wall artillery). Each variation keeps its last one in `<projects>/launch/<game>/<location>/<variation>.toml`,
written when a launch passes its checks; a launch takes `--config <file>`, else that last one (`--quick`: it must exist), else the
preset (one unit a side, the current game's: `[games.<id>.tools.tile] launch_army`, an empty key the game's vanilla one,
`GameProfile::launch`). `launch_config path|show|save <file>` prints or writes the one the next launch would take. The battle type's
map type is the one the user chose for the tile, shared with To mod pack (its dialog's *Type*, `save_to_pack --type`, `tile_launch_game
--type`, kept in `pack_exports`; a configuration file's is kept there too): the editor never chooses either (user 2026-12-11), and a
battle type of another map type is unset; a tile without one is not launched. Configurations written before read `land`, `siege` and
`coastal` as `land_normal`, `settlement_standard` and `land_normal`. The checks (`LaunchConfig::problems`): a type, one to
four armies a side each with a faction and units, experience 0 to 9, assault equipment only for the attackers of a battle at walls
(`settlement_standard`, `_sally`, `_relief`) and wall artillery only for its defenders (Attila only, `LaunchFacts::siege_extras`); a
`coastal_battle` only at a placement; a settlement battle at a placement only with its walls chosen. **Tile > Launch in game...**
(Ctrl+F5, `launch_dialog.rs`) edits the variation's configuration before launching: *Map* (the tile alone or the Map context's
placement, kept in the settings), *Map type* (*Land*, *Siege*, *Naval*) and *Battle type* (the map type's battle types; *Choose...*
until chosen; its tooltip says which units it takes), *You play* (the defenders or the attackers; the side's header shows the user
icon), a settlement battle's *Escalation* (the level loaded: one of the tile's escalation layers, its layers and the packs'
`bmd_data_escalation<n>`, the first by default; the walls are the variation's own, so no `tile_upgrades.xml` group is offered) and, at
walls, *Defences*, *Duration*, *Skip deployment*, and the weather's overrides (*Editor's* or a value: the environment file, time of
day, precipitation, season, wind as its sea surface); both sides' armies as unit cards (a faction picker, the count against 20, or 40
with *Big armies* (at most 4 factions then), the `...` menu: experience for all, *Save as preset...*, *Load preset...*, clear, remove;
a card's click selects, Ctrl several, Shift a range; the selected cards' experience from the row under their army or the keys 0 to 9;
Delete removes; right-click: experience, *Replace unit...* (the Add units list, a click replacing the units, their experience kept),
duplicate, remove; a red frame for a key the packs lack; `+` opens *Add units*: the faction's units or all, counts and experience); the
units the battle type takes (naval battles ships only, `coastal_battle` and `port_assault` both, the rest land units; a ship in a land
battle or a land unit in a naval one is an error; the unit tooltip and *Add units* name the pack a unit's row comes from; a new army in
a battle of ships has no general, the faction's being a land unit); at walls, an attacking army's *Equipment* row and a defending one's
*Wall artillery* row open their window (the custom battles' assault equipment with the walls each works against, or the wall artillery,
the faction's or all, with the experience of the ones added, one piece a bastion: the `*bastion*` building pieces of the layers
exported, the escalation chosen's included, counted for the defenders' armies together; counts change the army at once). **More sides**
(the game's *Enable non-vanilla features*, user 2026-12-12; gate G7b): *Add side* under the sides adds side 3 and on, up to 8 sides
(`LaunchConfig::others`, alliance 2 and on), two sides to a row under the attackers and the defenders, each with *Remove side*; a
further side is plain (no siege extras, no settlement to capture, never the player's) and fights every other; the game colours it as
the attackers. Its armies deploy in the tile's deployment zone group of the same `alliance_id` (side 3 alliance 2, side 4 alliance
3...); errors: the setting off, a placement (the campaign map has zones for two sides), a game without alliance indices (Rome 2), a
side whose zone the tile lacks (`LaunchConfig::sides_problems`). With the setting on, the Inspector takes a zone group's `alliance_id`
from 0 to 7, and the viewport and the minimap draw alliances 2 to 7 yellow, green, purple, cyan, orange and pink. The checks show live
under the armies, red errors disabling *Launch*: the configuration's own, the map's, and the keys against the packs' lists
(`wce_game_lists`; a unit the faction does not field, or wall artillery not in its list, is a warning). *Launch* keeps the
configuration as the variation's last one and launches it. **Army presets** (`wce_launch::presets`): one army a file,
`<projects>/armies/<game>/<name>.toml` (its name, the day saved, the army), saved from an army's menu (the name suggested from the
faction and the date; a name taken asks to replace it) and loaded into any army of either side (*Load preset...*: search, the army's
faction or all, units, extras, the date, delete in two clicks; a mark and a tooltip for keys the loaded packs lack); loaded into the
other side, the extras that side can't use are left out. The `launch_dialog` command does each of its actions (`open`, `type`,
`escalation`, `army`, `unit`, `equipment`, `artillery`, `weather`, `side add|remove`, `preset list|save|load|delete|window`,
`problems`, `quick`, `launch [--dry-run]`, ...). The battle: a `land` tile alone as the map (its variation folder; `land_normal`, the
playable area and deployment scaled from the tile's size; a tile with deployment zones gives each army the zone of its
`deployment_area_alliance_index`, the defender's inside the walls, the attacker's ring, and puts its unit in it, `launch::Zone`); a
`siege` or `naval` tile alone on a custom battle map of that type built as To mod pack builds it (`terrain/battles/wce_launch_siege/`
or `wce_launch_naval/`, the battle type;
the configuration's walls, else the tile's first `bmd_data_escalation<n>`: its gates and towers load only with one, gate G3x);
or the Map context's placement in the game's campaign map (`tile_map_position` = the placement's centre cell / the map's size, y from
the top; `settlement_standard` and the *Tile upgrades* for a `siege` tile; the kit's maps are not in the game's packs, so they fall
back to the tile alone). The tile alone (also when a placement can't be used) is in the editor's climate (`launch_climate.rs`;
`tile_launch_game --map tile|context`): the game draws a tile
alone in the `default` climate (summer), so the launch pack gives `default` the look of the climate and season the editor draws the
ground with: the tile's texture groups' ground textures (the season's, else summer, else `default`'s) under `default`'s summer names,
the climate's models of the grass list's keys under `default`'s names (a key it has no model for, `default`'s rock and mud patches,
leaves the grass list), and the climate's tree list and procedural props as `default`'s; the climate's texture scales and light
parameters are still `default`'s; the editor's climate `default` is the game's own look of a tile alone; the tile's weather (the
configuration's overrides
first); each army's units in rows of eight across the centre, its side's armies side by side (in the army's deployment zone when the
tile has one), assault equipment in front of the attackers, wall artillery with the defenders (the game mounts it on the walls); a
the player's side in alliance 0, the defenders owning the battlefield; a deployment phase unless the configuration skips it; the
elements its engine lacks left out (Rome 2: the alliances' indices, the tile
upgrades, a siege's extras). The XML of each type is pinned by `wce_launch`'s golden files (`tests/golden/`, `WCE_BLESS=1` rewrites
them), the elements of the in-game gates of [re/battle_xml.md](../../re/battle_xml.md). The game's executable, data folder, pack
format and campaign map are its profile's; a launch being prepared or a launched game keeps its own game when the editor switches to
another. **Linux** (`wce_launch::proton`): a game folder with the game's executable is the Windows build, started through Proton as
Steam starts it: the compatibility tool Steam runs the game with (`config/config.vdf`'s `CompatToolMapping`, the game's app id, else
the default; a custom tool of `compatibilitytools.d`, or Valve's folder in `steamapps/common` whose name reads as it), or the Proton
folder of Settings > Tile (*Proton*); inside the Steam Linux Runtime its `toolmanifest.vdf` requires (each tool's `commandline`, verb
`waitforexitandrun`), in the game's prefix `steamapps/compatdata/<app id>` (made by Steam at the game's first start). Wine quotes and
escapes every `"` of a program's arguments, so the command line goes into `wce_launch.bat` in the launch's folder, run by the prefix's
`cmd`; a loose launch's working directory is `Z:` + its path. The game does not inherit the editor's own DXVK-native settings
(`proton::EDITOR_ONLY_ENV`: `DXVK_WSI_DRIVER`, `DXVK_LOG_PATH`): Proton's DXVK reads them too, and with `DXVK_WSI_DRIVER=SDL3` Attila
crashed while a battle loaded (`Empire.Retail.dll+0x178c1b6`). A folder without the executable is a native Linux build, which is not
launched. The process checks read `/proc` (Steam is its `steam` client). Before the start: the game must not be running, Steam must be,
and a movie-type pack in `data\` that is neither the game's nor `@wce_proc_data.pack` opens a question (*Launch anyway*). The tool
waits for the game (its `update`) and removes the launch's folder and pack when it exits; the other launches' folders go only when no
game runs (a dry run clears only dry runs' `d...` folders); what an editor closed meanwhile left is removed at its next start.
`--dry-run` does everything but the game; `--async` runs as the menu does. `--xml <file>` launches with that file (UTF-8 or UTF-16) as
the battle XML instead of the generated one, read before anything is written; with `--xml-only` no tile is exported and the launch
pack holds only the XML (the in-game gates of [re/battle_xml.md](../../re/battle_xml.md)).

## Fixes

(`wce_editor::fixes`; a tool offers them with `Tool::fixes`; `fix list|open|apply|remove <id>`): one-time repairs of the game, not of a
document, as *Fix: ...* entries of the toolbar's game dropdown for the games they apply to, ticked when installed. Each opens a window
that says what it does before anything is written, works on a thread, and can take out what it wrote. Its packs go at the head of the
mod list, ahead of the mods they were built from, and are left out of what it reads, so building again does not patch its own work.
**Light wall torches** (Attila, `wce_tile_editor::building_effects`, docs/re/buildings.md): the two packs that make wall torches and
the lighthouse burn, built from the game and the chosen mods; the movie pack is one of the editor's own for Launch in game's check of
stray packs.

## Tables in files

(`wce_tile::user_files`, user 2026-11-16: buildings added without a rebuild; distributed with the app): `walls.toml` (the wall bases:
their families' numbers and each base's pieces, `wce_walls::profile`), `bridges.toml` (the road bridges' bases, `wce_walls::bridge`),
`road_fences.toml` (the dirt road types' fences and joiners, `wce_tile::road_fences`), `road_types.toml` (the dirt road types: name,
width, lanes, `wce_tile::road_dirt::styles`), `shores.toml` and `tile_gen.toml` (the tile generator's profiles, Attila only so far,
[tile_generator.md](tile_generator.md)), one set per game (user 2026-11-16: a game's buildings are not another's; `tables/attila`,
`tables/rome_2`, `tables/thrones_of_britannia`, read for the game the settings select; each game's lists only what its packs have,
checked by `wce_walls` example `tables_check` against the game's own files: Rome II has no dirt road type, its packs have none of the
decals), in the repo's `tables/`, packaged as the release's `tables/` folder (`.github/workflows/release.yml`) and read from the app's
folder (`user_files::tables_dir`: `<folder of wce.exe>/tables`, else the source tree's for a build run from `target`; a missing vanilla
file is logged and the copy built into the editor for that game used). **Mods' tables** (user 2026-11-16): every `<stem>_*.toml` beside
a vanilla file (`walls_tdd.toml`) is read over it, in their names' order, while a mod pack loaded in the editor (`selected_mod_packs`)
has a name starting with its top-level `mod_key` (`tdd_pack1_main_`; empty: always, the user's own changes; none: not read, logged):
its entries replace those of the same key or name (a wall family's numbers one by one) or are added. TDD's bases are Attila's
`walls_tdd.toml`. The editor never writes these files and an update replaces only those it ships. All are read again on each tile
opening; a set that does not read is logged once and the table before kept. The Inspector's wall base, road bridge, road type, fence
type and fence joiners rows are selectors listing them (user 2026-11-16: not text boxes), the road type's listing only types whose
pieces the prefab library has (`road_<type>_straight`; user 2026-11-16), the tables' first, then the library's other `roads_proc` types
and the fence type's with the road type's other named fences there, while a road is placed too.

## Changes since saved

(`wce_tile::changes`, `tile_document/changes.rs`, `changes_ui.rs`; `tile_changes [show|hide] [pick <n>]`, `tile_changes_revert
<n>|all`): the Tile panel's section below Problems lists what the tile changed since its last save: elements added, removed, moved to
another layer or group (grouped, ungrouped), put in another order, or with other values (the values as saved and now in the row's
tooltip), and the regions of the height, blend and ground type maps that differ. Each row has its kind's icon (plus, minus, pencil,
move, group, ungroup, repeat for an order change; a mountain for a ground region) in the colour of its post, and an undo icon that
reverts it. While it is open the viewport marks them (seen through what is in front): a post over each element in its kind's colour
(green added, red removed, amber changed, blue moved, teal reordered; a removed or moved one's post where it was, a line to where it
is), an outline round each ground region; a click on a row selects and frames the element (the camera goes to a removed one's place or
a region). Elements whose heights alone changed (their own position's, their points', their elements': they followed the ground under
them; `position` attributes only) are counted and listed only on request; reverting their ground region puts the landscape ones back
with it. *Revert* puts one change back as it was saved, one undo entry each, as one splice of the scene (`TedScene::splice_elements`:
the elements taken away and the saved texts put in, made from the end of the text back): an added element goes, a removed one goes back
in front of the element it was in front of as saved (the next one after it that kept its place; at the end when none did), a moved one
back there too, a reordered one back in front of that one, a changed one is its saved text again in its place (a layer's or a setting's
values only; a container's revert that would have to take a value away is refused). An element is its block: its values per variation
(`WceVariationValues` lines before it) are compared with it and go back with it (`TedScene::block_text`). Grouping is a move into the
added group: reverting a grouped element puts it back where it was, reverting the group puts back everything moved into it too.
Ungrouping is a move out of the removed group: those elements go back with the group (reverting the group takes them from where they
are now), not on their own. What is compared against: the scene's text as last saved (kept at each save; before the first, the scene as
read when the tile opened, its prefab references filled: the XmlDoc's origin), and the maps on disk (read only when the document says
they may differ; a combined project's maps, made from its terrain layers, are not compared; the height map read with the range it was
written with, which a Save as elsewhere may have changed for the heights in memory). A prefab stage writes something else, never its
own files: its save keeps its scene's text and its maps in memory (`StageMaps`), compared against from then on. Elements carry no
identity: the scenes are matched container by container, the same text first (whitespace aside), then the same type and name, nearest
position first (in order past a million pairs), what is left added or removed; of the matched ones, those off the longest run that kept
the saved order are reordered; an added and a removed one of the same text a move, an element removed here whose text is inside an
added container grouped, one added here whose text was inside a removed container ungrouped; the maps in 8 x 8 pixel blocks, joined
where they touch. Worked out on a thread while the section is open, 300 ms after the tile was last edited, nothing while the document
has no changes: 0.6 s on `western_city_a` (55 MB of scene).
