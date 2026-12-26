# Tile generator: alternative battle tiles with features (plan, 2026-12-13)

**Status (2026-12-26).** Branch `feature/tile-generator`, in the main checkout (the worktree removed for testing, user 2026-12-26; from
master 3a4ae6ee). Phase 0 done (findings in "Phase 0 findings"; the grass and fields test good in game). Phases 1 (framework and
relief), 2 (height patches and the features stage), 3 (the slope condition on biome layers and the forests stage) and 4 (the cliffs
stage and `cliffs.toml`) done: "Phase 1 notes" to "Phase 4 notes". The natural tiles rework reviewed by the user ("they finally look
good"; the biomes' rock rate left for a later biomes review, "Open questions"). Phase 4 reviewed by the user after the stairs fix
("looks good now"). Phase 5 (playability) dropped for now (user, 2026-12-26). Phase 6 (the Generate tile panel and Save as variation)
done and reviewed by the user ("looks good", after the crash fix; "Phase 6 notes"). Phase 7 (roads on road sets) done and approved (the
user moved on to the next step). Phase 8 (rivers on river sets) done; the user's first review (a rock face with no cliff pieces, the
dark band by the Y tile's river) fixed ("Phase 8 notes"), committed (cfc4773e). Phase 9 (batch) done and approved by the user ("it
seems it works correctly"; "Phase 9 notes"), committed (7b58fe96). Phase 10 (fields) tried and reverted: the results were bad, and
the farm generator is left for a later development (user, 2026-12-26; "Phase 10 notes"). The tile generator stands without it; no
next phase is planned; what is left is in "To do later". Scratch:
`~/wce_re/scratch/tilegen` (extracted models, `bounds.txt`, Thrones' and TDD's building lists, `ana.py`, `entries.py`; `agri_test/`:
the pack's sources and scripts). Harness: `gen_run/` there (a scratch copy of `attila_steppes_plains`' 4x4 in its `projects`, the run's
settings beside it, with TDD 1.2's packs; `gen2.txt` to `gen4.txt`: the earlier phases' runs; `cliffs.txt`, `face.txt`, `mid.txt`:
rugged seeds 3 and 9 with cliffs; shots in `out/`, `c_*` and `s_*` for cliffs; `panel.txt`: the panel and the `tile_gen set` commands,
shots `p_*`; Phase 7: `roads/` beside the plains tile, scratch copies of `roads_4x4_y_l1_b3_r0` and the masked
`roads_8x5_straight_l0_r4` with their entries, `../roads_bak` a clean copy of the folder (a save also refits the entry's
`min_height`/`scale`: restore it from the kit), `road1.txt` to `road6.txt`, `seeds.txt` (16 runs, the editor's tight-turn warnings),
`plains.txt` (dead ends), `stress.txt`; shots `r*_`; `../blend_stats.py` reads a blend map's channels; Phase 8: scratch copies of
`river/2x2_bl_rt`, `river/4x4_y_l1_r0_b3`, `river_crossing/2x2_riv_bl_lt_road_lb_br` and `river_start/2x2_small_bl` with their entries,
`../river_bak` clean copies (restore after a `save`), `v_*.txt` one run a tile (the editor won't open another tile over unsaved
changes), `y*.txt` / `x*.txt` close shots of the Y and crossing tiles, `../river_paint.py` the kit's river paint).

## Goal

Most vanilla land tiles are nearly flat (the plains sets' variations span -5 .. 0 m: `min_height -5`, `scale 5`), with simple forest
layouts, no cliffs and straight rivers, so campaign battles look alike. The generator makes **alternative variations** of those tiles
from a seed: higher relief (10 to 100 m), hills carrying forests, cliffs and rock formations, and (later) meandering rivers with fords
and snaking roads, using what the editor already has (procedural roads, rivers, shore biomes, biomes, terrain layers, building scale).
The plain variations can then be dropped from the entries in a mod. The generator is built as a pipeline of stages read from profile
files, so new stages and biomes plug in later without changing the ones there are.

## Decisions (with the user, 2026-12-13)

- **Output: new variations of the vanilla entries** (`ad`, `ae`, ... beside `aa .. ac`), each with its own `min_height` / `scale`, in
  the projects. The generator's job ends there: the tiles are material a map can use later (the Terrain tool, when a map's tiles are
  laid again). Getting them into the campaign's battle map (its tile map, built offline, which fixes every placement's variation) is
  out of scope here (user, 2026-12-13).
- **Cliff assets: a table with a fallback.** The piece lists live in `tables/<game>/cliffs.toml` (with `cliffs_<anything>.toml` over
  it, as `shores.toml`). The vik set is used when the packs provide it (TDD: `vik_cliff_*`, `vik_cliffs_*`, `vik_embedded_rocks_01..11`
  and the cliff trees `vik_cliff_oak_a/b`, `vik_cliff_maple_a`, `vik_cliff_rowan_a/b`, in `tdd_pack1_main` / `tdd_pack2_battles`; not
  in vanilla Attila); otherwise vanilla `attila_cliff_01..03` (`_inner`, `_outer`), `attila_cliff_mud_01..03`, `attila_rock_*`. A tile
  generated with vik pieces ships only with TDD, and says so.
- **First target: land tiles of 4x4 to 8x8 cells** (512 to 1024 m) of the plains, rolling and forest sets. A land edge fades to 0 m
  over its outer 64 m to meet the neighbours (docs/re/battle_maps.md, "final_heights"), so a 1x1 (128 m) tile has no room for relief:
  **1x1 tiles are left out**; **2x2** (256 m) tiles get variations with small features (a low hill, a copse, a rock outcrop) in their
  middle 128 m. River and road tile sets come later.
- **Editor first, batch later.** A *Generate tile* dialog and a `tile_gen` script command on the open tile; a headless batch that
  writes N variations per set comes once the results look right.
- **Relief per family**, drawn per variation from ranges in the profile, **in the game's units** (the entry's `scale`; the editor
  shows half as metres): plains 10-30, rolling 25-60, rugged / hills 50-100, a little under TDD's `middle_men_port_a` (8x8, a range of
  134 from -20), the height the user had in mind (2026-12-13); forest sets follow their landform word (`light_forest_rolling` is
  rolling).
