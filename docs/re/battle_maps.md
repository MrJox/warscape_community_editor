# Battle maps (2026-10-18 / 19)

What surrounds a tile in a battle: the map it is placed in. Goal: show a tile in the context of a kit battle map (the user picks the
map, and where a tile appears more than once, which placement).

## Kit sources (`assembly_kit/raw_data/terrain/battles/<map>/`)

- 69 settlement maps (`settlement_<culture>_<city|port>_<variant>_<size>`) and `main_attila_map` (the campaign's battle map).
- A settlement map: `tile_map.png` (64 x 64 cells, RGB), `climate_map.png` (64 x 64), `lf_heights.tif` (512 x 512, 16 bit: 8 px per
  cell), `lf_sea_heights.tif` (128 x 128), `normal.dds`, and a near empty `<map>.terry`.
- `main_attila_map`: `tile_map.png` 2032 x 1437 cells, `climate_map` / `culture_map` / `snow_map` (same size), `lf_heights.tif` 8128 x
  5748 (4 px per cell), `explicit_tiles.txt` (`x,y,tile path,rotation degrees`), `config.xml` (default texture groups), and BOB's
  final tile map already built: `tile_map.tiles` + `tile_map.index`. Its 32 MB `.terry` holds the battle locations (entities such as
  "Thermopylae" with an `ECRectangle` 2048 x 2048 and an `ECTransform` position).
- `tile_map.png` colours: `_tile_database/_settings.xml` gives each TILE_SET a colour (plains (90, 118, 71), settlement_western_cities
  (150, 75, 50) ...) and each climate one (`climate_map`: ROME_Med (255, 120, 0) ...). A tile's VARIATION can have its own colour
  (`TILES/settlement_western_cities_western_city_b.xml`: small = (150, 75, 64)): a map can pin a variation by colour; a tile set colour
  lets BOB choose.
- The cell is 1/8 of an 8 x 8 tile: a settlement tile (2048 local units, 1024 m in the editor) spans 8 x 8 cells.

## BOB's fill (`Warscape.AssemblyKit.dll` WARSCAPE::EDITOR_TILE_MAP; ported: `wce_tile::battle_map::fill`)

Exact against BOB on all 68 kit settlement maps and the campaign map `main_attila_map` (268 944 placements) (`--example
battle_map_check`, oracles from BOB's Terrain processor; the campaign map takes BOB 5 minutes).

- **Database** (`post_load_fixup`): tile set `i` = `0x80000000 | (i + 1)` (`_settings.xml` order, then "user" and "assembly_kit" when
  absent); tiles sorted by area (width x height) descending, then link targets descending, then location ascending (a total order),
  tile `i` = `i`; variation `v` of tile `t` = `0x40000000 | v << 16 | t`.
- **Cells** (`load_map`, `get_tile_id`): a tile set's colour wins, then a tile's, then a variation's (black: 0); the climate is the
  index of the climate with the pixel's colour (0 when none). `scan_tile_areas`: a padded box per set; a set cell pads by 128, a tile /
  variation cell by its tile's size, and a 0 cell counts as tile 0 (the largest).
- **Order** (`build_tile_map`): explicit tiles (`x,y,location,rotation`; a tile's location draws a random variation), then the scans 1 2
  9 8 5 7 6 3 4 0, then `calculate_flow`. Candidates per scan, in database order: masked tiles in the masked scans (4, 6), unmasked
  ones elsewhere; large (width or height >= `terrain_large_tile` 8) in 1 3 6, the others in the rest (both >= 8 excluded); 8: unmasked 2 x 2
  without links; 7: more than two link targets or one in another set, sorted by link target count (MSVC std::sort); 5: link targets in
  more than one set; 1 2: the set's `shared_geometry` is its name (no vanilla set). Each free cell, row by row, tries the candidates whose
  set's box holds it; the first that fits is placed (the masked scans keep trying).
- **The fit** (`test_final_tile_position`): per rotation, every (mask-valid) cell inside the map, free, non-zero and of the tile (a set
  cell: the tile's set; a tile / variation cell: the tile, and a variation cell pins it); then the tile's links: the linked cell's set
  (by `link_as_set`) against the link's, `TLT_EQUALS` passing when they match and the cell has no links yet or the link map has the
  set, `TLT_NOT_EQUALS` failing when they match. Then, for a random-rotatable tile, a variation is drawn (always, even when nothing fits,
  unless a cell pinned one; the exact scan's match is drawn over) and, unless the map is 64 cells wide, a starting rotation; the first
  fitting rotation from there wins. Masked tiles take the climate of their first cell.
- **Random generator** (fn 0x102806a0, state at +0x24 seeded 0x12344332): `x = x * 0x343fd + 0x269ec3`, `v = x >> 16`, rerolled while
  `v <= 0xffff % n`, result `v % n`.
- **Placing** (`place_tile`): the first cell gets the placed index (a 1-based list of the variations placed), the others `-(first + 1)`;
  rotation 0x10 (0 deg) .. 0x80, layer bits 0x700 (0x600 over a geometry tile). `add_tile_to_link_map`: a tile without link targets marks
  its cells with its set's link set; one with targets marks its cells' last slot and each target's set at the target cell.
- **Flow** (`calculate_flow`): from each river mouth, a breadth-first walk over the links into `river` / `river_crossing`; every tile reached
  takes, as its flip (flag 4), the `is_entry` of its `river` / `river_transition_end` link that lands on the tile it was reached from.
- **Heights** (`calculate_lf_min_maxs`): per placed tile, the min / max of the lf height field (`lf_heights.tif` / 65535) over the tile's
  box grown by 2 cells, in map fractions clamped to 0..1, times the field's size, all in single precision, the start truncated (on the campaign map, 1437 rows at 4 pixels per
  cell, a start of 92 comes out as 91.99999 and takes one more row).
- **Shared geometry** (scans 1 and 2, the campaign database: most land sets share `grass_01`, `sea` itself): the candidates are tiles of
  a set whose `shared_geometry` is its own name, placed on the geometry layer (bits 0x100) without the set boxes or the link map. In the
  fit (0x10281115) a cell must hold a tile set whose set is the tile set's shared geometry or has the same shared geometry. A tile-layer
  cell over a geometry tile then takes 0x600. Every tile of a set that shares geometry is flat (Attila's campaign: 85 tiles of 22 sets in
  the packs, `hf_height_map.data` 75 or 96 bytes, and their kit `final_heights.dds`; Thrones' campaign: 33 tiles of 9 sets; no battle
  database shares geometry): the editor's view, which leaves the geometry-only placements out and draws the textured tile with its
  own mesh, has the ground the shared mesh gives.
- **`also_place_tile_set`** (`BATTLE_TILE_MAP::add_tile`, 0x1027ad40; `sea_coast`, `river_mouth`, `cliff_custom`: `sea`): after a
  placement, the first 1 x 1 tile of that set (database order, none of the tile's own set) goes on each of the tile's valid cells (rows,
  then columns, rotated as the tile): variation 0, rotation 0x10, not flipped, render mode 0x300, the tile's climate and LF range.
- Exact on the campaign map `campaigns/main_attila_map` (618 743 placements, `tile_map.tiles` 117 MB).
- Not ported: resource tiles (scan 8 reads `EmpireDesignData/campaign_maps/<campaign>/dynamic_resources.png`, which the kit lacks; BOB
  then skips the scan), custom geometry (0x300 / 0x700 in `place_tile`; no kit tile has it).

## BOB's output: `terrain.tile_list` (game reader fn 0x118ff250)

Running BOB's Terrain processor on a kit map (the scratch kit, consumers = every file of the map folder, see the memory note on BOB
configurations) writes `working_data/terrain/battles/<map>/terrain.tile_list`, `lf_height_map.data` / `.dds` and `lf_sea_height_map.dds`
(the historical battles in terrain2.pack ship the same files). Layout, version 11 (little endian):

- u32 version (11), u32 placement count;
- f32 x 6 (0.5, 0.5, 1, 1, 500, 1.333);
- u32 0, u32 map width, u32 map height (cells: 64, 64), u32 x2 (half size: 32, 32), f32 x2 (origin: -32, -32), i32 x2 (-8, -8 for the
  settlement map; 18, 18 for catalaunian_plains), u32 x2 (64, 64 / 101, 101), u8 (0), then more header bytes up to the name table;
- u32 name count, then each name as u16 length + chars (`terrain\tiles\battle\<set>\<size>\<variation>`);
- placements, 19 bytes each: u32 name index, u16 cell x, u16 cell y, u16 flags (0x0710 / 0x0720 / 0x0740 / 0x0780: the low byte one
  bit per rotation, to confirm), u8 (2 or 3), f32, f32 (0.00999 / about 0.12 - 0.14; meaning open).

settlement_western_city_b_small: 73 placements; the settlement tile `western_city_b\small` at (28, 28), 4 x 4 plains around it, 8 x 8
plains (aa .. ad) elsewhere.

## Game side

- Land battles: `terrain.pack` `terrain/battles/main_attila_map/` (lf height map, 736 normal chunks, tile_map.tiles / .index / .png,
  locations.blm + masks, 2074 deployment files). Historical battles: `terrain2.pack` `terrain/battles/<name>/` (lf heights, normals,
  terrain.tile_list). The settlement maps are not packed on their own.
- `tile_map.index` + `tile_map.tiles` (BOB's `TILE_MAP::save` 0x102e3770, game reader fn 0x118ffb60; `wce_tile::battle_map::tile_map`):
  version 9 in terrain.pack. The index is u32 version, width, height (2032 x 1437). The tiles file is the tile layer then the geometry
  layer, one 20-byte cell each (i32 index: > 0 the 1-based name placed with its origin here, < 0 -(origin cell + 1), 0 empty; u16 rotation
  0x10 .. 0x80 | layer bits 0x700, an empty cell 0x10; u16 x 2 origin; u8 climate; u8 flipped (the river flow); f32 x 2 lf min / max),
  then u32 name count and the names (u16 length + bytes) in placement order. The game also reads versions 6 / 7 (16-byte cells, a chunk
  list of 75 x 75 cell rects in the index): the kit's `main_attila_map/tile_map.tiles` / `.index` are such an old file (7 names, it
  matches nothing) and are not the reference.
- terrain.pack's tiles are not BOB's fill of the kit's map: the same 665 names, statistically the same placements, but only about 72 %
  of the origins hold the same tile (other sources or database at CA). Their tile sets follow the kit's `tile_map.png` (terrain.pack's
  `tile_map.png` differs from it in 75 743 cells). For the campaign in game, terrain.pack's file is the one to show.
- `locations.blm` (game reader fn 0x118573a0; `wce_tile::battle_map::locations`): "BLMF", u32 version 8, u32 type count 9, u32 width,
  height; per battle type a name (u16 length) and u32 count, then 9 x i32 per location: the cell rect (x0, y0, x1, y1 inclusive), centre,
  an id (-1, or 0xffff0000 + n for coastal / bridge battles), 0, 0. Then u32 cell count and a climate table. Counts: land_normal 2,
  settlement_unfortified 123, land_ambush 23 560, naval_normal 23, port_assault 67, coastal_battle 224, settlement_standard 186,
  unfortified_port 44, land_bridge 665. A settlement_standard rect starts at its settlement tile's origin (186 settlement tiles placed).
  `locations.blm.mask0`: one u16 per cell (bit flags, meaning open). The battle setup that picks one is fn 0x10b93720.

## The area a settlement's battle is fought on

Read in Attila's Linux build; the areas of the shipped maps of Attila and Thrones of Britannia agree.

- **The type** follows the walls alone (`CAMPAIGN_MODEL::choose_battle_type`): `settlement_standard` with walls,
  `settlement_unfortified` without. A sally or a siege's relief is `land_normal`.
- **Walls** (`GARRISON_RESIDENCE::has_walls`): the region's bonus value `garrison_walls_15m` or `garrison_walls_8m` is 1 or more. They come
  from buildings' effects (`effect_bonus_value_basic_junction`, `building_effects_junction`). Attila's `minor` city chains have them at
  their last level only, its capitals' at every level; in Thrones a chain has them at all its levels (the towns) or at none (the villages).
- **The place** (`PENDING_BATTLE::generate_auto_generator_input`, `BATTLE_LOCATIONS_MAP::find_area`): the area of that type whose centre is
  nearest to the settlement's share of the map, however far. The campaign never asks for `port_assault` or `unfortified_port`.
- **Thrones' villages** stand under an invisible 1 x 1 tile, `catchment_dummy`, up to 8 cells from them, which makes their
  `settlement_unfortified` area (its kit's `bca_generation_spec.xml`); the villages' own tiles make none.

| Map | Walled at some level | `settlement_standard` | Open at some level | `settlement_unfortified` |
|---|---|---|---|---|
| `main_attila_map` | 186 | 186 | 124 | 123 (none for Omana) |
| `vik_attila_map` | 63 | 63 | 166 | 158 (8 villages have none of their own) |

## Heights of a placed tile (game)

- The battle ground is `LF(x, z) * lf_height - vertical_offset + the tile's own height` (rigidterrain `vs30_geom_new`: `y = t_low_res_height_map *
  g_height_map_lf_scale + hf * g_height_map_hf_scale - g_height_map_vertical_offset`, the HF coming with the tile mesh's vertices;
  RENDER_PARAMS `lf_height` 3000, `hf_height` 1, `vertical_offset` 20).
- Nothing flattens the LF under a tile: BOB's `lf_height_map.dds` is the map's `lf_heights.tif` (237 of 46.7 million pixels differ by 1 on
  the campaign map), and the shipped tiles' `lf_influence_map.png` are 1 everywhere. The campaign LF is mostly flat under settlements
  (range over the tile: median 2.7 m, 10th percentile 0, 90th 35 m). A placement's LF min / max (2 cells around the tile) is the vertical
  extent of its blend box (`g_blend_lf_min_max`).
- **Measured in Thrones (2026-11-16, a memory dump of a battle at `viking_hillfort_cities/saxon_hillfort_a/medium`, (385, 208) of
  `vik_attila_map`, read with `scripts/re/dump_cbs.py --by-name`):** `vs_height_map_cb` has `g_height_map_lf_scale` 3000 and
  `g_height_map_vertical_offset` 20 in every copy: the battle is not lowered by the LF under its tile (whose median is 9.98 m there), the
  ground is `LF * 3000 - 20 + hf` as on the map. The water is `ocean_v2` (`ocean2.hlsl`: its height `g_water_level * g_height_scale_meters`
  = 0.8 x 1; `coastal_water.g_water_level` 0.82), `ocean_VS.g_vs_sea_info` is 0. One copy holds a 1024 x 1024 LF window over 16384 game
  units with `g_blend_lf_min_max` (-20, 548.4); others 1616 x 1802 (the sea LF's size). `g_infield_dimensions` 2248. The camera stood at
  (1022, 93.6, -1022) game units, the battle's limit, at the hillfort tile's south-east corner (2 game units a metre: cell (393, 216)).
  The game shows open water over the loch east of it (land LF 1.8 m, `sea/1x1` tiles at x 395, `sea_coast` tiles either side whose land
  stands 1 .. 5 m over that LF), where the editor drew a sand bank. **Settled by a RenderDoc capture** of the same view
  (`D:\renderdoc\thrones_loch_frame5377.rdc`, read with `scripts/re/rd_terrain_dump.py`): the battle's `t_low_res_height_map` is a
  256 x 256 window of the campaign LF over 16384 game units (32 m a texel, the map's own), cells 256 game units; the game's ground
  over the loch is the sea and coast tiles' own (`LF * 3000 - 20 + hf`, within 0.1 of it per tile; the sea tiles at -40), the east bank
  5 .. 8 under the water. The editor's sand bank was `atlantic_mountains/large_short_30_l` (24 x 20 cells from (395, 210)), drawn
  over its whole rectangle: its entry's `mask` leaves those cells out (row y = the map's row from the tile's origin, v = h - z / 128 of
  the tile's frame), BOB's mesh has no squares there, and the loch's own placements lie under them. The map context now sinks a
  masked tile's ground over the cells its mask leaves out (`template::Mask`), the open tile's too. Left: the coast tiles' beaches show
  sand in the editor where the game, outside the battle's area, shows grass (its distance material, not traced).
- The game lifts a tile's objects by the LF: once the tiles' lists are merged (each moved by its tile's transform,
  `BATTLEFIELD_BUILDING_LIST::transform_buildings`), Linux `BATTLE_MAP_DEFINITION::adjust_object_heights` adds to each y (x, z in metres
  from the battle's centre):
  - a building by its `position_type`: `lf_relative` (2) the LF height at its x, z (`TERRAIN_SETUP::get_lf_height`: `(LF - vertical
    offset) * scale`), `relative` (0) the terrain height there (`get_height`: the LF and the tile's own), `absolute` (1) nothing;
  - a far building, a particle emitter: the LF height;
  - a prop marker (models and decals): the LF height, but one with `clamp_to_surface` (bit 2 of its flags) inside the battle's square
    (x and z within -1024 .. 1024, the constants at 0x03807eb4) takes the terrain height;
  - a point light: the LF height when its `lf_relative` flag is set (version 3 markers; versions 1 and 2 read it false), else the
    terrain height.
  Then the compressed height maps are freed. TEd writes `lf_relative` for every building and `clamp_to_surface` false; the compile
  (`wce_tile_io`) the same and the lights' flag 1. On the kit maps the LF under the settlements is flat, so it doesn't show there.
  `wce_tile::battle_map::context::MapObject::lift` holds the rule.

## The map context in the editor (Tile panel > Map context; commands `map_context`, `map_context_settle`, `map_context_cache`)

- Maps: every battle map of the mounted packs (2026-10-31: the folders of `terrain/battles` with a `tile_map.tiles`; the game's own
  campaign, `main_attila_map`, listed as `campaign (game files)`, the others as `<folder> (game files)`: Attila's `cha_attila_map`, TDD's
  `rom_third_age_map`; `map_context <folder>` in scripts), read with the packs' tile database (the packs tree in the kit's format,
  `wce_map_view::maps::PacksTree`, its folder keyed by the mounted packs: a mod's map names the mod's tiles), each `tile_map.*`,
  `lf_height_map.dds`, `locations.blm`; Launch in game puts the battle on the chosen one; and the kit's battle maps (filled by the port, `lf_heights.tif`). `wce_tile::battle_map::context`: the placements, where a tile is
  placed, each placement's frame transform (unit tests against `rotate_in_tile_space`).
- **Streamed** (2026-10-21; `wce_tile_editor::tile_document::context`): the map is cut into chunks of 8 x 8 cells, each drawn at a level by
  its distance from the focus (the orbit camera's target, the fly camera's eye, or the open tile with "follow the camera" off): **near**
  (everything of its tiles), **mid** (the tiles' coarse heights, quarter-resolution material, buildings and rivers: no vegetation, decals,
  lights, effects), **far** (the LF ground alone). The rings are the panel's sliders (defaults 8 / 24 / 64 cells); the far ring is at least what
  the camera sees (its far plane from its eye, whatever the focus, in whole chunks), so that no chunk comes and goes at the horizon; a
  chunk keeps its level within 2 cells past its ring's edge. Four worker threads build the chunks nearest first (a queued chunk no longer wanted is dropped); each
  frame the panel puts what they finished on one scene layer (a chunk's entities are a range of ids, removed in one pass).
  A change waits for its neighbours (`MapView::apply`, 2026-11-26): a chunk's content hangs on theirs (a tile reaches right and down
  out of the chunk it starts in; a chunk draws LF ground under the tiles a block holds), so a built chunk goes on only once nothing up
  and left of it by a tile's reach is still coming, and a removed chunk (or block) goes off only once nothing where it and its tiles
  reach is; at most 15 s. Each alone, a fast move from far away left tile-shaped holes down to the sea for a second or more.
- **Ownership**: a chunk owns the placements whose origin cell it holds; every cell has one owner: the first tile that has it as its
  own (the open tile, then the placements in the map's order; a tile's own cells are those its mask doesn't leave out,
  `MapPlacement::has`), else the first to cover it, else nobody. So the levels never overlap: a far chunk draws LF ground over the
  cells it owns (its own placements' too, which reach out of it by up to the largest tile), merged into a few rectangles. A placement
  with a cell of its own where the open tile has one is not drawn.
- **Templates** (`context/template.rs`): a distinct tile is opened once (a whole `TileDocument`, published into a scratch scene) for all its
  placements: its own heights every 2 units over the tile and 4 grid steps of its border (neighbours overlap instead of meeting at an edge
  whose two sides differ), a skirt ring 20 units down, a coarse grid of one 64-cell patch (the mid ring), its material with its border and an
  alpha map (1 over the tile, 0 over the border, 4-unit texels whose edges fall on the tile's: bilinear, it fades out over a texel past the
  edge as the neighbour's fades in; the resolve divides by the weights' sum), the same material at a quarter, and its other entities.
  Placements share the heights buffers and materials (`Arc`): the renderer keeps one copy of their geometry and maps on the GPU.
  A tile with no heights past its edge (drawn from `final_heights.dds`, or decompiled from the packs: its border is the edge repeated)
  has its overlap ring slope down 2 m per m instead (2026-11-16): such tiles meet their neighbours exactly at the edge (the export's
  seams; Thrones' `anglosaxon_port_b` and its beach's `sea_coast/2x2_tb_inner` agree to the centimetre), and the held edge stood over a
  neighbour whose ground falls away from the seam, a 0.5 m shelf ending in a step that cut the beach's decals.
- **Disk cache** (`context/cache.rs`, `<settings>/map_context/<key>.bin`, lz4): the template's heights, material and entities; the key hashes
  the tile folder's files (path, size, time), the terrain look, the trees switch and the format version. Rome small at the campaign's
  (619, 676) with the default rings: 89 tiles, 76 MB; 23 s to open them (four at a time), 0.5 s from the cache. The game files the tiles
  name are not in the key: `map_context_cache clear` empties it.
- **Heights as the game draws them**: the map's LF laid into the open frame (`LfMap`: the frame's axes are the map's turned by quarter
  turns, so its samples are the map's pixels, 8128 x 5748 on the campaign map) under every terrain, through the game's vertex shader
  (`t_low_res_height_map`, `g_height_map_lf_scale`, `g_height_map_vertical_offset`: `LF * 3000 - 20 - median LF under the open tile`, scene
  units), each tile's own heights in the vertices (`dot(P0, P2) * g_height_map_hf_scale`). The open tile's ground is drawn on it too (its
  objects and picking keep its own heights: where the LF varies under it, they are off by that much, where the game lifts each by the
  LF at its own x, z; the report gives the range). The neighbours' objects are lifted as the game lifts them (`context::map_object`,
  `MapObject::lift`): what the editor reads has no other position type than `lf_relative` (tile.ted has none; the decompile counts any
  other as a loss), no clamped prop and no light without `lf_relative`, so all of them by the LF at their position.
  The reference is the median (2026-11-01, was the mean): the campaign LF is flat under a battle's tile (Rome 2's Carthage: 0.142 m
  over its 8 x 8 cells, and the game's 256 x 256 LF window there is the campaign LF, whole-texel aligned, 0.07 m apart), but for its
  edges and corners, which pulled the mean 0.2 m up: the ground lay under the tile's objects (the grass pebbles floated) wherever it
  was flat.
  Three Kingdoms' campaign battle map is hilly under its tiles (`3k_main_map`: 115 m of relief in the median 8 x 8 cells of land), so
  the open tile's objects are drawn as the game stands them (`Tile::context_lift`, `MapFacts::context_lifts_objects`): instances, list
  trees, grass, rivers, walls and road pieces by the LF at their origin, decals fitted to the ground as drawn. The scene keeps its
  positions. What is drawn over it (markers, outlines, the tool's own marks: `Tile::shown_overlay`) and the gizmo (`Document::item_lift`)
  are lifted by the LF at their place, and what the mouse meets is looked for there (`Tile::pick_terrain`, `shown_point`) and kept at
  the tile's own height.
- **Placements as world matrices**: a terrain entity may be turned about y (the renderer's patch rows take the rotation; the LF is looked up
  by world position, so it stays right), its blend box is the material's rectangle turned with it, and the rotation index the blend shader
  takes (`T2.x`, its `icb` table) turns the maps back: no resampling per placement or rotation (the first version resampled every
  neighbour's heights and maps).
- **The LF texture's addressing** (`vs30_geom_new`): `uv = world xz / g_world_dimensions + g_lf_uv_offset`, one offset for both axes, so a
  texture's column 0 and its rows must start at the same x and z. The renderer draws each LF group's terrain in a frame moved by a shift
  (the camera constants moved with it, put back after) where they do; moving it to the map's corner (80 km away on the campaign map) lost the
  depth's precision (the sea, 30 units below, showed through the ground in stripes). The GPU gets a square window of the LF (2048 samples a
  side at most, the whole map when it is smaller) around the camera, made again when the camera leaves its middle, and the uv offset slides
  the shifted origin along the window's diagonal to the camera: the coordinates stay small where the terrain is seen.
- **LF normals**: `s_lf_normal_map` (ps30_blend) is read at `uv = (x, -z) / g_world_dimensions`, wrapping, .w = x and .y = -z of the normal;
  the context gives the map's LF normals laid out on that torus (4096 texels a side at most), so the far ground and the tiles get the LF's
  slope (it was flat).
- **Plain ground**: the far ring, the cells nobody covers and the tiles that could not be opened: zero heights on the LF's lattice (one
  buffer per rectangle size), a neighbour's material averaged to one colour (one id and one normal id for all of them), its blend box a
  little past its rectangle (2 units; 16 in the far ring) so that two of them side by side leave no pixel to neither (the resolve draws such
  a pixel black). The sea: one plane at 0 m over the cells within the far ring of the focus and 4 chunks more, moved with the focus.
- **Climates** (2026-10-22): the map gives every cell a climate (`climate_map.png`; BOB keeps it per placement: the tile map record's
  climate byte, the tile list's too), an index into the database's climates (`_settings.xml` order). Each placement's tile is opened in
  its climate (the template key and the cache key have it; around Rome the campaign map says ROME_Med, 3966 placements within 100 cells,
  and ROME_Atlantic, 36), and the plain ground is cut by the cells' climates, each with the base material given that climate's textures
  (`terrain_material::retexture`: the open tile's blend averaged, the climate's slots; one id per climate). The open tile keeps the climate
  of its own panel; the Map context section shows the map's at its placement and can use it. A tile's trees are its climate's list when the
  tile has one (`rome_med.tree_list.bin`), as the game picks them, else `default`.
- **Season snow** (2026-10-22): the kit's `snow_map_<season>.png` of the map (the campaign's: only winter has snow, 418 610 cells; read
  top-aligned, they are 4 rows taller than the tile map) marks where a battle can be snowy; the game snows a battle as a whole through its
  weather (`docs/re/terrain.md`). The viewer shows each place as it would be: "snow where the map says" (with an amount, the snowing
  intensity) gives the scene snow regions (`RenderScene::set_snow`: the frame -> cell transform and a byte per cell), and the renderer snows
  what lies in them and nothing else. The ground: a snowy tile's blend boxes (its box centre's cell) also mark stencil bit 0 (3), and the
  resolve runs twice, the other pixels at the weather's intensity (2 -> 1), the marked ones at the regions' (3 -> 1). Buildings and decals:
  their POSITION5 snow flag by where they stand. Trees (their shaders have no flag): in a snowy cell they are filed under `<model>#snow`
  (`MODEL_SNOW_SUFFIX`, the same model loaded again) and those batches draw at the regions' intensity. A deviation by design (one view spans
  places a battle never does). Coarse: a tile or a plain ground rectangle snows by its centre's cell (the far ring's rectangles reach half
  a chunk). A change of the tile's look (season, climate) builds the context again; `map_context_snow on|off [amount]` for scripts.
- **The renderer**: the scene logs its structural changes (`StructureChange`: removed id ranges, payloads replaced, anything else), so the
  draw set and the decals follow a chunk coming or going instead of rebuilding 150 000 items (45 ms a change, 170 ms at worst); the
  entities whose models are still loading are added when they come; the context's terrains skip the legacy patches (`Terrain::legacy`);
  the sea bed follows only the terrains over it; terrain materials stay on the GPU for 32 updates after their last use.
- Checked (2026-10-21, RX 7900 XTX): a lone tile against master: the same pixels (PSNR 65 - 75 dB, a few pixels of float rounding; 128-cell
  patches changed the distant level of detail and were dropped); a brush stroke and its undo the same. Rome small with master's rings
  (8 near, ground to 56): 10.3 / 13.4 ms a frame against master's 9.9 / 13.3 ms; the first ring 0.7 s against 2.8 s. Walking the focus east
  12 chunks while 9 new tiles open on the workers: 15.6 ms a frame on average, p95 40 ms, the worst 140 ms (new tiles' maps uploaded on the
  render thread).
- The kit's `plains/3x1/3x1_aa/height_map_0.png` is broken (its PNG signature went through a text-mode newline conversion: `0D 0A 1A 0D 0A`).
- **View distance and overview map** (2026-10-31): while the context shows, the camera's far plane is the panel's view distance (the
  game's battle camera's 13 000 scene units up to the whole map; `map_context_view <distance>`), and the LF ring follows it (the far
  chunks grow with its square: 632 at 13 000, 9 437 at 60 000, about 11 fps then on an RX 7900 XTX). The overview map over the viewport
  (top right) is the map's LF shaded (sea blue by depth, land by height, lit from the north-west), with the open tile's placement and the
  camera's view; a click or a drag moves the camera there.
- **Where a placement's tile comes from** (2026-10-31): the first source that has it, in the order every kit-layout loader follows
  (`wce_tile::sources`): the projects' kit layout, the Assembly Kits in the settings' order, then the packs decompiled into the kit's layout
  (for Attila only the fallback, read the first time a tile is in no kit; for Rome 2 the neighbours' tree).
- **Custom-mesh tiles** (`cliff_custom`, 48 entries, 2026-10-31). Not broken in the kit: they are another kind of tile. A variation folder
  holds `custom_mesh.cs2` (3ds Max's Cas2 export, one mesh per level: `_lod01` .. `_lod05`), `blend_map.tif` (the 16 weights, as a scene
  tile's) and `lf_mask.tif` (8 x 8 16-bit for a 2 x 2 tile: 4 pixels a cell, the LF's grid; 65535 on the plateau side); no `tile.ted`, no
  height map. The packs have BOB's `custom_mesh.rigid_model_v2` (material type CustomTerrain, 5 levels at 100 / 200 / 400 / 500 / 1000,
  texture `terrain\textures\battle\cliff\0_su`), `blend.dds`, `index.dds`, `ground_types.dds`, `hf_height_map.data` (the mesh's heights
  from above, 2 y, over its rectangle, 1 sample a unit) and an empty `terrain_outlines.xml`.
  - BOB's mesh is the CS2's (checked on `2x2_lb_rb/aa`, `custom_mesh_check`): the same positions (identical bounds per level), the same
    triangles in another order and wound the other way; per vertex (36 bytes) P0 float4, N0 u8 x 4 = the CS2 normal (z, y, x bytes, read
    as B8G8R8A8) and its colour alpha (0 on the plateau, 255 on the faces), N1 / N2 its tangent frame, T0 = four halfs: the CS2's uv channel 0
    and two at 0 in every file, which `vs30_custom_geom_mat` passes on (rpfm_lib read the 8 bytes as two f32 until its commit 9e8960db1). BOB keeps a few more vertices apart than the bytes differ by (3501 against 3482), by N1.
  - The game (findings of a Ghidra spike, `empire.retail.dll`): the tile loader takes `custom_mesh.rigid_model_v2` as the tile's only
    geometry (no patches); `vs30_custom_geom` (the surface's `vs30_geom` with the position made (x, 2 y, -z, 1), on the LF) draws it into
    the terrain's depth passes, so the tile's blend box projects its material onto it, and `vs30_custom_geom_mat` + `ps30_custom_geom_mat`
    add the albedo (`<name>_<climate>_diffuse.dds`, else `_default_`) to the blend accumulation with the weight `10 * N0.w`. `lf_mask` is
    Terry's to apply, on request (`Apply Per-Tile LF Patches`; BOB's copy is never called: docs/re/terry.md); the game never reads it.
  - The editor (`context::custom_mesh`, `renderer::terrain_custom`) draws them so. The tile frame's z runs to the map's south, the scene's
    to the north: a vertex is at (x, y, depth + z) (the placements say so: a cliff's plateau meets the land tiles south of it). Its terrain's
    patches are not drawn (zero heights: the LF there is the land the cliff drops from); under the sea beside the mesh `Frame::place` puts
    a floor of its own, off the LF, 40 m under the sea (where the sea tiles' bed is on the open sea's LF), so the neighbours' skirts reach
    it (the sea is transparent: with nothing under it the background showed; at the mesh's foot, 100 m down, the sea tiles' skirts left
    holes; what the game has there was not traced). In the far ring a cliff keeps its mesh (its LF is the land its face drops from: drawn plain,
    it stood as a slab over the sea). Not drawn: their shadows. Not read: the packs' form (every Attila cliff is in the kit).
  - **Sea tiles on the sea's LF** (2026-10-31). The campaign LF under a cliff tile is land (60 .. 130 m) up to its edge, and the
    neighbouring `sea` tiles (flat -20 m of their own) are sea (-20 .. +4 m). The game reads the campaign LF as the editor does (a plain
    bilinear resample, pixel k at k / W, no per-tile patches, `additive_type` never read: Ghidra, the battle terrain loader fn 0x1190cd40,
    the extracted grid fn 0x11806d80), yet at the same camera (from a memory dump of a battle at `terrain_plains_med/2x1` (594, 667)) the
    sea tile next to a cliff is open sea where, on the land's LF, its last 32 m rose 39 m out of the water. The battle also loads
    `lf_sea_height_map.dds` (4064 x 2874 L16, 0 = -20 m on all but 5246 pixels) and binds it for the sea geometry pass (fn 0x119256e0 with
    sea = 1, pass 0x15; techniques `sea_geometry_30(_new)`, `ps_sea_geom`). The editor draws the `sea` set's tiles on that LF (taken as 0:
    -20 m) in every ring; drawn so, the matched view agrees with the game's screenshot. ASSUMPTION: that pass is what draws the sea tiles
    (which patches it draws was not traced); the sea LF's few non-zero pixels are not read. Outside a campaign's own map, a `sea` tile goes on the sea's LF
    when the land LF under it reaches the sea somewhere (its lowest quarter-cell sample at most 10 m; 2026-11-16, was the median: Thrones'
    `vik_attila_map` has land LF ridges up to 38 m under sea tiles off its coast, `sea/1x1` at (377, 807) median 11.5 m, which rose out
    of the sea as a sand bank where the game has open sea; TDD's Long Lake stays on the land's 626 m). Side effect: at a beach the sea tiles sit a
    few metres lower than on the land's LF, and the open tile's seaward edge stands over them (Carthage: -20 m against -40 m). Since
    2026-11-01 a floor lies under the open tile (`Frame::open_floor`: its cells, off the LF, at the sea tiles' bed or under the tile's
    lowest height), as under the custom-mesh tiles: without it the views through that gap ran under the tile to the sky, which the sea
    refracted as a bright strip along its edges. A skirt on the open tile's grid closed the gap too, but showed along its land edges (a
    dotted dark line wherever a neighbour's ground lay a little lower than the edge, and a seam where it shifted the normal map).
    The floor has no blend box of its own (2026-11-22): `ps30_blend` discards by the box's xz rectangle only, not its heights, so the
    floor's plain colour went into every pixel of the tile above it (TDD's `middle_men_port_a` in `rom_third_age_map`: its ground dull and
    green); the open tile's box covers the same cells and colours the floor where it shows through the sea.
    Only where the land LF under the tile is at or under the sea (the median of its quarter-cell samples at most 10 m above 0;
    `Frame::on_sea_lf`): TDD builds the Long Lake of `rom_third_age_map` from `sea` tiles on a flat 626 m LF, and its battle sea LF is
    -20 m there; on it the lake's tiles sank 646 m into pits between their coast tiles.
    Three Kingdoms names the tiles that stand on the sea's LF in its tile database (`use_alt_lf`,
    docs/formats/three_kingdoms_tile_database.md): none of its battle tiles, so its battle maps' sea tiles are on the land's
    (`MapFacts::battle_sea_lf`). Along `3k_main_map`'s coasts the sea's lies about 30 m under it: on that one the shore broke off in
    steps.
  - Open: the LOD rule the game uses for them. (What the LF patches do: docs/re/terry.md, "Per-tile LF patches".)
- ASSUMPTIONS / known gaps: the median-LF reference for the open tile (above); the LF bilinear in the CPU lift and the shader on the same
  lattice (4.6 cm steps: the 16-bit LF); the tiles' alpha is the game's per-size texture (below, 2026-10-31); at the far ring's outer edge
  one can see under the ground's last edge in thin lines (master too); new tiles' material maps (mip chains) are built on the render thread
  (several arriving in one frame hitch it) - fixed, below.
- **Uploads off the render thread** (2026-10-21): a streamed chunk's terrains get their GPU side (the patches' vertex buffers, the
  material's maps with their mip chains, the climate's texture arrays) made on the loading threads (`Renderer::terrain_ready`; the D3D11
  device is free-threaded); the panel puts a chunk on the scene once all its terrains are ready (the version it replaces stays drawn
  meanwhile: no holes, no frame without textures), at most 3 ms of them a frame. The draw set builds the legacy terrain set again only
  when a legacy terrain comes or goes. The walk above: 12.9 ms a frame on average (was 15.6), p95 36 ms, the worst 54 ms (was 140);
  over tiles already in memory 10.5 ms, p95 28, worst 38. What is left comes with the chunks' level changes in one frame (the draw set
  update, the shadow pass's first draws with the new buffers, the sea) and the tile opening on the workers competing for the cores.
- **Removals cost the chunk, not the set; loading below normal priority** (2026-10-21): the draw set kills a removed entity's item
  through the entity -> item table (culling skips dead items, new ones take their slots, the arrays are packed again once a quarter of
  them is dead): its update went from 3.1 ms to 0.6 ms a change. The streamer's workers and the thread pool their tile loading runs on
  (its own: rayon's global one is the renderer's culling) are below normal priority (`jobs::lower_thread_priority`); a worker waits for
  another's tile outside that pool (waiting inside it deadlocked: a pool thread in a parallel loop took up the waiting job). The walks:
  12.4 ms a frame, p95 32, worst 46 while tiles open; 10.4 ms, p95 27, worst 35 over tiles in memory. Opening tiles still slows every
  pass by about 2 ms (memory and caches, which priority does not share out).
- The campaign map's heights are the game's own `terrain/battles/main_attila_map/lf_height_map.dds` (8128 x 5748, `l16_dds_heights`),
  laid into the open frame (`LfMap`); its 736 normal chunks are not read (the LF normals are made from the heights).
- **Render origin** (2026-10-21): far from the open tile (1,170 cells away on the campaign map, 150 000 scene units) float32 positions lost
  the depth's and the ground textures' precision: the blend shader rebuilds positions from depth and samples the layers at `world /
  repeat`, so the ground swam in moire rings as the camera moved (a 0.1-unit move changed 35 % of the pixels, now 0.3 %, as next to the
  tile). The renderer gives the shaders positions relative to a render origin (the camera, instances, terrain rows and blend boxes, the LF
  normal map rolled by it, decals, lights, grass, shadows, the sea, rivers, effects); the scene, culling and picking stay absolute. The
  origin stays within 1216 scene units of the camera and moves on that grid (2026-10-21; it was 16 384: 4 km from the origin, at the
  harbour of western_port_a, the blend pass's positions from depth were off enough that the ground slid a few pixels against the quay's
  stone as the camera moved; within about 1.2 km, as a game battle is of its own origin, it does not). DEVIATION: the terrain layers'
  tilings are rounded to whole divisions of the grid (`tiling`: 9, 40.1, 620, 1200.1 m become 9.007, 40.53, 608, 1216, at most 1.9 %
  off), so the ground's patterns do not move when the origin does; the grid is a multiple of the LF samples (32), its normal texels (64)
  and the alpha texels (4). What the terrain's resolve and the grass lay by world position does not fit that grid (the mid-distance
  detail repeats every 550 units, the snow's normals every 2000 and 100 / 7; Rome 2's detail 400, noise 1000), and rounding 550 to it
  would be 10 % off: those two draws take a frame of their own, a whole number of all the repeats from the world's origin
  (`Renderer::ground_shift`, 2026-12-29). Before, each move of the origin slid the detail over the ground (31 to 52 % of a view's pixels
  changed, now 0.4 %, the foliage swaying; Rome 2's by its shaders' code only, not run). A move rolls the LF normal map on the GPU (one level, from an unrolled copy: up to four region copies),
  shifts the decals' instances, makes the sea bed again (5 to 8 ms) and the particles alive keep their old places. The shadow cascades are fitted around the camera relative to it too (fitted absolute and
  moved to the origin after, their matrices lost the precision: the shadows, the trees' most, flickered as the camera moved); culling keeps
  an absolute copy. Its height is the sea's (`RenderScene::sea_level`, the map context's `-median LF / unit`): the shaders get heights
  relative to the sea, as the game's are to its sea at 0, so the terrain vertex shader's 9 cm lift of land and drop of sea bed (by the
  height's sign) separates the shore from the water as the game means it (relative to the open tile, it pushed all ground near a coast
  down). DEVIATION (2026-10-21): the height is measured from 1.5 steps of the 16-bit LF (6.9 cm) above the sea (`Frame::bias_y`). The
  map's coasts sit a step above 0 m (the LF holds 0 m to 4.6 cm: 437 / 65535 * 3000 - 20 = +0.5 cm, the coast at `western_port_a`
  is 438, +5.0 cm), and the tiles, built against their own sea at 0, lay their quays on ground just below it: measured from the sea, that
  ground was land, rose 18 cm against the quay's deck and fought with it as the camera moved (the tile alone draws it sunk). Ground
  less than 6.9 cm above the sea counts as sea bed now.
