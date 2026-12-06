# Edit performance on large tiles

Making the Tile tool's edits and frames cheaper on large tiles (the reference: TDD's `wildmen_city_a/medium`, 50 723 instances, opened
with `open_exported` from the packs). Measured with release builds and `wce --live --script` (fixed-step runs also sort the draw sets'
instances, which interactive sessions never do); harness and scripts in `~/wce_re/scratch/id_perf`. What the code does now:
[performance.md](../performance.md).

Status (2026-12-06, branch `perf-structural-edits`): done: the overlay cache no longer rebuilt by an edit (the highlight's own buffer,
selection masks ignored), the element index's serial pass halved (15.6 -> 7.5 ms), the Scene panel's tree rebuild (10-15 -> 4 ms), the
polygon fills cut at flat blocks (overlays 6.1 -> 3.4 ms of GPU a frame), the depth readback (step 4). Next: the user's choice on the
depth analysis (step 4), then step 5.

## Steps

1. On another branch, not here: `refresh_rivers` runs on every `update_view` (about 7 ms after any edit, a move too, with no river
   touched).
2. On another branch, not here: the minimap's siege overlay is drawn again after every edit (about 5.5 ms).
3. On another branch, not here: the building columns (3.5 ms) and `follow_vegetation_inputs` (2.5 ms) after every edit.
4. Not the draw lists: they already follow adds and removes (`update_draws`, well under 1 ms). The renderer's extra time on an edit
   frame (about 28 ms) was the shadows' depth analysis reading the G-buffer's depth back on the CPU: the staging copy is uncached
   memory under DXVK on the iGPU, read 4 bytes at a time; it was read only when the GPU had finished the frame before, which an edit
   frame's long CPU work let it do. Now the rows are copied out whole first (the same texels, the same range) and live runs read the
   oldest copy of a ring of 4 (the tone map's pattern): an edit frame's renderer 42 -> 24 ms. Left: the copy still costs about 11 ms a
   frame on the iGPU. Options for the user: the game's own reduction on the GPU (`analyse_depth_gpu`, already used with MSAA; closer
   to the game, but other shadow splits without MSAA, so the look and the reference captures change), or the analysis every few frames
   in live runs.
5. The element index patched in place after a structural edit instead of rebuilt (about 6 of its 7.5 ms).
6. Done: the editor's overlays on the GPU (`editor overlays`, was `display + overlay`).
