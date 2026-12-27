# A campaign map's source and the files made from it (Attila)

`wce_terrain_io::attila::map_source` holds a campaign map as `map.hex`, the hexes the Assembly Kit's map editor and CAIME paint, and
makes the files of `campaign_maps/<map>/` that follow from them. It is ported from CAIME (see `THIRD_PARTY.md`); the rules are in the
modules' headers. `map_source_check` compares all of it with the game's files, on `main_attila_map`, `cha_attila_map`,
`bel_attila_map` and The Dawnless Days' `rom_third_age_map`.

## What makes what

| File | Module | Against the game's |
| --- | --- | --- |
| `map_data.esf` | `map_data`, `areas`, `settlements` | the same bytes |
| `pathfinding.ppd` | `pathfinding`, `connectivity`, `movement_costs`, `road_segments` | the same bytes but for the bridges' order |
| `trade_routes.ptd` | `trade_curves`, `trade_network` | the same stretches and routes; the land routes' rows, which the game's repeats, once each |
| `display/borders/borders.pbd` | `border_lines` | 98.6% to 99.9% of the lines; the rest end a hex earlier in the game's |
| `*_lookup.tga`, `*_lookup_minimap.tga` | `lookup` | drawn by hand: only the changed hexes' pixels are painted again |
| `hlp_data.esf` | `game_files` | left to the game, below |

The movement costs are the db's: `campaign_ground_types` and the campaign's last row of `campaign_map_roads`.

## A map without its source

No game or mod ships `map.hex`. `import` reads all but two things from `map_data.esf`; `import_routes` reads the restriction
levels from `pathfinding.ppd`, and the trade routes from `trade_routes.ptd`, whose curves are followed back to the hexes they were
fitted to. A few stretches (about 1 in 50) can't be, and take the nearest hexes.

`game_files::GameMap` opens a map this way and writes a changed one's files. Lines of borders and trade routes that the change left alone
keep the game's own bytes; `rebuild` finds them by building the map before the change too.

## `hlp_data.esf`

`CAI_HLP_ROOT/CAI_HIGH_LEVEL_PATHFINDER`: the AI's ways between the regions' areas and the regions' distances, found by the engine's own
pathfinder. From the symbolised Linux build:

- `CAI_HIGH_LEVEL_PATHFINDER::load_hlp_data` reads it when a campaign starts. If that fails it calls `reprocess_hlp_data`, which works
  it all out from the map and writes the file under the working directory.
- A file made for another map isn't noticed: the check for it (`it_s_going_to_be_okay`) has no callers. So the old file can't stay.
- An ESF with an empty root is not safe: the loader reserves a count it failed to read. A file whose first four bytes aren't an ESF's
  (0xABCA, 0xABCD, 0xABCE, 0xABCF) is refused before anything else is read.

So a changed map ships an `hlp_data.esf` of a line of text. **Not tried in the game yet**: that the Windows build does the same, and how
long the first load takes.
