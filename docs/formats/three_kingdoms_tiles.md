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
| `bmd_data.bin`, `bmd_nogo_data.bin`, `catchment__bmd.bin` | BMD 35, read as a tree | objects decompiled (prefabs inlined, variant filtered); files carried, written back with the scene's edits (below) |
| `<climate>.tree_list.bin`, `<climate>.grass_list.bin` | tree list v3 (3K's layout), grass list v2 | read and written byte for byte (rpfm) |
| `river_mesh.wsmodel` (+ `.rigid_model_v2`) and the outfield's | river meshes, vertex format 13 | carried |

The tile's database entry is its own `terrain/tiles/battle/_tile_database/tiles/<set>_<name>.bin`
(docs/formats/three_kingdoms_tile_database.md).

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
- A battle turns the tile a quarter turn clockwise (seen from above, north up) for each step of its rotation, 0x10 to 0x80, and does
  not mirror it. On the campaign's battle map (`3k_main_map`) the 1,945 edges with relief that river tiles share, in all four
  rotations, meet within 0.3 m so, and 72 to 76 % of them any other way; the heights the game gives at 441 points of a battle in
  Changsha and in Chengdu are the turned height map's (r 0.998 and 0.994).

## The scene's edits in the BMDs

The BMDs hold much that the scene does not show (lights, sounds, no-go lines, the other variants' objects), so the export writes the
scene's edits into the carried files (`three_kingdoms::objects`). Each object of the scene names its node (`wce_bmd_ref`, a settlement
district's `wce_district_ref`), and the project carries where each stood (`decompiled_objects/objects.txt`).

- A building or prop: its transform and its model are written, its node removed when it is gone. The building links name buildings and
  prefab instances by their numbers; they are counted again after a removal, a link to a removed one is -1.
- An added one, or a copy, is written to `bmd_data.bin` without tags (it shows in every variant). The scene shows none of a record's
  other settings, so it has those of nearly all of the game's: a building is whole (`starting_damage_unary` 0; 1 is a ruin), a decal
  lies on the ground alone, once over its box. A copied prop or decal of that file has its original's. `is_prop_in_outfield`
  (buildings) and `allow_in_outfield` (props) are as the file's first object of the kind has them: nearly all files have them on all
  their objects or on none.
- A prefab instance: moved when all its objects moved as one, removed when all of them are gone. Edited in part it stays as it was and
  the export says so: only the prefab's file has its lights, sounds, trees and other variants.
