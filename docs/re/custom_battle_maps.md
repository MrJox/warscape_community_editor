# Custom battle maps (Attila)

How a battle gets into the custom battle map list: `battles_tables` rows and `terrain/battles/<map>/map_info.xml` maps, which become the
same records. Found 2026-12-05 from the user's `generic_northment_port_*.pack` packs (TEd's custom battle map exports, shown in game), the
editor's test packs, and the engine (`empire.retail.dll`, Ghidra project `attila`; addresses are RVAs, functions named by their VA).
"Proven" below is read in the code; "inferred" is not.

## Summary (what a map needs)

A battle record is listed when (proven, `FUN_113d3110`):

1. its type string equals the type chosen in the setup (`classic` for land, `siege`, `naval`, `ambush`...);
2. `release` is true (or a debug flag of the list is set);
3. it is offered in the mode: `singleplayer` for single player, `multiplayer` for multiplayer;
4. record byte `+0x95` is 0 (both builders leave it 0).

Nothing in the list looks at the tile, the battle XML or the map files: a map whose tile is missing is listed (and crashes when selected,
as the user's tests A, B and C did with the tile's pack not loaded).

Keys are unique: a `map_info.xml` map whose folder name is already a battle's key is **not added** (`FUN_110e01c0` looks the key up
first). So a `battles_tables` row of the same key wins over the folder, with its own `release` / `singleplayer` values.

Why the editor's maps did not show (proven from the pack's contents and the rules above; the exports of a trial To mod pack that wrote
custom battle maps, not kept: branch `tile-export-test-battle-old`):

- The first export wrote `battles_tables` rows copied from `Flat_Map`, whose `release` is `false` (every vanilla row in Attila has
  `release` false): rule 2 hides them.
- Its later `map_info.xml` folder `wce_dragonstone_help` has the key of that stale row (still in `wce_tiles.pack`:
  `db/battles_tables/wce_tile_battle_assembly_kit_dragonstone_help_battlefield`, `release` false), so the folder never became a record and
  the row stayed hidden. Test C (a folder with a new key) has no such row and is listed.

What an export should write (inferred from the rules; the map_info form is the one seen listed in game, test C; the trial wrote the
first form, refused a key of a loaded `battles_tables` row, and took its first version's rows out of the pack on every export):

- the `map_info.xml` folder with `battle.xml`, its key (the folder's name) not a key of any loaded `battles_tables` row, and no
  `battles_tables` row of its own (take out the first version's `db/battles_tables/wce_tile_*` and `text/db/wce_tile_*.loc` files); or
- a `battles_tables` row with `release` = true and `singleplayer` = true (and `multiplayer` for multiplayer), its type one the setup
  offers, plus the loc entries `battles_localised_name_<key>` and `battles_description_<key>` (a row without them is dropped,
  `FUN_110f3b90`); its `specification` a battle map folder or a battle XML.

## The packs

Each generic pack ships the tile (`terrain/tiles/battle/...` and `_ak_bf_tile_database`) and one battle map folder,
`terrain/battles/<map>/`: `map_info.xml`, `<map>.xml` (a battle XML whose `battle_map_definition` names the tile alone), and the map's built
files (`tile_map.index`, `tile_map.tiles`, `terrain.tile_list`, `lf_height_map.dds` / `.data`, `lf_sea_height_map.dds`, `locations.blm`
and its masks). No db tables, no loc. The game's own packs have no `map_info.xml`: their custom battles come from `battles_tables` and the
campaign map.

## map_info.xml (proven)

- `FUN_10fbba20` lists every `map_info.xml` the packs have and takes the folder between the path's last two `\` as the map's name; for
  each, `FUN_10fbc090` reads the folder's `map_info.xml` (root `map_info`):
  - `display_name`, `description`, `author`: text;
  - `type`: **required**, one of `land` (0), `siege` (1), `naval` (2); a missing or other value drops the map;
  - `historical`, `large_settlement`, `has_15m_walls`: `true` / `1`; `team_size_1`, `team_size_2` (0 becomes 1); `defender_funds_ratio`
    (a negative value becomes 0);
  - `icon.tga` in the folder, if there is one, is the map's icon;
  - the map's battle: `<folder>\battle.xml` when the folder has one, else the folder itself (`<folder>/`, a battle map: its tile map).
- `FUN_10fb4490` registers them: `FUN_10fb39b0` turns the type into a battle type (`land` -> `classic`, `siege` -> `siege`, `naval` ->
  `naval`; `historical` makes any of them `napoleon_historic`) and `FUN_110e01c0` adds a battle record, unless the battles already have
  that key. The record: `release` = 1, `singleplayer` = 1, `multiplayer` = (the type compared with `napoleon_historic`, `FUN_100e0b90`;
  its sense not checked), `+0x94` = 1 (a user map), the onscreen type name from the loc `battle_types_onscreen_<type>`.
- TEd's exports load as built battle maps (their `<map>.xml` is not the name the reader looks for). A `battle.xml` naming the tile alone
  needs no built map files (test C was listed with only `map_info.xml` and `battle.xml`; selecting it crashed only because its tile's pack
  was not loaded).

## battles_tables (proven)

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

## The custom battle list (proven)

- `FUN_113d32a0` fills the setup's map `list_box`: every battle record passing `FUN_113d3110`, then the campaign map's entries of the
  chosen type (table `FUN_10e23090`). The list marks user maps (`+0x94`) with their own icon.
- `FUN_113d3110(list, record)`: listed when `+0x95` is not 1 and the record's type equals the list's (`list+0x5c`) and (`release` or
  `list+0x68`) and, by the list's mode `list+0x6c`: 2 -> `singleplayer`, 1 -> `multiplayer`. Mode 0 lists `napoleon_historic` user maps.
- No check of the tile, the battle XML, the map's files, key buildings, walls, large settlement or team sizes.
- Elsewhere: `FUN_113019d0` picks a type's default map with the same type / release / mode checks; `FUN_11304220` (multiplayer
  matchmaking) also needs `matchmaking` and team sizes; the debug frontend (`FUN_11252800`, `FUN_11251420`) only release and multiplayer.
- The battle setup's map source (`FUN_11591a10`): 5 a user map (`+0x94`), 1 a battles row, 7 a campaign map position.

## Open

- Seen in game (2026-12-05): selecting a map with a `battle.xml` crashes the setup screen, its tile loaded or not (tests B, C and the
  editor's `wce_dragonstone_help`; a built map folder without one, test A, does not). The crash (dump of 12:09): a null read at
  `FUN_101c3b50` (`[ecx+0x14]`) on a worker thread, under `FUN_117cd110` (a battle terrain made by `FUN_10da9430`, the setup's map
  preview). So a custom battle map needs the built map files (as TEd's exports), not a `battle.xml`; the trial's maps (`battle.xml`
  only) listed but crashed. Not traced further: what in the preview's terrain build the `battle.xml` path leaves null.
- Inferred, not traced: that `battles_tables` are loaded before the `map_info.xml` scan (the observed hiding needs it), and the sense of the
  `multiplayer` comparison in `FUN_110e01c0`.
