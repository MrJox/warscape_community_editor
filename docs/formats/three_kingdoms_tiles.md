# Three Kingdoms' battle tiles

What a 3K tile folder in the packs holds, and how WCE reads and writes it. Status: docs/plans/three_kingdoms.md.

| File | Format | WCE |
|---|---|---|
| `hf_height_map.compressed_map`, `hf_water_map.compressed_map`, `hf_height_map_mesh_delta.compressed_map` | FASTBIN0 v3 `TABLE_INDEXED` (docs/formats/compressed_map.md) | read as maps; written back from the samples (byte for byte) |
| `hf_height_map.data` (206 older tiles, in place of the compressed one) | CHMF, as Attila's (docs/formats/tile_binary.md) | read; written in this form where the heights change |
| `mesh.rigid_model_v2`, `outfield_mesh.rigid_model_v2`, `shadow_mesh.rigid_model_v2` | RMV2 v8 terrain meshes (three_kingdoms_terrain.md) | made again when the heights change (the shadow mesh, an empty stub, carried) |
| `blend0.dds`, `blend1.dds` | DXT5 RGBA: the weights of the variation's 8 textures | carried, painted in the editor |
| `normal.dds` | DDS | made again when the heights change |
| `overlay_color.dds`, `ground_types.dds` | DDS | carried |
| `bmd_data.bin`, `bmd_nogo_data.bin`, `catchment__bmd.bin` | BMD 35, read as a tree | objects decompiled (a prefab instance's in a group, variant filtered); files carried, written back with the scene's edits (below) |
| `<climate>.tree_list.bin`, `<climate>.grass_list.bin` | tree list v3 (3K's layout), grass list v2 | read and written byte for byte (rpfm) |
| `river_mesh.wsmodel` (+ `.rigid_model_v2`) and the outfield's | river meshes, vertex format 13 | decompiled to splines; made again when a river changes (below) |

What no stage reads (`debug_protection_map.png`, `overlay_color_0.dds`, `overlay_color_1.dds`, `custom_mesh.rigid_model_v2` and
`hf_height_map_mesh_delta.data`, in eight tiles) is carried in the project's `decompiled_objects/others/` and exported as it came.

The tile's database entry is its own `terrain/tiles/battle/_tile_database/tiles/<set>_<name>.bin`
(docs/formats/three_kingdoms_tile_database.md).

The entries of 90 battle tiles name common maps (`terrain/textures/common/r.dds`, `i0.dds`, `flat_normal.dds`), 77 of them besides the
tile's own ones; the export leaves those names while the tile's maps are the packs' (`workflow::save_exported_with`).

A tile is one folder, and it can lie in another's: 122 battle tiles have 247 others below them (`gate_battles/gate_battles_a_v2` its
`both_deployments`, `hills_forest_dense_infield_large/4x4_a` its `forest0` and `forest1`), each with its own entry. So a tile's files
are those right in its folder, and what extracts, exports, shares or lists it leaves the others alone
(`GameFeatures::tile_variations`). The projects' entry is named by the folder too (`<set>_4x4_a_forest0`).

## Frames

All files of a tile share one frame, x east and z north while the tile is not turned, and it is the scene's in WCE. (Attila's and Rome
2's binaries count z from the tile's far edge, against the rows of its height map: `TileConventions::z_from_far_edge`.)

- The height map's row r is at the terrain mesh's z = r, in the older `hf_height_map.data` of 206 tiles too. The pictures' rows run the
  same way: `normal.dds`, `blend0.dds`, `blend1.dds` and `overlay_color.dds` with a cell of border on every side, `ground_types.dds`
  without.
- A BMD position (x, y, z) is (x / 2, y, z / 2) metres of the height map (`bmd3k_frame_check`). The river model's are the mesh's.
- The tree and grass lists' x and z are the BMD's, 2 units a metre, where Attila's lists hold metres. Over the packs' 3,698 grass lists
  and the 3,987 tree lists of this layout, those of 50 or more items run to twice the tile's metres and no further (2,820 of 3,127
  grass lists reach it to within a sixteenth), but on far tiles whose height map has fewer samples than metres. The trees are 0.2 m off
  the height map at the median, nearer than counted from the far edge in 485 of the 487 tiles that tell the two apart; the grass is 0.1
  m off, nearer in all 414.
