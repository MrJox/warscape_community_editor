# Custom battle maps (Attila)

How a battle gets into the custom battle map list (`battles_tables` rows and `terrain/battles/<map>/map_info.xml` maps, which become the
same records), and what a `map_info.xml` map needs to load and play. Found 2026-12-05 from the user's `generic_northment_port_*.pack`
packs (TEd's custom battle map exports), the editor's test packs run in game by the user, crash dumps, and the engine
(`empire.retail.dll`, Ghidra project `attila`; addresses are RVAs, functions named by their VA). Each finding says how it is known:
**code** (read in the engine), **game** (seen in game), or **inferred** (neither).

## Summary: a map that loads and plays

Seen in game (2026-12-05, test L below: the land map listed, previewed, and the battle loaded and played, with and without a map XML),
a pack with:

- the tile's compiled files at the path the map names (`terrain/tiles/battle/<location>/<variation>/`);
- the tile's database entry as XML, `terrain/tiles/battle/_ak_bf_tile_database/tiles/<name>.xml` (the kit's entry file), and no
  `tile_database.bin`;
- the map folder `terrain/battles/<key>/`: `map_info.xml`, `tile_map.index`, `tile_map.tiles`, `terrain.tile_list`, `lf_height_map.dds`,
  `lf_height_map.data`, `lf_sea_height_map.dds`, `locations.blm`, `locations.blm.mask0`, `locations.blm.mask1` (TEd's form: a 64 x 64
  cell map, the tile at its centre, `custom_tile` filler around it, flat LF; `locations.blm` without battle locations). The cells around
  the tile may be empty (game, 2026-12-05: `wce_empty_test`, then the editor's export).

The editor's To mod pack writes this form for a tile in no tile map (formats/tile_workflow.md, "Saving into a mod pack"; seen in game
2026-12-05: dragonstone_help loads and plays).

Not needed (game): TEd's `<map>.xml` in the folder (test L1 has none), the filler. Also seen in game (2026-12-05, dragonstone_help): a
`siege` map of this form loads; a pack with a `tile_database.bin` carrying the tile beside the XML entry previews and loads; the sea shows
in the battle but not in the setup screen's preview (no map of this form showed water there).

**Naval maps of this form: untested.** Not tried either: a map whose sea LF is at 0 (no sea).

## Listing (code)

A battle record is listed when (`FUN_113d3110`):

1. its type string equals the type chosen in the setup (`classic` for land, `siege`, `naval`, `ambush`...);
2. `release` is true (or a debug flag of the list is set);
3. it is offered in the mode: `singleplayer` for single player, `multiplayer` for multiplayer;
4. record byte `+0x95` is 0 (both builders leave it 0).

Nothing in the list looks at the tile, the battle XML or the map files: a map whose tile is missing is listed. **Listed is not loads**:
every test map below was listed, most crashed later.

Keys are unique: a `map_info.xml` map whose folder name is already a battle's key is **not added** (`FUN_110e01c0` looks the key up
first). So a `battles_tables` row of the same key wins over the folder, with its own `release` / `singleplayer` values.

