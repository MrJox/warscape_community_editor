# Three Kingdoms' battle tiles

What a 3K tile folder in the packs holds, and how WCE reads and writes it. Status: docs/plans/three_kingdoms.md.

| File | Format | WCE |
|---|---|---|
| `hf_height_map.compressed_map`, `hf_water_map.compressed_map`, `hf_height_map_mesh_delta.compressed_map` | FASTBIN0 v3 `TABLE_INDEXED` (docs/formats/compressed_map.md) | read as maps; written back from the samples (byte for byte) |
| `hf_height_map.data` (206 older tiles, in place of the compressed one) | CHMF, as Attila's (docs/formats/tile_binary.md) | read; written in this form where the heights change |
| `mesh.rigid_model_v2`, `outfield_mesh.rigid_model_v2`, `shadow_mesh.rigid_model_v2` | RMV2 v8 terrain meshes (three_kingdoms_terrain.md) | made again when the heights change (the shadow mesh, an empty stub, carried) |
| `blend0.dds`, `blend1.dds` | DXT5 RGBA: the weights of the variation's 8 textures | carried |
| `normal.dds` | DDS | made again when the heights change |
| `overlay_color.dds`, `ground_types.dds` | DDS | carried |
| `bmd_data.bin`, `bmd_nogo_data.bin`, `catchment__bmd.bin` | BMD 35, read as a tree | carried |
| `<climate>.tree_list.bin`, `<climate>.grass_list.bin` | tree list v3 (3K's layout), grass list v2 | read and written byte for byte (rpfm) |
| `river_mesh.wsmodel` (+ `.rigid_model_v2`) and the outfield's | river meshes, vertex format 13 | carried |

The tile's database entry is its own `terrain/tiles/battle/_tile_database/tiles/<set>_<name>.bin`
(docs/formats/three_kingdoms_tile_database.md).
