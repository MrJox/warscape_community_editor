# Rome 2's tiles

Rome 2's battle and campaign tiles are read and written by the Attila formats (`attila::TileBinary`, the decompiler and the compiler)
with Rome 2's conventions (`wce_tile_io::conventions::TileConventions::ROME_2`). Its Assembly Kit has no tiles, no TEd and no BOB
tile, vegetation or terrain processors: the packs are the only source, mod packs the only output (docs/plans/rome2.md).

## The packs

- The tiles are in `tiles.pack` .. `tiles4.pack`, their patches `tiles*_rome2.pack`, and `gaul.pack`, `greeks.pack`, `punic.pack`.
  `terrain*.pack` hold the battle maps (`terrain/battles`), the campaign and the ground textures.
- The patch packs (header type 2) replace single files of a folder, not folders, and an empty file in one removes the file of the
  packs below it (1,027 `.fxc`, about 30 tile files). `wce_vfs` puts the patch packs first and drops removed files.
- `data/manifest.txt` is stale (no `*_rome2.pack`, sizes wrong, packs that do not exist): the vanilla packs are rpfm's list
  (`GameProfile::ROME_2`).

## The tile database: XML in the packs

`terrain/tiles/<battle|campaign>/_tile_database/`: there is no `tile_database.bin`. `rome2::tile_database::Rome2TileDatabase` reads it
as rpfm's `TileDatabase`, which the decompiler and the editor read, and writes a tile back into its set's file
(`rome2_tile_database_check`: all 1,437 tiles give their file back byte for byte).