Why the editor's first maps did not show (game and the packs' contents, with the rules above): a first trial export (branch
`tile-export-test-battle-old`, not kept) wrote `battles_tables` rows copied from `Flat_Map`, whose `release` is `false` (every vanilla row
in Attila has `release` false): rule 2 hides them. Its later `map_info.xml` folder `wce_dragonstone_help` had the key of that stale row
(still in the user's `wce_tiles.pack`: `db/battles_tables/wce_tile_battle_assembly_kit_dragonstone_help_battlefield`), so the folder never
became a record.

A `battles_tables` row is listed (code) with `release` = true and `singleplayer` = true (and `multiplayer` for multiplayer), its type
one the setup offers, and the loc entries `battles_localised_name_<key>` and `battles_description_<key>` (a row without them is
dropped, `FUN_110f3b90`). Not tested in game.

## map_info.xml (code)

- `FUN_10fbba20` lists every `map_info.xml` the packs have and takes the folder between the path's last two `\` as the map's name; for
  each, `FUN_10fbc090` reads the folder's `map_info.xml` (root `map_info`):
  - `display_name`, `description`, `author`: text;
  - `type`: **required**, one of `land` (0), `siege` (1), `naval` (2); a missing or other value drops the map;
  - `historical`, `large_settlement`, `has_15m_walls`: `true` / `1`; `team_size_1`, `team_size_2` (0 becomes 1); `defender_funds_ratio`
    (a negative value becomes 0);
  - `icon.tga` in the folder, if there is one, is the map's icon;
  - the map's battle: `<folder>\battle.xml` when the folder has one, else the folder itself (`<folder>/`, a built battle map). Nothing
    in this reader names `<map>.xml` (TEd's battle XML beside it); no other reader of it was found (the engine's `.xml` string users were
    checked), and test L1 plays without it.
- `FUN_10fb4490` registers them: `FUN_10fb39b0` turns the type into a battle type (`land` -> `classic`, `siege` -> `siege`, `naval` ->
  `naval`; `historical` makes any of them `napoleon_historic`) and `FUN_110e01c0` adds a battle record, unless the battles already have
  that key. The record: `release` = 1, `singleplayer` = 1, `multiplayer` = the type is not `napoleon_historic` (Linux
  `EMPIREUTILITY::BATTLES_TABLE::add_user_created_map`: a historical map is single player only), `+0x94` = 1 (`m_user_created`), the
  onscreen type name from the loc `battle_types_onscreen_<type>`.

## Selecting and loading a map (2026-12-05)

The tests, all on the user's tile `assembly_kit/dragonstone_help/battlefield` (compiled by the editor, with terrain), land maps, with the
user's usual mods (TDD's packs, `twdll_loader_attila.pack`):

