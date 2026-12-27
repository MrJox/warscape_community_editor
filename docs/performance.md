# Performance

The passes below are dated logs; the first was made on the C++ editor (2026-10, between Phase 6 and Phase 7) and its code moved to the
Rust crates named in brackets. The tools for measuring are at the end of the first pass ("Tools for the next person").

## Performance pass (between Phase 6 and Phase 7)

Target set by the user: the Tile tool on `tdd_settlement_dunedain_cities/dunedain_city_osgiliath/minor` (a 45 MB `tile.ted`, 130 000 XML elements, 77 633 instances of which 26 984 buildings,
a 1280 x 1280 height map) at 60 stable fps or better, and the tile loading in under a second. Measured on this machine (RTX 4070 Ti SUPER, 16 logical CPUs, default adapter = the high
performance one).

| | before | after |
|---|---|---|
| frame time, whole tile in view | 579 ms (1.7 fps), p99 1.2 s | 5 to 7 ms (140 to 270 fps), p99 under 9 ms |
| close-up orbit / zoom in and out | not usable | 150 to 270 fps |
| dragging a building | a full rebuild per frame | 205 fps |
| brush stroke | 53 fps | 137 fps |
| duplicate / delete a building | 0.5 to 0.9 s | about 55 ms (one hitch) |
| `tile` command to first image (files cached) | 5.7 s of frame time plus 3 s of model loads | 0.37 to 0.45 s |
| every model and texture in place | 6 to 7 s | about 0.5 s later (full-resolution textures follow in the background) |
| first open with an empty extraction cache | 24 s | first image 0.9 s, buildings appear while the pack tool extracts them |
| memory held by one structural edit (undo record) | two copies of a 150 MB XmlDoc | a few hundred bytes of text splices |

The integrated AMD GPU (`WCE_GPU="AMD Radeon"`) is GPU bound at 20 to 30 fps in the same views (the four shadow cascades dominate: `gfx shadows off` gives 58 fps); the editor does not pick
it by default (`wce_render::gpu_adapter`: the high performance adapter unless `WCE_GPU` names another).

### What was slow (profile of the first measurement; the numbers come from `perf` and `profile`)

* Every mesh of every entity was one `Map` + one draw call, in the camera pass, in four shadow cascades and in the six faces of the environment cube: well over 100 000 draw calls per frame,
  no culling, always LOD 0. CPU 579 ms, GPU 593 ms.
* `std::istreambuf_iterator` read every file byte by byte: a 4 MB texture took 3 ms, a 45 MB tile 240 ms.
* Models and textures loaded one after the other on the render thread (3 s), `piece_bounds` parsed every building model once more (0.3 s).
* `rebuild_items` walked and re-parsed the ancestors of every instance (0.5 s, twice), `rebuild_batch` looped all markers once per type.
* The Outliner (since removed) copied and drew the whole element tree every frame (14 ms); a moved building rebuilt the draw list of the renderer (90 ms); a brush step rebuilt it too.
* A structural edit re-parsed the 45 MB file twice and copied the whole document for the undo stack.

### What changed

**Foundation.** A thread pool for parallel loops (rayon in the Rust port) and a prioritised job pool with re-ranking and cancelling
(`wce_foundation::jobs::JobPool`), scope timers (`wce_foundation::profile`, `wce_prof!`), whole-file and ranged reads in one call.

**Renderer** (`wce_render`):
* `DrawSet` (`wce_render::draw_set`): every mesh entity is one item in parallel arrays (bounding sphere, 3x4 matrix, model, flags: structure of arrays); every mesh at every LOD is a batch. A view (camera,
  shadow cascade, environment face) culls the items in parallel (frustum, screen size, LOD by distance), sorts the survivors by batch with a deterministic counting sort, and the renderer writes
  one instance buffer per view and issues one `DrawIndexedInstanced` per visible batch (about 4 700 draw calls for all views of the Osgiliath frame). The instance buffer is a ring with one
  `Map` per view.
* LODs: the model cache loads every LOD of an RMV2 (the files always have them: 1 to 5, switch distances 100 to 1000 m) and the draw set picks one per instance. Only entities with
  `MeshInstance::lod` / `Terrain::lod` use LODs and the size culling (the weather sample map keeps LOD 0 so that its pixels stay what they were). Shadow casters use coarser LODs in the
  farther cascades and skip casters smaller than `shadow_min_texels` shadow texels.