- The cells of the tile's database entry count from the far edge: y 0 is the northern row of `mask`, the links and the link targets
  (the river's bed or the coast meets the tile's edge at the cells linked so in 62 river and coast tiles, in none the other way).
  181 of the 789 battle tiles have a mask that leaves cells out, where the battle map has other tiles (`resource_han_temple_a`: its two
  front corners).
- A battle turns the tile a quarter turn clockwise (seen from above, north up) for each step of its rotation, 0x10 to 0x80, and does
  not mirror it. On the campaign's battle map (`3k_main_map`) the 1,945 edges with relief that river tiles share, in all four
  rotations, meet within 0.3 m so, and 72 to 76 % of them any other way; the heights the game gives at 441 points of a battle in
  Changsha and in Chengdu are the turned height map's (r 0.998 and 0.994).

## The ground's textures

The database entry names up to eight textures, `red0` to `alpha0` and `red1` to `alpha1`, each a single one: there are no variations as
in Attila's four groups. `blend0.dds` weighs the first four and `blend1.dds` the others; 59 of the 706 battle tiles with a `blend0.dds`
have no second map. Without a `blend0.dds` the game keeps the first texture only (52 of its database's 789 battle tiles, the sea's and
the default ones among them): the editor shows their ground so, and has nothing there to paint.

A tile's ground reaches over its border and fades into its neighbours' there by `terrain/textures/battle/alpha/<w>x<h>.dds`, as
Attila's does (docs/re/battle_maps.md, "Tile seams"); 120 of the 789 tiles name a map of their own.

The editor's blend map has 16 channels (a texture group times 4 plus its variation). A tile's first four textures are the groups' first
variations there, the others their second ones (`blend_field::three_kingdoms_slot`). The paint brush offers the textures the tile has;
a river's bed and a texture rule take a group's own. The first four can be changed in the Tile panel, the others are as the packs have
them.

## The height of an object

An object's `height_mode` says what its y is. The counts are of the `bmd_data.bin` of the packs' 766 battle tiles:

| `height_mode` | Objects | Its y | In the scene |
|---|---|---|---|
| `BHM_ABSOLUTE` | 93,422 | its height | `MSM_FREEFORM` |
| `BHM_TERRAIN` | 21,900 | 0 in every record: it stands on the ground at its x and z | `MSM_LANDSCAPE`, at the ground's height |
| `BHM_IGNORE` | 4, in one tile | its height | `MSM_FREEFORM` |
| `BHM_PARENT` | only in prefabs | its height above the instance that places the prefab | `MSM_FREEFORM` |

A prop has the same as a flag, `clamp_to_surface`. A prefab instance stands on the ground too where it is `BHM_TERRAIN` (one in six);
its group has `wce_on_ground` then, and a height edit moves it with the ground below its origin, as it moves what is
`MSM_LANDSCAPE`. A prefab inside another has no group of its own: where it is `BHM_TERRAIN`, what is at its origin is
`MSM_LANDSCAPE`.

## The scene's edits in the BMDs

The BMDs hold much that the scene does not show (lights, sounds, no-go lines, the other variants' objects), so the export writes the
scene's edits into the carried files (`three_kingdoms::objects`). Each object of the scene names its node (`wce_bmd_ref`, one of
another file `wce_district_ref`), and the project carries where each stood (`decompiled_objects/objects.txt`).

- A building or prop: its transform and its model are written, its node removed when it is gone, or when its layer is not exported
  (*Don't Export*; not so for the layers of the tile's other object files, below). The building links name buildings and prefab
  instances by their numbers; they are counted again after a removal, a link to a removed one is -1.