- **Playability: hard caps and checks.** Per profile, the **unwalkable share** (cliffs, ground over 30 degrees, deep water) runs from
  **10 % on plains to 30 % on mountains** (user, 2026-12-13; the families between take values between, set in their profiles: rolling
  about 15 %, rugged about 20 %); forest (walkable) has a cap of its own per profile (about 25 % to start). No open core: a battle is
  cut from the map around its place, not on a tile's middle, so the spread is held by a window rule instead (no 200 m square more than
  half unwalkable, a profile value) with every land edge reachable from every other over walkable ground. A tile that fails rerolls
  the stage at fault (a few times), then is reported.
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
  lines along the contour; the ground first shaped into the step (the pieces have no collision: the slope is what stops units, Phase 0
  findings (a)), then pieces laid as Thrones lays them: along the line on their local x, faces (local -z) downhill, 15 to 17 u apart
  (overlapping), turned a little and tilted 10 to 17 degrees at random, the heights mixed (`med` and `large` along a face by the drop,
  `bottom` and `base` for low steps, a pillar now and then), building scale only to fit a face between the pieces' heights; rock piles
  at the foot, embedded rocks on the face and the top, sparse cliff trees on the top and ledges (P2's conditions), texture rules for
  rock on the face. The ground behind follows the pieces' tops as the rivers' cliff banks' does (`river_cliffs`). Assets from
  `cliffs.toml` (sets: vik, vanilla, vanilla mud), the first set the game's files have; Rome 2 and Thrones lists later. Without
  *Enable non-vanilla features* the pieces stand at scale 1.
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
  docs/re/battle_ai.md; water deeper than wading; cliff pieces' and buildings' footprints), then: forest and unwalkable shares, the
  window rule, and every land edge reachable from every other (a flood fill). A `CheckKind` in the Problems panel for any tile, and the
  generator's acceptance test.
- **P8. Save as a new variation of an entry.** Today a save writes the entry next to the tile (its own variation's range), and *Save
  tile as...* makes a new entry. Needed: *Save as variation of...* an existing entry (the vanilla one copied into the projects by the
  sources' order): a new `VARIATION` row (`ad`, the next free name, the entry's other values copied), its folder, its range fitted to
  the heights. The vanilla variations are never written.
- **P9. A mixed grass and fields texture group (optional, the user's idea).** A tile has exactly four texture groups (its entry's
  `TEXTURE_GROUP` red, green, blue, alpha), each of four variations: `blend_map.tif`'s 16 weights (docs/re/terrain.md, "blend_map.tif
  has 16 weights"). Grass, fields, rock, mud and forest are five, one too many. A new group (say `grass_agri`) of variations 0, 1
  two grass textures and 2, 3 two of agri's frees a slot: grass and fields in one tile, with rock, mud and forest. What it touches:
  - **Textures**: a group is a folder per climate, `terrain/textures/battle/<climate>/<group>/<v>_<su|au|wi>_<diffuse|normal>.dds`;
    a climate without the group falls back to `default`, which is summer only, so the new group needs a folder in every climate with
    its seasons, else winter battles show summer grass. Made at export from the game's own grass and agri files (copied under the new
    names into the mod pack; never committed).
  - **The database**: the group's scale and light values go in the mod's `tile_database.bin` `<CLIMATES>` (as TDD's `mordor_gravel`).
    Scale and smoothness / reflectivity are per group, so the grass and the fields share them (agri's and grass's scales differ: to
    check how much that shows).
  - **Blending**: BOB reduces the four variations of a group to one weight and an index (`(1 w1 + 2 w2 + 3 w3) / (w0 + ... + w3) / 3`),
    and the shader blends the **two neighbouring** variations of that index. So within a group only neighbours mix cleanly: grass 1
    against fields 2 is a clean edge; grass 0 against fields 3 shows variations 1 and 2 along it. Field edges must be painted between
    neighbouring variations (the generator and the texture rules keep to that; the brush does not know it).
  - **Ground type**: by the group's name (`ground_type_from_texture_group`): grass and agri are both 1 (grass), so a mixed one should
    be 1 too, but an unknown name gives 1 with an assert in the game's code (harmless in the retail build, to check). Painting the
    ground type map explicitly avoids depending on it.
  - **Elsewhere**: the radar, the minimap and the editor's terrain material read groups by name and need the new group's textures
    (the editor's climate reading already takes a mod's groups, `climate_db`); the climates' grass lists are per group and variation
    and need the new group's rows (Phase 0 (c)). Campaign tiles are not concerned.
  - Phase 0 checks it with one hand-made test tile before the generator depends on it; the fields themselves (patches of `agri` with
    hedges or fences, from the farm tile sets) would be a stage of their own.

## The generator framework (P6)

- **Pure core in `wce_tile::tile_gen`** (no editor, no undo): the noise helpers moved out of `river_tile_gen` into `tile_gen::noise`;
  `Profile`, `Stage`, `Context`, `Plan`.
- **Profiles** are TOML in `tables/<game>/tile_gen.toml` (shipped) with `tile_gen_*.toml` over it by profile name (as `shores_*.toml`;
  one file of profiles rather than a folder, so the tables' reader serves it as it is): which tile sets
  they cover (by name patterns: `*_plains*`, `*_rolling*`, `*rugged*`, `*forest*`, regional words for the look), the relief range, the
  stages in order with their parameters (counts and size ranges of patches, forest share, cliff chance, road ranges), the biome presets
  and cliff set, the caps. A new tile set is a new profile or pattern; a new biome is a preset the profile names.
- **Stages** implement one trait: given the `Context` (the tile's extent, links, current heights, the claims raster, what earlier
  stages made) and their own seed, they return a `Plan` (elements to make, terrain layer contents, claims). Each stage's seed is
  `hash(tile seed, stage name)`, so rerolling one stage gives it a new seed and leaves the others'. Stages are registered by name; the
  profile lists them, so a new kind of feature is a new stage and a line in the profiles.
- **Claims**: a coarse raster (2 m) of what each place is for (water, road corridor, cliff, forest, edge band). A stage asks
  for places and marks what it took; the caps are measured on it; the playability check reads it with the heights.
- **Editor side** (`tile_document/tile_gen.rs`): applies a plan as elements in the `Generated` scene layer, each with `wce_gen_stage`,
  and terrain layers owned `tile_gen#<stage>`; one undo entry per generate or reroll. The record (seed, profile, per-stage seeds and
  overrides) goes in `tile_gen.wce` beside `tile.wce`. Rerolling a stage removes its elements and layers and runs it and the stages
  after it that read its output (a reroll of the patches remakes the cliffs and forests on them; a reroll of the forests touches
  nothing else); hand-edited elements of a rerolled stage are lost, and the dialog says so.
- **Stage order (land tiles):** relief (fbm, domain warped, amplitude from the family's range, edge fade 64 m) -> features (height
  patches: hills, plateaus, ridges, escarpments, placed off the edge band) -> water (river sets) -> roads (road sets)
  -> cliffs (cliff biome areas on the patches' steep sides and on natural steep ground) -> forests (most on hills: the area is the
  patch's base outline, so the wood starts at the hill's foot, its edge band there; a few free woods by `forest_areas`; within the cap)
  -> detail (texture rules preset, scattered rocks and undergrowth biomes) -> checks (caps, reachability; reroll the stage at fault) ->
  range (`min_height` / `scale` fitted to the heights).

## Phase 0 findings (2026-12-13)

Units: model and building-list numbers are the game's units; the editor shows half of them as metres (a battle tile's scene is TEd's
frame, docs/tools/tile/view_ground_and_minimap.md). Below, "u" is the game's unit.

**(a) Cliff pieces.** Bounds of LOD 0 with the mesh pivot added (rpfm_lib's decoded vertices are stored about the pivot,
docs/formats/tile_ted.md; `rmv_dump --profile` gives the shape across z), heights from the origin:

| Pieces | Long (x) | Height (y) | Deep (z) | Notes |
|---|---|---|---|---|
| `attila_cliff_01..03`, `_mud_01..03` | 34-36 | 12.3 (-4 .. 8.3) | 13-15 | `_inner` / `_outer`: corner pieces, deeper (16-21) |
| `vik_cliff_base_01/02` | 52-55 | 16 (-7 .. 9) | 26-29 | low step; 3 meshes each |
| `vik_cliff_bottom_01` | 53 | 23 (-8 .. 15) | 26 | |
| `vik_cliff_med_01/02`, `_med_curve_01/02` | 44-50 | 30-31 (-8 .. 22) | 20-25 | |
| `vik_cliff_large_01/02`, `_large_curve_01/02` | 45-52 | 37-45 (-11 .. 34) | 25-29 | `large_01/02`: the mesh lies wholly at z 6 .. 33 |
| `vik_cliff_large_pillar_01/02`, `vik_cliffs_med_pillar_01/02` | 25-35 | 31-43 | 20-29 | free-standing stacks |
| `vik_cliff_rock_pile_01/02`, `vik_cliffs_rock_pile_small_01/02` | 8-20 | 3-7 (mostly under 0) | 6-10 | foot debris |
| `vik_embedded_rocks_01..11` | 2-7 | 1-4 (mostly under 0) | 2-10 | sunk rocks; walkable platforms in their logic |
| `attila_rock_01..07`, `_med_01..07`, `_small_01..07` | 9-16, 4-8, 2-4 | 5-12, 2-6, 1-3 | | vanilla boulders |

- **The face is on local -z**, the flat top running back to +z (`vik_cliff_large_01`: the face from z 8 to 22, the top at y 33 from z
  22 to 33; `vik_cliff_med_01`: the face from z -6 to 6, the top at y 21 from z 6 to 12), as the rivers' `attila_cliff_*` (their face
  on -z). The origin is at or in front of the face's foot, so a piece stands on the low ground with its top level with the high ground.
