# Biome painting

## Status

2026-12-29, branch `feature/biome-painting`. All four steps and the brush as a spray can (below) are done and wait for the user's review; stable vegetation (docs/re/vegetation.md,
*Stable tiles*) is done on the same branch. So are the plants round the rocks (below). Harness: the scripts in
`~/wce_re/scratch/biome_paint` (`live1.txt` a stroke held, ended, cut and given up; `live2.txt` a 24,000 plant wood, run with `--live` for
frame times; `soft.txt` a polygon softened).

## What it is

The biome areas' polygons and whole-area generation, made to work as a biome painter (Prehistoric Kingdom's): plants appear under the brush,
edges blend, a stroke costs what it touches.

1. An area made again swaps only the plants that differ, and what is new pops in.
2. A soft brush paints a strength, shown live and made in blocks of 48 m.
3. An area's contents can be made objects of the tile.
4. Edges: trees thin out before bushes, textures break into patches and follow the hollows.

## Choices to review

- **An area stays a generated area**, with a strength on its polygon, not loose objects: it can still be rerolled, given another biome and
  follow the ground. *Make objects* is the way out, one area at a time.
- **Painting over another biome's area grows that area**, as before; it does not replace it. Making the two cross-fade would mean cutting the
  other areas in the same stroke.
- **A polygon area keeps its look** until it is painted on or softened, so tiles made before this don't change.
- **The exclusion runs 4 m or so past the plants**, and over holes erased inside an area: the game's own trees don't grow there.
- **No decals along the border**: only bushes and textures.

## Numbers

A stroke over a wood of 24,000 plants on an 8x8 tile, held for 150 frames: 14 ms a frame on average, 25 ms at the 95th percentile. A block
job takes 9 ms and a texture job 21 ms, both off the editor's thread. Making the wood objects takes one frame of about 140 ms.

## The brush as a spray can (2026-12-29)

As Prehistoric Kingdom's nature brush, read off a recording frame by frame: plants come in one by one at random places under the brush
for as long as it is held (its cost counter goes up with the mouse nearly still), going over a place again in the same stroke fills its
gaps, the counter stops once it is full, and nothing placed changes. The first try here, a stroke adding its strength once, was not
that.

- **The density adds up by time**, 6 times the biome's own a second at full strength, up to 3 times it. Stopping at the biome's own would
  leave its gaps (Broadleaf wood: 13% of the ground more than 6 m from a tree, at three times 1%).
- **What stands stays**: over 40 steps of a stroke nothing that came went or changed (`what_a_stroke_laid_stays_as_it_is_...`). Settling
  the trees' room as the density stood lost 15 to 22% of them a pass row by row, and a few at the brush's front by their numbers.
- **No edge band** in what the brush paints, for the same reason: no bushier, lower border; the falloff thins it.
- **Older areas** keep their cover: 12 built-in biomes by 3 polygons, whole and by blocks, came out the same.
- Harness: `~/wce_re/scratch/passes` (`spray2.txt` three sweeps in one stroke and a held brush, `live.txt` a dense wood's times).

## Plants round the rocks (2026-12-29)

`rock_plants` (docs/tools/tile/biomes_and_area_brush.md, *Plants around rocks*). Per rock of a flat 400 m square, at 0 and at the built-in
0.75 (plants inside the rock, within 0.7 m of its base, 0.7 to 5 m off; trees inside):

| Biome | 0 | 0.75 |
|---|---|---|
| Broadleaf wood | 1.26, 1.01, 9.31; 0.20 | 0, 4.52, 6.33; 0 |
| Pine forest | 0.56, 0.48, 3.96; 0.24 | 0, 2.14, 2.55; 0 |

It takes about 13 ms more for the whole square, off the editor's thread. The prototype's figures (5.1 plants inside a rock) were for rocks
drawn at twice their size.