- Earlier versions: a radius around the open tile built at once, every neighbour resampled into the open frame and one shared 2 m height map
  over all of them (130 neighbours from 45 tiles, 1.2 s, about 1 GB); growing the window until no neighbour stuck out ran through the
  12 x 12 sea and mountain tiles to 200 x 170 cells (5,350 neighbours, 6 GB) and the app was killed (OOM).

## Tile seams: the export's edge blend (findings 2026-10-22)

TEd's / BOB's tile export writes `final_heights.dds` and `final_alpha.dds` next to the raw maps (R32F, 1025 x 1025: the tile without its
border, 1 m a pixel; 900 of the kit's 915 tiles have them, the 15 without are never-exported custom tiles). Measured on
`settlement_western_ports/western_port_a/minor` (`height_map_0.png` scaled by the entry's min height -20 and scale 105.94):

- **Heights**: `final_heights` equals the editing heights exactly more than 64 m from the edges. Within 64 m of a land edge it is the
  editing height times a weight of the distance d (m) from the edge: 0 for d <= 2, then 0.0011, 0.0043, 0.0097 ... 0.1912 (16), 0.4087 (24),
  0.6253 (32), 0.7959 (40), 0.9067 (48), 0.9674 (56), 0.9933 (63), 1 from 64; one curve for every column (spread 0). So a land edge is 0 m
  (on the LF) whatever the tile has there. Edges the entry links to the sea keep the sea's -20; a `sea_coast` link gets a ramp. The left
  and right edges of this tile come out identical value for value (both have the same links: `sea_coast` at row 3, sea below): the edge
  is a profile of the links, not of the tile, so any two tiles that meet agree. The links' `blend_size` (48, 64, 128 px),
  `no_offline_blend` ("offline": done at export) and `<blend_quad/>`, and the tile sets' `linking_tile`, are the inputs (the link
  blend's base point and linking tile: docs/re/tile_links.md; the river links' cross-section: same file, "Rivers at their links").
- **Weights**: `final_alpha` is 0 at a land edge and 1 from about 64 m in (the same kind of curve); 1 along the edges linked to the sea.
- **Blend weights**: the packed `blend.dds` (DXT5, 1280 x 1280 with the border) matches the raw `blend_map.tif` reduction everywhere
  (1 to 2 levels, the compression): the export does not touch the texture weights at the edges; tiles' textures meet through
  `final_alpha`. What the game draws where both neighbours' alpha is near 0 (the map-wide ground: `config.xml`'s default texture groups
  in the cell's climate, the far / outfield maps?) is the engine's side, not traced yet.
- **The game's alpha** (2026-10-31): the tile loader reads `terrain\textures\%s\alpha\%dx%d.dds` (the entry's
  `custom_alpha_blend_texture` instead when it names one: lakes, river mouths, custom mountains), DXT5 over the tile with its border
  ((cells + 2) * 128 pixels a side, the blend map's grid; `2x3.dds` is 512 wide, 640 high). `ps30_blend` reads its R only
  (`r * 1.1 - 0.1 < 0` discards): 1 over the tile and an irregular part of its border, falling to 0 32 .. 96 m out in noisy, organic shapes
  (the four channels are four such outlines), so neighbours overlap and the resolve's division by the weights' sum crossfades them. The
  map context gives its neighbours this alpha (a straight synthetic 4 m feather made every tile a visible square).
- **The map context's heights at seams** (2026-10-31): a neighbour is drawn from its `final_heights.dds` when that is still the tile's (90 %
  of the samples more than 70 m from the edges within 0.25 m or 2 % of the height scale: the export equals the editing heights there; the
  files' times are useless, the kit's height maps are often minutes newer than their exports); the open tile from its editing heights
  with the export's fade (`TileProject::faded_height_at`, `edge_fade`), live; a tile decompiled from the packs (its `decompiled_terrain`
  folder) without it, its heights being the game's final ones already (faded again, Carthage's sea edges, -20 m in the packs, rose to the
  surface as a strip of land along the sea; 2026-11-01). Its height range is its `hf_height_map.data`'s min / max, not the database's
  (they differ: Thrones' `sea_coast/2x2_tt_straight/2x2_ab` has -8 / 16 in the database, -20 .. 6.8 in the file); a location's
  variations share one entry, so each decompile writes only its own variation's numbers into it (2026-11-16: written whole, the last
  variation decompiled put the database's range back on the others, and their sea bed rose above the sea as a sand shelf). Its material in a map context is the neighbours' kind (2026-11-01): over the
  tile with its border, faded out by the game's alpha (`template::game_alpha`), its normal map from the whole height map; cut at the
  tile's edge with no alpha, it met the neighbours' faded ground in a seam. Measured fade (`final_fade_check`, western_city_rome/small,
  plains/2x2/2x2_aa): 0 to 2 m, `1 - exp(-(d - 2)^2 / 930)` to 16 m, then 0.4087 (24), 0.6253 (32), 0.7959 (40), 0.9067 (48), 0.9674 (56),
  0.9933 (63), 1 from 64. Corners fade more than the product of their edges' weights (0.10 against 0.38 at (32, 32) of plains/2x2): the
  editor's open tile takes the product (ASSUMPTION), and does not tell sea-linked edges (-20 in the export) apart.
- The packed tile has `hf_height_map.data` ("CHMF" version 5, 1025 x 1025, min / max floats -20 / 22.1): the game's copy of the final
  heights: the battle loads it as the tile's high-frequency heights (Linux `TERRAIN_SETUP::load_hf_heightmaps`,
  `get_battle_heights`, through `get_tile_high_freq_height_raw_data`). It also has a tree list per climate (`rome_med.tree_list.bin`
  ...).

