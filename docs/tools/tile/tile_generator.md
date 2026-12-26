# Tile generator

(`wce_tile::tile_gen`, `tile_document/tile_gen.rs`; docs/plans/tile_generator.md.) It makes alternative variations of the vanilla land
tiles from a seed: more relief now, and in later phases hills carrying woods, cliffs, rivers and roads. It works on the open tile,
over the tile's own heights, and leaves them alone: what it makes goes in terrain layers it owns.

## Profiles

A profile says which tile sets it is for, how far a generated variation's heights span, and the stages in order with their settings.
The profiles are in `tables/<game>/tile_gen.toml`, a table in files ([saving_and_launch.md](saving_and_launch.md), "Tables in
files"); a `tile_gen_<anything>.toml` beside it replaces a profile of the same name or adds one.

- **`tile_sets`**: name patterns (`*` for any run of letters) matched against the entry's `tile_set` (or, without an entry, the
  folder above its size folders). A tile gets the first profile that matches, so the narrower patterns come first. The shipped ones
  are `rugged` (`*rugged*`, `*mountain*`), `rolling` (`*rolling*`, `*hills*`), `plains` (`*plains*`, `*steppe*`, `*farm*`,
  `*desert*`) and `forest` (`*forest*`, `*wood*`).
- **`relief`**: the span of the variation's heights, from and to, in the game's units: the unit of an entry's `scale`. The editor
  shows half of that as metres. The shipped ranges: plains 10 to 30, forest 15 to 40, rolling 25 to 60, rugged 50 to 100, all under
  `middle_men_port_a`'s 134.
- **`[[profile.stage]]`**: `kind` is a stage's name and the rest are its settings. `id` names it in the record when a profile has
  two stages of one kind.

## Stages

Each stage reads the tile's grid, its heights so far (the tile's own plus the earlier stages' layers) and the claims: a 2 m raster of
what each place is for, with the 64 m band along the edges claimed for the neighbours. It also gets its own seed, drawn from the
tile's seed, its id and how many times it was rerolled. It returns a height layer to add and the places it claimed. The same seed and
record always give the same tile.

- **`relief`**: rolling ground made of domain-warped fractal noise, faded to 0 over `edge_fade` metres from the edges so the land
  edges meet the neighbours. Its settings, each a range drawn by the seed (or one number):
  - `scale`: the largest hills' size, in metres.
  - `warp`: how much the hills bend and run together; 0 for none, about 0.5 for a lot.
  - `sharpness`: over 1 flattens the low ground and keeps the hills; under 1 rounds everything.
  - `below`: the share of the relief that lies under the edges' level, as hollows. The default is 0.2 to 0.3.

  Its height is scaled until the tile's heights with it span a height drawn from the profile's `relief`. A tile whose own ground
  already spans that much still gets relief spanning the profile's lowest height.

## In the editor

`tile_gen <seed> [profile]` generates the open tile; with no profile named, it uses the one for its tile set. Each stage's height
layer is laid as a terrain layer owned `tile_gen#<stage>`, on top of the user's
([terrain_layers_and_rules.md](terrain_layers_and_rules.md)). The record of seed, profile and rerolls is kept with the tile and saved
as `tile_gen.wce` beside `tile.wce`; TEd never sees it, and Save for Assembly Kit gets the heights through the composed map.

- `tile_gen reroll <stage>` gives one stage a new seed and makes every stage's layers again. The stages not rerolled come out the
  same.
- `tile_gen remove` takes the generator's layers and record away and keeps the user's edits since.
- `tile_gen profiles` lists the profiles.

Each command is one undo entry.
