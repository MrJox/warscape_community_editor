# Tile generator: alternative battle tiles with features (plan, 2026-12-13)

**Status (2026-12-13).** Branch `feature/tile-generator` (worktree `.claude/worktrees/tile-generator`, from master 3a4ae6ee). Design
and plan only; nothing built. Next step: Phase 0 (spikes). Harness: to be set in Phase 1 (a scratch copy of `attila_steppes_plains`'
4x4 and 8x8 entries in the projects, `tile_gen` script runs with fixed seeds, shots).

## Goal

Most vanilla land tiles are nearly flat (the plains sets' variations span -5 .. 0 m: `min_height -5`, `scale 5`), with simple forest
layouts, no cliffs and straight rivers, so campaign battles look alike. The generator makes **alternative variations** of those tiles
from a seed: higher relief (10 to 100 m), hills carrying forests, cliffs and rock formations, and (later) meandering rivers with fords
and snaking roads, using what the editor already has (procedural roads, rivers, shore biomes, biomes, terrain layers, building scale).
The plain variations can then be dropped from the entries in a mod. The generator is built as a pipeline of stages read from profile
files, so new stages and biomes plug in later without changing the ones there are.

## Decisions (with the user, 2026-12-13)

- **Output: new variations of the vanilla entries** (`ad`, `ae`, ... beside `aa .. ac`), each with its own `min_height` / `scale`. The
  game draws one of an entry's variations at random; replacing the plain ones later means removing their rows in a mod.
- **Cliff assets: a table with a fallback.** The piece lists live in `tables/<game>/cliffs.toml` (with `cliffs_<anything>.toml` over
  it, as `shores.toml`). The vik set is used when the packs provide it (TDD: `vik_cliff_*`, `vik_cliffs_*`, `vik_embedded_rocks_01..11`
  and the cliff trees `vik_cliff_oak_a/b`, `vik_cliff_maple_a`, `vik_cliff_rowan_a/b`, in `tdd_pack1_main` / `tdd_pack2_battles`; not
  in vanilla Attila); otherwise vanilla `attila_cliff_01..03` (`_inner`, `_outer`), `attila_cliff_mud_01..03`, `attila_rock_*`. A tile
  generated with vik pieces ships only with TDD, and says so.
- **First target: land tiles of 4x4 to 8x8 cells** (512 to 1024 m) of the plains, rolling and forest sets. A land edge fades to 0 m
  over its outer 64 m to meet the neighbours (docs/re/battle_maps.md, "final_heights"), so a 1x1 (128 m) tile has no room for relief:
  1x1 to 2x2 tiles get light detail only. River and road tile sets come later.
- **Editor first, batch later.** A *Generate tile* dialog and a `tile_gen` script command on the open tile; a headless batch that
  writes N variations per set comes once the results look right.
- **Relief per family**, drawn per variation from ranges in the profile: plains 10-30 m, rolling 25-60 m, rugged / hills 50-100 m;
  forest sets follow their landform word (`light_forest_rolling` is rolling).
- **Playability: hard caps and checks.** Per profile: forest at most ~25 % of the battlefield, cliffs and other impassable ground at
  most ~8 %, an open core kept clear, every edge reachable from every other over passable ground. A tile that fails rerolls the stage
  at fault (a few times), then is reported.
- **Output is ordinary elements, rerollable per stage.** Height patches, biome areas, cliff areas, road splines and rivers in a
  `Generated` scene layer, each tagged with its stage; terrain layers owned by the stage; the seed and profile recorded. Hand edits
  stay possible; rerolling one stage (the forests alone) leaves the others.
- **Look: a profile per tile set**, mapping it to biome presets (trees, undergrowth, rocks, texture rules) for its region; by default
  the vanilla tile's own tree and texture keys (read from its kit or decompiled vegetation and blend groups).

## What exists

| Need | Already in the editor | Where |
|---|---|---|
| Seeded relief | fbm value noise, edge fade to 0 over 64 m | `wce_tile::river_tile_gen::{fbm, relief, ReliefSettings}` |
| A prototype generator | `river_tile_gen <seed>`: relief, a meandering river link to link, widths varied, a cliff bank on its sharpest bend, woods, a road routed round steep ground, a ford when there is no road; one undo entry | `wce_tile::river_tile_gen`, `tile_document/river_tile_gen.rs`; docs/tools/tile/rivers.md |
| Road routing | grid search: length, grade (steep ground gone round), turns, water crossed once, seeded noise; simplified to few points | `wce_tile::road_route` |
| Procedural roads | `WceRoadSpline`: terrain layers, pieces, fences, T/X junctions, fords under 0.75 m, generated bridges over deeper water, snap to road links, crossing AI hints | `wce_tile::roads`, `road_layout`; docs/tools/tile/roads.md |
| River crossings | fords on rivers (`wce_fords`, depth, curved ends, stones, splashes, AI hints, go regions); a road over a river becomes its ford or bridge | docs/tools/tile/rivers.md "Crossings" |
| River shores | shore biomes (River shore, Lake shore, ...), amounts, width variation by seed, cliff banks with the game's cliff pieces | `wce_tile::shores`, `layers`, `river_bed::CliffBank` |
| Forest biomes | biome areas (polygon + biome + seed): trees, undergrowth, rocks, edge band, texture rules inside the area; presets in `raw_data/art/biomes` | `wce_tile::biomes`, `layers`; docs/tools/tile/biomes_and_area_brush.md |
| Forest outlines | round noisy areas kept off lines, spaced | `river_tile_gen::forest_areas` |
| Rock scale | a biome's `rock_scale` range written as building scale (twdll, *Enable non-vanilla features*) | docs/plans/building_scale.md |
| Height patches | terrain layers (height, blend, ground type), owned layers per generator (`owner`), under/over the user's | `wce_tile::terrain_layers` |
| Texture by terrain | texture rules: height, slope, hollows / ridges, water, roads, water flow | `wce_tile::texture_rules` |
| Variations | combined projects; per-variation terrain patches; export per variation | `wce_tile::variations` |
| Battle tile map | BOB's tile-map fill (exact on `main_attila_map`), `TileMap::write` | `wce_tile::battle_map::{fill, tile_map}` |

## What is missing (prerequisites)

Each is a feature in its own right, useful by hand as well as to the generator; the generator's phases depend on them.

- **P1. Height patches as elements** (`WceHeightPatch`). Today a hill is hand-painted into a terrain layer. Needed: an element with a
  footprint (an outline, or an ellipse with a turn), a **shape** (dome, plateau / mesa: flat top and steep sides, ridge along its long
  axis, escarpment: a step along one side, basin), a height, a rim profile (how the sides fall: smooth, steep, terraced), noise on the
  outline and the top, and an owned height layer (`height_patch#<id>`) made again when it changes, as roads own theirs. Inspector rows,
  a Create entry, `height_patch` commands. It exposes its **base outline** (where it meets the ground) and its **steep sides** (lines
  where its slope passes a threshold) for the stages after it.
- **P2. Terrain conditions on biome layers.** A biome lays its trees, undergrowth and rocks over its whole area; `layers.rs` has no
  slope or height conditions (texture rules do). Needed: per layer, the texture rules' conditions (slope, height, hollows / ridges,
  distance to the area's edge) as weights on its chance, sharing `texture_rules`' condition code. Gives "trees thin out up a steep
  side", "rocks only on slopes", and is what the cliff biome's scattered layers need.
- **P3. A cliff biome.** Laid where the ground is steep inside its area (or along a patch's steep sides): the steep runs traced into
  lines along the contour; cliff pieces chained along them facing downhill, sunk and tilted to the ground, sized by **building scale**
  to the drop they cover (P3 needs the pieces' footprints and heights: Phase 0); rock piles at the foot, embedded rocks scattered on
  the face, sparse cliff trees on the top and ledges (P2's conditions), texture rules for rock on the face. The piece chaining is the
  rivers' cliff banks' (`river_cliffs`: overlap, ends falling to the ground, the ground behind following the pieces' tops), lifted from
  a bank line to any line. Assets from `cliffs.toml` (sets: vik, vanilla, vanilla mud), the first set the game's files have; Rome 2 and
  Thrones lists later. Without *Enable non-vanilla features* the pieces stand at scale 1 and the drop they cover is cut to their
  height.
- **P4. Road variety by seed.** Routing exists. Needed: the road's settings drawn within ranges (type `dirt` / `dirt_track`, width,
  fences and their chance, damage, sharp corners), its simplified points jittered sideways within a limit (rejected where the grade
  would pass the road's maximum), and the route's grade weight from the profile so roads snake round hills rather than over them. A
  road tile's links say where roads enter; the plains sets have no road links, so their tiles get no through roads (at most a dead-end
  track to a feature, if the profile asks).
- **P5. River stage from `river_tile_gen`.** Its steps split into stages of the framework (P6), with the shore drawn within ranges
  (shore biome, reeds and stones amounts, width variation, cliffs: outer bends or none, bank decals) and the meander's settings from
  the profile. Crossings keep today's rule: a road over the river is its own ford or bridge, a river with no road gets a ford.
- **P6. The generator framework** (below).
- **P7. A playability check.** A passability raster of the tile (slope over 30 degrees, the game's automatic no-go,
  docs/re/battle_ai.md; water deeper than wading; cliff pieces' and buildings' footprints), then: forest and impassable shares, the
  open core, and every land edge reachable from every other (a flood fill). A `CheckKind` in the Problems panel for any tile, and the
  generator's acceptance test.
- **P8. Save as a new variation of an entry.** Today a save writes the entry next to the tile (its own variation's range), and *Save
  tile as...* makes a new entry. Needed: *Save as variation of...* an existing entry (the vanilla one copied into the projects by the
  sources' order): a new `VARIATION` row (`ad`, the next free name, the entry's other values copied), its folder, its range fitted to
  the heights. The vanilla variations are never written.
- **P9. Shipping (last).** Variations are drawn when the battle map's tile map is built (BOB's fill, `build_tile_map`, its random
  generator), not by the game: `main_attila_map`'s `tile_map.tiles` / `.index` in `terrain.pack` hold the variation of every placement.
  So a new variation reaches campaign battles only with the tile map built again (`battle_map::fill`, `TileMap::write`) and shipped in
  the mod with `tile_database.bin` and the tiles. A new variation changes every later draw of the fill, so all the map's random tiles
  change, not just this set's. To check in Phase 0: that a mod pack's `tile_map.tiles` and `tile_database.bin` are read over
  `terrain.pack`'s.

## The generator framework (P6)

- **Pure core in `wce_tile::tile_gen`** (no editor, no undo): the noise helpers moved out of `river_tile_gen` into `tile_gen::noise`;
  `Profile`, `Stage`, `Context`, `Plan`.
- **Profiles** are TOML in `tables/<game>/tile_gen/` (shipped) with user files over them by name (as `shores_*.toml`): which tile sets
  they cover (by name patterns: `*_plains*`, `*_rolling*`, `*rugged*`, `*forest*`, regional words for the look), the relief range, the
  stages in order with their parameters (counts and size ranges of patches, forest share, cliff chance, road ranges), the biome presets
  and cliff set, the caps. A new tile set is a new profile or pattern; a new biome is a preset the profile names.
- **Stages** implement one trait: given the `Context` (the tile's extent, links, current heights, the claims raster, what earlier
  stages made) and their own seed, they return a `Plan` (elements to make, terrain layer contents, claims). Each stage's seed is
  `hash(tile seed, stage name)`, so rerolling one stage gives it a new seed and leaves the others'. Stages are registered by name; the
  profile lists them, so a new kind of feature is a new stage and a line in the profiles.
- **Claims**: a coarse raster (2 m) of what each place is for (water, road corridor, cliff, forest, open core, edge band). A stage asks
  for places and marks what it took; the caps are measured on it; the playability check reads it with the heights.
- **Editor side** (`tile_document/tile_gen.rs`): applies a plan as elements in the `Generated` scene layer, each with `wce_gen_stage`,
  and terrain layers owned `tile_gen#<stage>`; one undo entry per generate or reroll. The record (seed, profile, per-stage seeds and
  overrides) goes in `tile_gen.wce` beside `tile.wce`. Rerolling a stage removes its elements and layers and runs it and the stages
  after it that read its output (a reroll of the patches remakes the cliffs and forests on them; a reroll of the forests touches
  nothing else); hand-edited elements of a rerolled stage are lost, and the dialog says so.
- **Stage order (land tiles):** relief (fbm, domain warped, amplitude from the family's range, edge fade 64 m) -> features (height
  patches: hills, plateaus, ridges, escarpments, placed off the edge band and the open core) -> water (river sets) -> roads (road sets)
  -> cliffs (cliff biome areas on the patches' steep sides and on natural steep ground) -> forests (most on hills: the area is the
  patch's base outline, so the wood starts at the hill's foot, its edge band there; a few free woods by `forest_areas`; within the cap)
  -> detail (texture rules preset, scattered rocks and undergrowth biomes) -> checks (caps, reachability; reroll the stage at fault) ->
  range (`min_height` / `scale` fitted to the heights).

## Phases

Each phase ends with its tests (determinism: the same seed gives the same tile.wce and layers, byte for byte; a stage's reroll leaves
the others' output unchanged), a scripted run on the harness tiles with shots, and its docs in `docs/tools/tile/`.

0. **Spikes.** (a) The vik and vanilla cliff pieces: footprint, height, pivot, which side is the face (from their rigid models); how
   they chain (TDD's tiles that use them, as the rivers' cliffs followed the kit's settlements). (b) The vanilla 4x4 / 8x8 plains and
   rolling tiles: their entries, variations, sizes, trees and textures, the look the profiles start from. (c) Whether a mod pack's
   `tile_database.bin` and `main_attila_map/tile_map.*` win over `terrain.pack`'s (one test battle, with the user). (d) Building scale
   limits for rocks (how large before they look wrong, collision and no-go).
1. **Framework and relief.** `tile_gen` core, profile loading, claims, the relief stage, the record, the editor's apply and reroll, the
   `tile_gen <seed> [profile] [reroll <stage>]` command. `river_tile_gen` moves onto the shared noise without changing its output.
2. **Height patches** (P1), by hand and as the features stage.
3. **Biome layer conditions** (P2) and the forests stage (hills carrying woods).
4. **Cliff biome** (P3), `cliffs.toml`, the cliffs stage.
5. **Playability check** (P7), caps and rerolls in the pipeline.
6. **Generate tile dialog** (styled as the biomes window: profile, seed and its reroll, per-stage reroll and main knobs) and **Save as
   variation** (P8). First user review of generated plains, rolling and forest tiles.
7. **Roads on road sets** (P4).
8. **Rivers on river sets** (P5): `river`, `river_shallow`, `river_crossing`, `river_ford`; `river_tile_gen` becomes a profile.
9. **Batch**: headless, N variations per set from a list of seeds into the projects, with a contact sheet of shots for review.
10. **Shipping** (P9): the tile map rebuilt and packed with the tiles and `tile_database.bin`; checked in game.

## Open questions

- Should 1x1 and 2x2 tiles get variations at all (light detail: a copse, a rock), or be left to the vanilla ones?
- The open core's size and the caps' numbers per family: start from the values above, tune in Phase 6's review.
- Regional looks: which biome presets per region (steppe, mediterranean, desert, atlantic, gaul) exist or must be made (Phase 0b lists
  them).