- What the scene has on the landscape is written `BHM_TERRAIN` with height 0, the rest `BHM_ABSOLUTE` at its height.
- An added one, or a copy, is written to `bmd_data.bin` without tags (it shows in every variant). The scene shows none of a record's
  other settings, so it has those of nearly all of the game's: a building is whole (`starting_damage_unary` 0; 1 is a ruin), a decal
  lies on the ground alone, once over its box. A copied prop or decal of that file has its original's. `is_prop_in_outfield`
  (buildings) and `allow_in_outfield` (props) are as the file's first object of the kind has them: nearly all files have them on all
  their objects or on none. 96 of the packs' 862 battle tiles have only `bmd_nogo_data.bin`: there nothing added is written, and the
  export says so.
- A prefab instance is a group with the prefab's name, its objects in it (those of prefabs inside it too). It is written when it moved
  or turned whole, and removed when all its objects are gone. Edited in part it stays as it was and the export says so: only the
  prefab's file has its lights, sounds, trees and other variants. One on the ground stays on it, or gets a height of its own where it
  was lifted off. A copy of the group is written as single objects.
- A building slot's objects, which the game places from the settlement's buildings, are shown only (a group a slot).
- What else the editor can add or change (trees, lights, effects, zones, AI hints and so on) is not written, and the export's note
  names it. For the trees the project carries where they stood (`decompiled_objects/trees.txt`).
- So it is with a building's `properties` (`on_fire`, `starting_damage_unary`, `indestructible`, `ai_breachable` and the others): the
  decompile shows TEd's defaults for every building, the export keeps what the file has.

## Rivers

A battle tile's rivers are a model of their own, `river_mesh.wsmodel.rigid_model_v2`: a part a river, none on a tile without one (57 of
the packs' 747 have a river). The packs hold no splines, so the decompile makes them from the model, for 56 of the 57
(`test_tiles/12x12_temperate_test` has an older vertex without the distance along: its river is carried as it is):

- **Rows** (`three_kingdoms::river::model_rows`): BOB lays five vertices across the river at each sample; the vertices of one distance
  along are a row, its middle one the centre, its width from the offsets across. The model has no flow, fade or foam: TEd's defaults.
- **Segments** use `river::fit_splines_within` as in Attila (docs/formats/tile_decompile.md, "Rivers"). BOB rounds positions
  to half floats. The fit allows 0.25 tile units horizontally (0.5 m in battle). Across 4,108 rows in the packs' 159 rivers,
  `river_fit_check` measured a maximum of 0.246 tile units from the sampled centres to the fitted curve. Between widely spaced
  rows the curve can deviate further (3.35 m in a synthetic river 52 m wide).
- z is the scene's, as the heights' and the objects' (above); Attila's river block counts it from the far edge.

An export with the rivers as decompiled writes the packs' files. An edited, added or removed river makes the river files again
(`stage_b::three_kingdoms_rivers`), all of the tile's rivers in them:

- Both river models and their `.wsmodel` as BOB builds them (`battle_river_files`). Each part has the carried model's material of its
  number; after a river was added or removed, that of the carried river whose ends are nearest (six of the packs' tiles have rivers of
  different materials). Where the geometry path and materials by part have not changed, both `.wsmodel` files keep their original
  bytes, even when the elements in the file are in another order.
- `hf_water_map.compressed_map`, the river model rasterised. It stays as decompiled where it holds other water than the rivers': three
  of the packs' 53 battle tiles with both, `resource_han_farm_rice_a`, `resource_han_tools_a` and `large_waterfall_aa`.

Consecutive rows can share a centre at either end, even where the width changes. Sampling skips zero-length intervals. All
Where the original mesh snaps multiple centre samples to the same position, the fit can have repeated points. Resampling
a height edit there can make the strip double back. If just one point of a collapsed segment changes height, the exporter
checks the entire fitted course, the handles and the attributes against the project. With an unambiguous match and repeated
centre vertices it moves the coincident vertices in that part together. It keeps the original triangles, texture coordinates
and flow direction and updates the local normals and binormals. The shared bounds and pivot include the changed height.
Other edits use the regular spline builder. A vertical segment that goes through that builder can still miss its height.
Check the export summary to see which path applied.

