# Tile generator and height patches

(`wce_tile::tile_gen`, `wce_tile::height_patch`, `tile_document/tile_gen.rs`, `tile_document/height_patches.rs`;
docs/plans/tile_generator.md.) The generator makes alternative variations of the vanilla land, road and river tiles from a seed: a
meandering river in place of the kit's, an eroded landform, roads from the tile's road links, cliffs, woods where the ground would
grow them and texture rules that follow the ground. It works on the open tile, over the tile's own heights and maps, and leaves them
alone. What it makes goes in terrain layers it owns, in elements the user can edit afterwards, and in texture rules named
`Generated: ...`.

## Height patches

A `WceHeightPatch` is a closed outline that raises or lowers the ground inside it. Make one from the Create panel (Rivers & roads,
drawn) or with `height_patch <shape> <height m> <x> <z> <x> <z> <x> <z>...`. Each patch owns a height layer (`height_patch#<id>#...`)
that is made again whenever the patch moves, its points or settings change, or it is deleted or undone, as the prefabs' ground is. A
setting being dragged in the Inspector shows at once.

Its Inspector rows (`height_patch_set <attr> <value>` on the selected one):

- **Shape**:
  - *dome*: a round hill, highest at the deepest point inside the outline;
  - *ridge*: a hill along the outline's long middle, with a sharper crest;
  - *plateau*: sides rising to a flat top;
  - *escarpment*: a plateau steep on the side it faces and six times as gentle behind;
  - *basin*: a plateau going down.
- **Height (m)**: how high it rises over the ground under it, or how deep a basin goes. Metres as the editor shows them; the height
  map gets twice that in the game's units.
- **Sides**: smooth, steep (straight: the height over the side width) or terraced (three steps).
- **Side width (m)**: a plateau's, an escarpment's face's, a basin's. Narrower is steeper; past 30 degrees units can't climb it.
- **Face direction (deg)**: which way an escarpment's face looks (0 along x, 90 along z).
- **Roughness**: how far its foot wanders inward and how much its top is ruffled, 0 to 1. The foot never leaves the outline, so the
  outline is the patch's base.
- **Seed**: the roughness's pattern.

Patch layers and the generator's layers go **under** the user's height layers (`terrain_layers::UNDER_OWNERS`). Hand paint, roads and
rivers are laid over them. `height_patches` lists their layers. Save for Assembly Kit writes a patch as the heights it makes; TEd never
sees the element.

## Profiles