| Test | Map folder | Tile database | Result (game) |
|---|---|---|---|
| X | `map_info.xml` + `battle.xml` (Launch in game's battle XML: the tile alone, both armies with deployment areas) | `tile_database.bin` | listed; crash on selecting it (preview) |
| Y | as X + `terrain.tile_list` and the LF files; `battle_map_definition` names the folder, as the historical battles do | `tile_database.bin` | listed; crash on selecting it (preview) |
| Z | as X | XML entry, no `.bin` | listed; crash on selecting it (preview) |
| lift | built map folder (summary), no `battle.xml` | `tile_database.bin` | listed, previewed (minimap all sea); crash while the battle loaded |
| L1, L2 (first) | built map folder; L2 also with a `<map>.xml` (Launch's battle XML) | XML entry | listed, previewed; crash while the battle loaded |
| L1, L2 (again) | the same, the tile's deployment zones restored (below) | XML entry | listed, previewed, **the battle loaded and played** |

### The preview crash of a `battle.xml` map (code, dumps)

Dumps at 16:52, 16:54 and 16:59: an access violation at `+0x1c3b50` (`FUN_101c3b50`: `return [ecx + 0x14]`, `ecx` 0) on a worker thread,
under `FUN_117cd110` / `FUN_10da9430` (the setup's map preview). The caller, `FUN_1181e380` (return address `+0x181e3ec`), builds the
preview of a battle whose map is a tile: a 64 x 64 cell map with that tile at its centre (`FUN_118dde20(0x20 - w / 2, 0x20 - h / 2,
..., 0x700, 1)`, the form of TEd's maps). Before that it looks the tile up, `FUN_11929760([this + 0xc], name)`: the name with `/` as `\`,
its trailing `\` dropped, compared (case included) with each database tile's `location\variation`; none matched, it returned 0, and
`FUN_101c3b50` read through it. So the preview's tile database did not have the tile, whether it came in the pack's `tile_database.bin`
(X) or as an XML entry (Z). Y names a folder, which no tile's name matches. **Not traced**: which database the preview holds and why it
lacks a mod's tile that the battle itself finds (game: Launch in game's battle, its tile in the launch pack's `tile_database.bin`,
loaded dragonstone_help on 2026-12-05).

The earlier conclusion of this document, that a `battle.xml` map crashes because of the `battle.xml`, rested on tests whose tile was
missing (`assembly_kit/generic_northment_port_minor/battlefield`, which no pack ships) or compiled without terrain (dragonstone_help
before its density fix); X, Y and Z repeat the crash with the tile present and compiled.

### The load crash: the tile's deployment zones (game, a dump)

The lift test's dump (16:41): an access violation at `+0x665d77` in `FUN_10665d00`, called per army from `FUN_106643c0` while the battle
loads. It splits the army's units in two by a per-unit test (`FUN_10674a40`), and for each kind asks `FUN_106644c0` for the first
matching entry of a list at the army's `+0x1e8` (count `+0x54`, 12-byte entries at `+0x58`, starting with two floats); the list was
empty, so it got 0 and read `[0]`. The list is the army's deployment area's suggested placements (Linux `ARMY::m_deployment_area`,
`DEPLOYMENT_AREA::m_suggested_placements`, 12 bytes: `m_centre_front`, `m_facing`, `m_is_on_land`; the lookup is
`DEPLOYMENT_AREA::default_suggested_placement`, first land or sea one). `DEPLOYMENT_AREA::generate_suggested_placements` makes one per
AI-hint default deployment line whose centre lies inside the area and the playable area, else falls back to a search.

The first L run crashed while the battle loaded (no dump that time: where is not known). Between it and the second, only the tile changed: its deployment
zones had been regenerated by the editor's Generate SiegeAI; restored to the tile's earlier ones (identical, element for element, to the
`tile.wce.bak` of 2026-12-03), the battle loads. With the regenerated zones the compiled `deployment_areas.xml` had, for alliance 0,
four `standard additive` boundaries, a `guerrilla exclusion additive` and a `guerrilla exclusion subtractive`, and for alliance 1 a
`standard additive` and a `guerrilla exclusion additive`; with the restored ones alliance 0 two `standard additive`, alliance 1 one. Vanilla tiles use all four boundary types (243 `deployment_areas.xml` of the packs: 536
standard additive, 186 standard subtractive, 214 guerrilla exclusion additive, 107 guerrilla exclusion subtractive), so the types alone do
not explain it. Open: what in the regenerated zones leaves the army without a deployment area.

### How vanilla gives built maps (game files)

The historical battles in `terrain2.pack` (`ad_decimum`, `adrianople`, `catalaunian_plains`, `dara`, `frigidus`, `olbia`, `samarra`,
`soissons`, `utus`) have folders with only `terrain.tile_list`, `lf_height_map.dds` / `.data` and `lf_sea_height_map.dds`; their battle
XML (`data.pack`, e.g. `script/ad_ad_decimum/ad_battle.xml`, UTF-16) gives each army a `deployment_area` and names the folder in
`battle_map_definition` (`terrain/battles/ad_decimum/`).

## The tile database (code)

`FUN_118cb000` (TILE_DATABASE's constructor, called from three places, each with its last argument 1) reads its `tile_database.bin`, then,
after checks of its path not traced, the per-tile XML entries: `FUN_11902ff0` lists `*.xml` in
`terrain/tiles/battle/_ak_bf_tile_database/TILES` and appends each as a tile record. That is the folder TEd's packs ship their entry in
(as `tiles`, lower case; test L used it so).

## The packs

Each generic pack ships a tile (`terrain/tiles/battle/...`, its entry in `_ak_bf_tile_database/tiles/`) and one battle map folder,
`terrain/battles/<map>/`: `map_info.xml`, `<map>.xml` (a battle XML naming the tile alone), and the map's built files. No db tables, no
loc, no `tile_database.bin`. `generic_northment_port_siege_minor_bt.pack` ships the tile its map names; `generic_northment_port_minor.pack`
ships another tile's files (`tdd_settlement_dunedain_ports/dunedain_port_b/minor`) and only the entry of the tile its map names. The game's
own packs have no `map_info.xml`: their custom battles come from `battles_tables` and the campaign map.

The built files of a TEd map against the editor's `wce_terrain_io` build code for the same tile (2026-12-05, the siege pack's tile, climate
`ROME_Med`): `lf_height_map.dds` / `.data`, `lf_sea_height_map.dds` (L16 256 x 256, every sample 436), `locations.blm` (no battle
locations: the cell count and the climate table), `mask1` and `tile_map.index` byte for byte; `tile_map.tiles`, `terrain.tile_list` and
`mask0` differ only where TEd's fill of the `custom_tile` set drew its other tiles (`hadrians\8x1`, `4x2_carnac\carnac`) where the
editor's placed `adrianople\aa` alone.

## battles_tables (code)

- `FUN_110d0b70` reads a row (version 6): key `+0x00`, type `+0x0c`, is_naval `+0x18`, specification `+0x1c`, screenshot_path `+0x28`,
  map_path `+0x34`, team_size_1/2 `+0x40`/`+0x44`, release `+0x48`, multiplayer `+0x49`, singleplayer `+0x4a`, intro_movie `+0x4c`, year
  `+0x58`, defender_funds_ratio `+0x5c`, has_key_buildings `+0x60`, matchmaking `+0x61`, playable_area width/height `+0x64`/`+0x68`,
  is_large_settlement `+0x6c`, has_15m_walls `+0x6d` (older versions leave the later fields 0).
- `FUN_110d7860` / `FUN_110f3b90` make the records: a row is dropped unless the loc has `battles_localised_name_<key>` and
  `battles_description_<key>` (else the key without its first three characters is tried) and `battle_types_onscreen_<type>`.
  `FUN_110cf530` fills the record.

## The battle record (0xb0 bytes; `FUN_110cf530`, `FUN_110e01c0`)

| Offset | Field |
|---|---|
| `+0x00` | key |
| `+0x0c` | battle type (`classic`, `siege`, ...) |
| `+0x24` | is_naval |
| `+0x4c`, `+0x50` | team sizes |
| `+0x54` | the name shown in the list |
| `+0x6c` | release |
| `+0x6d` | multiplayer |
| `+0x6e` | singleplayer |
| `+0x7c` | year |
| `+0x80` | defender_funds_ratio (0 becomes 1.0 for rows) |
| `+0x84`, `+0x85` | has_key_buildings, matchmaking |
| `+0x94` | a user map (`map_info.xml`): 1; rows: 0 |
| `+0x95` | 0 for both; the list skips a record where it is 1 |
| `+0x98`, `+0x9c` | playable area |
| `+0xa0`, `+0xa1` | large settlement, 15 m walls |

The records are the battles list (`FUN_10e1a470`).

## The custom battle list (code)

- `FUN_113d32a0` fills the setup's map `list_box`: every battle record passing `FUN_113d3110`, then the campaign map's entries of the
  chosen type (table `FUN_10e23090`). The list marks user maps (`+0x94`) with their own icon.
- `FUN_113d3110(list, record)`: listed when `+0x95` is not 1 and the record's type equals the list's (`list+0x5c`) and (`release` or
  `list+0x68`) and, by the list's mode `list+0x6c`: 2 -> `singleplayer`, 1 -> `multiplayer`. Mode 0 lists `napoleon_historic` user maps.
- No check of the tile, the battle XML, the map's files, key buildings, walls, large settlement or team sizes.
- Elsewhere: `FUN_113019d0` picks a type's default map with the same type / release / mode checks; `FUN_11304220` (multiplayer
  matchmaking) also needs `matchmaking` and team sizes; the debug frontend (`FUN_11252800`, `FUN_11251420`) only release and multiplayer.
- The battle setup's map source (`FUN_11591a10`): 5 a user map (`+0x94`), 1 a battles row, 7 a campaign map position.

## Open

- Why the preview's tile database lacks a mod's tile for a `battle.xml` map (above); which database it is.
- What in the deployment zones regenerated by Generate SiegeAI leaves an army without a deployment area at load (to be done separately).
- What `large_settlement` changes (shelved 2026-12-05, likely a leftover of older games): the engine reads it from `map_info.xml`
  into the record (`+0xa0`) and no table selects on it; none of the battle list's callers reads it directly. `has_15m_walls` picks
  the siege vehicles: `battlefield_siege_vehicles` marks the ladders and towers `uses_8m_wall` / `uses_15m_wall` (game data). The
  record's `m_has_15m_walls` reaches the setup screens' equipment checks through `UIDLL::map_location_has_15m_walls`
  (`BattleSetupPlayer::CheckForExtraEquipment`, `SPPlayerForce::ClearInvalidUnitsAndEquipment`, ...); the per-vehicle test not traced.
- Naval maps of this form (untested). A map without a sea (its sea LF at 0). Why the setup screen's preview shows no water on these
  maps.
- Inferred, not traced: that `battles_tables` are loaded before the `map_info.xml` scan (the observed hiding needs it).
