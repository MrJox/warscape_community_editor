# Every editor at 144 fps

**Status** (2026-12-26, branch `perf/editor-frame-rates`): steps 1-5 done, step 6 not started. Next: the brush stroke, if it is wanted.
Harness: `scripts/perf/` (`run.sh nav|edit|paint|cinematic`). Numbers and what the code does: [performance.md](../performance.md), "Every
editor at 144 fps".

Goal: every frame of every editor within 6.94 ms on the development PC, also under heavy loads, with the images unchanged.

## Steps

1. Done: measure every editor; `vsync off` measures a frame's cost, not the monitor's rate.
2. Done: the Tile, Terrain and UI tools (walks of the whole scene each frame, lists rebuilt each frame).
3. Done: armies in the Cinematic tool (poses and instances on the pool, kept while nothing moves).
4. Done: soldiers culled by view, and by where their shadows can fall.
5. Done: the images compared with the build before (every tool, fixed step), the gates, the changed crates' tests.
6. Not started: what still goes over: a brush stroke (about 8 to 9 ms a frame) and its end (45 to 55 ms once), new ground while panning,
   the camera among thousands of men (the shadows' triangles: a finer cull than crowds).