A profile says which tile sets it is for, how far a generated variation's heights span, and the stages in order with their settings.
The profiles are in `tables/<game>/tile_gen.toml`, a table in files ([saving_and_launch.md](saving_and_launch.md), "Tables in
files"); a `tile_gen_<anything>.toml` beside it replaces a profile of the same name or adds one.

- **`tile_sets`**: name patterns (`*` for any run of letters) matched against the entry's `tile_set`; without an entry, the folder
  above its size folders. A tile gets the first profile that matches, so the narrower patterns come first. The shipped ones are
  `rivers_shallow` (`river_shallow`, `river_start_shallow`, `river_mouth_shallow`), `rivers` (`river`, `river_crossing`, `river_ford`,
  `river_start`, `river_mouth`), `roads_mountain` (`roads_mountain`), `roads` (`roads`, `roads_stone`, `roads_eastern`, `roads_nordic`,
  `roads_sassanid`, `roads_western`; not `roads_ambush`), `rugged` (`*rugged*`, `*mountain*`), `rolling` (`*rolling*`, `*hills*`),
  `plains` (`*plains*`, `*steppe*`, `*farm*`, `*desert*`) and `forest` (`*forest*`, `*wood*`).
- **`relief`**: the span of the variation's heights, from and to, in the game's units: the unit of an entry's `scale` and of the height
  map. The editor shows half of that as metres. The shipped ranges: rivers_shallow 20 to 45, rivers 25 to 55, roads 30 to 60, plains 30
  to 50, forest 40 to 70, rolling 50 to 80, roads_mountain 60 to 100, rugged 70 to 120, all under `middle_men_port_a`'s 134.
- **`[[profile.stage]]`**: `kind` is a stage's name and the rest are its settings. `id` names it in the record when a profile has
  two stages of one kind.

## Stages

Each stage reads the tile's grid, its heights so far (the tile's own plus the earlier stages'), and the claims: a 2 m raster of what
each place is for. Before the first stage, the editor claims:

- the 64 m band along the edges, for the neighbours;
- on a masked tile (its entry's `mask`), the cells outside the mask, which are the neighbours' ground, and the 64 m band round them:
  the tile's edge runs round its mask, for the landform's fade, the woods' thinning and the roads' routes alike;
- the tile's water, wherever a river's, a lake's or the sea's surface is over the ground;
- its roads, procedural or the kit's road splines;
- its buildings.

It also passes the tile's road links (`Tile::road_link_points`), where its roads must leave it, its river links (each with its water
level and width) and its kit rivers' lines: the kit's `SplineRiverInstance`s, and those a river stage took off before. A stage also
gets its own seed, drawn from the tile's seed, its id and how many times it was rerolled. It returns a height layer to add, height
patches, roads, biome areas and buildings to make, texture rules, the kit's painted road to take off, and the places it claimed. The
same seed and record always give the same tile.

- **`rivers`**: a river tile's kit river replaced by a meandering one between the same ends. It runs first, so the stages after keep
  off its water. Each kit river gives one new river: an end within 64 m of a river link is that link's (square to the edge, 50 m
  straight in, at the link's water level and width), and an end inside the tile (a start's spring, a mouth's sea) stays where the kit
  has it. On a Y tile, a river whose end is within 10 m of another's water is made after it and ends on the new river. Between its ends
  the line meanders by `meander`; its corners are cut and its bends eased until each turns on at least 1.5 times its half width, so the
  inner bank never folds. Its points are 25 m apart, its width `width` varied by `width_variation` along it and blended to the links'
  over 60 m.
  - The ground: the kit river's old bed, to `fill_reach` metres past its water (12), is filled from its banks (from the ground without
    the kit river's own bed, which goes with it); the new river's valley floor lies `floor` metres (1) over its water out to `bank`
    metres past it (8), and the ground beyond is lowered towards it out to `valley` metres, never raised. Both fade out over the edge
    band, so the kit's ground stays at the links. The river's own bed is cut as any drawn river's is ([rivers.md](rivers.md)), at the
    stage's water at every point (an end inside the tile included).
  - The kit's bed paint (`paint`: blend channels 0 and 12 on the vanilla sets) within `paint_reach` metres (6) of the kit river and
    its water ground types are taken off, in a terrain layer owned `tile_gen#rivers` under everything else.
  - The shore: a shore biome (`shore_biome`, weights by name) with its reeds and stones (`reeds`, `stones`: weights by `none`, `few`,
    `some`, `thick`), a cliff bank on the outer side of the sharpest bend with a chance of `cliff_bank`, and on a tile with no road
    link a ford near the middle of the first river, `ford_length` metres long. A road over the river gets its ford or bridge from
    the roads stage, as any road does.
  - The kit river comes off the tile with the elements within 15 m of its water (buildings such as bridges, vegetation, AI hint and
    no-go polygons, decals, particle emitters, vegetation exclusion polygons). They are kept in the record, and **Remove**, an undo, or
    a profile with no `rivers` stage puts them back, each in its layer (at its end). The new river is a `SplineRiverInstance` named
    `River <n>` in the `Generated` layer, marked with its stage.
  - A tile with no kit river is left as it is: the vanilla `river_mouth` 2x2 tiles (river carved and painted, no river element) and
    the big `river_start` tiles (meshes only).
  - Shipped: `rivers` 30 to 45 m wide, cliff banks 0.3 to 0.6; `rivers_shallow` 22 to 35 m, 0.1 to 0.3. Both go on with a landform
    (`water_fade` 70), roads, woods and texture rules; `rivers` also has cliffs.
- **`landform`**: the ground as one landscape. A field of domain-warped fractal noise mixed with ridged noise (crests and the valleys
  between them) is faded into the tile's own ground over a wide edge band whose width a noise bends, so the land edges still meet the
  neighbours without a straight rim, and over `water_fade` metres from the tile's water. It is scaled to a span drawn from the
  profile's `relief`, then eroded: water droplets run downhill cutting gullies and laying soft feet, fans and floors, and a talus pass
  lets ground steeper than `talus` slide. It is scaled again after the erosion, which wears the crests down, but never so far that its
  slopes (all but the steepest 1 %) pass `talus`: the span gives way (the summary says "lower, to keep its slopes under the talus").
  Its settings, each a range drawn by the seed or one number:
  - `scale`: the largest landforms, in metres.
  - `warp`: how much they bend and run together.
  - `ridges`: 0 to 1, the share of ridged noise.
  - `sharpness`: over 1 opens the low ground and gathers the high ground into hills.
  - `below`: the share of the ground inside the edge band that lies under the edges' level, as hollows and valleys; the edges sit
    among the heights, so the middle neither rises from them all round nor sinks.
  - `edge_band`: in metres; 0.15 of the tile by default, at least 64. `edge_warp`: 0 to 1 (0.4), how much a noise bends it.
  - `water_fade`: in metres (60).
  - `droplets`: water erosion, droplets per cell of a 2 m grid; 0 for none.
  - `talus`: the steepest slope loose ground holds, in degrees; 90 for no talus pass.
  - `share`: the share of the drawn relief it spans (1).
- **`cliffs`**: escarpments cut into the ground along its contours, dressed with a cliff set's pieces. From a free place a cliff walks
  both ways along the line of that place's height (straight on where the ground is flat) until it has its drawn `length` or meets the
  edge band (`keep`, 40 m past it), the tile's water, roads or buildings (`clearance`, 20 m) or another cliff (`apart`, 60 m); the
  walked line is smoothed and cut where it bends more than 75 degrees from its middle's heading. Its high side is the side the ground
  climbs to. The ground is cut into a step there: a `drop` (the game's units, from and to) that dies away over `taper` (0.15) of the
  length at each end, each end ramp at least 1.1 m long per unit of drop. `low` (0.2) of the drop is cut below the line, fading back
  over `front` metres (60), and the rest is raised behind it, flat for `hold` metres (8), then back to the ground over `back` (70).
  Where the pieces cover the face, its ground is stairs: a riser for each row of pieces, steep but less than their rock faces (so it
  stays behind them; at least 2 m wide, as the height map holds a metre a pixel), and a ledge `ledge` metres deep (2) under the row's
  flat top. Where the drop is too low for a piece (towards the ends) the face is a plain slope `face` metres wide (6), blending into
  the stairs. The step reads the line's drop as a smooth mean of its points' drops, so a bending line leaves no wall in the ground.
  - The pieces have no collision; the step's slope is what stops units.
  - The pieces go along the line as Thrones of Britannia lays them: `spacing` metres apart (7.5 to 8.5), overlapping, their faces to
    the low side, turned up to `turn` degrees (8) and tilted by `tilt` (2 to 6). Each riser gets a row of them: the lowest piece whose
    face reaches the riser, its face a little in front of the riser's foot and its flat top a little over the ledge behind it. Up to 4
    rows, each about 80 % of the tallest piece's face; the rows are offset along the line so their seams don't line up.
  - Low mounds from the set's `bases` stand at the foot now and then (`bases`, a chance a place, 0.4), as do rock piles (`piles`,
    0.5). Rocks are sunk into the ground on the top and at the foot (`rocks`, 0.8), and a pillar stands in front of a cliff now and
    then (`pillars`, 0.3).
  - The pieces are `BUILDING_INSTANCE`s, `MSM_FREEFORM`, in the `Generated` layer, marked with their stage. The step's face and a
    few metres either side of it are claimed, so the woods keep off.
  - The set comes from `tables/<game>/cliffs.toml` (`cliffs_<anything>.toml` over it). The stage takes the first set the game's files
    have a face piece of (by the building list of the kits and packs, or the piece's model in the packs), with the pieces they have;
    `sets` names the sets a profile takes. With no building list, it takes the first set that needs nothing.
  - The shipped sets are `vik` (TDD's: the 11 to 18 m faces of TDD 1.1; TDD 1.2 ships only its bases, piles and rocks, so it isn't
    taken), `vanilla` (`attila_cliff_01..03`, about 4 m) and `vanilla_mud`. The summary names the set, what it needs, and each
    cliff's middle.
  - Shipped: `rugged` 1 to 3 cliffs (drops 24 to 36 units), `roads_mountain` 0 to 2, `rolling`, `forest` and `roads` 0 to 1;
    `plains` none.
- **`forests`**: woods where the ground would grow them, made as biome areas (`VegetationExclusionPolygonInstance` with `wce_biome`) in
  the `Generated` layer, marked with their stage. A forest field over the claims raster weighs steady slopes (`slopes`), the height
  against the ground `around` a place (`tops` for hilltops and crests, `hollows` for valley floors), a warped noise in patches of
  `patch` metres (`noise`) and a finer one that frays the edges. It is cut at the level that woods the drawn `cover`, off the tile's
  water, roads, buildings and cliffs by `clearance` and thinning out over `edge_keep` metres from the tile's edges. Pieces under
  `min_area` square metres are dropped, and each traced into a ragged outline. A hole of `min_clearing` square metres (300) or more is
  a clearing, made as a plain vegetation exclusion polygon (`Clearing <wood>.<n>`, also in the `Generated` layer); smaller holes are
  filled. `glades` (0 to 1, 0.4) opens more clearings in the bigger woods, in patches about `glade_size` metres across (45). Slopes and
  hollows count only from twice `edge_keep` in: the band the landform fades over is low and sloped against the middle, and counted
  there the woods ring the tile. One biome is drawn for the tile (`biomes`, weights by name); the tile's own copy of it is used if it
  has one, else the built-in one is taken in with an edge band of `edge` metres (12) and `edge_density` (0.35) of the trees at the
  boundary.
- **`textures`**: texture rules after the tile's own, named `Generated: ...`: rock on faces steeper than `rock_slope` degrees (mud,
  as bare earth, where the tile set has no rock), and at 0 to 1 strength `scree` under it, `silt` down the gullies where water runs,
  mud in `hollows` and drier grass on `crests`; a strength of 0 leaves the rule out. Generating again replaces them; the woods' floors
  come with their biomes.
- **`roads`**: procedural roads (`WceRoadSpline`, [roads.md](roads.md)) from the tile's road links, made as any road is (its ground,
  texture, pieces and fences, off the editor's thread). With two links or more, a road runs between the two farthest apart and each
  other link branches onto it where the branch first comes onto the road (the editor makes the T junction). Each end leaves its link
  20 m straight in, square to its edge, so it meets the neighbour's road. With one link, a road runs from it to the highest of the
  places tried about `dead_end_length` metres in; with none, a dead end like it starts from the middle of an edge, with a chance of
  `dead_end`. The way is routed over the ground (`road_route`): steep ground costs `grade_weight`, a turn of 45 degrees `turn`
  metres (20), water and buildings are kept off, and so is a masked tile's outside, whose outline costs as the edges do. Its points
  are kept 12 m apart, hairpins dropped, then moved sideways by up to `wander` metres where the grade stays within the road's
  maximum and no turn gets sharper than 50 degrees; the stretches are then cut to 30 m at most, since a road's curve is a uniform
  Catmull-Rom through its points and loops where its stretches differ much in length. Its corridor (half its width and `clearance`
  metres) is claimed, so the cliffs and woods keep off it. Settings, each a range or one value:
  - `type`: weights by road type (`dirt`, `dirt_track`, the road types' table), or one name. `width`: times the type's own width.
  - `fences`: the chance of fences on both sides; `fence_damage`: the share of them destroyed.
  - `wander` (metres), `grade_weight`, `turn` (metres), `clearance` (metres, 6).
  - `dead_end` (0 to 1, 0) and `dead_end_length` (metres, 150 to 300).
  - `paint`: the blend channels the kit's road tiles paint their road with (8 on the vanilla road sets: the third texture group's
    first, a thin line over a wider band of the second). The pixels over a fifth of those channels and `paint_reach` metres round
    them (8) take the ground around them, filled in from outside inwards; the road ground type is cleared all over. Both are
    terrain layers owned `tile_gen#roads` at the bottom of their stacks, under the texture rules and the new road's own layers.
  - Shipped: `roads` mostly dirt with a chance of fences, `roads_mountain` mostly tracks that keep to the contours (`grade_weight`
    10 to 16); `plains` and `forest` a dead-end track 3 times in 10, `rolling` 1 in 4, `rugged` 15 in 100.
- **`relief`** and **`features`**: the first generator's rolling noise and stamped height patches (domes, ridges, plateaus,
  escarpments, basins as `WceHeightPatch` elements), no longer in the shipped profiles; a profile may still list them. `relief`:
  `scale`, `warp`, `sharpness`, `below`, `edge_fade`, `water_fade`, `share`. `features`: `count`, `radius` (metres for an 8x8 tile,
  smaller tiles in proportion), `height` (game units), `rim_width`, `roughness`, `gap`, `clearance`, `shapes` and `rims` (weights by
  name).

