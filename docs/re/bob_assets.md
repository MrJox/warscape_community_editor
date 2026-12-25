# BOB on models, clips and textures: what it does to a CS2

Measured on 2026-12-25 for the asset importer ([plan](../plans/asset_import.md)), black box: real BOB runs over Attila's kit sources,
its outputs compared with the sources by script, plus the names in its DLLs. The command line is in [bob.md](bob.md).

## Running it as a reference

`scripts/re/bob_oracle.py`: `setup` copies what BOB needs from a kit to a scratch kit (2.7 GB), `run` builds raw files and keeps what
BOB wrote, `compare` compares two such folders. It starts BOB on a desktop of its own, so no window shows and nothing takes the focus.

- `raw_data/Lighting/Rigid_Materials.xml` is required: it maps a CS2 material's name to a shader. Without it every model fails with
  "Rigid Material Name default not found".
- Two BOBs can run at once **if each has its own scratch kit** (`bob.log` and the configuration belong to the kit).
- A run exits with 1 when any one file fails; the others are still written. In the kit's own sources the failures are missing textures
  (`t_albedo`, on the test buildings) and, on the ship, the materials `rope` and `water_displace_volume`, which the XML lacks.
- 66 buildings take about 100 s; 148 clips, skeletons, unit parts and ship files 30 to 40 s.

## Determinism

Two runs over the same input give the same bytes for `.anim`, `.bone_inv_trans_mats`, `.cs2.parsed`, the XMLs and the DB rows. In an
RMV2 only uninitialised memory differs, 12 bytes a mesh, counted from the mesh's start: **60 to 69** (after the lighting constants'
name) and **626 and 627** (the alignment after the material's strings). `compare` ignores them, and `.agf` and `.model_statistics`,
which are never packed. A model that differs only in the order of its vertices and triangles is counted as `content`, not as a
difference.

## `.meta` and `.snd.meta`

BOB does not write them. With `IgnoreMetadata = false` in the clips' `rules.bob` files, all 82 `.anim` files are byte-identical to
those made with `true`, and no other file appears. No kit DLL holds the string `snd.meta`.

## Meshes

- **Vertices** are merged when position, normal and **every** UV channel agree to four decimals. Vertex colour does not keep them
  apart. This gives BOB's exact vertex count for 956 of the 1155 meshes compared. In most of the others BOB merges less (the Gondor
  gateway: 3114 vertices against 2753); why is open. Splitting by UV winding (mirrored UVs) was tried and is not the reason.
- **Order**: triangles are reordered for the vertex cache, then vertices are numbered by first use. The optimiser is not identified.
- **Triangles** without area are dropped (4 of 9064 on the mumak).
- **Tangent and binormal**: for each triangle the usual `dP/dU` and `dP/dV`, **not normalised**, summed over the triangles of the
  merged vertex, then normalised. They are **not made perpendicular to the normal** and the binormal is not a cross product, so both
  have to be stored as computed. On the seven models looked at closely this fits 95 % or more of the vertices on five. The other two
  are ground plates with triangles whose UVs have no area: there is no tangent to compute and BOB stores a leftover (0.2 and 0.9 fit).
- `generic_spangenhelm_elite` has some tangents of the right direction stored almost at zero length (0.055, 0.008, 0.008). Not
  explained.

## Clips

Checked on every frame of 77 clips for the bones whose CS2 parent is a skeleton bone (worst difference 0.008 degrees), and on three
frames of each clip file for all bones: 17,571 rotations within 0.002 degrees, 684 translations within 0.00001.

- **Frames**: `2 * round(span * fps / 2) + 1`, halves rounded up, so always an odd number; `span` is the timeline's end minus its
  start. Compute it with a small tolerance: 1.2666667 s at 15 fps is meant to be exactly 9.5.
- **Times**: frame `i` is taken at `start + i * span / (frames - 1)`. The file still says `fps`, so a clip whose length is no multiple
  of two frames plays slightly faster or slower than authored. Between keys: slerp for rotations, linear for translations.
- **Bones**: a track is the bone's transform relative to its parent **in the skeleton**. CS2 nodes that are no bones (`ref_hips` and
  the like) are folded into the bone below them.
- **Top bones** are also turned by the scene root's rotation, the quaternion (x, y, z, w) at bytes 64 to 79 of the root's metadata:
  half a turn about Y in the clips looked at.

## Textures

Compressed with `nvtt.dll` (NVIDIA Texture Tools); two runs give the same bytes. 40 TGA files made 34 DDS in 220 s, two BOBs at once.
The formats come from the kit's own `raw_data/rules.bob`, by the end of the file's name:

- `_diffuse`, `_ao`: DXT1 (with one-bit alpha when needed); `_specular`: DXT1; `_normal`: DXT5 with the channels moved (DXT5n).
- `_gloss` and `_level` together make one `_gloss_map`, DXT1. Its mip chain is one level short; the others go down to 1 x 1.
