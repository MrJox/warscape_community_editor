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

## Buildings

66 buildings of the kit and 4 more of the battle kit, compared property by property (`building_check`, 2026-12-26). `Building` in the
configuration, `[Building]` in `rules.bob`.

**Models** (RMV2 version 6), one a piece and level, one mesh a material of each source mesh:

- Positions are half floats from the mesh's pivot (the node's place), which the mesh header stores.
- Directions are stored **z, y, x**, each `floor((v + 1) * 127.5)`: cut, not rounded.
- Lighting `default_dry`. Levels of detail are drawn to 100, 200, 400, 500 and 1000 m.
- The material's attribute `rigid_material` names the shader; none is `default`. Textures `t_albedo`, `t_normal`, `t_smoothness`
  (gloss), `t_specular_colour` and the mask, and between the normal and the specular map:

| Name | RMV2 material | Also stores |
|---|---|---|
| `default` | `DefaultMaterial` | |
| `tiled_dirtmap` | `TiledDirtmap` | `t_dirtmap_uv2`, `t_alpha_mask`; how often UV 2 repeats |
| `ship_ambientmap` | `StandardAmbient` | `t_ambient_occlusion_uv2` |
| `terrain_blend` | `TerrainBlend` | no mask |
| `decal` | `Decal` | |
| `decal_dirtmap`, `dirtmap` | `DecalDirtmap`, `Dirtmap` | `t_decal_dirtmap`, `t_decal_dirtmask`; the repeats |
| `unlit` | `Unlit` | the diffuse texture only |
| `projected_decal` | `ProjectedDecalV3` | a box instead of a mesh: the plane's, as high as it is wide, and its textures' common path |

**Logic file** (`<key>_tech.cs2.parsed`, version 13; the fields: [buildings.md](buildings.md),
[platforms_and_bridges.md](platforms_and_bridges.md)):

- An object's number in the file is its scene node's. Pieces come in the order of their first collision or line.
- **Outlines and footprints**: one plain `hard` line counts, and only if it comes before the `outline..hard` ones; those are in the
  order of their names, gates last. A single line is turned to go one way round, several keep their own. A level that mixes hard,
  outline and gate lines gets no footprint. A line's points are every third the scene has (the others are its tangents).
- **Platforms** are the triangles joined to flat, strictly convex polygons, each triangle in turn taking the first neighbour that fits.
- **Boxes**: the building's is around everything that can be hit; a level's is around its **last** collision mesh and the soft
  collisions after it.
- **Firing lines**: start, end and direction are the properties `EFLine_Info`, `EFLine_Info_End` and `EFLine_Direction` (3ds Max's
  axes: y and z change places). The logic file has the property `EFLine_Name` and the direction as it is; the row in `models_building`
  has the object's name and the direction at length 1. Docking lines likewise.
- **Fires**: points over the collision mesh about `IncendiaryRadius` apart, and the triangles nearest to each. A gate's level burns at
  its closed or ajar gate.
- Without a collision or gate anywhere there is no logic file; a building without any collision crashes BOB.

**Zones** (`<key>_zone_tech.xml`): the corners are the properties `Region_pos1` and on, else the line's points; six significant digits.

