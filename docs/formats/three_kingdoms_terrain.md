# Three Kingdoms' terrain mesh and height map

The files a battle tile's ground is drawn from and stands on. The folder's other files: docs/formats/three_kingdoms_tiles.md.

## The terrain mesh (`mesh.rigid_model_v2`)

Attila's BOB mesh (`terrain_mesh::rmv2`) with these differences, found on 84 of the extracted tiles' meshes (`tk_mesh_check`: all 84
written again byte for byte):

- RMV2 version 8.
- The LOD record is 8 bytes longer: a u32 0, then a byte 0 and 3 bytes BOB leaves uninitialised (`00 61 00`, `ff ff ff`, `00 20 00`).
  The blocks start at 0xa8, and the LOD distance is 1 000 000 (Attila: 0xa0, 70).
- The block type is 0x60, vertex format 96 (`WeightedTextureBlend`; Attila 0x61).
- Triangles are stored the other way round, (b, a, c). The vertices are numbered by their first use in (a, b, c) order.
- As in Attila:
  - the vertices are f16 x, height, z and alpha (0 on 3K);
  - blocks are split at 65 000 vertices, the triangle that fills a block starting the next one;
  - the shader name is `rigid_default` and the block's name `TerrainBase<k>`;
  - the bounds are of the f32 positions;
  - the trailer is the tile's size, its samples per row, 1, 16, and the count of the surface's indices. The size is in samples here
    (a tile of 12 x 12 cells at 32 samples a cell: 384 x 384, its vertices to 1,536).

6 of the 90 meshes have another version or more than one LOD and are not covered yet.

### Making it from heights

`wce_tile_io::three_kingdoms::terrain` makes the meshes and the height map of a tile whose heights changed as BOB does, byte for byte
on a parity corpus of 8 battle-tile projects compiled by BOB (`tk_battle_terrain_parity`): the grid with the merger's flags, the
skirts, BOB's triangle merger, the vertices numbered by their first use, the skirts' triangles last, and `hf_height_map` the mesh
rasterised back. A tile whose heights did not change keeps the game's files.

The textures (`normal.dds`, `blend0.dds`, `blend1.dds`) are not BOB's to the byte: they are compressed by the codec of Attila's BOB
(`attila::ati_dxt`), and Three Kingdoms' BOB has a later build of it, which comes to another result on a few blocks.

### A tile with a mask

178 of the game's 789 battle tiles leave cells out with the entry's `mask` (32 of the 38 city tiles: only the middle 4 x 4 of their
8 x 8 cells are theirs). The mask's first row is the tile's far edge (z's end). The meshes then hold the ground of those cells only. On
the 136 of them with a compressed map, 232 meshes (`tk_masked_mesh_check`):

- A square of samples has ground when one of its corners stands in a cell of the tile's, the corners' rows counted from the far edge.
  So the ground goes a square further where x begins and where z ends: the cities' covers x 255 to 768 and z 256 to 769.
- The skirts stand at the sides of the tile's cells whose neighbour is not one: row by row of cells from the far edge, left, right,
  further, nearer, every sample of the side twice, as it is and 10 lower. None of them is merged, and they share no vertex with the
  ground.
- A sample without ground is 0 in `hf_height_map` (all 136), and the map's range includes it.

## The height map and the mesh delta

- The height map's samples are min + v / 65 535 × (max − min) metres, min and max being the compressed map's second and fifth header
  floats (0.8 mm median against the terrain mesh).
- `hf_height_map.compressed_map` is the tile's `mesh.rigid_model_v2` rasterised to the samples, row r at the mesh's z = r. A sample no
  triangle reaches (outside a tile's mask) is 0.
- `hf_height_map_mesh_delta.compressed_map` is signed metres (the header's range, `river_rice_paddies/straight_aa` -1.08 .. +0.49 m)
  and mostly 0: the city tile has 111 samples off 0 of 1 050 625; the paddy tiles ~6 500, a blob of relief (+-0.5 m) over the paddies'
  flat ground (the height map flat at -1.91 m there), beside the river. Some tiles have none (`desert_dunes_infield/8x8_a`). What BOB
  makes it from is not known. WCE keeps it where the saved heights equal the carried ones (to 1 mm) and writes 0 where they changed;
  unchanged, the file is not written again.