- `_settings.xml`: `CONVERSION_PARAMS` (`triangle_decimation_*_factor<n>`, Attila's `*_factors<n>`), `RENDER_PARAMS` (fewer than
  Attila's), `TEXTURE_GROUPS` > `GROUP name='group14' red='sand' green='forest' blue='grass' alpha='mud'`, `CLIMATES` > `CLIMATE` >
  `TEXTURE` (no `TEXTURES` wrapper; `const_smoothness<n>` is Attila's `lerp_smoothness<n>`; only what differs from the defaults:
  reflectivity 0.009, smoothness 0.1). A texture without `blend_pixel_scale`, and a group without a `TEXTURE`, repeat every
  `RENDER_PARAMS blend_pixel_scale` (9 m in the battle database; fn 0x115bfb40), not Attila's 40.1: only `rock` lists its own (40.1).
  Per variation the game keeps `const_reflectivity`, `lerp_reflectivity`, `const_smoothness`, `lerp_smoothness` (0 when missing), the
  DX11 composite's `g_light_params_array` entry of the layer.
- One file per tile set, or several sets in one file: `TILE_DATABASE` > `TILE_SET name red green blue [also_place_tile_set link_as_set
  linking_tile shared_geometry]` > `TILE location masked width height texture_group red_channel .. alpha_channel
  custom_alpha_blend_texture [encampable requires_infield_lodding random_rotatable red green blue]`, with `NEW_MASK data` (the
  mask's bits, Attila's `mask` attribute), `LINK_TARGET x y target_set`, `VARIATION name [red green blue] scale min_height
  normal_strength overlap_border_size [raw_data_tri_density] [blend_common index_common] [normal_common]` and `LINK x y test name base_x
  base_y no_offline_blend is_entry blend_size` (`test` is `equals` / `not_equals`, Attila's `TLT_EQUALS` ...). An attribute at its
  default is left out (`random_rotatable` true, `raw_data_tri_density` 128, the others false, 0 or empty). Numbers are `%.6f` as MSVC
  rounds them (half away from zero); colours integers.
- `texture_group` names a settings group with the tile's four channels; a saved tile whose channels no group has adds one
  (`group<n>`) to `_settings.xml`.
- The workspace of a decompiled tile gets the settings in the kit's format (`rome2::kit_settings`), the tile's entry as the kit
  writes it, like an Attila tile.
- Heights (2026-12-04): a big tile's `mesh.rigid_model_v2` is split into `RsTerrain` blocks of at most 65,000 vertices, each a strip
  across the tile (`settlement_roman_cities/roman_city_rome_8x8/medium`: `TerrainBase0` .. `TerrainBase5`, the first only the 290 m at
  the far edge, then a `RiverOutfield` block). Its vertices are four halfs x, height, z, alpha (Attila's packed meshes alike), and
  **rpfm read them scaled by the alpha** until its commit d92f64b03 on develop (2026-12-04; `read_vector_4_f32_normal_from_vector_4_f16`:
  x, y, z times w unless w is 0; its writer divided back): the alpha runs 0 to 0.988 (0 on the edges and the skirt), so those positions
  sat up to 1.2 % nearer the origin, up to 12 m off on an 8 x 8 tile. rpfm_lib now reads `RsTerrain`, and up to model version 6 `ProjectedDecalV4` and `WeightedTextureBlend` (since its bcb6733fd: Attila's
  `RS_TERRAIN` and `RS_TERRAIN_depreciated2`, 825 tile blocks; Warhammer III uses those ids for decals and texture blends), unscaled (`ProjectedDecalV4` is BOB's
  block: two of Attila's kit meshes checked, every vertex on the grid read raw) unscaled. The game draws the raw halfs: in the RenderDoc capture of a battle at Carthage
  (`D:\renderdoc\rome2_carthage.rdc`, `scripts/re/rd_terrain_pairs.py`), `greek_carthage/medium`'s four draws are the file's blocks
  (the same index counts, 384,084 / 386,067 / 386,064 / 171,750), each vertex placed at world x = 2 x - 1024, z = 1024 - 2 z from its raw
  halfs (16,135 of 16,135 sampled, rpfm's positions = raw x w within the capture's rounding), every one on the 1 m grid and at the tile's
  `hf_height_map.data` heights, row 1024 - z (median 4 mm, 99 % within 4 cm). Attila's `attila_steppes_impass/small_oval_45_l/aa`: 100 %
  of the raw positions on the grid, 46 % of the scaled ones. Read so, where a battle tile's mesh has ground it is the height map (Rome 2's settlements: median 1 mm); off it are
  the skirt (alpha 0, 10 m and more down) and the parts of a height map a narrower mesh leaves out (the minor ports: 768 of 1024 m).
  The decompile takes the mesh's heights (from all its terrain blocks) only for a height map left at 0 under the mesh
  (`decompile::UNSET_UNDER_MESH`: Rome 2's campaign mountains, 1.07 % to 54 % of the samples; battle tiles at most 0.15 %). Before
  (2026-12-02 to 12-04), the scaled positions put Rome 2's big cities 1.7 to 2.3 m off their height maps on average, so the decompile
  took their meshes, and only the first block of them (`roman_city_rome_8x8/medium`: a third of the tile 2 to 12 m off its buildings).

## The tile folders

The same files as Attila's (CHMF heights and water, the DDS maps, RMV2 meshes, XML logic, markers, building lists), and:

- no FASTBIN anywhere: no `.tree_list.bin` / `.grass_list.bin`, procedural BMDs, escalation BMDs, civilian files or outfield tents.
  The vegetation is the older lists (`<climate>.tree_list`, `default.tree_list`, `default.grass_list`; `wce_formats::old_lists`: tree
  records of 10 bytes, half floats x, y, z, a 0, the scale byte (/ 127), two bytes (the first 0 in the files looked at; meaning not
  known: the trees are put on the terrain); grass records the three half floats), which the tile tool shows (the yaws as the FASTBIN
  lists');
- `tile.ted_binary` (TEd's state, 76 bytes mostly) and `non_terrain_buildings.outlines` / `non_terrain_sprawl.outlines` (an
  `OUTLINE_LIST` per building list): carried into the project and written back as they are.

### Markers

| Class | Rome 2 versions | Notes |
| --- | --- | --- |
| PROP_MARKER | 3 (empty files only), 4, 5, 6 | 4: version 5 without the last flag (`unknown_69`, the water plane's): records of 69 / 86 bytes |
| PARTICLE_EMITTER_MARKER | 3 (empty), 4, 5 | as Attila's 4 and 5 |
| POINT_LIGHT_MARKER | 1 (empty), 2 | |
| AI hint polyline / list, separator | 1 | as Attila's |
| GENERIC_MARKER | 1 | one file (`custom_tile/2x2/front_end_scene_final`): records of a key (`BMD_GM_FRONTEND_CHARACTER`), x, y, z (f32) and two bytes; carried along (no TEd type known) |

A decal's scale (prop markers): in Attila from version 6 the fields are signed and the rows' lengths their magnitudes; in Rome 2, at
every version, the fields are magnitudes and the rows carry the sign (Attila's version 5). `TileConventions::signed_decal_fields`.

### Building lists

CAAB ESF `BATTLEFIELD_BUILDING_LIST` > `BATTLEFIELD_BUILDING_LIST_BLOCK`, one block per building:

| Version | Values | Fields past the six flags |
| --- | --- | --- |
| 10 | 14 | none (no `position_type`) |
| 11 | 15 | `position_type` |
| 12 (Rome 2) | 16 | `position_type`, f32 `burn_amount` |
| 12 (Attila) | 17 | `position_type`, bool `toggleable`, bool `lite` |

The f32 is 0 in 159,320 buildings, 1 in 137 and between in a few, never with `on_fire`; EmpireUtility's XML writer of Rome 2's kit
writes ` burn_amount='` right after ` dockable='`. It is TEd's `burn_amount` of the building instance. Every version is a TEd
list of Rome 2 (decompiled to instances); the compiler writes the decompiled file's version (else 12) with the game's layout.

The game chars a building by this amount even when it is not burning: TEd's default 1 (Attila's TEd, the only one at hand; Attila's
list has no such field) showed new buildings burnt in Rome 2 (user, 2026-12-03). Rome 2's EmpireUtility starts the field at 0 (both
`BATTLEFIELD_BUILDING` constructors, the field at +0x78). So in a Rome 2 tile the editor gives new buildings 0
(`wce_tile::new_instances::ROME2_BURN_AMOUNT`): the ones added in the editor, a wall's pieces, and what an export generates
(roads, biomes, shores, building splines, walls and their bridges). Buildings already in a tile keep their value.

Rome 2's TEd wrote each building's `scale` as the length of each axis of its matrix in memory: 1 within a few ulps, which the
project's text cannot carry (the compile writes 1; `tile_decompile_check` counts it apart).

Re-encoded with rpfm, a Rome 2 list has the same values but not always the same bytes (147 of 530 lists of the packs the same,
2026-10-26). Some write their ASCII string table in index order (rpfm's `strings_in_index_order`); most of the others (295, the same
size) only order the table otherwise: neither index order nor the games' string hash map (rpfm's hash and growth, other initial sizes
and growths, nor MSVC's `unordered_map` with FNV-1a, give it). The rest are 11 to 39 bytes shorter in ours: block sizes padded to five
bytes elsewhere than rpfm's model of Attila's 1 MiB write buffer. The game looks strings up by their index: the order and the padding
change no value.

### Capture locations

`capture_location_list.xml` is Attila's, but an older file of Rome 2 has several `CAPTURE_LOCATION_LIST`s (alternative sets): two
tiles of the packs in effect (`egyptian_port_b/large`, `hb_carthage/large`) and older copies the patches replace. The first list is
decompiled; the file is carried in the project (`decompiled_logic/capture_location_list.xml`) and the compile writes its other lists after
the project's.

## Saving (docs/formats/tile_workflow.md)

`File > Export > To mod pack...` (`save_to_pack <pack>`) compiles the project and puts the tile's folder and its tile set's file
(`_tile_database/<set>.xml`, `_settings.xml` when a texture group was added) into the pack, replacing the pack's files of the folder.

- Stage A (the logic, markers, building lists): compiled from the project.
- Stage B (BOB's terrain files): carried while their inputs are unchanged, made again otherwise with the Attila port. Its inputs: the
  workspace's settings, and the linking tiles the project links to, decompiled from the packs into the workspace (unmarked, as a kit's)
  with their `final_heights.dds` (their height maps without links) the first time a save needs them (`workflow::provide_linking_tiles`).
  Rome 2's `battlefield_buildings` has no `height_map_mesh`: no building stamps its height into `hf_height_map.data`. No `tile.agf`
  (`TileConventions::not_shipped`). Known difference: the shipped meshes are decimated less than the port's (roman_city_a/small: 74,719
  vertices in the game's mesh, 22,590 in ours, from the same `CONVERSION_PARAMS`); no Rome 2 BOB to check against.
  The meshes are written in Rome 2's terrain block (2026-12-02; before, an edited tile shipped Attila's block, which Rome 2 does not
  draw: the buildings stood in the game over no ground): RMV2 version 6, block type 0x42 (`RsTerrain`), its header 0xa4 (Attila's
  0x61 block's without the last u32, the count of surface indices), and 16 bytes a vertex: Attila's four halfs (x, height, z, alpha)
  then the normal as four halfs, BOB's `calculate_normal` of the final heights (across, along the rows, up; flat ground (0, 0, 1)) and 1.
  The packs' `atlantic_mountains/small_round` outfield mesh made again matches its normals at every shared vertex (median 0.0002).
  The vertex shader declares the normal but never reads it (docs/re/rome2_renderer.md).
- A variation that names common maps (`blend_common` / `index_common`, `normal_common`: the sea tiles', and a flat tile's
  `terrain/textures/common/flat_normal.dds`) ships none of them while they are still the common textures; one edited away from them is
  written and the entry stops naming the common ones (the blend and index maps as a pair), else the game drew the common texture over
  the edit (`workflow::drop_common_maps`).
- Stage C (vegetation): Rome 2 has no vegetation parameters, so the generated trees can't be made again. Its lists hold only generated
  trees (every one on the generator's grid, in the tiles looked at). When the project changed, each carried `<list>.tree_list` keeps its
  generated trees and gets the project's static trees (the `VEGETATION_INSTANCE`s inside an exclusion polygon, as BOB collects them; the
  model `battleterrain\vegetation\trees\<species>\<variant>`, no per-climate conversion) in place of its off-grid ones
  (`stage_c::older_tree_lists`); the grass and the rest are written as decompiled. The decompiler makes the off-grid trees of
  `default.tree_list` instances, so a saved tile opens with its trees.

## The campaign's battle map

`terrain/battles/main_rome_map`: `tile_map.index` / `.tiles` version 6 (`wce_tile::battle_map::tile_map`: the index adds 736 chunk
rectangles; 16-byte cells without the LF height range; the names are tile locations without a variation), `locations.blm` version 7
(read as 8), `lf_height_map.dds` as Attila's. The tile tool's map context reads the neighbours from a tree in the cache
(`<cache>/neighbours/rome_2/raw_data`: the whole database's entries in the kit's format, each tile decompiled from the packs the first
time it is shown). The map names a tile without its
variation, so a placement is any variation's. The sea tiles ship no maps: their variation names common ones (`blend_common`,
`index_common`, `normal_common`, `terrain/textures/common/`), which the workflow reads from the packs when it decompiles a tile and
leaves out of a save while they are unchanged.

## Checks

- `rome2_tile_database_check -- <Rome 2>`: every tile written back into its set's file, byte for byte.
- `tile_decompile_check -- <Rome 2> [--filter ..]` with `WCE_GAME_KEY=rome_2`: decompile, read back, compile, compare.
- `tile_workflow_check -- <Rome 2> <scratch> <folder>..` with `WCE_GAME_KEY=rome_2`: the editor's open and save, file by file, the set
  file against the packs'.
- `scripts/gates.sh` runs them with `WCE_ROME2=<Rome 2 folder>`.