**Collapses and gates** (`building_..._anim`): a model whose parts each have a bone, and an `.anim` with `building` for a skeleton and
the frame rule of [Clips](#clips).

**Rows**: `battlefield_buildings` (version 19) and `models_building` (version 3), one table file a building. BOB writes no
`battlefield_buildings` row when the database has the key.

### What is not as BOB has it

Everything else is the same on all of the 70: files' names, bounds, pivots, materials, textures, collision vertices, triangles and
edges, pipes, soft collisions, firing and docking lines, extents, effects, zones, clip bones and places, both rows (to the last bit of
a number read from text).

| What | The same | Why |
|---|---|---|
| Files | 64 of 70 | BOB stops at `height_map_mesh` ("unrecognisable type") and leaves six ruins without a logic file; the importer makes it and sets the row's `height_map_mesh`, which vanilla's ruins have |
| Clip turns | 20,647 of 20,694 | **deliberate**: between keys whose quaternions have opposite signs BOB turns the long way round |
| Clips' last frame | 28 bones differ | **deliberate**: BOB takes it at the end of the timeline even when parts move on after it, so fallen parts hang in the air; here it is where the parts end |
| Platforms | 113 of 156 levels, their order 111 | 37 levels have platforms that look down: BOB leaves their triangles apart, the importer turns them over and joins them. 6 differ by a polygon |
| Collision neighbours | 170 of 172 | edges with three faces: any of the others may be the neighbour |
| Outlines, footprints | 155 and 153 of 156 | one gateway (`gondor_fort_gateway_oil_e`): the same lines, some the other way round or in another order; why is open |
| Vertices | 721 of 917 meshes, 326,938 for 331,452 | BOB keeps some vertices that agree to four decimals apart |
| Triangles | 910 of 917 meshes | 1 to 4 without area |
| Tangents | 662,981 of 670,239 | follow from the vertices kept apart, and textures without area |
| Order | | 1.469 vertices computed a triangle with a cache of 16, BOB 1.505 |
| Fires | 1028 points for 444 | BOB's are random and often far fewer than the radius asks for |

In game (2026-12-26): `eastern_new_1` and `gondorean_marchingcamp_table`, imported under other names and launched on a new tile, were
in the battle under their keys at full health; a battle script set the first on fire, which took it to 49 % in a minute, and destroyed
the second, which went to 0 with its collapse; no crash. Read from the game by the script, not looked at on the screen.

## Unit parts

Skinned parts, weapons and shields: `Cs2` in the configuration, `[RigidModelV2]` in `rules.bob`. The kit has 17 with their sources;
probes with changed copies settled the rest (`part_check`, 2026-12-26). RMV2 version 6; the material names and textures of "Buildings"
hold, with the weighted shaders for skinned meshes.

- **Levels of detail** go by the number in `_lodN` at the end of the name (any case): 100, 200, 400, 500 and 1000 m. `LODDistance1` to
  `4` change nothing. A drawn mesh without it is an error; with `SingleLOD` all meshes are in one level at 100 m.
- **Names**: a skinned mesh loses `_lodN`, a rigid one keeps it; cut to 31 characters. Parent and matrix index -1, identity matrices.
- **Skinned**: pivot 0; positions are the scene's (the node's place is ignored) turned half a turn about Y: (-x, y, -z). Directions are
  stored x, y, z, rounded; the tangent's slot has the direction of v, the bitangent's that of u.
- **Rigid**: not turned, the pivot is the middle of the box; directions as in buildings (z, y, x, cut).
- **Weights**: strongest first, `floor(w * 255)`. Two bones a vertex, but four for the skeletons whose `.bone_table` says so. With two,
  the second's byte is 0 and what was dropped is not made up for; with four, the kept ones are made 1 and the rest of the numbers
  repeat the first bone. Weights that add up to less than 1 make BOB shrink the position.
- **Attachment points**: an `AP_` mesh's place relative to the bone it is below; in a rigid model bone -1 and its place in the scene.
  After them `weapon_01`, `03`, `02`, `04`, `05` for the skeletons that have those bones. On every mesh of every level.
- **BOB refuses**: a skinned mesh with a rigid shader and the reverse, `weighted_cloth` and `weighted_cloak`, a skeleton it doesn't
  know, bones the skeleton lacks, vertices without weights, missing textures (diffuse, gloss, normal; the mask of a skin).
  `AnimationType` left empty on a skinned part gives an empty file and no error.
- `DisableAlphaTest = true` leaves out the material's list of integers. The importer has no such setting, nor `SingleLOD`.

### What is not as BOB has it: unit parts

Levels, names, bounds, pivots, materials, textures, attachment points and triangles are the same on all 15 that both make.

