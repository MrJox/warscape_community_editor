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
| `hlp_data.esf` | | the game's is kept, below |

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

- `CAI_HIGH_LEVEL_PATHFINDER::load_hlp_data` reads it only while a campaign is made from the db's tables, that is, while a startpos is
  built (`CAI_INTERFACE`'s constructor, `standard_startup_process`, `do_real_world_get`). A startpos holds a copy of the record, and
  that copy is what a campaign plays with. So a file the game can't read is not made again in play: the startpos needs a right one.
- `reprocess_hlp_data` makes it again when the file is refused, or for the CLI command `cai_process_map_data`:
  `CAI_REGION_BORDER_ANALYSER::determine_region_transitions`, then `compute_distances`.
- A file made for another map isn't noticed: the check for it (`it_s_going_to_be_okay`) has no callers.

How the engine makes it: a node per walkable area of a region, at the settlement's position when it is in the area, else at the area's
central cell. A flood over the area's hexes finds the stretches of border with each neighbour area. Each stretch gets a transition
point, where the way between the two nodes crosses it. The costs between an area's transition points are the cheapest ways over the
area alone, round its settlements.

Moving towns, slots, ports or roads leaves the areas and their borders as they are, so the game's file is kept.
