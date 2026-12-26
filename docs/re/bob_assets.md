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

| Name ends in | Format | Channels | Smaller sizes average |
|---|---|---|---|
| `_diffuse`, `_ao` | DXT1, holes where alpha < 128 | as they are | colours to the power 1/2.2 |
| `_specular` | DXT1 | as they are | 1/2.2 |
| `_normal`, `_packed_normal` | DXT5 | x in alpha, y in green, red 255, blue 0 | normals, made length 1 again at every size |
| `_gloss` + `_level` = `_gloss_map` | DXT1 | gloss's red in red, level's green in green, blue 0 | 2.2 |
| `_mask1` to `_mask3` = `_mask` | DXT5 | the red of each in red, green, blue; alpha 1 (of 255) | 2.2 |
| `_parallax` | DXT5 | red in alpha, green, alpha in blue, red 255 | 2.2, alpha as it is |
| dirt, decal, weight and colour masks | DXT5 | as they are | 2.2, alpha as it is |
| `_density` | DXT1 if alpha is 255 everywhere, else DXT3 | as they are | 2.2 |
| `_diffuse_ab` | DXT5 | colour times alpha^(1/2.2) | 2.2 |
| `_diffuse_alpha_data` | DXT5 | as they are | 2.2 |
| anything else | DXT1 | alpha ignored | 2.2 |

- **Smaller sizes** are means of 2 x 2 pixels, each colour raised to the power in the table before the mean and taken back after it.
  `NeedGammaCorrection` with NVIDIA's compressor uses 1/2.2, so those come out darker than a plain mean; without it, 2.2. With
  `Compressor = ati` it is 2.2 with the setting and a plain mean without.
- **ATI's compressor** (gloss maps, `_ab`, `_alpha_data`) leaves out the last size, 1 x 1.
- **`UseHighQualityOneBitAlphaFiltering`** keeps the share of opaque pixels the same in every size.
- **Header**: flags 0xA1007, caps 0x401008, the first size's bytes as pitch; normals also have pixel format bit 31. Two reserved words
  name NVIDIA's tools.
- **Refused**: a side that isn't a multiple of 4; gloss and level of different sizes; gloss without level.
- **Grey `.tga` files**: BOB uses the grey as alpha too, so a grey `_diffuse` or `_ao` gets holes where it is dark. The importer doesn't
  copy this: its grey images are opaque.
- `_smoothness` + `_metalness` and `_billboard_normal` + `_billboard_displacement` are also combined, for other games; not imported.
- **`TargetPath`** is a base: the folders between its `rules.bob` and the file are kept below it. When it ends in a folder called `_`
  (`RigidModels\campaign\prop\textures\_`), every file goes straight into the folder above that.
- Folder rules in the kit change the format of some `_diffuse` (DXT5 for projected decals, `dxt1_or_dxt5` for decals, blended for unit
  patterns) and the largest size (helmets).

**How textures compare** (`texture_check`, root mean square error from the uncompressed pixels, all sizes; 155 textures BOB made in a
scratch kit and 93 it had left in the campaign kit). The importer's is no larger than BOB's on any of the 248, neither in the largest
size, which is compared with the source itself, nor over all sizes, which are compared with the averages above.

| Textures | Colour | Specular | Normal | Gloss | Mask |
|---|---|---|---|---|---|
| Naval, BOB / ours | 6.92 / 3.12 | 2.31 / 1.71 | 1.64 / 1.31 | 1.61 / 1.57 | 3.29 / 2.18 |
| Buildings | 4.56 / 3.11 | 1.78 / 1.28 | 2.00 / 1.79 | 2.50 / 2.48 | |
| Units | 3.43 / 3.00 | 2.98 / 2.34 | 1.82 / 1.57 | 1.46 / 1.41 | 2.39 / 1.71 |
| Campaign | 5.87 / 3.11 | 3.03 / 2.26 | 4.36 / 2.55 | 2.09 / 2.03 | |

The campaign's figures for BOB include three textures whose source doesn't match its output (`byzantine_normal`,
`slot_market_underlay_normal`, `mor_lava_rock_diffuse`), probably changed after BOB ran.

**Colours between a block's end points** differ by device: Microsoft's software device rounds down, as `dds_decode` does; an RTX 4070 Ti
and an AMD Radeon each round in their own way, mostly within 1, but NVIDIA's green is off by up to 5 when the ends are far apart. The
errors above round down. As the NVIDIA card has them the importer's are still smaller for every kind of texture, but on 10 single
textures (6 gloss maps and nearly flat ones) BOB's is, by 0.24 at most.