| What | The same | Why |
|---|---|---|
| Made | 15 of 17 | **deliberate**: a shield with a weighted shader (the rigid one is taken) and a head without a skin mask (the game's stand-in `test_mask` is named), both of which BOB refuses |
| Vertices | 66 of 67 meshes | as in buildings: BOB keeps some that agree apart |
| Normals | 253,418 of 253,974 corners | a byte off |
| Bones and weights | 241,566 of 241,608 corners | **deliberate**: a bone named twice in a vertex is counted once, and the weights kept are made 1 |

Not compared: four bones a vertex against BOB's files of whole parts, only on single probes.

In game (2026-12-26): a helmet, a shield (both under new names) and an armour of the kit, dropped on `att_rom_legio_comitatenses_west`
in the Unit tool and packed with **Project to mod pack**, played in a battle. A second battle had the other models of the three slots
taken out of the packed definition by script, so that every man had to wear the imported ones. Both times all 160 men stood to the end
of the check, without a crash; the second time the game's memory held data of all three models. Not looked at on the screen.

## Clips

Checked on every frame of 77 clips for the bones whose CS2 parent is a skeleton bone (worst difference 0.008 degrees), and on three
frames of each clip file for all bones: 17,571 rotations within 0.002 degrees, 684 translations within 0.00001.

- **Frames**: `2 * round(span * fps / 2) + 1`, halves rounded up, so always an odd number; `span` is the timeline's end minus its
  start. Compute it with a small tolerance: 1.2666667 s at 15 fps is meant to be exactly 9.5.
- **Times**: frame `i` is taken at `start + span * (i / (frames - 1))`, in double precision, then rounded to single. The file still says
  `fps`, so a clip whose length is no multiple of two frames plays slightly faster or slower than authored.
- **Between keys** `a` and `b`, `a` the last one strictly before the time: linear for translations. Rotations go the short way: with a
  dot product of 0.99 or more a straight blend, whose length is not put right, else a slerp (angle and sines in double precision, the
  two factors in single).
- **Stored rotations**: each part times 32767.5, rounded half to even, cut to the range of 16 bits; not made of length 1 first.
- **Bones**: a track is the bone's transform relative to its parent **in the skeleton**. CS2 nodes that are no bones (`ref_hips` and
  the like) are folded into the bone below them, from the bone upwards, in single precision.
- **What is stored**, by the type of the bone in the `.bone_table`: `BT_ROOT` and `BT_FLOATING` turn and move, `BT_CORE` turns,
  `BT_FACE` and the hands have nothing; the seven keys of `rules.bob` add to that.
- **Top bones** are also turned by the scene root's rotation, the quaternion (x, y, z, w) at bytes 64 to 79 of the root's metadata:
  half a turn about Y in the clips looked at.

`clip_check` (2026-12-26) converts the 84 clips and skeleton files with these rules: 77 are BOB's byte for byte, 4 but for the last bit
of one to three values in single precision, and the 3 files of inverse places are within 0.01 mm. The skeleton was found without being
told for all 78 clips.

## Skeletons

- A skeleton's `.anim` has two identical frames of the pose at the timeline's start, 20 fps, an end of 0.1 s, every bone turning and
  moving. The bones are those of its `.bone_table` (`name, type, order` lines, `version =` and `cinematic =` above them), sorted by
  order, depth and name; a floating bone has no parent.
- `.bone_inv_trans_mats`: 1, the number of bones, then for each the inverse of its place in the model, 12 floats. BOB inverts a general
  matrix, so its last bits differ from an inverse made from the turn and the place.

### What is not as BOB has it: skeletons

- Without a `.bone_table` BOB writes an empty file and no error; here every node is a bone, with a warning (**deliberate**).

### Seen in the game

A unit of vanilla legionaries with a table, a fragment and two clips of its own, named by its `land_units` row, fought a battle to the
end (2026-12-26): 160 of 160 men, the clips in the game's memory. The game reads all animation tables when it starts, also those no unit
names. A project row in `db/land_units_tables/!wce_unit_tool` wins over the game's: with 7 for its ammunition instead of 2, the men had 7.
How the clips look was not checked on the screen.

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