## Radar (`loading_screen_radar.jpg`; black box, 2026-11-11)

The battle minimap the game shows when the tile folder has this file (else it draws one from the buildings, plain). The editor draws
one: docs/plans/radar.md.

- `loading_screen_radar.jpg` in the battle tile folder: 512 x 512 JPEG (Photoshop CS2, 2014), 87 vanilla folders have one.
  Nothing in TEd or BOB makes it.
- It covers **the tile without its border** (0 .. extent), north (+z) up: CA's port radars line up with the tile's coast and quays
  only that way (the bordered area is 1.25 x too big on a 1024 m tile with a 128 m border).
- **On a map** (Linux build's code, 2026-12-29): the game takes the picture of any tile on the battle's ground that has one, the last
  found winning. It turns it with the tile (90, 180, 270 degrees clockwise) only in a battle the campaign makes
  (`BATTLE_SETUP_INFO::create_battle_map_definition`, when `m_auto_generator_input` is set). In one started from a battle XML a turned
  settlement has its minimap the wrong way round (seen at `nordic_port_a\minor`, turned 180), so the Terrain tool's launch pack
  carries the pictures of the turned tiles near the battle already turned (`launch_radar`).
- CA's look, measured on nordic_city_b, sassanid_port_b, western_city_b, dunedain_city_c and the TDD ports:
  - parchment, median land about (147, 115, 78), with a faint pattern of rectangular field strips and grain;
  - roads cream-white, about 3 px (6 m) wide, an even network;
  - forests olive (about 90, 95, 50) blobs with a dark edge, only the dense woods;
  - the sea grey-blue to teal (about 100, 120, 125), textured, an ink shore;
  - buildings grey-brown with black outlines, merged into blocks, some red;
  - walls thick black lines;
  - **cliffs**: their top edge a cyan line with ink ticks hanging down the slope (not walls: elven_port_a's cyan lines follow its
    cliffs; western_city_b's arc is the cliff north of the town, its rocks grey beyond).

## Open

- The flags / byte / floats of a placement; the header fields after the origin.
- How the game places and blends the tiles (lf heights, the tiles' own heights, final_alpha, the far / outfield maps).
- How a campaign battle picks its location and area (fn 0x10b93720); `locations.blm.mask0`.

## Three Kingdoms' small battle maps

- Settlements, resources (farms, mines, ports) and the historical battles have maps of their own, `terrain/battles/<map>/` (a custom
  battle's siege is on one): 138 folders of the packs have a `tile_list.bin` and no `tile_map.index` / `.tiles` (49
  `settlement_<city|port>_<culture>_<letter>_<size>`, 27 `resource_*`, 7 `historical_battle_*`, the others ambush, dynasty and test
  maps). The map views list them by `tile_list.bin` (`wce_map_view::maps::game_maps`). Beside it: `lf_height_map.dds` with a `.data`
  (81) or a `.compressed_map` (57), the same of `lf_sea_height_map`, `climate_map.cm` (125), `tile_map.bmd` (107).
- Where a battle map has a `lf_height_map.compressed_map` (those 57, `3k_main_map` and `3k_siege_map`), its `lf_height_map.dds` has the
  same samples, stretched over the full 16 bits (all 0 on a flat map). The real range stands in the `.compressed_map`'s header, as
  fractions of 1 (`3k_main_map`: 0 to 0.4098): a sample stands for `lowest + (highest - lowest) * sample / 65535`, which the database's
  height range turns into metres. `lf_sea_height_map` has the two files alike. `wce_tile::battle_map::built_lf_heights` reads the heights
  with the range.
- `tile_list.bin` is a `FASTBIN0` form of version 11's tile list (`wce_tile::battle_map::tile_list`, the module's notes): the names
  first, then the file's own climates (a placement's climate byte numbers them), an extra u32 before the battle size, 21-byte
  placements. All 160 lists of the packs (these, 14 of vistas and 8 of campaigns) fit the layout to their last byte.
- Every Han settlement map is 64 x 64 cells with the settlement tile at (28, 28), flags 0x710 (rotation code 0x10, no turn), the
  Nanman ports' too; the Nanman city a's is at 0x80, the city c's at 0x40. In the game a custom siege on such a map (han_a
  small_walled) has its sun and sky turned by 90 degrees against the map (one captured frame): not the placement's rotation, so it is
  the battle's (open).
- LF scale: 3K's battle maps use their battle database's `lf_height` 4000 and `vertical_offset` 20 (`_tile_database/_settings.bin`; in
  a RenderDoc capture the game's `g_height_map_lf_scale` and `g_height_map_vertical_offset` too), not Attila's 3000: `maps::load_map`
  reads them. han_a small_walled's flat LF (344 of 65535) is at +1.0 m.
