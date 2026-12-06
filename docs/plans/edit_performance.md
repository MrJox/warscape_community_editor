# Edit performance on large tiles

Making the Tile tool's edits and frames cheaper on large tiles (the reference: TDD's `wildmen_city_a/medium`, 50 723 instances, opened
with `open_exported` from the packs). Measured with release builds and `wce --live --script` (fixed-step runs also sort the draw sets'
instances, which interactive sessions never do); harness and scripts in `~/wce_re/scratch/id_perf`. What the code does now:
[performance.md](../performance.md).

Status (2026-12-06, branch `perf-structural-edits`): done: the overlay cache no longer rebuilt by an edit (the highlight's own buffer,
selection masks ignored), the element index's serial pass halved (15.6 -> 7.5 ms), the Scene panel's tree rebuild (10-15 -> 4 ms), the
polygon fills cut at flat blocks (overlays 6.1 -> 3.4 ms of GPU a frame). Next: step 4, then step 5.

## Steps

1. On another branch, not here: `refresh_rivers` runs on every `update_view` (about 7 ms after any edit, a move too, with no river
   touched).
2. On another branch, not here: the minimap's siege overlay is drawn again after every edit (about 5.5 ms).
3. On another branch, not here: the building columns (3.5 ms) and `follow_vegetation_inputs` (2.5 ms) after every edit.
4. The renderer's draw lists made again after an add or a delete (10-15 ms): patch the added and removed entities in, as moved ones
   already are.
5. The element index patched in place after a structural edit instead of rebuilt (about 6 of its 7.5 ms).
6. Done: the editor's overlays on the GPU (`editor overlays`, was `display + overlay`).
