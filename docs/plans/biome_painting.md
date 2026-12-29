# Biome painting

## Status

2026-12-29, branch `feature/biome-painting`. All four steps are done and wait for the user's review; stable vegetation (docs/re/vegetation.md,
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

## Plants round the rocks (2026-12-29)

`rock_plants` (docs/tools/tile/biomes_and_area_brush.md, *Plants around rocks*). Per rock of a flat 400 m square, at 0 and at the built-in
0.75 (plants inside the rock, within 0.7 m of its base, 0.7 to 5 m off; trees inside):

| Biome | 0 | 0.75 |
|---|---|---|
| Broadleaf wood | 1.26, 1.01, 9.31; 0.20 | 0, 4.52, 6.33; 0 |
| Pine forest | 0.56, 0.48, 3.96; 0.24 | 0, 2.14, 2.55; 0 |

It takes about 13 ms more for the whole square, off the editor's thread. The prototype's figures (5.1 plants inside a rock) were for rocks
drawn at twice their size.
