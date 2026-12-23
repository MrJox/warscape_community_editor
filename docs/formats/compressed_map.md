# `.compressed_map` (Three Kingdoms)

CA's FASTBIN0 `TABLE_INDEXED` raster: a 16-bit map cut into tiles, each compressed on its own. Three Kingdoms' battle tiles use it for
`hf_height_map.compressed_map`, `hf_height_map_mesh_delta.compressed_map` and `hf_water_map.compressed_map`, its campaign tiles for
their heights, its maps for the LF height maps (land and sea) and the heights of the campaign's global meshes. A map's
`climate_map.cm` is the same file under another name, except in version 1 (69 of the game's 146), which is not read.
`wce_formats::compressed_map`.

```text
"FASTBIN0", u16 version (2 or 3), u32 width, u32 height, u32 tile width, u32 tile height (16 x 16 in every file of the game),
f32 x 6 (version 2: x 2), u16 13 + "TABLE_INDEXED", u32 n + u32 offsets[n], u32 n + u16 sizes[n], u32 data length, the tiles one
after the other
```

The six floats hold the value range, the second the lowest value and the fifth the highest (the others are 0 in every file): a pixel
stands for `lowest + (highest - lowest) * pixel / 65535`. In a tile's height map that is metres, in an LF map a fraction of 1 (up to
0.4098 in `3k_main_map`'s), in `climate_map.cm` 0 to 65535. Version 2 has these two floats only (73 of the game's 2,309 files: the LF
maps of 35 battle maps and three campaign tiles).

Tiles are row-major, row 0 first; edge tiles are full size, padded with the edge pixels. A tile is a block of a CHMF file
([tile_binary.md](tile_binary.md), "CHMF"); its first byte is the mode:

| Mode | Then |
|---|---|
| `m` < 128 | `m + 1` u16 values (here in the order they first appear), then an index a pixel of `ceil(log2(m + 1))` bits |
| `128 + k` | u16 minimum, then a delta a pixel of `k + 1` bits |
| 143 | the 256 u16 values |

Bit streams are packed least significant bit first. BOB chooses: one value, a one-value palette (3 bytes); else a palette (at most 127
values) or the minimum and deltas (at most 13 bits), whichever has fewer bits a pixel, the deltas on a tie; else raw. (For CHMF it
sorts the palette, takes up to 128 values and compares the sizes.) The layout and the rule were worked out from the game's files.
`compressed_map_check`, an example of `wce_formats`, checks both on a folder of extracted files.
