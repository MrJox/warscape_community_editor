# Biome painting

## Status

2026-12-29, branch `feature/biome-painting`. All four steps are done and wait for the user's review; stable vegetation (docs/re/vegetation.md,
*Stable tiles*) is done on the same branch. Next, if the user wants it: plants round the rocks (below). Harness: the scripts in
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

## Not built yet: plants round the rocks

Prototype of 2026-12-29 (`~/wce_re/scratch/veg_results/prototypes.patch`, `Broa.png`, `Pine.png`): a biome's small plants near a rock move to
its base. Per rock of a Broadleaf wood: plants inside the rock 5.1 to 0.9, within 0.7 m of its base 1.7 to 11.1, 0.7 to 5 m off 11.1 to 5.9.
Trees stand inside rocks today too. To build: the rock's real base outline, trees and plants kept off it, a *Plants around rocks* slider (0:
today's), and its reach added to `block_margin`.