- **No collision and no platforms** in the cliff pieces' logic files (`tech_dump`: level 0 empty); the embedded rocks have walkable
  platforms. So a cliff blocks nothing by itself: the ground under it has to make the step (over 30 degrees is the game's no-go), as
  the rivers' cliff banks do. The cliff stage shapes the ground first and dresses it with pieces.
- **How CA lays them** (Thrones of Britannia: 22 tiles, 6,500 pieces; TDD places only bases and rock piles, in `middle_men_city_*`):
  chained along their local x (a neighbour's direction against x: |cos| 0.75 median), **15 to 17 u apart** though 45 to 50 u long
  (each overlapping the next by about two thirds), **tilted 10 to 17 degrees** (median; up to 140, upside down, now and then: their
  faces read as different rocks), **scale always 1** (Thrones has no building scale). Rock piles and embedded rocks lie round them on
  both sides (the foot and the top). Pillars stand apart. So the chaining is not the rivers' (end to end at 11.5 m over 18 m pieces):
  close, overlapping, turned and tilted at random, the heights mixed (med and large along one face, bottoms at its foot).
- The vik cliff trees (`vik_cliff_oak_a/b`, `vik_cliff_maple_a`, `vik_cliff_rowan_a/b`) are trees, for the top and the ledges.

**(b) The vanilla land tiles** (kit entries; `scale` in u):

- Sizes: most land sets have 1x1, 2x2, 4x4 and 8x8 entries (forest, farm and plains families also 2x1, 2x3, 3x1); each has 1 to 5
  variations. `plains` has entries with no variations. The mountain sets are big custom tiles (10x10 to 40x18), not targets.
- Relief now: the plains sets about -5 .. 5 u; `terrain_rugged_hills*` and `*_forest_rugged` only 17 to 28 u (flatter than their
  name); the rolling sets 16 to 81 u; `attila_steppes_rolling_valley` -69 .. 74; `gaul_*` up to 143. So "rolling" already has hills;
  the plains and rugged sets are what stand out flat.
- Texture groups: plains / forest / rolling: grass, mud, rock, forest (in some order); farm and `town_greek_plains`: grass, mud, agri,
  forest (no rock); steppes: grass, forest, mud, sand; desert and med variants swap in sand. A generated variation keeps its entry's
  four groups (they are the entry's, not the variation's), so cliffs on a farm tile have no rock texture unless P9's group frees a
  slot.

**(c) Grass and fields** (from the packs and the game's code):

- `agri` has textures in every climate but **summer only** (`<v>_su_*` in `default`, `rome_continental`, `rome_med`,
  `rome_atlantic`, ...; TDD's weather pack), while `grass` has `su`, `au` and `wi` in the main climates. The game's texture
  table keeps, per group, climate, season and variation, whether the file exists and a fallback (`TERRAIN_TEXTURES::add_texture_group`,
  0x03468fd0 in the Linux build: `m_exists[v]`, `m_fallback[v]`), so a missing season falls back, as vanilla `agri` does in winter.
- `agri` is **not in any climate's texture list** (the packs' `tile_database.bin` nor the kit's `_settings.xml`), so it has no scale or
  light values of its own; which the game uses for it is not settled (the editor leaves its scale at the material's default). The test
  tile settles it, by comparing a farm tile in the editor and in game.
- Light values are **per variation** (`lerp_smoothness0..3`, `lerp_reflectivity0..3`), so a mixed group keeps grass's for its grass
  variations and agri's for its field ones; only the scale (`blend_pixel_scale`, grass 9) is shared.
- A `TEXTURE_GROUP` named `climate` takes the climate's `texture_set` (grass in most, `mordor_gravel` in TDD's Atlantic).
- **The test** (2026-12-13): a pack `data/!wce_grass_agri_test.pack` (the database in effect, TDD's `tdd_pack0_patch`, with a
  `grass_agri` entry copied from `grass` in every climate that has grass, by `tdb_add_group`: re-encoded byte for byte without the
  change; and `terrain/textures/battle/<climate>/grass_agri/` in the 9 climates: v0 grass 0, v1 grass 1, v2 agri 1 (rows with
  sprouts), v3 agri 0 (bare rows), agri's summer files for every season grass has there; 145 files, 200 MB) and a project tile
  `assembly_kit/grass_agri_test` (4x4; groups grass_agri, mud, forest, rock; a field ringed grass 0 -> grass 1 -> v2 -> v3, a v2 field
  straight on grass 0, a v3 field straight on grass 0, a grass 1 meadow, a mud track, forest and rock patches). In the editor
  (ROME_Continental, summer; the pack's files as a loose folder): every group draws; the clean and the skipped edges look alike, the v3
  on grass 0 edge shows a faint dark band; the database's `default` climate lists no `grass` either (its scale comes from elsewhere,
  likely `RENDER_PARAMS` `blend_pixel_scale` 9, as Rome 2's; grass's is 9 too). Found: **the 3D grass is listed per group and
  variation** (`grass grass_agri/0: no model, not drawn`), so the new group has no grass blades until the climates' grass lists get
  entries for it (copied from grass's for v0, v1 and agri's for v2, v3). In game (the user, launched from the editor in summer and in
  winter, with a farm tile beside it): every launch looked good. So P9 holds; Phase 10 can rely on the group.

**(d) Building scale** (docs/plans/building_scale.md): twdll's scale covers drawing, collision, paths, platforms and the camera; LOD,
impostors and shadows were not traced. The cliff pieces have no collision or platforms, so for them a scale is a matter of looks
(their textures stretch with them: about 1.5x at most before the rock reads too coarse, to check by eye in Phase 4) and of their
shadows and LODs (to check in the game then). Thrones' cliffs need none: its faces are built of mixed heights, which the generator
does too; scale is for fitting a face to a drop between the pieces' heights.

## Natural tiles rework (user review, 2026-12-26)

The user's review of Phases 1 to 3: the tiles do not look natural. "A plain with a blob of forest and a stamped shape is not natural";
the tile as a whole has to read as one landscape. What the shots showed: the hills are stamps (a hard ring at the foot, a cone, a
mesa), the relief under them is nearly flat and they ignore it, the woods are blobs that cap a whole hill and copy its outline, and
the ground's textures do not change at all. Decisions (2026-12-26):

- **Hybrid landform.** The ground is one landform field baked into the generator's height layer: domain-warped noise with a ridged
  share (ridges and valleys, not bumps), then eroded (water droplets cut gullies and lay soft foot slopes and fans; a talus pass
  keeps slopes under the profile's angle), faded to the tile's own ground over a wide, noise-bent edge band (not a straight 64 m
  rim). Height patches stay as a hand tool and for the cliff step, not made by default; their feet get softer and their shapes less
  regular.
- **Woods follow the ground.** A forest field from the ground (slope, height against the ground around: hilltops and sides, hollows
  and valley floors by profile) plus noise, cut at the level that gives the profile's cover; small pieces dropped, the rest traced
  into ragged outlines. A hill gets part of a wood, not a cap. Fringe trees past the edge by a wider, sparser edge band; clearings as
  exclusion polygons inside the woods that the biome keeps off.
- **Textures now.** A texture rules step after the woods: rock on steep faces, the forest floor under and around the woods, mud or
  darker grass in hollows, by the tile set's texture groups.

Order: landform (replaces relief and features in the profiles) -> woods -> textures; then back to the cliff step. Each step is
checked on shots of the plains, rolling, rugged and forest profiles before the next.

First pass (2026-12-26), shots on the steppes 4x4 (`gen_run/land.txt`, `woods.txt`, `tex.txt`; `l_*`, `w_*`, `t_*` in `out/`):

- `landform` (`tile_gen/landform.rs`, `erosion.rs`): warped fbm (6 octaves) mixed with ridged noise, a bent edge band (a fifth of the
  tile), droplet erosion (Beyer's particle method; the counts per cell of a 2 m grid) and a talus pass, scaled again after the
  erosion (it wore the plains' span from 10 to 7.6 game units). Rugged seed 9: a ridged mass with gullies; the gentle profiles roll.
- `forests` rewritten: the forest field (slopes, tops, hollows, noise, fray) cut at the drawn cover's level, pieces traced
  (outer sides followed round, Chaikin, Douglas-Peucker). Woods piled against the flat edge band at first: `edge_keep` thins them
  over 48 m from the edges. The built-in biomes' 12 m edge band at 0.4 kept; a 20 m band at 0.2 left narrow woods nearly empty.
  The outline is traced with a BTreeMap: a HashMap's order made the outlines differ run to run.
- `textures`: rules named `Generated: ...` after the tile's own. Rock falls back to mud, not sand: the steppes' sand is near white
  and read as snow on the slopes.
- The shipped profiles are landform, forests, textures; relief and features stay as kinds. The features' patches as a hand tool:
  their softer feet and less regular shapes not done yet.
- Not done in the first pass: clearings; keeping woods off deployment zones (not wanted: the user, 2026-12-26, woods on them are
  intended); softer hand patches (not wanted: the generator draws nothing by hand).

Second pass (2026-12-26, the user: clearings, and the gentle profiles too subtle; `gen_run/subtle.txt`, `s_*` in `out/`):

- Clearings: a wood's holes of `min_clearing` (300 m²) or more become plain vegetation exclusion polygons; `glades` lowers the
  field in noise patches so the bigger woods get some. Biome areas' contents now keep off any plain exclusion polygon inside them
  (`KeepOff::clearings`, in the areas' signatures), which a user's hand-drawn one also gets.
- Relief: plains 30 to 50, rolling 50 to 80, forest 40 to 70, rugged 70 to 120 game units; smaller landforms (a 4x4 gets several
  rises, not one swell); the edge band 0.15 of the tile. Seen: plains 24 m, rolling 29, forest 29, rugged 38 on the steppes 4x4.
- The woods ringed the forest profile's tile, its middle one big clearing: the landform rose from the edges all round (a fixed
  `below` under a noise whose middle sat higher) and the forest field took the band's rise for slopes and its lowness for hollows.
  Fixed both ways: `below` is now the share of the ground inside the band under the edges' level (a quantile), and slopes and
  hollows count only from twice `edge_keep` in.
- The droplet erosion dug pits without end: its settings are for heights of about 1 over the map, and in cells a hollow's drop grew
  the capacity. The droplets now see the heights over the landform's span; the talus pass still in cells. Its change is faded by the
  band's weight once more, the droplets' by its square.

## Phases

Each phase ends with its tests (determinism: the same seed gives the same tile.wce and layers, byte for byte; a stage's reroll leaves
the others' output unchanged), a scripted run on the harness tiles with shots, and its docs in `docs/tools/tile/`.

0. **Spikes.** (a) The vik and vanilla cliff pieces: footprint, height, pivot, which side is the face (from their rigid models); how
   they chain (TDD's tiles that use them, as the rivers' cliffs followed the kit's settlements). (b) The vanilla 4x4 / 8x8 plains and
   rolling tiles: their entries, variations, sizes, trees and textures, the look the profiles start from. (c) The mixed grass and
   fields group (P9): one test tile with it, seen in the editor and in a custom battle in summer and winter (with the user). (d)
   Building scale limits for rocks (how large before they look wrong, collision and no-go).
1. **Framework and relief.** `tile_gen` core, profile loading, claims, the relief stage, the record, the editor's apply and reroll, the
   `tile_gen <seed> [profile] [reroll <stage>]` command. `river_tile_gen` moves onto the shared noise without changing its output.
2. **Height patches** (P1), by hand and as the features stage.
3. **Biome layer conditions** (P2) and the forests stage (hills carrying woods).
4. **Cliff biome** (P3), `cliffs.toml`, the cliffs stage.
5. **Playability check** (P7), caps and rerolls in the pipeline. Dropped for now (user, 2026-12-26: "no need for that phase, at least
   for now").
6. **Generate tile dialog** (styled as the biomes window: profile, seed and its reroll, per-stage reroll and main knobs) and **Save as
   variation** (P8). First user review of generated plains, rolling and forest tiles.
7. **Roads on road sets** (P4).
8. **Rivers on river sets** (P5): `river`, `river_shallow`, `river_crossing`, `river_ford`; `river_tile_gen` becomes a profile.
9. **Batch**: headless, N variations per set from a list of seeds into the projects, with a contact sheet of shots for review.
10. **Fields** (if P9 holds): the mixed group, and a fields stage. Tried and reverted (2026-12-26); left for later.

## Phase 1 notes (2026-12-26)

- `wce_tile::tile_gen`: `noise` (moved out of `river_tile_gen` unchanged, plus `warped_fbm` and a splitmix `Rng`; the river tile
  tests pass as they were), `profile` (the registry; `Params` reads numbers and ranges), `claims` (2 m cells, a bit set each, the edge
  band claimed), `record` (`tile_gen.wce`: seed, profile, rerolls per stage; a stage's seed is FNV(stage id, rerolls, seed)
  through splitmix), `relief`, and `run` (the stages in order over the base heights; each output's height added for the next).
- A run always makes every stage again from the record (no partial reruns): the stages are deterministic, so those not rerolled come
  out the same, and "the stages after it that read its output" needs no bookkeeping. Revisit if a stage gets slow.
- The relief scales itself so that the tile's heights **with** it span the drawn height (a bisection on the scale), and at least
  spans the profile's lowest height on its own (a tile already that steep still gets relief). On the 4x4 steppes plains, seed 7:
  plains 15 units, rugged 61.
- The editor's apply: the base is the height stack's composite without `tile_gen#` layers (or the field); the layers are replaced in
  one `change_stack` and the record set by its own command, joined into one undo entry. The `Generated` scene layer comes with the
  first stage that makes elements (Phase 2).
- Profile matching reads the entry's `tile_set` (the project folder is a variation's, `<set>/<size>/<variation>`).

## Phase 2 notes (2026-12-26)

- **Units, a Phase 1 bug fixed**: the height map holds the game's units, not the editor's metres (`terrain_height` is the map's value
  over `unit_scale`). Phase 1 divided the profile's game units by 2 and made half the relief it reported. Now a profile's ranges go
  into the map as they are; a patch's height is in the editor's metres (as its Inspector row says) and `HeightPatch::raster` writes
  it times `unit_scale`.
- `WceHeightPatch` follows the prefabs' ground (`prefab_ground.rs`): derived layers, owner `height_patch#<id>#<signature>` (outline,
  settings, variations), remade by `refresh_height_patches` (gate: history, structure, edits, drafts; before the prefabs' ground,
  the rivers and the roads, and in `finish_road_jobs`). No undo command of its own.
- The landforms (`tile_gen#`, `height_patch#`) are `UNDER_OWNERS`: under the user's height layers, so roads, rivers and hand paint
  go over them. Heights add, so only the roads' and rivers' grading sees the order.
- Shapes are read from the distance inside the outline (a dome and a ridge over the deepest distance, a plateau over the side width,
  an escarpment with a per-edge width by its facing). The roughness only pulls the foot inward, so the outline is the patch's base
  (P1's "base outline"). P1's "steep sides" are left to Phase 4, which can trace them from the composed heights.
- The features stage's sizes are an 8x8 tile's, scaled to the tile (a 4x4 half; at least 0.35): with the 8x8 sizes a 4x4 got one
  patch at most and never a ridge.
- The editor claims the tile's water (surface over the ground: rivers, lakes, the sea), roads (procedural and the kit's road
  splines) and buildings before the stages; features keep `clearance` past their reach from them, the relief fades out over
  `water_fade` from the water. Reported in the command's result (the steppes 4x4 has none: its blue shape is a deployment zone).
- A generate or reroll removes the generator's elements first (`wce_gen_stage`), the base heights read without their layers, and
  makes the new ones in the `Generated` scene layer; all one undo entry.
- The relief's `share` leaves part of the profile's range to the features (rugged 0.5, the others 0.6); the total is not fitted yet
  (the range stage, Phase 6, fits `min_height` / `scale` to whatever the tile spans).

## Phase 3 notes

- P2 is a slope condition only: a grid layer's `slope` (a `texture_rules::Range` in degrees, with `slope_fade`) weighs its chance,
  the slope from the lay's ground by central differences 1 m either side. Off by default, so the built-in biomes and the shore hashes
  are unchanged; the shore biome window's Advanced view has a Slope row. Height, hollow and distance-to-edge conditions were left
  out: the edge distance is the layer's `edge` span already, and nothing needs the others yet (add them with the cliff biome if its
  layers do). The standard biomes (trees, undergrowth, rocks) have no per-biome slope setting yet either.
- The forests stage reads the earlier stages' patches (`Context::patches`) and returns `WoodArea`s (outline, biome, seed); the
  editor makes them as biome areas (`adopt_biome` when the tile lacks the biome). One biome per tile, drawn from `biomes`.
- A hill's wood is its outline spilled outwards (`spill`), so it starts at the foot; no wood on basins. Open-ground woods come from
  `river_tile_gen::forest_areas` filtered by the claims (off water, roads, buildings by `clearance`; off the hills), taken in a random
  order up to `free`. A wood that would overlap another or pass the `cap` is skipped.
- The wood sizes started at 30 to 70 m (an 8x8's): on a 4x4 they were 20 m blobs; now 50 to 110 (forest profile 60 to 130).
  First look (4x4 steppes): forest seed 4 one hill wood and two open woods, 9 % of the tile; rugged seed 9, 2 to 4 %.
- Creating elements right after the generator's height layers change tripped the patched-index check (a building's snapped height
  stale): `apply_tile_gen` marks the index invalid after the layers change, so it is rebuilt rather than patched.

## Phase 4 notes (2026-12-26)

- With the user: cut escarpments (along noise-picked contours of the ground so far, whatever its slope there), mostly on rugged tiles
  (1 to 3; rolling and forest 0 to 1; plains none), the vik set first and the vanilla one as the fallback, a face higher than the
  pieces built of stacked rows of them.
- TDD 1.2 (`tdd_pack1_main_v1.2.0_rev.2` to `tdd_pack7_movie_v1.2.0_rev.2`) no longer ships the vik faces, curves and pillars that
  1.1 had: only `vik_cliff_base_01/02`, the rock piles and the embedded rocks. So the set is picked per piece: a set is taken only if
  the game's files have one of its faces, then filtered to the pieces they have (`CliffSets::pick`); with TDD 1.2 that is `vanilla`.
  The vik faces stay in `cliffs.toml` for packs that have them. The vik bases are 30 to 37 degree mounds, gentler than the step, so
  they are `bases` (dressing at the foot), not faces.
- First review (user, rugged seed 9): "the cliffs barely show up outside the ground, when their goal is to hide the ground". Two
  causes. The vanilla pieces' `top` was their bounding box's (8.2 units), but their flat top starts at 6.5 and their face reaches down
  to -4 (measured from their front profiles, the pivot added; the face is a near-vertical skin with a flat top plate about 5.5 m
  deep), so they stood too low. And the ground was a smooth slope up the face, which rose behind each row and buried most of it.
  Now the face's ground is stairs where pieces cover it: a riser for each row (at least 2 m wide, as the height map holds a metre a
  pixel; a 1.2 m riser and 0.5 m ledge blurred into a plain slope), hidden behind the row's rock, and a ledge (`ledge`, 2 m) under the
  row's top plate; rows stand for 80 % of the tallest face each. `foot` was added to the pieces (face height = `top` - `foot`); the
  vik tops were near their profiles' already (feet added). `turn` went from 20 to 8 degrees (a turned 35 u piece's ends left its
  riser), `taper` from 0.25 to 0.15 (the tapered ends, half of a cliff, were mostly bare slope).
- The step's ground must have no seams: the drop at a place is a blend of the line's samples near it (not the nearest one's, which
  jumped where a curling line's nearest part switched to its end and left bare vertical walls), with zero-drop points continuing past
  each end, and the side measured across the line's interpolated normal. The line is smoothed and trimmed where it bends more than 75
  degrees from its middle's heading; each end ramp is at least 1.1 m a unit of drop. A test walks rugged seeds for walls off the face.
- The pieces are `BUILDING_INSTANCE`s, freeform, tagged with the stage (`GEN_STAGE`) like the other stages' elements, so a reroll or
  a remove takes them; `Context::known` tells a stage which models the game has. Woods keep off the cliffs' claims.
- Not done: trees on the cliffs' tops (left for the biomes review with the rock rate).

## Phase 6 notes (2026-12-26)

- With the user: the panel in the Inspector, as the biomes' (the Tile tool has no floating windows; the first answer, a floating
  window, was on the wrong idea that the biomes had one); main knobs only (relief, landform, cliffs, forests and textures), each *From
  seed* or a value set; a change generates live, debounced; the profile's stages only (no stage turned on or off); Save as variation
  goes on with the new variation.
- A stage says its knobs (`Stage::knobs`: key, label, help, a number's range and unit, or a biome). The record holds the relief and
  the settings set (`Record::relief`, `Record::sets`; `<set stage key value>` in `tile_gen.wce`, the value as TOML), and `run` lays
  them over the profile (`Record::applied`). A number in place of a range still takes the seed's draw, so a knob changes its own stage
  and what follows from it, not the other stages' draws. `biomes` takes one name too.
- Live runs: the generator's inputs are read on the editor's thread (the cliff sets' keys the game has, as a set), the run is a job
  (`jobs.rs`) and its result laid when polled (`TileTool::update_generate` every frame) if the history's version is the one it was
  started at; one laid while the last laid is still the top of the history (its version) joins its undo entry. A debug build takes
  about 3 s a run on a 4x4.
- A crash after a few profile changes in the panel (user, 2026-12-26: index out of bounds in `TedScene::type_of` under
  `Tile::update_view`): the editor publishes its documents before the tool's update, and the panel's result was laid in the tool's
  update, so the view ran over element indices the lay had moved. The panel now publishes the document right after laying (as the
  editor does after an edit). Shown with a probe on the harness's rapid profile changes (`crash2.txt`, `generate_panel profile`): an
  instance 913 of 464 elements before, none in two runs after.
- Laying it selected the last element made, and a new selection closes the Inspector's detail panel: the generator now sets an empty
  selection hint.
- Save as variation reuses Save tile as: the next free name of the projects' entry (else the tile's own) and folders, and when the
  projects have no entry, the tile's own entry copied whole with the new variation added (Save tile as copied only the variation and
  gave it a new colour: right for a new tile, wrong for a variation). The save fits the range (harness: rugged seed 9 with relief 60,
  `ad` saved with min_height -11.5, scale 60.6).

## Phase 7 notes (2026-12-26)

- With the user: the generator lays its own road (a `WceRoadSpline`) between the links and the kit's painted road goes, the terrain
  being new; road types dirt and dirt_track only (stone and the rest once they exist); knobs for the type and width, the fences and
  their damage, and the wander and grade weight; tiles with no road link get a dead-end track when the profile asks.
- The vanilla road sets' tiles have no road elements: the road is painted, in the blend map's channel 8 (the third texture group's
  first: a thin line) over a wider band of channel 9, and the road ground type, on every road set but `roads_ambush` (mostly
  channels 9 and 10: an ambush map, left without a profile). The stage asks for channel 8 to come off (`paint`); its pixels and 8 m
  round them are filled from the ground around (outside in), as terrain layers under everything else, so the textures stage and
  the new road paint over them.
- Road tiles are often masked (`roads_8x5_straight_l0_r4`: a staircase of 128 m cells): the claims gained `Outside` and the edge
  band round the mask, and the landform and forests measure the edge round it (`Claims::edge_distance`); the route keeps off the
  outside and its outline costs as an edge (`road_route::route_within`), else the road ran along the flat band at the mask's
  outline in square corners.
- The routes came out with square corners and, once their points wandered, with zigzags and hairpins (the editor's road layout
  warned of turns of 90 to 180 degrees in 8 m). Fixed by: a 45 degree turn costing 20 m in the route (6 for the river tiles'
  roads), an end reached going out square to its edge (`arrive`), the points kept 12 m apart and hairpins (over 75 degrees)
  dropped before they wander, a wander capped at 0.3 of the nearer stretch and by the turns it makes, a branch ending where it first
  comes onto the road instead of running along it to its junction, and every stretch cut to 30 m at most: the road's curve is a
  uniform Catmull-Rom through its points, whose handle (a sixth of the way between a point's neighbours) loops past a short
  stretch beside a long one (a 37 m handle on a 12 m stretch made the 167 degree turns at the links). 16 runs on the two harness
  tiles: no warning left.
- A run of the panel with `wander 25` before those fixes never quit: the editor's road job on the looping line did not end (the
  quit waits for it). Not seen since (`stress.txt`: wander 30 on 7 seeds).

## Phase 8 notes (2026-12-26)

- With the user: the kit river is replaced (kept in the record; Remove or an undo puts it back) and its old bed filled and its paint
  taken off; starts and mouths too; knobs for the meander, the width and its variation, the shore (biome, reeds, stones) and the
  cliff bank; crossings as today's river tiles have them (a road over the river gets its ford or bridge from the roads code; a tile
  with no road a ford near the middle).
- The kit's river paint (measured, `river_paint.py`): blend channel 0 is the bed (about 0.8 inside), channel 12 its banks, and the
  ground type under the water deep water. The roads stage's `Unpaint` became general (ground types to clear, and the lines it is
  restricted to), so the rivers stage asks for those to come off near the kit river only.
- Kit facts: the `river_mouth` 2x2 tiles have no river element (carved and painted), so the stage leaves them; the big `river_start`
  tiles have only meshes; `river_start_2x2_small` has a river and a lake (`water_plane`), and its new river ends at the kit's spring
  by the lake. `river_crossing` has a wooden bridge, AI hints, no-go polygons, rocks and reeds by the river: the elements within 15 m
  of the kit river's water go with it into the record (`Stashed`: their text and parent layer), the rocks farther out stay.
- The claims on a regenerate counted the generated river's water and the generated ground (the tile's water read 1.2, 12.1, 9.2 %
  on three runs of one seed): the water map now takes the kit rivers alone and the ground from the base heights.
- The Y tile's branch ended at the old junction, off the new main river: an end within 10 m of another kit river's water is now
  moved onto the new river. The corner tiles' inner bank folded at the 90 degree turn: the line's corners are cut (Chaikin, 3
  times); a wide river (about 50 m on the crossing tile) still turned on its half width by the link, so its bends are eased until
  each turns on 1.5 times its half width (the test fails without it).
- User review (2026-12-26): on the user's `river_crossing/2x2_riv_bl_lt_road_lb_rt` (seed 1501968628, harness
  `~/wce_re/scratch/tilegen/user_run`: a copy of the user's project tile and settings, `u*.txt`) a stepped face with rock texture and
  no cliff pieces, and the dark band beside the Y tile's river. Measured (temporary prints of each height layer at a row of places),
  four causes:
  - The user's kit river cuts its own bed (a `river:` layer). The stages read the heights with it, the old bed was filled against
    them, then the river went with its layer: the fill stood over ground without the cut and rose by its depth (about 6 m over the
    banks, a cliff at its edge). A profile with a rivers stage now reads the heights without the kit rivers' own layers (the claims
    still read them, the kit's water standing over its cut bed).
  - The editor's bed for a drawn river followed the kit's cross-section, gentle out to 64 m x width / 45 from its middle (2.8 times
    its half width), and cut whatever stood over it; the landform had raised the ground there, and the bed shaved a band off the
    hillside with a crease at each side (the dark band). A bug of the bed (user): it now follows the kit's profile within the river's
    width only, its banks climbing at the bank slope from its edges (`river_bed::Channel::profile`). A first fix, a `Bank` claim the
    landform faded from, was dropped for it.
  - A river's end inside the tile (the Y's junction, a start's spring) was made at the ground and kept that water, so its bed cut
    under the valley's floor (a 2.6 m shelf). `GenRiver` carries the stage's water at every point, set on the river (the river's
    heights are the game units over the unit scale, as `river_links` puts an end on its link).
  - On a small tile the landform barely varies across it (a field of 0.32 to 0.41 over 80 m), and the scale to the drawn span made 5 m
    trenches of the fine octaves; the talus pass runs before that scale, so its slope did not hold (37 degrees for a talus of 28). The
    scale now gives way so the slopes (but the steepest 1 %) stay under the talus. Of 16 runs on the land and road tiles, rugged
    1 to 3, rolling 2, forest 2 and roads 2 and 4 came out lower, all within their profiles' relief.
- Open: restored elements go at the end of their layer, not their old place (the bytes of tile.ted differ in order after Remove, the
  elements are the same). A start tile with no road gets a ford too. The rugged tiles' slopes now hold their talus (36 to 40
  degrees) outside the cliffs, a change to the look reviewed in Phase 4: to check with the user.

## Phase 9 notes (2026-12-26)

- With the user (grill): a **Generate variations...** dialog in the Tile tool (pick tile sets, a count; progress and cancel) and a
  `tile_gen batch` command doing the same in `--script` runs. A batch covers whole tile sets, all their sizes; each entry a profile
  covers gets N variations by its set's profile; 1x1 tiles and tiles no profile covers are skipped and listed. Seeds are random (from
  the clock), kept in each variation's record. A batch run again adds variations (the next free names); earlier ones stay. The review:
  in the projects folder, `tile_gen_review/<date-time>/`, one PNG sheet per tile (a top view and a low oblique view per variation,
  labelled with its variation, profile and seed) and a text report (made, skipped and why); `tile_gen reject <tile> <variation>...` and
  buttons in the dialog's results delete the variations not wanted (only generated ones, never vanilla or hand-made).
- Built: `wce_tile::tile_gen::batch` (the plan, the sheet, `reject`), `wce_tile_tool/src/batch_generate.rs` (the dialog, the run as a
  state machine in the tool's update, a step a frame: open, generate off the thread, save, wait for the models, trees and grass, shoot;
  the next variation opens the tile again), the 5x7 label font moved from `wce_ui_model` to `wce_formats::pixel_font`.
- Rejected variations are moved to `<projects>/backup/tile_gen_reject/`, not deleted (the entry as it was goes with them).
- A kit entry lists variations the kit may not have (the Gaul sets' tiles have no folders in the vanilla kit; `plains_3x1`'s
  `3x1_aa` has a height map that is not a PNG): each tile starts from its first variation with files, a tile with none is skipped, and
  a tile that does not open is a failure in the report; the batch goes on.
- The shots: the game's view (`render_offscreen`), the top view's eye just above the tile's highest ground (the game's fog grows with
  the distance from the eye: from 6000 units up the tile was white), the low view at 0.7 of the tile's longer side, pitch 0.35. The
  editor's view (tried) draws the overlays (areas, the tile's border).