56 supported river models read back after rebuilding. If a spline collapses to a point or a river cannot be read back, the
export keeps the original river files and reports that the edits were omitted.

A campaign tile's river model (under `terrain/tiles/campaign`) is drawn, not decompiled: its scale is not known.

## Cuts in the ground and flat surfaces

Two BMD lists describe the ground. Both are passed to the scene and preserved unchanged on export.

- `TERRAIN_STENCIL_TRIANGLE_LIST`: triangles (`position_0` to `position_2`) under which the ground is not drawn, as over a city's
  canals and in the rice fields. Four tiles have some of their own (the two strip mines, a Han city, a test tile); 29 prefabs have
  some, and 19 tiles place one of these.
- `CUSTOM_MATERIAL_MESH_LIST`: flat meshes (`vertices`, `indices`) with an `.xml.material` each. They are the water of farms, marshes,
  salt pans and rice fields, and the dark in the pits of the strip mines. 36 tiles have some of their own (187 of the 265 are
  `resource_han_salt_a`'s), and 15 prefabs one.

Those of a prefab go with its group: when it is moved, hidden or deleted, so are they. A copy of the group, which is exported as single
objects, has none.

## A tile's other object files

`bmd_data.bin` names them in its `LAYER_INSTANCE_LIST` (`bmd_data.<layer>.bin` beside it), each with tags:

- `settlement_district_*`, a settlement's houses by region and district (840 files of 100 tiles). The tags say which one it is.
- `override.<name>` (12 files of nine tiles: the temple of `resource_han_temple_a`, the towns of two gate battles, six Nanman
  settlements). Its flag, the game's `override_tags`, is set: the layer's tags (`building_level_5`, `settlement_district_ea`) hold for
  its objects in place of the battle's variant (`wce_own_tags` on its buildings).

The decompile shows the districts in one layer and each `override` file in one of its name. These layers are not exported, as their
objects are written back into their own files (the Scene tree says which, `entity_types::own_file` in `wce_tile_tool`); the viewport's
Game view shows them all the same.

## Settlements

- A city or port tile has a folder per size: `small`, `small_walled` and `medium` (the Nanman ones `small` and `medium`). Walls are no
  tag: every Han `small_walled` and `medium` places the city wall prefabs (`3k_main_han_city_wall_straight_01`, `_gate_01`,
  `_bastion_01`, `_tower_01` ...), no `small` does (`han_c`'s two display stairs apart). `battles_tables` has a battle per folder
  (`3k_main_settlement_city_han_e_small` ...): of the Han ones, `small` is of type `unfortified_settlement`, the others `siege`. So an
  unfortified battle stands on `small`. The variant's *Walls* `unfortified` leaves a walled folder's wall pieces out of the project;
  the exported `bmd_data.bin` keeps them.
- A building's piece can be a BMD (`set03_ridges01/set03_ridges01_piece01_destruct01.bmd`, a composite) that places other buildings by
  tag: five `3k_set03_ridge01side01<district>`, each for `building_level_5` and one `settlement_district_*`. The editor shows of a
  composite the parts of the project's variant and, for a building of another file, of its district or own tags; one that places
  nothing in the variant shows nothing.

## Vegetation parameters

The game ships what BOB generates its trees and grass from, in the packs and not in the kit: `battleterrain/vegetation/` has 27
`<climate>_<texture>_tree_parameters.xml` (`ard`, `cld`, `nan`, `sbt`, `tmp`, `trp` and two `dyn_` climates; 127 groups, 1,226
objects), `generation_categories.xml`, `per_climate_densities.xml` and `per_climate_tree_conversions.xml`, and
`terrain/vegetation/battle/grass/grass_generation_spec.xml` the grass. Every group names a `<texture>`, none the `<channel_group>` of
Attila's groups, which `wce_tile::vegetation::params` takes them by, so nothing is generated for a 3K tile: its tree and
grass lists stay as the packs have them, also where its ground or its exclusion polygons were edited. Open: which ground a `<texture>`
group grows on, checked against the packed lists.
