# Tile generator and height patches

(`wce_tile::tile_gen`, `wce_tile::height_patch`, `tile_document/tile_gen.rs`, `tile_document/height_patches.rs`;
docs/plans/tile_generator.md.) The generator makes alternative variations of the vanilla land tiles from a seed: an eroded landform,
woods where the ground would grow them and texture rules that follow the ground now, and in later phases cliffs, rivers and roads. It
works on the open tile, over the tile's own heights, and leaves them alone. What it makes goes in terrain layers it owns, in elements
the user can edit afterwards, and in texture rules named `Generated: ...`.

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
  `rugged` (`*rugged*`, `*mountain*`), `rolling` (`*rolling*`, `*hills*`), `plains` (`*plains*`, `*steppe*`, `*farm*`, `*desert*`)
  and `forest` (`*forest*`, `*wood*`).
- **`relief`**: the span of the variation's heights, from and to, in the game's units: the unit of an entry's `scale` and of the
  height map. The editor shows half of that as metres. The shipped ranges: plains 10 to 30, forest 15 to 40, rolling 25 to 60, rugged
  50 to 100, all under `middle_men_port_a`'s 134.
- **`[[profile.stage]]`**: `kind` is a stage's name and the rest are its settings. `id` names it in the record when a profile has
  two stages of one kind.

## Stages

Each stage reads the tile's grid, its heights so far (the tile's own plus the earlier stages'), and the claims: a 2 m raster of what
each place is for. Before the first stage, the editor claims:

- the 64 m band along the edges, for the neighbours;
- the tile's water, wherever a river's, a lake's or the sea's surface is over the ground;
- its roads, procedural or the kit's road splines;
- its buildings.

A stage also gets its own seed, drawn from the tile's seed, its id and how many times it was rerolled. It returns a height layer to
add, height patches and biome areas to make, texture rules, and the places it claimed. The same seed and record always give the
same tile.

- **`landform`**: the ground as one landscape. A field of domain-warped fractal noise mixed with ridged noise (crests and the valleys
  between them) is faded into the tile's own ground over a wide edge band whose width a noise bends, so the land edges still meet the
  neighbours without a straight rim, and over `water_fade` metres from the tile's water. It is scaled to a span drawn from the
  profile's `relief`, then eroded: water droplets run downhill cutting gullies and laying soft feet, fans and floors, and a talus pass
  lets ground steeper than `talus` slide. It is scaled again after the erosion, which wears the crests down. Its settings, each a range
  drawn by the seed or one number:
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
- **`forests`**: woods where the ground would grow them, made as biome areas (`VegetationExclusionPolygonInstance` with `wce_biome`)
  in the `Generated` layer, marked with their stage. A forest field over the claims raster weighs steady slopes (`slopes`), the height
  against the ground `around` a place (`tops` for hilltops and crests, `hollows` for valley floors), a warped noise in patches of
  `patch` metres (`noise`) and a finer one that frays the edges. It is cut at the level that woods the drawn `cover`, off the tile's
  water, roads and buildings by `clearance` and thinning out over `edge_keep` metres from the tile's edges. Pieces under `min_area`
  square metres are dropped, and each traced into a ragged outline. A hole of `min_clearing` square metres (300) or more is a
  clearing, made as a plain vegetation exclusion polygon (`Clearing <wood>.<n>`, also in the `Generated` layer); smaller holes are
  filled. `glades` (0 to 1, 0.4) opens more clearings in the bigger woods, in patches about `glade_size` metres across (45). Slopes
  and hollows count only from twice `edge_keep` in: the band the landform fades over is low and sloped against the middle, and
  counted there the woods ring the tile. One biome is drawn for the tile
  (`biomes`, weights by name); the tile's own copy of it is used if it has one, else the built-in one is taken in with an edge band of
  `edge` metres (12) and `edge_density` (0.35) of the trees at the boundary.
- **`textures`**: texture rules after the tile's own, named `Generated: ...`: rock on faces steeper than `rock_slope` degrees (mud,
  as bare earth, where the tile set has no rock), and at 0 to 1 strength `scree` under it, `silt` down the gullies where water runs,
  mud in `hollows` and drier grass on `crests`; a strength of 0 leaves the rule out. Generating again replaces them; the woods' floors
  come with their biomes.
- **`relief`** and **`features`**: the first generator's rolling noise and stamped height patches (domes, ridges, plateaus,
  escarpments, basins as `WceHeightPatch` elements), no longer in the shipped profiles; a profile may still list them. `relief`:
  `scale`, `warp`, `sharpness`, `below`, `edge_fade`, `water_fade`, `share`. `features`: `count`, `radius` (metres for an 8x8 tile,
  smaller tiles in proportion), `height` (game units), `rim_width`, `roughness`, `gap`, `clearance`, `shapes` and `rims` (weights by
  name).

## In the editor

`tile_gen <seed> [profile]` generates the open tile; with no profile named, it uses the one for its tile set. A stage's height layer is
laid as a terrain layer owned `tile_gen#<stage>`, and its patches as elements. The record of seed, profile and rerolls is kept with
the tile and saved as `tile_gen.wce` beside `tile.wce`. TEd never sees the record; Save for Assembly Kit gets the heights through the
composed map.

- Generating again replaces the generator's layers and elements; a patch's edits are lost then.
- `tile_gen reroll <stage>` gives one stage a new seed and makes everything again from the record. The stages not rerolled come out
  the same.
- `tile_gen remove` takes the generator's layers, elements, texture rules and record away, and keeps the user's own edits.
- `tile_gen profiles` lists the profiles.

Each command is one undo entry.
