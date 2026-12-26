# Tile tool: Shores, lakes, coast and waterfalls

## A river's shore by its points

(`river_point_shores.rs`, `wce_tile::shores::ShoreStretch`): a selected river point's *Shore at this point* rows give it its own reeds,
stones, shore decals, bed decals and cliffs (each *as the river* by default, the river's value shown; with the Inspector's *all points*
ticked, every point's; the river's attribute names on the point), from halfway to the point before to halfway to the one after, blended
over 10 m into its neighbours'. The river's *Shore variation* (its Shores; `wce_shore_var_cliffs`, `wce_shore_var_amounts`,
`wce_shore_var_seed`: 15 %, 30 % and the river's id by default) gives its points values of their own by a seed: a point starts a run of
two or three points (not its ends, a point between runs) unlike the river's own cliffs there by the first chance (where the river has
none, a cliff on the outer bank of the run's middle bend, a side by the seed where it runs straight; where it has one, a break in it:
at 0 % the river's cliffs stand as they are), and each of its amounts but the rapids goes a step up or down from the river's by the
second; its two chances and its seed draw them again as they change (when a slider's drag ends), as do *Randomize shore* and the reroll
button (another seed), in place of those it gave before; *Reset variation* takes them away; a point's values set by hand are kept by
both (the variation's are marked `wce_shore_random`, shown *(varied)*). One undo entry each. `river_shore <point>|all
reeds|stones|decals|bed_decals|rapids <amount>|river`, `river_shore_random <cliff %> <amount %> <seed> | reset | list`.

## Rapids

(a river's Shores, *rapids*, `wce_shore_rapids`, none by default; a point's own too): every 8 m along the river, by its amount and a
coarse noise (so that they gather in stretches), now and then a rock or a clump of two to four out on its water (6 m off its drawn
edges), each sunk to stand 0.6 to 2 m out of the water (the table's `rapids`, `{ key, top }`: Attila's `rock_01_med`, `rock_01_large`,
`rock_02_med`, `rock01_wall` and how tall each stands over its origin), turned by the seed, with the battle water splash (`splash`) on
its upstream side; none within 12 m of a ford's ends, nor under a bridge.

## Lakes

(step 5, `lakes.rs`; the Create panel's *Lake*, drawn as a closed outline): the kit's way, one `water_plane` model
(`SIMPLE_MESH_INSTANCE`) freeform at the water and scaled over the outline's rectangle and 8 m round it (the model's bounds measured: x
-0.414 .. 0.909, z -0.632 .. 1.485, not centred), its water 0.25 m under the outline's lowest ground; the outline kept on it
(`wce_lake_outline`). It can be painted too: the area brush's *Paint* while a lake is drawn makes one from the stroke, and *Paint its
shape* on a selected lake grows or cuts it (its outline rounded off, its plane following it, its water where it was; a lake cut in two
becomes two). Its Inspector's *Lake*: the water's height, and *apply height patch* (`wce_lake_ground`, on for a new lake): its own
height layer digs its basin, *basin depth* (`wce_lake_basin`, 2 m for a new lake) under the water inside the outline (sides at 30°,
only digging), and raises the ground under the water outside the outline to 0.25 m over it, over its plane and fading over 12 m past
it, so that the water stays inside; its basin and a bank round it take the bed texture, and the ground under its water (within its
plane, where the ground is lower than the water) the water ground types as a river's, by depth: *deep water* from 3 of the game's
units, *shallow water* under that, none on dry ground under the plane (the kit's lakes have none: units crossed them at full speed, as
grass); off, the ground as it is. The Problems report a lake whose water stands over ground past its outline (*Lower to its shore*).

## Shores

(step 10, `wce_tile::shores`, `shores.rs`; what they are made of, the reeds, lilies, stones, rocks, mounds, decals and the ford splash,
is the table `tables/<game>/shores.toml`, with `shores_<anything>.toml` files over it as the road fences have: a mod_key, a list there
replacing the shipped one whole, read on each tile opening; Rome 2's its own, checked against its packs (its stones, bank stones and
decals; no mounds: `bank_rocks` and `bank_mounds` may be empty; in Rome 2 the reeds and lilies stay in the editor, its exports carrying
the packed tree lists), Thrones of Britannia's Attila's, unchecked; the Inspector's *Shores* on a river or a lake, `wce_shores`, on for
the ones the editor makes): reed beds where a smooth noise along the shore is high (dense inside, thinning at their edge, gaps between;
each bed mostly one of Attila's vanilla bulrush, calamus or marsh plants), in the shallows up to 0.8 m deep and on the wet bank up to
2.5 m from the water; a few water lilies (freeform, on the water) further out; small stones in runs along the waterline (where the
ground is within 0.35 m of the water) and now and then a small boulder on the bank. *Reeds* and *stones*: none, few, some or thick, how
much of the shore they take (`wce_shore_reeds`, `wce_shore_stones`). A ford's ends (the curved ends of its walkable stretch) are lined
across the river with small stones (half a metre to a metre), gaps here and there, so that it shows where it is, and splash
(`enviro_vfx_watersplashes`, Attila's battle water splash, every 8 m across, on the water; *ford splashes*, `wce_ford_splashes`),
whether or not the river has a shore (its terrain patch on); the ford itself, bank to bank, and its banks half its length past its ends
(6 m at least: its shallow ramp) are kept clear of stones (its end lines reach three quarters of the way to its sides), where units
step on and off it; reed clumps stand on a ford too, few, its crossing kept open. Along a river's banks (not by its fords): *shore
decals*, rocks from the waterline (where the ground meets the water) up the bank, not by its fords, near continuous along it under the
reeds and stones (none where no waterline is found: the ground not under the water first, as with the river's terrain patch off) (found
from the heights: the bank's profile meets it short of the ribbon's edge; `global_terrain_rocks_04/01/03`, `beachrocks01`: the kit's
most used; not `mud_stone01` or `stones1`, whose normal maps hold y where the decal shader does not read it, so they were lit from one
side whole, dark or bright by their turn; 5 to 8 m, `wce_shore_decals`), and *bed decals*, mud and dirt from the waterline into the
water, where it is shallowest, and over each ford's floor, where the bed shows most, in clumps of three to six overlapping decals of
their own sizes and turns (not squares scattered) (`global_terrain_mud_01/02`, `dirt_1/2`, 3 to 6 m, `wce_bed_decals`; the river's
water shader hides a bed a metre deep, so they show faintly); the two meet at the waterline; their boxes 10 m tall, centred on the
ground, and rarely a long flat rock (`rock_flat`) or a low ground mound (`global_ground_pathborder`) laid along the bank (with the
*stones*). A river with its terrain patch on gets vanilla's AI hints in an export (layer `WCE rivers`; drawn in orange with the
polygons): an `AIH_RIVER_EDGE` along each bank at the water's edge, an `AIH_BRIDGE_CROSSING` over each ford (docs/plans/rivers.md, AI
hints) and a go region over each ford from bank to bank and 8 m onto them, 2 m inside its ends (green), so that the game's generated
no-go regions (its steep banks, its water) leave the crossing open. Kept off buildings and roads, each place's from a seed of the
river's (so an edit elsewhere leaves them be). Under a bridge over the water nothing of the shore's that would poke through its deck
stands: its reeds, lilies, stones, rocks and mounds are taken away under a kit bridge's footprint (a `bridge` building's model bounds,
turned and scaled) and under a road bridge's deck (its line and width), 2 m round each (`wce_tile::shores::Cover`); its decals and a
ford's splashes stay. Bridges are not kept off as the other buildings are (a circle as wide as the building), which bared the banks far
up and down the river; the shore is made again when a bridge's model loads or a road's bridge is made. Made again off the editor's
thread when the water or the ground changes (not during a drag), drawn locked, written at export in a layer `WCE shores`, with
vegetation exclusion polygons round the reeds (`wce_tile::vegetation::cover_polygons`: a convex outline per 12 m square of reeds, 1.5 m
past them): BOB keeps a placed plant only inside one, so without them no reed reached the game. `shores` makes them now and logs their
counts. `water_planes` logs the tile's planes.

## Shore biomes

([plans/shore_biomes.md](../../plans/shore_biomes.md)): a shore is a biome laid along a water's edge (`wce_tile::layers`: `lay`, one
generator for the biome areas and the shores; a biome's `layers`, grid layers sharing the shore's places, the first that lays taking
one, and edge layers walked along the bank; the rivers' fords, cliff banks, rapids and waterfalls still their own code after them). The
built-in ones are made from `shores.toml`: *River shore*, *Lake shore*, *Lake beach* and the coasts' *Sandy beach*, *Rocky coast*,
*Shingle beach*, *Marsh coast*. A river's or a lake's Shores section picks its *shore biome* (`wce_shore_biome`; missing: its kind's),
its amount rows scaling the biome's layers by group. In the biomes window shore biomes are marked with waves; for one, *Give the
selected water this shore* takes the place of Draw and Paint (a changed one becomes the tile's copy, in `biomes.wce`), and its Advanced
view edits the layers (keys, amount group, density, zone from the edge, depth and height over the water, sizes, clumps, spacing,
the ground's slope it lays on as a soft range in degrees, `slope` / `slope_fade`; an edge layer's chance, offset and size) and the
texture band, whose rules hold within that band of each water with it (`AreaMask::water`). Each water and each biome area is one part of `tile_document/generated.rs`: made again off the editor's thread
only when its own inputs change (its line, widths, fords, cliffs, settings and seed, the heights within 24 m, the buildings, bridges
and roads near it, the table). `biomes window [simple | advanced] [preset]`.

Shore buildings (stones, bank rocks, mounds, the coasts' rocks and shingle, and the water's own: ford stones, rapids, a waterfall's
rocks, cliff banks' and waterfalls' end rocks) take their sizes with the game's *Enable non-vanilla features* setting, as a biome's
rocks ([biomes_and_area_brush.md](biomes_and_area_brush.md)): a building layer's size range (its *Sizes* row; the built-in shores'
stones 0.8 to 1.3, bank stones 0.8 to 1.4, bank rocks 0.85 to 1.25, mounds 0.8 to 1.3, the coasts' rocks as they were), and the
advanced view's *River features* rows for the water's own (`ford_stone_scale`, `rapids_scale`, `falls_rock_scale`, `end_rock_scale` on
the `<BIOME>`, 1 by default and then not written; also `biomes set`). A rapids' or a falls' rock keeps its top where it was; a size
moves nothing. Without the setting the size rows of building layers and the River features rows are hidden and every shore building is
at scale 1 (`shores::at_model_size`; the biome keeps its sizes). Cliff bank pieces always stay at 1 (they are fitted to one another).

## A lake's shore

its banks walked round its outline, the water on their right, so it takes the rivers' edge layers too (shore decals over the waterline,
bed decal clumps, bank rocks and mounds). *Lake shore*: bigger reed beds to 1 m deep, lily patches out to 2.5 m, fewer stones; *Lake
beach*: fewer reeds, a wide band of stones along the waterline, twice the decals, sand 8 m up. Its basin's side goes on up out of the
water at its slope, higher land cut down to it and eased back over 12 m, lower ground raised to the rim.

## A lake's cliff banks

(its Inspector's *Cliff banks*, `wce_lake_cliffs`, with its height patch: none, *steep*: where the ground 12 m out stands 3 m or more
over the water, *all round*, or *painted*): the ground raised behind and the river's cliff pieces and end rocks along them, as a
river's. *Paint cliffs* (a lake alone selected) turns the area brush into a cliff brush: a drag along the shore makes it a cliff,
Ctrl + drag takes it off (`wce_lake_cliff_marks`, places on the shore every 2 m, kept when the outline is edited; shown as orange
posts; one undo entry a stroke); the first stroke starts from the cliffs there were. Bridges and buildings do not break a lake's cliffs
yet. `lake_cliff_brush on|off|add|erase`.

## Sea coast

(`tile_document/coast.rs`, `wce_tile::coast`): on a tile of the sea's sets (`sea`, `sea_coast`, `sea_coast_landing`, `river_mouth`),
the Tile panel's *Sea coast* section lays a shore biome along the coastline: the ground's 0 m contour traced every metre over the tile
(not its border; the sea is ground 5 cm or more under 0 m, so land edges brought down to 0 m by the game's heights are no coast),
traced again when the heights change. Coast shore on or off (a landing tile starts with *Sandy beach*, the others with *Rocky coast*),
its biome, *Rocks*, *Decals*, *Dirt* and *Plants*, its seed (*New*), kept in `biomes.wce` (`<COAST>`), one undo entry a change. The
presets follow the kit's coast tiles: beach decals along the coast under the water, rocks in clusters some 30 m apart, sand up the
beach. The coast stops at the tile's edge. `coast [off | <biome> [seed n] [rocks|decals|dirt|plants amount]]` (with no words: its
lines).

## Waterfalls

(`river_falls.rs`, `wce_tile::shores::falls_pieces`): a river point's *Waterfall at this point* (its drop in metres, `wce_falls`; 0:
none; set when the drag ends, one undo entry, the river's terrain patch turned on): the water comes to the point at its height and
leaves it that much lower towards the river's last point (the game's water runs from its first point to its last whatever their
heights: the arrows; *Reverse river* first on a river drawn uphill). The river stays one element and one file: the game's river file is
a spline a segment, and the segment after the point starts at its foot. Its bed digs a plunge pool past the foot (as wide as the water
or the drop, half the drop deeper than the bed, 4 m at most); *Make downhill*, on a river with a waterfall, walks its points in order
and keeps each drop. The shore lays, whether on or off: its curtains across the lip (`falls`: `campaign_vfx_waterfall`, scaled 1 + drop
/ 4 between 1.5 and 3, one every 1.1 m a unit of scale, turned to fall downstream), rocks across the lip breaking the curtain (spread
evenly, a place every 6.5 m three in four taken, the curtain cut 2.8 m either side), splashes in two rows in the pool (`falls_splash`),
mist over it (`falls_mist`), rocks at the foot with a splash each (`falls_rock_splash`), white water past the pool (the fords' splash),
a rock at each end of the lip and either side of the pool; its reeds and stones cleared round it, no effect on a bank over its water.
Bridges over a waterfall are not looked at. `river_falls [<point> <drop>]` (with no words: the river's waterfalls), `river_reverse`.
