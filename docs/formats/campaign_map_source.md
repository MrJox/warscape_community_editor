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
| `hlp_data.esf` | `ai_ways` | the areas that are as they were keep the game's; the others by its rules, below |

The movement costs are the db's: `campaign_ground_types` and the campaign's last row of `campaign_map_roads` (`hlp_data.esf`: its first
level, the lowest `threshold`).

## A map without its source

No game or mod ships `map.hex`. `import` reads all but two things from `map_data.esf`; `import_routes` reads the restriction
levels from `pathfinding.ppd`, and the trade routes from `trade_routes.ptd`, whose curves are followed back to the hexes they were
fitted to. A few stretches (about 1 in 50) can't be, and take the nearest hexes.

`game_files::GameMap` opens a map this way and writes a changed one's files. Lines of borders and trade routes that the change left alone
keep the game's own bytes; `rebuild` finds them by building the map before the change too.

## Regions made and gone

`founding` puts a region with its town on the map and takes one off it. A new one is the last of the land regions, so the seas' numbers
go up by one; everything made from the hexes goes by the regions' names, so what is far from the change still keeps the game's bytes.
The lookup images give it a free colour of their palette, the one its row in the db's `regions` has.

In the db a region has a row in `regions` (its colour) and `region_to_province_junctions`; one with a settlement also in
`campaign_map_settlements` and `region_religions`. `campaign_map_regions` has exactly the regions of a map for every map but
`main_attila_map`, which has no rows. The game's tables have rows of regions no map has, but for `campaign_map_regions` and provinces,
whose regions are all on one map: a region that is gone loses its rows in those two. A map several campaigns share (`main_attila_map`:
the prologue too) changes for all of them, while only the edited campaign's startpos is made again.

## `hlp_data.esf`

`CAI_HLP_ROOT/CAI_HIGH_LEVEL_PATHFINDER`: the AI's ways between the regions' areas and the regions' distances, found by the engine's own
pathfinder. From the symbolised Linux build:

- `CAI_HIGH_LEVEL_PATHFINDER::load_hlp_data` reads it only while a campaign is made from the db's tables, that is, while a startpos is
  built (`CAI_INTERFACE`'s constructor, `standard_startup_process`, `do_real_world_get`). A startpos holds a copy of the record, and
  that copy is what a campaign plays with. So a file the game can't read is not made again in play: the startpos needs a right one.
- `reprocess_hlp_data` makes it again when the file is refused, or for the CLI command `cai_process_map_data`:
  `CAI_REGION_BORDER_ANALYSER::determine_region_transitions`, then `compute_distances`.
- A file made for another map isn't noticed: the check for it (`it_s_going_to_be_okay`) has no callers.

The record is one flat list, whose fields the head of `ai_ways` names. After the nodes come three region by region tables that the game
fills in when it loads the file; they are kept as they are.

The rules, as the engine applies them and `ai_ways` follows them:

- **Nodes:** the areas of kinds land (0), bridge (3) and sea (4), in the regions' order and the areas'. A node stands at the settlement
  when that is in the area, else at the area's centre. Its body is the area's walking group in `map_data.esf`.
- **Borders:** a flood from the node over its area, and over the areas without a node (beaches, cliffs) whatever region they are of.
  The first hexes it comes to of other nodes' areas are the border on their side.
- **First crossing** of two areas: on the cheapest way between the two nodes, the last hex of the border on one side and the first on
  the other. Border hexes less than 10 from it are dropped.
- **More crossings**, while there are border hexes left: the last of them (by column, then row; the second area's side first) and all
  that touch it, on both sides, make a stretch. The hexes left nearest its mean position, one of each side, are the next crossing, if
  they are less than twice as far apart as each is from the nearest hex of the whole border opposite; then those near it are dropped
  too. If not, only the hex the stretch began at is.
- **Costs:** the cheapest way from hex to hex by the ground's costs; a road's first level along roads; 500 over a bridge; nothing
  within a town; boarding away from a port has a price of its own (3200 in `main_attila_map`, 1400 in `rom_third_age_map`), which is
  taken from the file, as most of its crossings from land to sea have it. Between a node's crossings, over the area alone and round its
  town.
- **Flags:** whether the two areas are of different kinds; and, for those, whether the way goes through a town.

`map_source_check ways` makes all the nodes of the four maps anew and compares. The nodes, their places and bodies are the same. The
crossings are as many within 2%, 86% to 90% of them within 5 hexes of the game's and 13% to 25% on the very same hexes: the engine's
choice between ways that cost the same is not known, and each crossing moves those after it. The costs between crossings on the same
hexes are the same in 58% to 99.9%, and within a tenth in 81% to all.

So only what a change touches is made this way (`ai_ways::rebuild`): the nodes of changed areas, and their neighbours' crossings to
them. Everything between two areas that have the same hexes stays the game's, number for number, wherever the regions' numbers go.
Moved towns move their nodes; moved roads change nothing.