* An orthographic view (Top-down, the Cinematic tool's Layout) has one distance for the size culling and the LODs of its buildings,
  props and trees (not of soldiers, grass or a campaign map's vegetation): the one at which the battle camera shows as much ground
  (`draw_set::ortho_distance`). Its trees stop before their billboard.
* Terrain: patches of 64 x 64 cells (full resolution: 1280 x 1280 vertices for Osgiliath, the old tool downsampled it to 427 x 427), each with up to five index buffers on one vertex buffer
  (stride 1, 2, 4, 8, 16), skirts that close the cracks between patches of different detail, frustum culled per patch. A new height payload rebuilds only the patches whose heights (plus the margin
  the normals read) changed; terrain has its own draw set, so a brush stroke does not touch the 36 000 building items.
* Picking draws the visible items of both sets with an id stream (`TEXCOORD0` per instance) instead of one draw per entity.
* The scene overlays (markers, polygons) are transformed to world space once and reused until the scene changes; the grid and selection outline are added per frame.
* The shadows' depth analysis is the game's reduction on the GPU (`analyse_depth`), with or without MSAA; only its one texel is read
  back, from the oldest of a ring of 4 copies in live runs (fixed-step runs the previous frame's, waiting for it). The CPU scan of the
  G-buffer's depth it replaced read uncached staging memory under DXVK on the iGPU: 28 ms a frame, 11 ms with its rows copied out
  first; the renderer's CPU time on `wildmen_city_a/medium` went from 16 to 4.5 ms a frame.
* A polygon's fill on its cover (`tile_document/cover.rs`) is cut at blocks of up to 32 cells where the cover is flat within 10 cm, and
  a block no edge crosses is one quad: the polygons of `wildmen_city_a/medium` went from 1.66 to 0.78 million triangles, the overlays
  from 6.1 to 3.4 ms of GPU a frame on the iGPU (`editor overlays` in `perf full`; the editor's passes after the image have timers of
  their own).
* `RenderScene`: dense id index (ids are sequential), `reserve`, a log of entities whose matrix changed (`moved_since`) so a dragged building patches one item, and revisions that tell structure
  changes from terrain and overlay payload updates.
* `ModelCache` / `TextureCache` are thread safe and asynchronous: `try_get` queues a load on the io pool, nearest model first, and returns nothing until it is ready (the renderer keeps
  asking, `revision()` says when something finished); `model()` blocks (fixed-step runs request everything in parallel and wait once, so frame N is the same every run).
* Texture mip streaming: a large DDS first loads only its small mips (it reads the tail of the file: a 2048 x 2048 DXT5 texture becomes 256 x 256 and 1/64 of the bytes), the full texture
  loads in the background after the models and replaces the view at the start of a frame (`pump` in `wce_render::model_cache`). Off in fixed-step runs.
* Environment cube, shadows, G-buffer share the same culling code; GPU time per pass is measured with timestamp queries (`GpuTimer`).

**Tile tool** (`wce_tile_editor::tile_document`):
* the element index (`tile_document/index.rs`): one parallel pass over the XML elements (type, position, orientation, scale, building key, polygon flag) and one sequential pass for the parent chains replace the per
  instance walk; `is_instance`, `world_position`, `world_matrix` read it. Kept in sync by attribute edits (`index_edited`) and patched by structural ones (`patch_index`).
* A biome area or shore made again swaps only the plants that differ, and takes the rest out in one pass
  (`tile_document/generated.rs`). They were all removed one by one, each removal going over the scene: a small stroke on a wood of
  23 000 plants on `terrain_rolling_hills/8x8/aa` was a frame of 4.4 s, on a marsh of 59 000 one of 27 s; now about 30 and 60 ms.
  A painted area is made in blocks of 48 m (`biomes.rs`, `biome_patches`): a stroke under way remakes and compares only the blocks it
  reaches, one job at a time, on the heights and the keep-off taken once a stroke (`BiomeGround`).
* Markers (everything without a model) are grouped by type in structure-of-arrays form; draw-distance culling is a loop over three float arrays. Pick: a uniform grid over the ground plane and a
  ray walk through its cells instead of testing 77 000 spheres.
* Opening: the scene parses while the tile database and the height map load; models are not read at open any more (the draw set requests them, the document learns from the model cache which
  ones failed and turns those buildings into boxes, `poll_models`); a background job extracts the building pieces and their textures from the packs in batches on the first open.
* Structural edits (duplicate, delete, add, move to layer, polygon points): `XmlDoc::splice` patches the element table in place (no re-parse) and records the text change; the undo entry is that list
  of splices (`TedSpliceCommand`). `bake_pending` turns pending attribute edits into text first, so a record always refers to the text the undo stack leaves behind (last in, first out).
* After a structural edit that adds or removes whole elements (`SpliceEffect::Shift`) the splice command patches the element index
  (`Tile::patch_index`): the elements that went leave its arrays, those that came are parsed and composed alone, and the world
  transforms are not renumbered. It is built in full again (15.6 -> 7.5 ms on `wildmen_city_a/medium`, 50 723 instances: model keys
  and rotation matrices in its parallel pass, runs of one element type skipping the name's hash) for a combined project's view, an
  edit inside an instance (a polygon's points) and any other edit. Moves to a layer, Group and Ungroup record their steps
  (`shift::Step`) and are followed the same way (`SpliceEffect::Renumber`): the index patched, the scene renumbered, only what moved
  made again (413 -> 63 ms there, against a full republish); so are the area brush's strokes and a holder's shape replaced (the
  holder refreshed). An undo entry of several commands follows its one renumbering, then the elements made again and the items the
  other commands touched, by their numbers before and after it. What follows an edit reads the index rather than attribute texts
  (the real buildings for the rivers' bridges, the trees' inputs), the building columns keep a hash per building and find joints
  through a grid, and the minimap's siege overlay is read again only when what changed feeds it: `update_view` after an edit there
  14 -> 6 ms, the edit frame 35-57 ms CPU. A full republish keeps the polygons' fills by their key, a polygon its own first (the
  deployment zones' were built again, each zone's polygons rebuilding one another): 420 -> 207-227 ms there. Debug builds check every patch against a full build. On that
  tile the index after a delete or undo went from 8-11 ms to 0.6 ms, `publish_change` from 13-16 ms to 5 ms. The scene follows by
  renumbering (`tile_document/shift.rs`). The selection highlight has a GPU buffer of its own and the renderer ignores changes of
  selection-mask overlays, so an edit no longer collects every overlay of the scene again (30 ms there). The Scene panel's tree pairs
  an open layer's shown children with all of them in one walk and makes keys only for rows that open (10-15 -> 4 ms). With the live
  clock (`wce --live --script`), a delete or undo there is one frame of 45-65 ms CPU (idle: 9 ms CPU, GPU-bound on the iGPU): mostly
  `update_view` (steps 1-3 of docs/plans/edit_performance.md) and the tree. Fixed-step runs cost more: their draw sets also sort each
  batch's instances (`DrawSet::stable`, `drawset.order_stably`), which interactive sessions never do.

**Vfs**: extraction requests from many threads combined into one pack tool call, 130 single-file calls became about 10 (gone with the
server: the packs are read in-process now, [vfs.md](vfs.md)).

### Tools for the next person

* Status bar (right): frames per second and milliseconds of the last 60 frames; not in fixed-step runs (their shots must not depend on the machine).
* `perf [reset|full]`: frame time (mean, p95, p99, worst), draw set statistics, GPU time per pass and, with `full`, the CPU scope timers. `profile [reset]`: the scope timers alone. `vsync off`,
  `gfx <feature> on|off` (shadows, ssao, fog, clouds, ...), `gfx lod_scale|min_pixels|shadow_min_texels <x>`, `wait_loaded [s]` (script: until models and textures are in, prints how long it took).
* `wce --live --script file.txt` runs a script with the live clock, background loading and the real mouse (the default for scripts is the fixed-step clock). Scenario scripts used for the
  numbers above are in `scripts/perf/` (`nav.txt` orbit and zoom, `edit.txt` drag, brush, duplicate, delete, undo, `load.txt` opening,
  `paint.txt` a ground types stroke and a texture paint stroke: `scripts/perf/run.sh paint <tile folder>`).
* Gates: `perf_check` (thread pool, frustum and LOD culling, DDS stream plan, element index against the transform walk on three tiles, pick grid against brute force), `xml_splice_check`
  (in-place structural edits against the re-parsing ones, undo and redo exact). Both in `scripts/gates.sh`.

### Differences the gates show (explained)

* The two tile captures (`capture_tile_*`) were re-baselined: terrain at full resolution instead of every third sample, skirts close the pinhole cracks between patches (black pixels in the old
  captures), LODs on building models, buildings drawn in batches. They were compared by eye against the old ones (`build/gates_base_p6`).
* The weather window shots and wce captures accept one level in under 0.05 % of the pixels (4 pixels in the dry shot): meshes of one kind are now drawn together, so surfaces at exactly the same
  depth can resolve the other way. The sample map's pixels are otherwise identical.
* `render_check`: "houses in view 8, picked right 3" became "picked right 6" (same tie-breaking reason in the id pass); the check is a lower bound and stays satisfied.

### Not done / ideas

* Occlusion culling. Frustum, size and LOD culling were enough (4 to 7 ms); the hardware path would be a Hi-Z from the previous frame's depth.
* Done after the pass: the XML parse (125 ms for 45 MB) now reads the text in up to 32 pieces on the compute pool (`parse_in_pieces`: pieces start at a '<' after a line break, the merge checks
  that nothing crosses a boundary and falls back to the one-go parse otherwise) and the UTF-8 copy is parallel: parse 32 ms, `tile.open` 134 ms to 58 ms. `xml_splice_check` compares both parsers.
* The shadow cascades cost 3.5 ms on the discrete GPU and 25 ms on the integrated one: casters are drawn into every cascade they touch.
* `XmlElement` was a heavy structure in the C++ code (strings and vectors per element); not measured again since the port.

## The map context from afar (2026-11-07)

(`wce_tile_editor::tile_document::context`, the renderer's `BAKED_BLEND_PS`.)

`rom_third_age_map` from 56 000 units up, view distance 93 000 (a 7900 XTX; it is CPU-bound). What held a far view back, in the order it showed:

| Tile ground | Before | LF by blocks | Baked | Merged blocks |
|---|---|---|---|---|
| 24 cells | 13 fps, 8.7 GB | 33 fps | | 76 fps |
| 128 cells | 11 fps | 16 fps, 15 GB | 15 fps, 9 GB | |
| 512 cells | stopped | | 2.3 fps, 13 GB, 62 000 draws | |
| the whole map | | | | 23 fps, 7 300 draws |

* **Rectangles.** Past the rings a campaign map was 40 000 chunks of LF ground, each its own rectangles.
* **Texture arrays.** A tile's material binds an array for its set of 16 ground textures, and tiles differ: 414 arrays at 128 cells, 9 GB of files, and at 256 cells the app stopped at 35 GB. The template budget does not count them. `Template::bake_far` makes a tile's far material one colour image instead (the mean of each texture, mixed by its blend and index maps as ps30_blend mixes them), and a blend pass of ours (`BAKED_BLEND_PS`) draws it with no arrays.
* **Draws.** A tile has its own vertex buffer, so it is a draw in each of the terrain's passes. `Frame::build_block` merges a block's tiles into one grid (their heights over the LF) and one colour, sea tiles and uncovered cells pulled down to the sea bed in the same grid. Tiles go per tile only in the blocks the near and mid rings touch.

Rome 2 has its own terrain pass, with no baked blend: it keeps the per-chunk levels. A block shows as LF ground first and is merged when its tiles have been read, so the first time over a whole map takes minutes and writes the tile cache (`map_context`) as it goes. Blocks are not thinned by distance (the strides of two neighbours part by more than a skirt closes), and their blend boxes are tall: the height the blend pass finds from the depth is tens of units off at those distances, and a pixel out of every box is black. Where a tile starts in a block and reaches into a chunk, the chunk fills those cells with LF ground. The climates' plain colour comes from the first tile opened, so it can differ between runs. `perf`'s worst frame right after `map_context_settle` is the wait itself, not a frame: script commands run inside the frame.

## Panning a streamed map (2026-11-17)

The Terrain tool panned as slowly on a campaign map, whose tiles are nearly empty, as on the battle map (10 and 12 fps, a laptop's RTX
5070 Ti on battery; scripts in a scratch folder: `cam_look` one step a frame for 400 frames, `--live`, `perf full`). The frame's own cost
is set by the cells and the rings, the same on both (2032 x ~1440 cells); what differed was work done again every time a streamed chunk
landed (most frames), and it was not the tiles':

| | before | after |
|---|---|---|
| campaign map, pan near Rome | 10.1 fps (`camera.obstacles_refresh` 140 ms, on 231 of 400 frames) | 76 fps |
| battle map, the same pan | 12.4 fps (`render.ocean_sea_bed` 266 ms, on 79 frames) | 53 fps |
| campaign map, still at Rome | 9.7 ms, worst 224 ms | 9.0 ms, worst 54 ms |

* The camera's obstacle boxes (`camera_world::ObstacleProbe`) and the ground probe (`coords::GroundProbe`) follow the scene's structure log
  instead of reading every entity again; a few campaign props 6 500 units across had put 1.6 M entries in the obstacles' 64 m buckets
  (large boxes now keep their range in a list, large terrains go in a coarser grid).
* The sea bed texture read the LF's lock once a texel from every thread: once a row now (`Terrain::ground_in`), and the terrains over each
  square of a 32 x 32 grid (271 -> 9.5 ms; the texture the same to the bit over 34 rebuilds).
* The campaign sea draws its chunks' rest positions: their wave displacement is no longer computed (1 -> 0.3 ms a frame).

Then the sea's own frame (on AC power, the same pans; `render.ocean` a frame: battle 2.22 -> 1.74 ms, campaign 0.84 -> 0.38 ms, a still
campaign view 0.30 ms):

* The chunks' vertices are written straight into the mapped vertex buffer (a vector of a few megabytes made, zeroed and copied each frame
  was 0.4 ms), and flat chunks (the campaign water's) laid out as last frame are not written again.
* The surfaces' blended angles go into a kept buffer on the calling thread, and only when the frame pair or the blend moved (handing
  160 000 values to the busy pool each frame: 0.33 -> 0.26 ms).
* Fixed on the way: a model of decals alone (the campaign's `fallen_leaves` patches, 6 500 units across) was a camera obstacle, a cube
  4 600 units tall about its decal boxes: a fly or walk camera over a campaign forest was shoved 4 000 units aside (an orbit gave up past
  its 512-unit reach). Decals are painted on what is under them: no obstacle now.

Screenshots of the sea (both maps, two views each, fixed clock) differ from the build before by less than two of its own runs do.

Left: shadows and terrain passes as before.

## Every editor at 144 fps (2026-12-26)

Plan and steps: [plans/editor_frame_rates.md](plans/editor_frame_rates.md). Release builds at 2560 x 1360 without vsync on the RTX 4070 Ti
SUPER and Ryzen 7 7800X3D; the mean's frames per second, then the 99th percentile in milliseconds (144 fps is 6.94 ms).

| | before | after |
|---|---|---|
| Weather, VFX, Audio, Unit | 325 to 3700 fps | about the same |
| UI (`diplomacy_hud`) | 202 fps, 8.4 | 2170 to 2440 fps, 0.7 |
| Prefab | not measured alike | 488 fps, 2.4 |
| Terrain: a battle map / a campaign map, still | 258 / 235 fps | 389 / 331 fps |
| Tile: Osgiliath minor, whole / close | 82 / 74 fps, 16.9 / 18.8 | 279 / 234 fps, 4.6 / 6.2 |
| Tile: eastern city medium, whole / close | 55 / 50 fps, 22.1 / 26.8 | 254 / 201 fps, 5.0 / 7.1 |
| Tile: Rome medium, whole / close | 60 / 54 fps, 20.5 / 27.8 | 237 / 230 fps, 4.8 / 8.1 |
| Cinematic: 20 cohorts (3 240 men) from afar, still / playing | 15 / 18 fps | 219 / 193 fps, 5.5 / 9.1 |
| the same with the camera among them, still / playing | not measured | 95 / 83 to 91 fps |

Still over 6.94 ms: the camera among 3 240 men (72 M triangles of shadows, all of which fall in view), a brush stroke (108 to 121 fps) and
its end (one frame of 45 to 55 ms), single frames while a building is dragged over grass (p99 8 to 13 ms) and while a map pans over new
ground (p99 9 to 15 ms).

What changed:

* The sea and the campaign's overlays, the decals and the ropes no longer walk every entity of the scene each frame: the scene keeps an
  index of its entities by kind (`KindIndex`) and a revision of its content (`content_revision`), and what is made from them is kept.
* `XmlDoc::elements_named` reads an index made at first use and dropped when the text changes.
* Soldiers (`renderer/skinned.rs`): poses, palettes and instances are made on the compute pool, and not at all while nothing moved
  (`RenderScene::pose_revision`). A figure's parts are kept by the bones its weapons use (`Figure::parts`).
* Soldiers are culled by crowds of up to 96. A shadow cascade draws only the crowds whose shadows can fall on the slice of the view it
  serves (`draw_set::ShadowReach`): the slice drawn out towards the sun, a shadow ending under the lowest ground the slice shows. The
  cascade's light box holds far more, and nothing reads the cascade there. The images are the same.
* Pickers build their lists only while they are open; the UI tool keeps a layout's draw list until the layout changes.
* `vsync off` presents with tearing where the system can: a flip-model window was paced by the compositor, so it measured the monitor.

`scripts/perf/run.sh cinematic` is the army; `--window <WxH>` sets the window's size, and `perf full` names the slowest frame's scopes.

## Edits in the Terrain tool (2026-12-27)

An edit updates only what it touched, as in the Tile tool: how, the rule for new code and the numbers are in
[terrain_finish.md](plans/terrain_finish.md), "6c".

## Export pass (2026-10-28)

Target set by the user: Save as exported tile / Launch in game (stages A, B and C, `attila::workflow::save_exported`) drastically faster,
**the output byte for byte the same**. Measured with `--example export_bench` (wce_tile_io) on 8 kit tiles (plains 8x8, dense forest 4x4,
river 2x2, western city a medium, lakes 10x10, farm 2x2, swamp 8x8, TDD's Cair Andros small): every file compared with the output of
`master` before the pass (335 of 335 the same after each change).

| | before | after |
|---|---|---|
| the 8 tiles (16 logical CPUs) | 298.5 s | 12.1 s |
| plains 8x8 / Cair Andros small / western city a medium | 46.9 / 57.4 / 57.4 s | 1.3 / 1.7 / 4.2 s |
| the 8 tiles on one thread (`RAYON_NUM_THREADS=1`) | 298.5 s | 34.9 s |

What changed (each exact by construction; the order every container is read in is BOB's):

* **The vegetation pick** (`vegetation::generate`, 93 % of the time): per candidate and group the old code looked the group up by name,
  built the group's texture list (an allocation, string compares) and re-checked the pixel's validity and its texture's sum for each of 16
  channels. Now the groups are resolved once per generator (`GroupView`), the pixel once per candidate (`TileInputs::pixel`, `wce_tile::vegetation::generate`, the same
  arithmetic), the groups' objects pre-filtered by the generator's mask, the weight buffers reused: 32 s -> 1 s for plains on one thread.
* **One tree generator run per category**: BOB runs it twice (tree list, props) with the same category, mask, seed and density
  (`vegetation::trees_and_props`).
* **`CaMap`**: CA's position hash puts a grid's points into few buckets (2.6 % of them at 200 000 points, 42 entries scanned per lookup).
  The buckets now only keep the order (lists linked through a slab); lookups go through an index of the exact key; a key equal to another
  but hashed apart (-0 and 0) is found only while they share a bucket, as a bucket scan finds it. A differential test against the old map
  (random inserts and removes, -0, NaN) checks answers and order.
* **Candidates** cached per seed and density for the tile (the categories share them), made before the categories run; their duplicate
  set has a multiplicative hash; an exclusion polygon is skipped when the point is outside its y range (no edge counts then).
* **Fingerprints** (stages B and C) only for a decompiled project, the only one that stores them: they were computed for every tile and
  read the whole generator input.
* **Threads**: stage B and C side by side; in stage C the categories and the grass; in stage B the textures and the terrain, the two
  meshes, and the DXT5 rows (blocks met before in a row taken from the row's cache); the scene walk's top-level subtrees.
* Grass: groups and thresholds resolved once, the pixel once per candidate.

Not done: the scene is written back to TEd's text for stage C's readers (0.8 s for a 45 MB scene; exactness of the numbers' text is what
the readers rely on); the project's XML read (1.1 s for the same tile); SIMD in the DXT5 colour search (it reproduces x87 double-precision
evaluation with float stores, and is parallel already) and in the pixel's normalisation (exact with SSE lanes per texture, small gain).
`wce_prof` scopes (`export.*`, `stage_b.*`, `veg.*`, `compile.*`) show the split; `export_bench` prints them.
