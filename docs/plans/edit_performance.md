# Edit performance on large tiles

Making the Tile tool's edits and frames cheaper on large tiles (the reference: TDD's `wildmen_city_a/medium`, 50 723 instances, opened
with `open_exported` from the packs). Measured with release builds and `wce --live --script` (fixed-step runs also sort the draw sets'
instances, which interactive sessions never do); harness and scripts in `~/wce_re/scratch/id_perf`. What the code does now:
[performance.md](../performance.md).

Status (2026-12-06, branch `perf-structural-edits`, on master with the strokes' rebuild work): done: steps 1-6, the avoidable full
republishes (cases 1-7 below) and the polygon fills kept across a full republish. A duplicate, delete or undo on the reference tile is
one frame of 35-57 ms CPU (idle 8.6 ms); a full republish 207-227 ms (was 420). Nothing left in this plan; ready for review.

## Steps

1. Done: `refresh_rivers` after every edit was 7.3 ms, 6.5 of it the bridges' footprints (`bridge_covers_cached`): finding the
   real buildings read every building's key text and its category (`real_building_elems_of`). From the index now (type and key by
   number, each key's category once): 1 ms.
2. Done: the minimap's siege overlay (5.5-6 ms) was read again after every renumbering edit. Now only when what came, went or moved
   feeds it (`Tile::changes_feed_siege`: layers, buildings, the siege AI, deployment zones, no-go regions, capture locations,
   walls): a building's copy still does, a tree's no longer.
3. Done: the building columns (3.5-4.2 ms -> 1.9-3.4 ms; what is left is the gather and the entities of the building that changed):
   each building's hash is kept with its columns and pieces, the joints are found through a grid of cells (each column against every
   other was quadratic; checked equal on the reference tile), only the buildings whose hash changed are walked again.
   `follow_vegetation_inputs` (2.4 -> 1 ms): the trees' key, scale and placement from the index, not their attribute texts.
4. Not the draw lists: they already follow adds and removes (`update_draws`, well under 1 ms). The renderer's extra time on an edit
   frame (about 28 ms) was the shadows' depth analysis reading the G-buffer's depth back on the CPU: the staging copy is uncached
   memory under DXVK on the iGPU, read 4 bytes at a time; it was read only when the GPU had finished the frame before, which an edit
   frame's long CPU work let it do. Now the rows are copied out whole first (the same texels, the same range) and live runs read the
   oldest copy of a ring of 4 (the tone map's pattern): an edit frame's renderer 42 -> 24 ms. Left: the copy still costs about 11 ms a
   frame on the iGPU. Then (the user's choice, a visual change accepted) the game's own reduction on the GPU without MSAA too, as
   with it: only one texel is read back. The renderer's CPU time 16 -> 4.5 ms a frame at rest, about 17 ms on an edit frame; with
   shadows on, the captures of the tile differ by the new splits (mean 0.5 to 4.9 levels of 255 in four views).
5. Done: the element index patched by the splice command of an edit that adds or removes whole elements (`Tile::patch_index`),
   built in full otherwise; debug builds compare every patch with a full build (135 patches in the crate's tests, the four edits of
   `live.txt` on the reference tile). After a delete or undo: index 8-11 -> 0.6 ms, `publish_change` 13-16 -> 5 ms, the edit frame
   52-79 -> 44-64 ms CPU.
6. Done: the editor's overlays on the GPU (`editor overlays`, was `display + overlay`).

## Full republishes

An edit whose command does not say what it changed (`SpliceEffect::Structure`, `TileFlipCommand`, a joined command holding one) or
that leaves more than one change waiting publishes the whole tile again: 420 ms on the reference tile (AC power; the polygon fills
made again 132 ms of it, the renderer 71 ms, the minimap's siege overlay 25 ms), against 40-70 ms for an incremental edit. The
avoidable ones, by value:

1. Done: a move to a layer (`move_items`, the Scene panel's drag; `move_to_layer`). 413 -> 63 ms, its undo 405 -> 51 ms.
2. Done: Group, Group into layer, Ungroup. About 63 ms, and their undos.
3. Done: the Inspector's edit of several items (`push_splice_attrs`): flags and export types follow as a layer's eye
   (`SpliceEffect::Shown`), positions and orientations of instances that are not layers as the gizmo's moves (`Touched`), with a
   surface mode their entities are made again (`Remade`); a layer's position still publishes in full. About 48 ms.
4. Not a case: a flip of the selection already only touches its items (`push_splice_touching`); `TileFlipCommand` is the whole tile's
   flip, where everything changes.
5. Done: the area brush (`area_stroke`, the biome brush too): the area goes and comes back with its points, its copies come
   (`Step::Went` / `Step::Came`); an area whose parent is not a layer publishes in full.
6. Done: an undo entry of several commands (Draw river snapped to its links; `join_last`) with one renumbering: the scene follows it,
   then the elements made again (`Remade`) and the items the other commands touched, each by its number before the renumbering and
   after it (the commands' items are numbered as the list was when they ran). Two renumberings, or one with a change of what is
   shown, still publish in full.
7. Done: a shape that replaces one in a holder (`new_items.rs`): the replaced one goes, the new one comes, the holder is refreshed
   (`Renumbering::touched`); the index is built again for it (the holder's own entry follows its shapes).

Bakes, generators, variation folders, resizing and the game view stay full. Cases 1-2: the edit records its steps (`shift::Step`:
blocks moved, spans that came or went; `TileDocument::move_stepped`), checks them against the list before and after (each element's
type, its parent's new number), and the splice command (`SpliceEffect::Renumber`) patches the index (`patch_index_renumbered`: what
came or moved parsed and composed again) and has the scene renumbered, what moved made again as an added item is. A move from or
into something other than layers (a holder, an instance) or steps that do not check out publish in full as before. Checked: the
crate's partial-publish test (each edit, its undo and redo, against a new publish), debug builds' index check on the reference tile.

## Polygon fills across a full republish

Still applicable after master's stroke work (`Tile::ground_changed` rebuilds only the fills under a stroke; it does not touch the full
publish). A full publish already kept the fills aside (`spare_covers`) and took each back by its key, yet 14 fills (deployment zones,
about 500 m across) were built again every time, 131 ms: `rebuild_polygon` rebuilds every other polygon of a deployment zone with
the one asked for (a hole of one is another), so the zone's first polygon took its siblings' kept fills, and each sibling then found
neither. `cover_for` now takes the polygon's own fill first when its key matches. Measured with every republish forced full: the
polygons 176 -> 12 ms, the full republish 364-391 -> 207-227 ms (the rest: the renderer's new entities, about 65 ms; `update_view`
19 ms; the vegetation and the other entities).
