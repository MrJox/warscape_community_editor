# Opening and saving exported tiles in the editor

`wce_tile_io::attila::workflow` ties the round trip together for the editor (the tile tool's `open_exported` / `save_exported` / `save_to_pack`
commands, File > "Open exported tile...", File > Export > "As exported tile..." and "To mod pack...").

## The game

`workflow::Game::from_vfs(<mounted packs>, <kit>)` (the editor's packs: the release, the patches, the chosen mods; `Game::load(<game>,
<folder>)` for the checks mounts every pack of the folder) reads, once:

- from the packs (`attila::game_data::GameData`): the tile databases (Attila's `tile_database.bin`, every pack's that has one, a mod's
  first; Rome 2's XML database, docs/formats/rome2_tiles.md), the buildings' destruction levels (`<key>_tech.cs2.parsed`, else the
  models' `_destructNN` names) and the `battlefield_buildings` tables (category, `destruct_thresholds`; through rpfm's schema of the
  game, `wce_foundation::settings::rpfm_schema_path`: `$WCE_RPFM_SCHEMA`, the settings' DB schemas folder, the editor's downloaded
  schemas, else rpfm's own), the game's conventions (`TileConventions`);
- the kit's vegetation parameters (`assembly_kit/working_data`), when the kit has the tiles.

## Opening

`open_exported(game, files, folder, workspace)`: the exported tile (a folder on disk under `.../terrain/tiles/`, or the packs' folder
`terrain/tiles/<kind>/.../<variation>`) is read (`attila.tile_binary`), decompiled (docs/formats/tile_decompile.md) and written as a TEd
project into the workspace, a kit-like tree: `<workspace>/raw_data/<folder>` and the entry in
`<workspace>/raw_data/terrain/tiles/<kind>/_tile_database/TILES`, with the kit's `_settings.xml` next to it. The editor then opens it
like a kit tile. In the editor the workspace is the projects folder in the kit's layout (`<projects>/assembly_kit`, `$WCE_TILE_WORKSPACE`
for the tests; see "Settings and first run" in docs/editor.md): the project is at the tile's own folder (the kit's tile of the same name
shares it), its `tile.wce` marked `wce_extracted_tile="true"` (docs/formats/tile_wce.md). A project there already opens instead; the
Tiles panel and the menu ask first whether to extract over it (`open_exported ... --fresh`). The decompile's notes go to the log.

## Saving

`save_exported(game, project folder, out)`: the editor saves the project first (tile.wce, the terrain layers); the scene is converted for
TEd and the maps composed from the layers (`save_exported_with` takes the converted scene), then the project is compiled with stages A, B
(the kit's `raw_data` for BOB's inputs: the tile database settings, the linking tiles' heights, the buildings' height meshes) and C, and
written to `<out>/<folder>`; `out` is the folder File > Export asks for (`save_exported [folder]`: by default the entry's last one, else the
projects folder). The tile database in effect for the tile's kind gets the project's entry (`merge_entries`: the row of the same location
replaced, or a new one where BOB's order puts it, larger tiles first; a missing tile set added) and is written to
`<out>/terrain/tiles/<kind>/tile_database.bin`: packs replace a file by its path, so the mod's database must hold every tile. While a
decompiled project's terrain is unchanged the row keeps the database's `min_height`, `scale` and `raw_data_tri_density` (the decompiled
entry's are its height map's range). Files already in that folder that the compile did not write are noted, not removed. A combined project
(docs/formats/tile_wce.md) exports each ticked variation (`--variations a,b`) as a project of its own. Each exported project gets its
`loading_screen_radar.jpg` drawn by the editor, unless a hand-made one is there (docs/plans/radar.md).

`save_exported_with(game, project folder, scene, out, base_of)` is the same for a project with buildings the game's packs don't have yet
(generated walls, docs/plans/procedural_walls.md): `base_of` names the building a key was made from, whose destruction levels and
thresholds the compile uses for it.

## Saving into a mod pack

`save_exported_to_pack(game, project folder, scene, pack)` (File > Export > To mod pack..., `save_to_pack <pack>`): the same compile into a
scratch folder, then its files (the tile's folder, the tile database's: Attila's `tile_database.bin`, Rome 2's tile set file and
`_settings.xml` when a texture group was added) into the pack, created if missing; the pack's files below the tile's folder go first
(of a Three Kingdoms tile only those right in its folder: other tiles lie below it, `workflow::write_to_pack`).
A game whose kit has no tiles (Rome 2) saves only so. An extracted tile is read without its extracted mark, as it was fingerprinted.

A pack's tile database takes the place of the game's whole, so an export into a pack that has tiles already keeps their entries
(`keep_pack_entries`: those of its `tile_database.bin` that the game's lacks or has otherwise, and those it has as XML).

A tile in no tile map of the mounted packs (`wce_tile_tool::tile_maps`: every built battle map of the packs but custom battle maps, by
the tile names they place; any variation of the tile counts) gets a custom battle map with it, unless the dialog's checkbox says otherwise
(`wce_tile_tool::pack_export`): the form seen loading and playing in game ([re/custom_battle_maps.md](../re/custom_battle_maps.md)),

- the tile's entry file as XML in `terrain/tiles/battle/_ak_bf_tile_database/tiles/` and no `tile_database.bin`, unless the pack has
  other tiles with entries in it: then it stays, with this tile's entry too;
- per exported variation `terrain/battles/<key>/` (a combined project's others `<key>_<variation>`): `map_info.xml` (the name, the type
  `land`, `siege` or `naval`, which the user chooses: none by default, and no map is exported until one is (user 2026-12-11: a
  settlement exported as `land` crashed the game's AI); kept per tile and shared with Launch in game (`pack_exports`' `map_type`;
  `save_to_pack --type`, `tile_launch_game --type`); 4 a side; `has_15m_walls` 1 for a siege map whose variation the dialog ticks
  *15 m walls*, kept per tile, `save_to_pack --15m-walls <variation,...|all>`; else 0, as `large_settlement` always) and the built files of `wce_terrain_io::attila::custom_map` (64 x 64 cells, the variation at
  `32 - size / 2` as the game's preview places a tile, the other cells empty; flat LF at 436, 0 m; the sea LF at 436 when the tile has a sea,
  `Tile::has_sea`, else 0; `locations.blm` without battle locations, its masks), written by the Terrain tool's build code
  (`attila::build::{tile_map_files, battle_lf_files, sea_lf_file, locations_files}`); the folder is replaced whole;
- out of the pack: the first trial's `db/battles_tables/wce_tile_*` and `text/db/wce_tile_*.loc` (a row of the map's key hides it) and the
  maps an earlier export of the tile wrote under another key.

Seen in game (2026-12-05): dragonstone_help exported so, a land map, loads and plays; a `siege` map loads; the sea shows in the battle,
not in the setup screen's preview. **Naval maps are untested** (the dialog warns). Not tried: a map without a sea (its sea LF at 0). A pack keeping a `tile_database.bin` beside the entry also loads (a test pack).
`custom_map_check` compares a map with TEd's of the same tile.

## Checks

- `tile_workflow_check -- <game> <scratch> <tile folder>...`: open and save as the editor does, then the saved folder against the packs'
  file by file and the database against the one in effect. farm_western/1x1/aa: 29 of 31 files and the database identical (two stage-A
  files within the text's precision); a campaign river tile all 17 and the database; western_city_b/small 41 of 59 (the stage-A files,
  the text's precision and TEd's garbage bytes). `WCE_WORKFLOW_EDIT=1` moves a tree and raises the terrain before saving: the terrain
  and vegetation are made again, the textures carried, the database row takes the new height range.
- `scripts/tile_exported.txt` (the app, `--script`): open from the packs, move a tree, paint, `save_exported`, the files exist.

## The Tiles panel

Its source combo lists the projects, the kits, then "game packs (exported tiles)": the tile databases in effect (battle and campaign) as
rows. A double-click or a variation button opens the tile through `open_exported` from the packs. A tile extracted before opens the
project, edits included, after asking (open it, or extract over it); `open_exported <folder> --fresh` extracts it again. `tile_browse
<kit number | packs> [filter]` sets the source and filter from a script. In a game whose tiles have no variations (Three Kingdoms,
`GameFeatures::tile_variations`) a row is a tile's folder, with one *Open* button.