## In the editor

**Tile > Generate tile...** shows the Generate tile panel in the Inspector:

- **Profile** and **Seed**, with a button for a new seed (the settings set are kept). Another profile starts from its own settings.
- **Relief** (the height the tile spans) and each stage's main settings: the river's meander, width and its variation, shore
  biome, reeds, stones and cliff bank; landform's hill size, ridges and erosion; the roads' type,
  width, fences and their damage, wander and how much they avoid slopes; the cliffs' count, length and height; the woods' cover and
  biome; the slope rock shows from. A choice (the woods' biome, the road type) lists the profile's names. Each shows *From seed* and
  the profile's range until it is dragged; then it holds that value (the reset button gives it back to the seed). A value set leaves
  the seed's draws as they were, so the rest of the tile does not change with it. Heights show in the editor's metres (the game's units
  over 2).
- Each stage's header has a **Reroll** button: a new seed for that stage alone.
- A change generates the tile again off the editor's thread once the controls have been still for half a second. Results laid one after
  another, with nothing else edited between, are one undo entry; a result made from a tile edited meanwhile is let go.
- **Generate** (a tile not generated yet), **Save as variation** and **Remove**. What the last run made shows below them.

**Tile > Save as variation** (also `save_as_variation`) saves the open tile as a new variation of its tile in the projects folder: the
first free name (`aa`, `ab`, ...), its height range fitted to its heights. When the projects have no entry for the tile yet, the
vanilla entry is copied whole (its colours and variations kept; their folders stay where they are) and the new variation added. The
vanilla variations are never written. The editor goes on with the new variation.

The generator lays a stage's height layer as a terrain layer owned `tile_gen#<stage>`, and its patches, woods and buildings as
elements; nothing is selected after it. The record (seed, profile, rerolls, the relief and settings set) is kept with the tile and
saved as `tile_gen.wce` beside `tile.wce`. TEd never sees the record; Save for Assembly Kit gets the heights through the composed map.

- `tile_gen <seed> [profile]` generates the open tile; with no profile named, it uses the one for its tile set. Generating again
  replaces the generator's layers and elements (rivers, patches, roads, woods, clearings, cliff pieces and rocks); their edits are
  lost then.
- `tile_gen reroll <stage>` gives one stage a new seed and makes everything again from the record. The stages not rerolled come out
  the same.
- `tile_gen seed <seed>` generates it again by another seed, its settings kept; `tile_gen set <stage> <key> <value>` sets a stage's
  setting over the profile's (a TOML value, else the words as a text, such as a biome's name; `seed`: the profile's again);
  `tile_gen relief <units>` sets the relief (`seed`: the profile's range again).
- `tile_gen wait` waits for the panel's run and lays it; `generate_panel [close]` shows or hides the panel, and
  `generate_panel profile <name>` / `generate_panel seed <seed>` change it as its controls do (generated off the editor's thread).
- `tile_gen remove` takes the generator's layers, elements, texture rules and record away, puts back the kit river and the elements
  the rivers stage took off with it, and keeps the user's own edits.
- `tile_gen profiles` lists the profiles.

Each command is one undo entry.

## Batch

**Tile > Generate variations...** makes new variations of every tile of the tile sets ticked in its dialog (each set shows how many
tiles it has and its profile; a set no profile covers can't be ticked), a count of them per tile (1 to 20). Each variation is
generated by a random seed with its tile set's profile and saved as the tile's next variation (Save as variation's rule: the variations
it has stay, the new ones take the next free names). Every variation starts from the tile's first variation whose files are in the
projects or a kit (a kit's entry can list variations the kit does not have). A 1x1 tile, a tile no profile covers and a tile whose
files are nowhere are skipped. While it runs, the dialog shows the tile, the variation and the step, with Cancel (it stops after the
step under way; what was saved stays). The open tile must have no unsaved changes; the batch leaves the last variation it made open.

The review goes to `<projects>/tile_gen_review/<date-time>/`: a PNG sheet per tile, a row per variation (labelled with its variation,
profile and seed) showing the tile from above (orthographic, the whole tile) and from low on a side, both as the game draws them, taken
once the models, trees and grass have come in; and `report.txt`, each variation's summary (as the panel shows it), the failures and the
tiles skipped and why. The report is written after each tile, so a batch stopped half way keeps what it made.

The dialog lists what the last run made, each with a button that takes it back; `tile_gen reject <tile> <variation>...` does the same
for any tile (`<tile>`: its entry's name, `<set>_<name>`). Only variations the generator made (their folder has `tile_gen.wce`) can go:
their folders and the entry as it was move to `<projects>/backup/tile_gen_reject/<date-time>/<tile>/`, and the entry lists the rest.

- `tile_gen batch <count> <tile set>...` runs a batch and waits for it (the script goes on when it is done; its message is the
  summary); `tile_gen batch cancel` stops one.
- `generate_variations [<tile set>...]` opens the dialog, the sets named ticked.
