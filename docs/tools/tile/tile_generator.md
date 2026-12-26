# Tile generator and height patches

(`wce_tile::tile_gen`, `wce_tile::height_patch`, `tile_document/tile_gen.rs`, `tile_document/height_patches.rs`;
docs/plans/tile_generator.md.) The generator makes alternative variations of the vanilla land tiles from a seed: relief and height
patches now, and in later phases woods on the hills, cliffs, rivers and roads. It works on the open tile, over the tile's own heights,
and leaves them alone. What it makes goes in terrain layers it owns and in elements the user can edit afterwards.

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
add, height patches to make, and the places it claimed. The same seed and record always give the same tile.

- **`relief`**: rolling ground made of domain-warped fractal noise, faded to 0 over `edge_fade` metres from the edges (so the land
  edges meet the neighbours) and over `water_fade` metres from the tile's water (60 by default, so banks stay level). Its settings are
  each a range drawn by the seed, or one number:
  - `scale`: the largest hills' size, in metres.
  - `warp`: how much the hills bend and run together; 0 for none, about 0.5 for a lot.
  - `sharpness`: over 1 flattens the low ground and keeps the hills; under 1 rounds everything.
  - `below`: the share of the relief that lies under the edges' level, as hollows. The default is 0.2 to 0.3.
  - `share`: the share of the profile's `relief` it spans; the features add the rest.

  Its height is scaled until the tile's heights with it span `share` of a height drawn from the profile's `relief`. A tile whose own
  ground already spans that much still gets relief spanning that share of the profile's lowest height.
- **`features`**: height patches placed off the edge band, apart from each other, and clear of the tile's water, roads and buildings.
  They are made as `WceHeightPatch` elements in the scene's `Generated` layer, each marked with its stage (`wce_gen_stage`), so they
  can be moved and reshaped afterwards. Its settings:
  - `count`: how many to try for.
  - `radius`: in metres for an 8x8 tile; smaller tiles take them in proportion, a 4x4 half. A ridge is longer and narrower.
  - `height`: in game units.
  - `rim_width`: in metres.
  - `roughness`: 0 to 1.
  - `gap`: metres between their reaches; below 0 they may meet.
  - `clearance`: metres kept from the tile's water, roads and buildings.
  - `shapes`: weights by name, `{ dome = 3, ridge = 2 }`.
  - `rims`: weights for the sides of plateaus, escarpments and basins; domes and ridges are smooth.
- **`forests`**: woods made as biome areas (`VegetationExclusionPolygonInstance` with `wce_biome`) in the `Generated` layer, marked
  with their stage. Most go on the features' hills: a hill's wood is its outline spilled a little past it, so the wood starts at the
  hill's foot and its edge band (smaller, sparser trees) lies there. Basins get none. Then a few woods on open ground, kept clear of
  the tile's water, roads, buildings and the hills. Woods never overlap, and stop at the cap. One biome is drawn for all the tile's
  woods; the tile's own copy of a biome of that name is used if it has one, else the built-in one is taken into the tile. Its
  settings:
  - `hills`: the chance a hill gets a wood, 0 to 1.
  - `spill`: metres a hill's wood reaches past its foot.
  - `free`: how many woods on open ground to try for.
  - `radius`: an open-ground wood's radius, in metres for an 8x8 tile; smaller tiles take them in proportion.
  - `cap`: the share of the tile woods may cover at most, 0 to 1.
  - `clearance`: metres an open-ground wood keeps from the tile's water, roads and buildings (12).
  - `biomes`: weights by biome name, `{ "Broadleaf wood" = 2, "Pine forest" = 1 }`.

## In the editor

`tile_gen <seed> [profile]` generates the open tile; with no profile named, it uses the one for its tile set. A stage's height layer is
laid as a terrain layer owned `tile_gen#<stage>`, and its patches as elements. The record of seed, profile and rerolls is kept with
the tile and saved as `tile_gen.wce` beside `tile.wce`. TEd never sees the record; Save for Assembly Kit gets the heights through the
composed map.

- Generating again replaces the generator's layers and elements; a patch's edits are lost then.
- `tile_gen reroll <stage>` gives one stage a new seed and makes everything again from the record. The stages not rerolled come out
  the same.
- `tile_gen remove` takes the generator's layers, elements and record away, and keeps the user's own edits.
- `tile_gen profiles` lists the profiles.

Each command is one undo entry.
