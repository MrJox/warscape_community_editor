# rpfm_lib rigid model materials: every type Attila's engine reads

rpfm_lib refuses some `rigid_model_v2` material types, so `wce_formats::rigid_model::decode` patches the bytes (80 / 81 read as their
twins, 26 cut out) and retries. The goal: rpfm_lib reads and writes every material type Attila's engine loads, each checked against the
engine's reader, and the editor drops its patching layer.

**Status** (2026-12-10, branch `rpfm-materials`): done. rpfm_lib side committed on rpfm's `develop` (7f1da054); corpus round trip
after it: v6 identical 18 684, all 8 refused files byte-identical, no regressions, only the 616 vertex files below. Editor side
committed: rpfm_lib bumped, renamed fields, the patch layer gone (`decode` is rpfm_lib's read), geometry readers skip NonRenderable
blocks. Open: ship flags from NonRenderable locators (docs/re/units.md), the vertex encoding issue below.
Harness: `~/wce_re/scratch/materials/rt` (`rmv2_rt <data dir>`: every pack's `.rigid_model_v2` through rpfm_lib, decode + encode +
byte compare, failures by version, region and block types; 17 s for vanilla + TDD), `survey.py` (block types by walking sizes, no
decoder), the Ghidra query server.

Decisions (user, 2026-12-10): every type Attila's engine reads (no Warhammer-only work without an oracle); audit every existing reader
against the engine, not only the new ones; commits on rpfm's `develop`; proof is the corpus round trip (vanilla + TDD, byte-identical).

## The engine's reader (Linux build)

- `RIGID_MODEL_LOADER_V2::load_rigid_model_v2`: version 6 through `load_string`, 1 to 5 through `load_unistring` (wide strings).
- Each block starts with `MESH_HEADER_V3` (80 bytes; `_WIDE` 112), whose `m_shader_flags` is the material type, a `RIGID_SHADERS` value.
  Version 6 types 58, 60, 62-65, 68-75, 77-86, 89 and 91-94 follow with `MESH_HEADER_V5` (860 bytes) and its params (attach points 84,
  textures 260, strings, floats 8, ints 8, vec4 20), then cloth (60: `VERTEX_CLOTH_MESH_HEADER_V5`), collision shape (62:
  `COLLISION_SHAPE_HEADER_V5`, a sphere's position and radius) or rope (92 / 93: `ROPE_HEADER_V5` 24 / `_V6` 28) data. 48, 49, 66, 67
  and 87 are packed headers of their own; the rest are read in `load_mesh` from the bytes after `MESH_HEADER_V3`.
- `load_mesh` makes a mesh for 26, 29, 30, 40, 45, 46, 48, 49, 58, 60-75, 77-87, 89-97; any other type draws nothing.

## What changed in rpfm_lib

- Material types named after `RIGID_SHADERS` (Uk27 StandardSimple, StandardSimple StandardV3, CampaignTrees BurningPanelV2, PointLight 38
  VertexWindV2, Uk54 StandardV4, Uk56 BurningFrameV3, Uk57 RainV3, ShipAmbientmap StandardAmbient); new PointLight 28, TreeCampaignV2 40
  (no reader: no file, header not traced), RopeV5 92.
- New readers: NonRenderable 26 (name + 3x4 matrix, indices without vertex data), RopeV5 (no low point index), and 80, 81, 85 through
  the default reader (`MESH_HEADER_V5`).
- Typed fields instead of unknowns: terrain headers (duplicate name, tile dimensions, pitch, step, overlap size, shadow indices), decals
  (decal type, parallax scale, tiled, angle), collision shape, rope (connections, mesh indices, radius, low point), cloth (main bone count;
  `BONE_DATA` bones), and the block's render flags, kept instead of written as 0.
- Not covered: Collision (61; no file, vertex layout unknown), string params (no file has any; the engine's 24-byte in-memory stride says
  nothing of the disk layout), types 76 and 88 (the engine doesn't load them).

## Baseline (rpfm develop 5dcf0067, 2026-12-10)

19 555 files; identical: v1 2, v3 4, v5 249, v6 18 676. Refused: 26 (5 files), 80 (1), 81 (2). Changed bytes: 616 TDD files, all in
vertex data (types 65, 68, 70, 73; packed normals and tangents), none in a material header: a vertex encoding issue, outside this plan.