- Harness: `~/wce_re/scratch/tilegen/batch_run` (empty projects, the user_run settings), `b1.txt` (2 per tile of
  `gaul_light_forest_rugged`, 71 s), `b3.txt` (reject: `aa` refused, `aj ai` taken back), `b4.txt` (`plains`: 1x1 skipped, `3x1`
  failed, three made); the sheets in `projects/assembly_kit/tile_gen_review/`.

## Phase 10 notes (2026-12-26)

- Tried on the farm sets (`farm_western`, `farm_eastern`, `farm_nordic`, `farm_sassanid`, each its own profile) and reverted
  uncommitted: the user found the results "quite bad" and left the farm generator for a later development. Nothing of it is in the
  tree.
- What was built is kept as a patch against 7b58fe96, with the plan as it stood (the grill's answers, the vanilla farm survey, the
  design and what the runs showed): `~/wce_re/scratch/tilegen/phase10_fields_parked/` (`phase10_fields.patch`, `git apply` from the
  repository root; `tile_generator_plan_with_phase10.md`). In short: a `fields` stage of procedural parcels (greedy rectangles along
  the contours and roads, `field_*` decals tiled over agri paint, `border_1` decals, `lowfence_3` fences or a `Hedgerow` biome
  strip), orchard prefabs fitted by their footprints, small farmsteads; the vanilla farm content taken off by name patterns and kept
  in the record (a `by` field on the stash); each field a `UserInstanceGroup`.
- Lessons for the next attempt: the crop paint must go over the texture rules' layer (under it the rules hide it); the agri texture
  of these sets is a green crop, so the look rests on the decals; parcels as plain rectangles tiled with small decals read as a grid
  of stripes, nothing like the vanilla fields' large `global_fields_*` decals and hand-shaped quads.

## To do later

The plan's phases are done; these are left for later (user, 2026-12-27), none blocking the branch:

- **Fields (the farm generator).** Parked: the patch and the earlier plan are in
  `~/wce_re/scratch/tilegen/phase10_fields_parked/` ("Phase 10 notes"). A new try wants large field decals and irregular plots, not
  rectangles tiled with small decals.
- **Playability check** (Phase 5, P7): the unwalkable-share caps and the rerolls in the pipeline. Dropped for now.
- **Biomes review** (its own thread, on how biomes work): the biomes' rock rate (the user after the rework's first pass, 2026-12-26:
  "looks way better now"); trees on the cliffs' tops; the rock formations' softer feet and less regular shapes.
- **Forest numbers:** the forest cap and the window rule's numbers are still the starting values above; tune them from use.
- **Regional looks:** which biome presets per region (steppe, mediterranean, desert, atlantic, gaul) exist or must be made (Phase 0b
  lists them).
