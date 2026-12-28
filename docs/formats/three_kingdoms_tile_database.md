# Three Kingdoms' tile database

`wce_formats::three_kingdoms_tile_database`. 3K ships its tile database in the packs in the kit's layout, binary:
`terrain/tiles/<kind>/_tile_database/_settings.bin` and one file a tile in `tiles/` (`<set>_<name>.bin`). Its `terrain2.pack` also has a
`terrain/tiles/battle/tile_database.bin`, but that one is a Warhammer leftover (climates `emp`, `brt`, `dwf` ..., no 3K tile; its render
parameters are version 7, its climates 4) and is not read. Gate: `tk_tile_database_check` (wce_tile_io example): the battle settings and
all 789 tile files of the game write back byte for byte.

Strings are u16 length + Latin-1; every record starts with its u16 version.

## A tile (`tiles/*.bin`, versions 5 to 7)

The kit's `working_data/terrain/tiles/battle/_tile_database/TILES/_assembly_kit_<guid>.xml` and its `.bin` (tile 7, variation 10) name
the fields.

```text
"FASTBIN0", u16 version, name, tile_set, mask, [6+: nogo], u32 width, u32 height,
colour (7: 3 x u8; older: 3 x f32), u8 requires_infield_lodding, u8 random_rotatable, custom_alpha_blend_texture,
u8 scalable, u8 encampable, custom_blend_tile,
u32 n + variations, u32 n + link targets (u16 1, tile_set, i32 x, i32 y), u32 n + links (Attila's version 1),
u8 barbarian, u8 use_alt_lf
```

`scalable` holds other bytes than 0 and 1 in the game's files (`'1'`, `'h'`, up to 255: what was in the buffer); it is kept as stored.

`use_alt_lf`: the game draws the tile's ground on the map's other LF, the sea's (`lf_sea_height_map`), in place of the land's. It is
off on all 789 battle tiles, the sea's too, and on for 24 of the campaign's: the sets `sea` (20) and `generic_sea` (4).

A variation (versions 8 to 10): its texture set first (u16 2, faction_key, then 8 textures `red0` .. `alpha1`), then location (the
tile's folder, `terrain\tiles\battle\<set>\<name>\`), name, f32 min_height, scale, normal_strength, overlap_border_size,
u32 raw_data_tri_density, blend_common, index_common, normal_common, colour (10: 3 x u8; older 3 x f32), u8 requires_sea_in_infield,
f32 shadow_camera_depth, u8 enable_sea_water_plane, u8 is_subterranean, [9+: fog_mask].

Every tile has one variation: its own folder. In rpfm's form (what the decompiler and the editor read) it is a variation named by the
folder's last part (`8x8_a`) of a tile at its parent folder (`terrain\tiles\battle\desert_dunes_infield`), as Attila's are; the tiles of
one parent stay separate rows (`decompile::find_tile_variation` picks the row with the variation). A tile that lies in another's
folder has that folder as its location, so a folder can be both a location and a variation: it is the variation (`TileIndex::resolve`).

## `_settings.bin`

```text
"FASTBIN0", u16 1, render parameters (u16 13 ...) and conversion parameters (u16 4 ...): kept as bytes,
u32 n + climates, u32 n + tile sets
```

The parameters are not decoded; the climates start at the first count followed by climates and tile sets that read to the end. The
first four floats of the render parameters read as Attila's (lf height 4000, hf height 500, blend pixel scale 1, unit scale 12), the
twelfth is `vertical_offset` (the battle settings' 20, the campaign's 240).

- Climate (version 7): name, f32 r, g, b, u32 n + textures (version 9: name, 7 x f32), 2 x f32 (in Attila's place of the grass alpha
  addition and multiplier). No texture set or destruction climate.
- Tile set (version 2): name, linking_tile, u32, link_as_set, f32 r, g, b, u8. In the campaign's `_settings.bin` (4 climates, 27 tile
  sets) a u16 stands on either side of link_as_set in the u32's place; the versions are the same, so the layout that reads the file to
  its end is taken.
