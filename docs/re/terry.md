# Terry: the kit's terrain tool (survey, 2026-11-02)

What the Assembly Kit's map-level terrain tool does, for the Terrain tool's plan (docs/plans/terrain_editor.md). The survey (the first
sections) is black box: the strings and exported symbols of the binaries, the kit's data files and the projects it saved. The later
sections, each dated, add BOB runs, Thrones' Terry as an oracle and Ghidra readings. Attila's Terry crashes at launch (user, 2026-11-02);
Thrones of Britannia's runs (slowly) and is the one to take references from.

## Where it is

- Terry is not an executable of its own: it is a plugin of **TWeak** (`binaries/TWeak.AssemblyKit.exe`), the DLL
  `TWeak_TerrainMetadataEditor.AssemblyKit.dll` (namespace `TerrainMetadataEditor`, menu `&Terry`, project extension `.terry`), on Qt 4
  and `QtToolUtility.AssemblyKit.dll` (namespace `QTU`: the entity / component model, the brushes, the grid painter). The same files ship
  in Thrones' kit (1 253 376 bytes against Attila's 1 252 352). Rome 2's kit has no Terry.
- Its data: `editor_working_data/Terry/bca_generation_spec.xml` (the battle catchment area generator's rules), `layout_map_legend.xml`
  (campaign layout colours -> guide models), `Terry/bca_generation_errors.txt` (written).
- The 3D view is the engine's own scene (`WARSCAPE::TW_SCENE::terrain`, `rigid_v2`, `vfx`, `weather`; `Weather/default_battle.environment`
  / `default_campaign.environment`), with `toggle_terrain_vtex` (the virtual-texture path, docs/re/terrain.md) and a water plane switch.

## Projects

`raw_data/terrain/<battles|campaigns>/<map>/<map>.terry`: XML, `<project version="3"><scene version="10">`, a flat list of `<entity id name>`
(64-bit hex ids) with `<components>` and `<children>` (child ids). The map's images sit next to it.

| Project | Entities | Components (count) |
|---|---|---|
| `battles/main_attila_map` (32.8 MB) | 53 782 | ECTransform 52 016, ECRectangle 49 814, ECLandscapeAbove 49 814, ECTileAlignment 24 907, ECBattleCatchmentArea 24 907, ECProcedural 24 882, ECDeploymentZoneRegion 2 202, ECPolyline 2 202, ECDeploymentZone 1 766 |
| `campaigns/main_attila_map` (12.3 MB) | 14 644 | ECTransform 14 644, ECSeasonMask 14 632, ECMesh 14 322, ECLandscapeAbove 14 322, ECPropMesh 14 322, ECVFX 310, ECEnvironmentVolume 12 |
| a settlement map (`battles/settlement_*`) | 0 | (`<project version="3"><scene version="10"/></project>`, 62 bytes) |

- A battle catchment area (BCA): an entity named after the battle (`Thermopylae`), `ECRectangle` 2048 x 2048, `ECTransform` (position in
  world units, y on the LF), `ECLandscapeAbove`, `ECTileAlignment`, `ECBattleCatchmentArea catchment_type` (`land_normal`, `land_ambush`,
  ...), and a child `Catchment Region` (a larger `ECRectangle`). `ECProcedural` marks the generated ones (24 882 of 24 907: almost all).
- Deployment zones: `ECDeploymentZone` (alliance, category, configuration, type) with `ECDeploymentZoneRegion` children holding an
  `ECPolyline`.
- Campaign props: `ECMesh model_path="RigidModels/campaign/..." opacity glow_amount burn burn_amount`, `ECPropMesh
  visible_inside/outside_snow_zone, visible_inside/outside_destruction_zone`, `ECSeasonMask spring summer autumn winter`.
- Other components in the DLLs: `ECRiver` (a spline, `Flow_frequency`), `ECSpline`, `ECCircle`, `ECVFX` / `ECVFXSignature`,
  `ECEnvironmentVolume` (inner / outer radius), `ECCamera`, `ECSignature`, `ECRiverSignature`.

## Features (from the UI strings, slots and class names)

- **Tile map** (`TileMap`, a 2D view `TileMapView` and the 3D one): tile set layers (`TileSetLayer`, `add_layer`, layers inserted and
  removed; `Paint Tile Set`, `Fill Tile Set`, `Command_PaintTileSet`) and a tile instance layer (`TileInstanceLayer`: `Place Tile`,
  `Add Tile`, `Move Tile(s)`, `Remove Tile(s)`, rotation; `instance_fits_on_map`, `instances_occupying`, `subtile_masked_valid`): the
  `tile_map.png` and the `explicit_tiles.txt`. "There are elements in this map that are missing from the database." `Import Map`.
- **Tile window** (`Tool_TerrainWindow`: `Tile Window Enabled / Centre / Size`, `set_tile_window`): the part of the map whose real tiles the
  3D view loads; the rest is the LF ground.
- **LF heights** (`Tool_LFHeightMap`, one operation `OpSimpleChannel0` with `Subtract`): painting `LF Height (Normal)` and
  `LF Height (Sea)` (`lfhm`, `lfhm_sea`; `Editable Low Frequency`); brushes `FalloffBrush` (hardness, falloff models `Radius Sin`,
  `Radius Sin Sin` in a `FalloffModelDialog`), `ImageBrush` (a grey float image, `Load Brush`), `UnitDiskBrush`, `UnitSquareBrush`; size,
  scale, aspect ratio, rotation. `Allow Undo Of Terrain Painting` is an option (their undo of a stroke was costly). `Apply LF Patches`,
  `Apply Per-Tile LF Patches` (the custom-mesh tiles' `lf_mask.tif`, docs/re/battle_maps.md).
- **Entities**: create modes spot, circle, rectangle, polyline, spline (`New Battle Catchment Area`, `New Deployment Zone`, `New River`,
  prop mesh, VFX, environment volume); select / translate / rotate / scale gizmo, clone, multi-selection; a scene tree, the entity
  properties, the undo stack view; a quadtree spatial manager.
- **Generate Battle Catchment Areas** (`BattleCatchmentAreaGenerator`, `Zonifier`): from `bca_generation_spec.xml` (per battle type the
  tiles / sets that make its infield and those it must not contain, its boundary, its deployment zones' categories and restrictions;
  globals `deployment_min_area`, `deployment_split_width`, `deployment_coarseness` 0.05, `map_border_for_outfield` 32, `delete_invalid`)
  and `deployment_mask.png`; messages "Removing old BCAs", "Generating deployment zones", "Less than two zones created", "More than two
  zones created - just kept largest two", "Infield contains restricted tiles". `on_dump_locations_blm`: the BCAs are what
  `locations.blm` lists (docs/re/battle_maps.md).
- **Campaign layout** (`CampaignLayoutDrawer`, `Layout Map Configuration`): `layout_map.png` drawn over the map (opacity, relative scale,
  tile extension), its colours placed as guide models (`layout_map_legend.xml`); `db/campaign_map_playable_areas.xml`.
- **Seasons** (`SeasonManager`, `season_changed`, `update_valid_for_season`): what shows per season (the season masks).
- **BOB**: Terry runs BOB_Terrain's actions `Terry file`, `Tilemap` (7 minutes on the campaign battle map) and `Heights & Normals`
  (`binaries_terry\bob.log`, docs/re/bob.md).

## The maps' files (Attila kit)

| File | `battles/main_attila_map` | `campaigns/main_attila_map` |
|---|---|---|
| `tile_map.png`, `climate_map.png` | 2032 x 1437 cells | yes |
| `lf_heights.tif` (16-bit grey) | 8128 x 5748 (4 px a cell, 93 MB) | 16256 x 11528 (375 MB) |
| `lf_sea_heights.tif` | 23 MB | 23 MB |
| `normal.dds` | 250 MB | 250 MB |
| others | `culture_map.png`, `snow_map*.png`, `nogo.dds`, `explicit_tiles.txt`, `config.xml`, `tile_map.tiles` / `.index` (an old version 7 pair) | `layout_map.png`, `lf_sea_colour*.tif`, `masks.xml`, `season_mask_*.png`, `snow_mask/` |

## BOB_Terrain's outputs (Phase 0, 2026-11-02)

Fresh BOB runs on a scratch kit (how: docs/re/bob.md, "The Terrain processor headless"): `main_attila_map` (14 minutes) and `wce_relief`, a
copy of `settlement_western_city_b_small` with synthetic relief written into its `lf_heights.tif` (563 .. 4160) and `lf_sea_heights.tif`
(every TEd-made map in the kit has a flat LF, 436 or 655: useless for this). The 42 BOB outputs already in the user's `working_data` were
built with an older tile database: they are not fill oracles (33 of 43 differ, all by the custom tiles; a fresh run agrees).

| File | Written by | What it is | Status |
|---|---|---|---|
| `terrain.tile_list` | Tilemap | the placements | the port's fill exact (`wce_relief` 73 / 73, docs/re/battle_maps.md for the rest) |
| `tile_map.index` / `.tiles` | Tilemap, with `save_final_tile_map` | the final tile map (v9) | the port's `fill_kit_tile_map` + writer: `main_attila_map` byte-identical (116 834 848 bytes); on `wce_relief` every byte but BOB's uninitialised LF floats of non-origin cells |
| `lf_height_map.dds` | Heights & Normals | L16, no mips, the TIFF's samples through `trunc(f32(f32(a * f32(1 / 65535)) * f32(65535)))` (a sample one step lower now and then) | made byte for byte (`heights_build_check`, `wce_relief` and `main_attila_map`) |
| `lf_sea_height_map.dds` | Heights & Normals | L16 with a full mip chain (to 2 x 2: 11 levels for 4064 x 2874); level 0 as above; each level from the float level above: `f32(((a + b) + c) + d) * 0.25` over the 2 x 2 block, then truncated the same way | made byte for byte, every level (`heights_build_check`, `wce_relief` and `main_attila_map`'s 11 levels of 4064 x 2874: odd sides halve with floor) |
| `lf_height_map.data` | Heights & Normals | CHMF v5 of the LF samples converted as the DDS's (header min = the lowest, max 65535; spacing 1); whole regions of 16 x 16 cells (cells of 8 x 8 samples on a settlement map, 4 x 4 on the campaign one: 11 430 regions; the last row and column reach past the map, rows 1424 .. 1440 of 1437, with its edge samples); each region's tag `[region min, 65535]` | made by `wce_terrain_io::attila::heights` byte for byte (`heights_build_check`: `wce_relief` and `main_attila_map`, 53 MB) |
| `locations.blm` | Tilemap, with `save_meta_data_map` | per battle type the `.terry`'s BCAs in entity order; then the cell count and the climate table | made byte for byte (`wce_terrain::locations`, `built_check`; "locations.blm and its masks" below) |
| `locations.blm.mask0` / `.mask1` | Tilemap, with `save_meta_data_map` | a u16 bitset per cell | made byte for byte (below) |
| `deployment/deployment_NNNN.xml` | Tilemap, with `save_meta_data_map` | `BATTLE_DEPLOYMENT_AREA_HASH_TABLE`: one file per BCA with zones (entity order); per alliance a `deployment_area` per zone (`DZC_*` as `DAC_*`), per region a `standard additive` / `subtractive` boundary relative to the BCA (f32, `%f` rounding half away from zero) | made byte for byte (`wce_terrain::deployment`: 883 of `main_attila_map`, 384 of Thrones' `vik_attila_map`) |
| `<map>.agf`, `entities.agf` | all | BOB's asset list (`##folder`, `#all`, `#tiles`) | text |

- `Terry file` (7 s on the 32 MB project) writes nothing visible; the blm, masks and deployments come out of `Tilemap` when the map's
  folder has a `rules.bob` with `save_meta_data_map` (docs/re/bob.md).
- No normal chunks were written: the game's 736 (`normals/normal_N.dds`, 576 x 576 DXT5 with mips by NVTT: 144-cell squares 64 cells
  apart, the old tile map's chunk grid) come from elsewhere, likely cut from the kit's 250 MB `normal.dds` (8128 x 5764 ARGB); not made
  (open).
- `Tilemap` logs "Failed to find tile for point 360x977" (and three more points) on `main_attila_map`; the port gives 4 messages too.

## The scene's structure, from the files and BOB (2026-11-03)

- **Two trees.** An `<entity>`'s `<children>` is the logical tree (a BCA's: its `Catchment Region`, then its deployment zones); its
  `ECTransform`'s own `<children>` is the spatial one, which positions are relative to (a BCA's: the region only). A zone has no
  transform; its regions' positions are on the map (`DZR 0` at -105150 under `BCA 00521` at -104192).
- **Units.** Positions are metres from the map's centre (the tile list's `origin_offset`: `width / 2`, `height / 2` in whole cells), x
  east, z north, 256 a cell: every settlement and port BCA of `main_attila_map` (421) has its centre on a settlement or port tile so
  read, 4 do with z flipped. A polyline's point (x, y) is at (x, z) + its entity's position: BOB's deployment files have the points
  shifted by the BCA's position, y as z.
- **Deployment zones** come in pairs, alliance 0 then 1 (`DZ k/0`, `DZ k/1`; 883 pairs on `main_attila_map`), children of a BCA: BOB's
  `Tilemap` writes one `deployment_NNNN.xml` per BCA with zones (per alliance, its regions as boundaries relative to the BCA's
  position, `DZC_RIVER` as `DAC_RIVER`), none for zones of no BCA. Checked on an edited map: the boundaries are the model's.
- **Versions.** The kit's projects with entities are all `<project version="3"><scene version="10">`; the empty ones are mostly 2 / 3.
  BOB's `Terry file` fails (exit 1, no message) on a version 2 / 3 project with entities in the version 3 / 10 form.
- No entity of the kit is turned or scaled (52 016 transforms of `main_attila_map`: `rotation="0 0 0"`, `scale="1 1 1"`).

## Running Thrones' Terry: the BCA generator's oracle (2026-11-03)

Thrones of Britannia's TWeak / Terry runs on a scratch copy of its kit, driven through its window (it has no command line for a project
or an action: `/standalone <plugin>` and `/autotest` only). What it needs besides the kit: a `data` folder beside the kit holding
`movies.pack` (its test for the game; a junction to the game's `data` does), and `working_data/terrain/tiles/battle` and `campaign`
`tile_database.bin` (from the game's packs; without them loading a project crashes in `Warscape.AssemblyKit.dll`). In Load Options,
"Scene (Entities)" must be on: without the scene, Save writes the LF TIFFs and not the `.terry`.

`vik_attila_map` (Thrones' campaign battle map) through `Tools > Generate Battle Catchment Areas`, then Save As: 636 BCAs (the shipped
project: 630) with their `Catchment Region`s, 780 deployment zones with 1 088 regions; the types: coastal_battle 125 (shipped 118),
land_bridge 236 (235), port_assault 25, settlement_standard 63, settlement_unfortified 158, unfortified_port 29 (31). No
`bca_generation_errors.txt` was written. The fresh output is the oracle; the shipped project came from other inputs or an older
generator. Kept outside the repository (`I:\wce_scratch\thrones_kit\oracle` on this machine).

## The BCA generator (Ghidra, 2026-11-04)

Thrones' `TWeak_TerrainMetadataEditor.AssemblyKit.dll` (project `kit`, `GenerateBattleCatchmentAreas.cpp`, main fn 0x10062bc0); ported as
`wce_terrain::bca` and `bca::zones`, checked by `bca_check` against the oracle above: every one of the 636 BCAs (name, type, cell) and of
their 780 zones, 1 088 regions and 8 317 polyline points (to 5 cm) agrees (gate `bca_<map>`, `WCE_BCA_ORACLE`).

- **The battle field.** The BCAs come from Terry's `BATTLE_TILE_MAP`, in its tile order (the BCA names count up). Terry builds it as the
  game does (`TERRAIN_SETUP::build_terrain` in Thrones' `Warscape.AssemblyKit.dll`: `BATTLE_TILE_MAP::load` of a `terrain.tile_list`, else
  `TILE_MAP::load` of `tile_map.index` / `.tiles` and `TILE_MAP::build_battle_field`, row by row over the origin cells, tile layer
  then geometry layer), through the game's file system: for `vik_attila_map` that is the game packs' tile map (they ship no
  `terrain.tile_list`), not BOB's in working_data. With BOB's battle field the BCAs are the same 636 at the same cells, 514 by the same
  name. A tile_list's tiles missing from the tile database are dropped in order (fn 0x1036da10).
- **BCAs.** Per tile instance, per spec type in the spec's order: a tile in the type's `infield` (its tile set's name, its location under
  `terrain/tiles/battle/`, or that and `/<variation>`) makes a BCA at `(x + width / 2, y + height / 2)` (the unturned size) unless one of
  that type is there or it is within `map_border_for_outfield` of the edge; named `BCA %05d` by the count so far. Another instance of
  `infield_restriction` in the 8 x 8 cells around it (-4 .. 3; a cell's instance is the first whose unmasked subtiles cover it): "Infield
  contains restricted tiles".
- **What shipped areas stand on** (`locations.blm` against the tiles, 2026-12-30; CA's `main_attila_map` and TDD's
  `rom_third_age_map` the same, but for a few of TDD's): every settlement tile has a `settlement_standard`, a `minor` one a
  `settlement_unfortified` too; every port's a `port_assault`, a `minor` one an `unfortified_port`; `sea_coast_landing` a
  `coastal_battle`; fords a `land_bridge`; ambushes 4x4 and 8x8 land tiles whose `deployment_areas.xml` has `DAC_AMBUSH`. The kit's
  spec names none of a mod's settlement sets. The rules of our own are made from this (`bca::rules`); the example `bca_rules_check`
  compares both with a map's areas.
- **What it removes first** (Attila's own DLL, fn 0x10062b40, 2026-12-29): the BCAs whose entity `is_procedural` (QtToolUtility: it has an
  `ECProcedural` and that component is active), and what is under them. One without the component, or with `active="false"`, stays.
- **Deployment zones** (types with a `<deployment category>`), per configuration (one, 0; `dual_config` two):
  - the instances of the 8 x 8 cells around the centre; each one's region in 1/128 cells relative to the centre cell's corner: its
    variation's `deployment_mask.png` for the configuration (mirrored vertically, `width / tile width` pixels a cell, luminance
    `(11 R + 16 G + 5 B) >> 5` above 25 the key 1, above 76 the key -1; the configuration's key, else -1), else none for a tile in the
    deployment's `restriction`, else its unmasked subtiles. Turned with the instance (Qt transforms; the flip is ignored). Thrones' kit
    has no tile folders, so no masks were read; Attila's has 107 (`<tile>/<variation>/deployment_mask.png`, 8-bit RGB, 128 pixels a
    cell mostly; 62 under `main_attila_map`'s tiles). Against Attila's shipped `main_attila_map.terry` (made from other inputs, as
    Thrones' shipped one: no oracle) the zones of 23 551 of 24 337 common BCAs agree; unmirrored masks lose 850 BCAs to errors;
  - their union cut to the battle rectangle: -512 .. 511 inset by `int(1024 * 64 / (unit * 128 * 8) + 1)`, 33 for unit 2 (+-958 m);
  - the Zonifier: the region's y-x banded rectangles' sides as directed unit edges (top left to right, bottom right to left, right side
    down, left up; an edge meeting its reverse cancels), in a multimap by start point (x, then y); a polygon traced from the first edge:
    at each end the first edge from there, the second when the turn is to the left (float cross product > 0) and there is one, a vertex
    where the direction changes; every edge start recorded in a point -> polygon hash. A polygon becomes a hole of the first polygon of
    the other area sign met stepping right (1/128) from its rightmost vertex;
  - each polygon in cells (x 1/128), then Douglas-Peucker from its least point (x, then y) to its greatest and back, squared distances in
    f32 against `deployment_coarseness`^2;
  - fewer than two: "Less than two zones created"; more: "More than two zones created - just kept largest two" (a stable sort by area);
    with `split` (coasts) both outlines cut by two lines along the centroids' axis, `deployment_split_width` / 2 to each side
    (Sutherland-Hodgman in f32): each side a zone of pieces;
  - the entities: `DZ <configuration>/<alliance>` (`ECDeploymentZone`, type `DZT_1V1`, category `DZC_<CATEGORY>`), zone 0 alliance 0 and
    zone 1 alliance 1; with `dual_config` configuration 1's alliances swap when its centroids' axis points against configuration 0's.
    An area below `deployment_min_area`: "DZ c/a is too small". Under it a `DZR <n>` per outline then per hole, depth first
    (`DZRT_ADDITIVE`, a negative area `DZRT_SUBTRACTIVE`), the points `tile_to_world_space(centre + p)`; the region's transform at its
    first point, the points relative (y as z).
  - With `delete_invalid` a BCA with any error goes (the oracle: 57 of 693, its number not reused).
- The y of the BCAs and regions is the terrain's height (the tiles' too: -21.8 on a sea tile whose LF is 0 .. 0.014): the editor
  writes the LF's alone (`terry_view.rs`, `lf_metres_at`), not the tiles'.

## locations.blm and its masks (Ghidra, 2026-11-04)

BOB_Terrain's `Tilemap` (BOB_Terrain.AssemblyKit.dll fn 0x10011f60, its masks from ToolDataBuilderDll's `process_terrain_internal`
fn 0x1002e2f0) through the engine's `WARSCAPE::BATTLE_LOCATIONS_MAP` (`add_catchment`, `set_mask`, `save`; Thrones' engine DLL has the
names). Ported as `wce_terrain::locations`; byte for byte (`built_check`) on Attila's `main_attila_map`, `wce_edit`, `wce_relief` and
Thrones' `vik_attila_map`.

- **Records**: the rectangle's edges and the centre to cells as `w / 2 + trunc(x / 256)`, `h / 2 - trunc(z / 256)` (metres, truncated
  toward zero: an exact half rounds the two sides of the map's centre opposite ways); the id `0xffff0000 + n`, `n` the BCA's deployment
  file's number, for a BCA with zones, else -1.
- **Order**: the types and the climate table are `CA_STD::UNORDERED_MAP`s iterated bucket by bucket: 4 buckets, a key appended to
  bucket `hash % n`, grown to `2n + 1` when the keys outnumber the buckets; the hash (fn 0x1003eb50) starts at 0xf73a51c9 and xors each
  signed byte from the last back, shifted 0, 8, 16, 24 in turn. The types are inserted as their first BCA comes, the climates in the tile
  database's order.
- **The climate table** (fn 0x1002d110): per climate of the database, the `environment_map.xml` entries whose `climate` contains its
  name (a substring: `ROME_Destruct` takes `ROME_Destructdes`'s) give `battle_types` land 2, sea 4; `time_of_day` day 0x20000, night
  0x10000; `precipitation` dry 0x400000, rain 0x200000, fog 0x40000, snow 0x100000, storm 0x80000.
- **mask0** per cell of the tile layer (a covered cell: its origin's tile): 1 an `encampable` tile; 0x100 no tile; 8 a tile with a
  barbarian variation `minor`; bits 4 .. 7 the cell's climate; 0x400, 0x800, 0x1000, 0x4000, 0x8000 the `culture_map.png` colour of the
  first five `tile_upgrades.xml` entries with `id` and a colour (when the image covers the map); 0x200 snow; then BOB_Terrain's own
  pass over `nogo.dds` (B, G, R bytes): (185, 139, 0) 4, (0, 174, 0) 2.
- **mask1**: 0x1000 a barbarian variation `small`, 0x2000 `medium`; snow (fn 0x1002dbc0): with `snow_map_sp`, `_su`, `_au`, `_wi.png`
  of one size (BOB accepts them unless both sides differ from the map's: `main_attila_map`'s are 4 rows taller), a white cell sets
  0x100 << season and mask0's 0x200; without them a white `snow_map.png` cell sets 0x200.
- The engine reads them back as `get_available_enviroment_mask` (the climate's flags, 0x200, mask1 << 16), `get_culture_id`, the snow
  attrition queries and `point_contains_mask` (`AM_BARBARIAN_*`).

## The no-go map (2026-12-30)

`nogo.dds`, a pixel a cell, becomes mask0's bits 2 and 4, the engine's `AM_LAND` and `AM_SEA` (its enum `AREA_MASK`; 1 is `AM_FLAT`).
Read in the Linux build, `WARSCAPE::BATTLE_LOCATIONS_MAP`:

- **`land_normal` and `naval_normal`**, and any type the map has no area of, unless an area of the two is centred on the battle's own
  cell (`find_area`): the nearest cell whose 8 x 8 cells, -4 .. +3 each way, are all on the map and have the bit (`find_standard`):
  `AM_SEA` for a type with `naval` in its name, else `AM_LAND`. None: no place is found.
- **`land_ambush`**: the nearest area whose 8 x 8 cells all have `AM_LAND`; the others are passed over.
- **An encampment** (`find_encampment`): 8 x 8 cells with `AM_LAND` that are `AM_FLAT` where the camp's tile covers them.
- The other types take the nearest area, whatever the cells.

The kit's file (`main_attila_map`): 2032 x 1437, B, G, R, A, 11 mips that nothing reads (Terry's guide asks for none); 8,622 pixels
have alpha 0 and the usual colours. Its bits are the shipped mask0's on every cell. (The shipped mask0 has no culture bits at all,
though the kit's `culture_map.png` gives every cell one: it was built from other files.)

## The heights under the tiles (2026-12-30)

Creative Assembly's guide to Terry ("Low Frequency Map", the Total War wiki) says what ground each tile needs: settlements, bridges,
fords, swamps and lakes level, ports at 0.141909 m, coasts and river mouths at 1.88144 m, rivers falling to the sea. How far each
reaches it does not say: measured in the heights of `main_attila_map` (CA) and of TDD's `rom_third_age_map` (TDD), both of the packs.
The heights have 4 samples a cell, 32 m apart.

- **Coasts** (`sea_coast`, `sea_coast_landing`, `river_mouth`): the share of samples at the height, by samples from the nearest sea
  cell: 0: 64 %, 1: 85 %, 2: 92 %, 3: 78 %, 4: 42 %, 5: 16 %, 6: 3 %. TDD's Long Lake is painted with the sea's tiles at about 625 m:
  its shores are at its own height.
- **Ports**: within 1 m of the height from 2 cells off the sea to nearly 7 and from 1 cell in from each side (CA 95 % and more, TDD
  85 to 95 %); looser at the water's edge, on the flanks and in the last cell inland.
- **Settlements**: level within 1 m to the tile's edge for 71 of CA's 119 and one cell in for 104; for TDD's 135, 2 and 45, two cells
  in 118. At their edge TDD's are 3.7 m off (median), a tenth of them over 21 m.
- **Fords**: level (0.3 m) for 2 samples from the middle, 0.9 m off at 3, 2 m at 4, 5.7 m at 6 (the third quartile).
- **Swamps**: 203 of CA's 217 (cells that touch taken as one) are level within 1 m; 6 of TDD's 122, some going up 36 m.
- **Rivers**: from tile to tile down the way that climbs least, one step in five climbs by more than 1 m on both maps (1,486 of 7,583;
  1,918 of 9,633) and one in twelve by more than 5 m (620; 776). The longest climbs are 224 m (CA) and 240 m (TDD).
- Neither map has a bridge tile (`river_crossing`). A lake's water is where its own tile's ground is under its `water_plane`.

The editor: `wce_terrain_io::attila::bedding` finds what is off by more than 1 m (rivers: 5 m) and puts it right; the example
`bedding_check` does both to a packs' map in memory and looks again.

## Per-tile LF patches (Ghidra, 2026-11-03)

Project `kit` in `I:\wce_scratch\ghidra_kit` (Attila's `TWeak_TerrainMetadataEditor.AssemblyKit.dll` and `ToolDataBuilderDll.AssemblyKit.dll`,
image base 0x10000000).

- Terry's `Apply Per-Tile LF Patches` (action `on_apply_lf_patches()`, fn 0x100018d0, `ApplyPerTileLFPatches.cpp`): the map's tile
  instances grouped by variation; each variation folder's `lf_mask.tif` read as a scalar field (none: skipped); for each instance
  `TerrainMetadataEditor::apply_lf_patch` (fn 0x10001270): the mask must be the tile's cells times the samples a cell; its rectangle at the
  instance's origin cell times that (turned: w and h swap for 0x20 / 0x80) must lie in the LF, else the instance is skipped; every mask
  sample below 0.9 (`DAT_100c2ec8`) is written into the LF sample under it, the others leave it. Mask sample (u, v) goes to the field at
  (fn 0x10001080, rotation = the instance's flags & 0xf0): 0x20 (h - 1 - v, u), 0x40 (w - 1 - u, h - 1 - v), 0x80 (v, w - 1 - u), else
  (u, v). One undo step, "Apply LF Patches". Tiles with a mask: the custom-mesh cliffs (0 on the low side, 65535 on the plateau) and the
  `sea` set (all 0).
- BOB has the same walk, `apply_per_tile_lf_patches` (fn 0x1002c5c0, `TerrainProcessor.cpp`, the same transform at fn 0x1002c4f0), which
  multiplies the LF by the mask (fn 0x1002c3f0), but nothing calls it (no call, jump or address of it in the DLL): BOB builds the LF as the
  TIFF has it, which agrees with the heights outputs matching the TIFF's byte for byte.
- No Attila kit map has them applied: on all 113 every low sample under a patch differs from the mask (the campaign map: 2.1 million
  samples, mostly the coasts under sea tiles). So the orientation could not be checked on data; both DLLs agree on it.
- The editor: `wce_terrain::lf_patch`, the Terrain tool's "Apply per-tile LF patches" (`terrain_lf_patches`). ASSUMPTION: the mask and
  the LF are read as 0 .. 1 of 65535, so the value written is the mask's raw sample (the masks hold only 0 and 65535).

## Campaign maps (Ghidra, 2026-11-04)

BOB's `Terry file` and `Tilemap` on `terrain/campaigns/main_attila_map` (a scratch kit), every one of its 13 files made byte for byte by
`wce_terrain_io::attila::build` (`build_check campaigns/main_attila_map`, gate `build_campaign_<map>`):

- **`prop_marker.markers`** (`PROP_MARKER` v9, class 645566, repository 645563): BOB_Terrain's fn 0x10037b00 per `ECPropMesh`, in
  entity order. The model path (after `working_data/` when it has one) is the group; the matrix is the kit's `ECTransform::world_transform`
  (QtToolUtility; below); the flags are the four visibility getters, the season mask, and 0x10, the fauna bit, when the path holds
  `/fauna/` (case-sensitive: `unknown_74` in our layout, 1694 records). Groups in the engine's marker table order.
- **The transform** (QtToolUtility, all f32 SSE): `on_rotation_changed` (rva 0x190e0) takes the Euler degrees, `d * f32(pi) * f32(1 /
  180) * 0.5` each, `CA::ca_sincos` (x87 `fsin` / `fcos`, rounded to f32), then the quaternion `x = (cz cy) sx - (sz sy) cx`, `y = (sz cy)
  sx + (cz sy) cx`, `z = (sz cy) cx - (cz sy) sx`, `w = (sz sy) sx + (cz cy) cx` (products left to right). `update_transform` (rva
  0x1b0a0): `x2 = 2x` ..., the rotation `[[1 - yy - zz, xy - wz, xz + wy], [xy + wz, 1 - xx - zz, yz - wx], [xz - wy, yz + wx, 1 - xx -
  yy]]` (`xx = x2 * x`, `xy = y * x2`, `wz = w2 * z` ...; `1 - a - b` left to right), times the scale on each column, the translation in the
  last column; full 4 x 4 products, so a zero entry comes out +0. A marker's row `i` is the transform's column `i`.
- **`particle_emitter_marker.markers`** (`PARTICLE_EMITTER_MARKER` v9, class 618864): per `ECVFX` the same matrix, `autoplay`, the
  visibility flags, `scale` and the seasons.
- **`environment_collection.xml`**: the `ECEnvironmentVolume`s, outer radius 0 the global lighting, the others spheres (`%f`); CRLF lines.
- **The LF**: `lf_height_map.dds` the 16256 x 11528 LF's 2 x 2 box average, `lf_height_map_lq.dds` its 4 x 4 one: each output sample
  the block's samples as `a * f32(1 / 65535)` summed row by row from 0 in f32, divided by the block's size, times 65535, truncated (not a
  chain of halvings: that is ±1 off). `lf_height_map.data`: CHMF v5 of a sample a cell, the LF point-sampled at each cell's corner (every
  8th sample; converted as the DDS's), 16 x 16 samples a region, the last row of regions past the map holding the LF's edge samples; the
  header's two counts 1 and 8 (the samples a cell and the LF's samples a cell: the game's `WARSCAPE::COMPRESSED_HEIGHT_MAP::convert`
  writes `height_pixels_per_tile` and `pixels_per_tile` = LF width / tile map width, `::load` reads them as
  `m_height_pixels_per_tile` and `m_normal_pixels_per_tile`), which a decoder reading them as samples a cell takes for 16 x 128.
- **The fill**: as a battle map's (docs/re/battle_maps.md) with the campaign database's shared geometry and `also_place_tile_set`; the
  battle field has the campaign's header (`is_campaign` 1, LF position 0, 0, origin offset 0, -height).
- `locations.blm` is 28 bytes (`BLMF`, 8, 0, width, height, 0, 0) and both masks empty.
- **Heights** (2026-11-04): a campaign map's LF metres (`lf_height` 712, `vertical_offset` 38.28) and its tiles' heights are drawn at
  the campaign database's `unit_scale`, 0.2 game units a scene unit (a battle map's 2): five scene units an LF metre, a cell 128. The
  game's own `lf_normal.dds` (8128 x 5764 DXT5, x in alpha, z in green) tilts about 14 times as far for an LF slope as the battle map's
  `normal.dds` does, `normal_lf_scale` (1.3 / 1) taken out (`campaign_normal_scale`); 10 by the unit scales. Drawn at the battle's 2
  the campaign was flat. The kit's props' `.terry` y does not follow that (0.0022 an LF metre at the lowest, five times lower): the
  game stands them on the ground (`ECLandscapeAbove`); a new prop's y keeps the kit's scale.
- **Prop models** in the view: each prop's model with the export's transform (in `.terry` units, so times 1 / 0.0025 into the view),
  standing on the drawn ground, within 48 cells of the camera.
- **Texture group `climate`** (2026-11-04): 61 campaign tiles have it on all four channels (the roads), many more on some. It stands
  for the cell climate's `texture_set` (`europe` -> `grass_b`, `desert` -> `sand_a`; the `default` climate's when a climate has none); the
  campaign's textures are all under `terrain/textures/campaign/default/<group>`. Unresolved, those tiles had no material: holes onto the
  sea plane (`ClimateList::group_of`).
- **Rivers of the campaign tiles** (2026-11-04): BOB's `river_spline<n>.xml` has x and z as the scene's / 0.2 (the database's unit; a
  battle tile's / 2), and its width is the full width of the packs' ribbon (the river block of `mesh.rigid_model_v2`: 70 for a file's 70,
  z the other way as in a battle tile). Many kit tile.ted rivers were edited after their file was written (`4x2_varient1`: 9 straight
  points 37 m up, the file 32 points along the carved bed, 1.48 m down, where `final_heights.dds` has the bed), and the width factor of
  a file to TEd is 5 or 1 (`river_files::Factors`). The map's view draws an unedited campaign river from its file, else TEd's points at
  / 0.2 (width x 5), and stretches its heights with the tile's (x 10). `cliff_custom` variations with only `custom_mesh.CS2` (no blend
  map; the packs ship none for any) are drawn as their mesh alone: the game's tile loader (fn 0x118f7410) makes a tile's Near / Far
  Blend only when it has both `blend.dds` and `index.dds` (a missing `normal.dds` takes `terrain/textures/common/flat_normal.dds`),
  so such a cliff has no blend box of its own and takes its neighbours' and its own albedo. Until 2026-11-16 the renderer left any
  terrain without a material out, mesh included (TDD's `rom_third_age_map`: square holes along the cliff coasts); a custom-mesh
  terrain now passes without one, and its floor under the sea takes the plain material of its climate.
- **Objects of the campaign tiles** (2026-11-16): BOB writes a campaign tile's TEd positions and x / z scales times 5 (the database's
  `unit_scale` 0.2; a battle tile's times 0.5), y and the y scale as they are: `swamp_01/4x3/aa`'s water plane, TEd (59.85, -4.90, 29.34)
  scale (30, 1, 20), is in the packs' `prop_marker.markers` at (299.2, -4.9, 384 - 146.7) scale (150, 1, -100), over the pool its
  ground has there. The editor read every tile in the battle unit (2): a campaign tile's objects stood at a tenth of their place and size,
  in the tile's corner (the Dead Marshes' pools without water, their water planes under the ground). A campaign tile project now has
  the unit 0.2 on every axis (`TileProject::unit_scale`; its heights too, as the map's view had them), in the Tile tool and the map's view.
- **Heights of TDD's campaign tiles** (2026-11-16): their `hf_height_map.data` has a block table cut short (`wce_formats::chmf`: a
  missing block reads as 0, the minimum): `lakes/22x32_rauros`' is -36 over nearly the whole tile, a lake without shores, while its
  `mesh.rigid_model_v2`, which the game draws, has the bowl and the sandy shore at the falls. The decompiler takes such a tile's heights
  from the mesh (`terrain_heights::mesh_heights`, LOD 0): its z runs from the far edge, as the markers' (its cells cover 669 of the 682
  the entry's mask keeps that way, 511 the other), 943 triangles fanning across the tile from a few vertices left out (edges over
  512), seams up to a few samples filled from their neighbours. `hf_mesh_check` compares a tile's mesh with its height map, a kit's
  `final_heights.dds` and its mask.
- **Lighting** (2026-11-04): the game lights a campaign map with its `environment_collection.xml`'s `global_lighting` (Attila:
  `lighting/europe_sp.lighting`, sun azimuth 262.8, from the west, as the game's screenshots show), not a battle weather (which drew its
  grass dark grey-blue).
- **Sea**: drawn by `waterplane.hlsl`'s campaign shaders (vs30_main_campaign: a flat plane, the world position on;
  ps30_campaign_<quality>_water_quality): the water's colour is `s_lf_colour`, the map's `lf_sea_colour.dds` (read linear), at
  `(x / g_wp_world_size.x, 1 - z / g_wp_world_size.y)` from the map's south-west corner, lit by the sun and ambient, blended with the
  refraction by depth, plus the sky's reflection; output `colour * overlay.a + overlay.rgb`.
- **Roads** (2026-11-05): the kit's `tile_map.png` paints every road `roads_climate` (level 0; `main_attila_map`: 59 084 cells of
  (149, 104, 38), none of `roads` or `roads_stone`), and the game upgrades a road's tiles by the road's level (Linux build,
  2026-12-08):
  - Roads are the map's `pathfinding.ppd` roads (`CAMPAIGN_PATHFINDER_DATA_SOURCE`; `ROAD::construct`: a u32 count of region pairs,
    the pairs as u16 1-based region indices into the ppd's own region list, 0 none; a u16 count of hex edges, each u16 column, u16 row
    (the hex map's, row 0 the south edge: all 14 938 cells of `main_attila_map`'s edges have road edges in `HEX_MAP_DATA`), u8 edge
    mask), not regions.
  - `pathfinding.ppd`, little-endian (`CAMPAIGN_PATHFINDER_DATA_SOURCE::CAMPAIGN_PATHFINDER_DATA_SOURCE`,
    `CAMPAIGN_PATHFINDER::CAMPAIGN_PATHFINDER` and the state constructors it calls): 8 bytes `\x89PPD\r\n\x1a\n`, u32 version (1 or 2),
    u32 region count and the regions' keys (u32 length + bytes), u16 width, u16 height; the hexes (width x height x 8 bytes); u32 count
    of u16 movement costs; u16 count of tile groups (u16 connectivity index, u16 region); per region of the list a u16 count of 5-byte
    hex edges (u16 column, u16 row, u8 mask; `REGION_STATE`); u16 count of beaches (u16 land and u16 sea connectivity index, two lists
    of 5-byte edges; `BEACH_STATE`); u16 count of 4-byte beach connectivity pairs; u16 count of linked edges (two lists of 4-byte
    positions each); the heuristic cache (`HEURISTIC_CACHE::load`: tile groups squared u32s, a u32 n, (n + tile groups) u32s); u16 count
    of roads, the roads; version 2: u8 count of restrictions (`RESTRICTION_STATE`: u32 count of 5-byte edges); 4 bytes no loader reads.
    `main_attila_map` (6 871 111 bytes, version 2, 187 regions, 1016 x 720): the road count at byte 6 756 531, 521 roads, 5 660 pairs,
    15 560 edges, 3 restrictions, read to its last byte (`roads_check`; `attila::pathfinding` writes it back byte for byte).
  - Levels: the campaign's `campaign_map_roads` rows sorted by `threshold`, rows of an equal threshold merged
    (`CAMPAIGN_PATHFINDER::CAMPAIGN_PATHFINDER`); a level is an index into that list, so `att_road_lv_1` (threshold 0) is `road0`
    (`roads_climate`, left as the kit paints it), `lv_2` `road1` (`roads`), `lv_3` `road2` (`roads_stone`).
  - A road's value: the highest over its region pairs of (a's + b's `CAMPAIGN_BONUS_VALUE_ID_BASIC_ROADS`) times 0.5; its level the
    last row whose threshold the value reaches (`ROAD::update_for_startpos`). The bonus is `att_effect_building_road` (scope
    `region_to_region_own`; 96 buildings, no technology or effect bundle gives it; `main_attila`: `att_road_lv_1` 0, `att_road_lv_2`
    10, `att_road_lv_3` 40; `turns_required_to_upgrade_to` 1).
  - A new campaign sets every road's level at once (`CAMPAIGN_MODEL::CAMPAIGN_MODEL` ->
    `CAMPAIGN_PATHFINDER::update_for_startpos`): no turns. Later changes go one level a step after `turns_required_to_upgrade_to` /
    `_downgrade_from` rounds (`ROAD::round_started`); a save keeps each road's current level, target and turns (`ROAD::save`). This
    replaces the earlier reading "every road level 1 at the start, a higher level after its turns" (capture C, 2026-11-20: Rome's road
    drawn `roads`, its region's own level 2 or more): the pair's mean explains it (not checked against the values). The editor levels
    the ppd's roads so (`roads::CampaignRoads`; `main_attila`: 208 roads at level 0, 272 at 1, 41 at 2); a map without a ppd keeps its
    older per-region level, capped at 1 (`roads::START_LEVEL`);
  - level n > 0: `terrain/tiles/campaign/tile_upgrades.xml`'s `road0_to_road<n>` (`roads_climate` -> `roads` -> `roads_stone`, 30
    tiles each, same names and variations; the linking tile `1x1_straight` has none and stays). The file's other groups:
    `road<a>_to_road<b>` for every other pair, `farmland_mediterranean` and `farmland_northern` (grass, mud and snow tiles to farmland,
    53 each). Applied by `FUN_1186de70` with a group list its callers (`FUN_11806d80`, `FUN_1181e380`) pass; `FUN_10b44670`
    (`CAMPAIGN_PATHFINDER::highest_road_level<19>`) takes the highest road level of the 19 hex cells around a settlement;
  - where roads run: `map_data.esf`'s `HEX_MAP_DATA` (u32 1016, u32 720, 5 120 640 bytes): 7 bytes a hex cell, row 0 the south edge.
    Bytes 0 and 1 a u16 `REGION_AREA_INDEX` (`HEX_MAP_DATA::load`): bits 0 to 8 the region (an index into `REGIONS_BLOCK`; 171
    `att_reg_terra_incognita`, the sea and off the map: all 186 settlements' main cells are in their own region), bits 9 to 15 the
    region's area; byte 2 the ground type (13 values), 3 the climate type (5), 4 the attrition (9), byte 5 the road's edges (a 6-bit
    mask: 9, 18, 36 straight through, 5, 10, 20, 40, 17, 34 bends, 21 and 42 junctions; 15 027 cells), byte 6 the river's (10 770
    cells). The game keeps 8 bytes a cell at run time (`HEX_MAP_CELL`), and a road edge as `'~'` minus its level (an index into the
    level's movement costs; `FUN_10b9d440`, `CAMPAIGN_PATHFINDER::CAMPAIGN_PATHFINDER`).
  The editor draws them so in the view (Terrain panel: "roads and farmland at the campaign's start").
  - 2026-11-05, how the game applies them (`FUN_10b28060`, `CAMPAIGN_TERRAIN_DISPLAY::update_road_level`): it keeps a road level per
    hex cell (a hash keyed `row * 1016 + column`); when a cell's level changes it formats `road%u_to_road%u` (old, new) and has the
    terrain apply that group at the cell's world position (`TERRAIN_SCENE_NODE::upgrade_tile`: every tile whose bounds hold the point,
    looked up by its current tile). A tile upgraded no longer matches another cell's `road0_to_` group, so a tile takes the level of
    the first of its road cells the game updates. The order (`CAMPAIGN_PATHFINDER::update_road_levels`, `ROAD::update_road_level`):
    `pathfinding.ppd`'s roads in file order, each road's hex edges in order, level-0 roads skipped; a cell on two roads gets
    `road<a>_to_road<b>` from the second. The editor replays this (`CampaignRoads::upgrade_events`, `apply`): each cell whose level
    changes applies its group to the tiles holding its centre whose current tile the group lists (`main_attila`: 2 869 road tiles
    upgraded; the older per-region rule gave 5 656). Farmland the same way, by its explored cells' centres, in their order (73 tiles).
  - A level-0 road hardly shows, as the data has it: `roads_climate`'s tiles have `climate` on all four channels and their
    `blend_map.tif` is 100 % one layer (channel 1, variation 2: the climate's ground), so only their heights and normals differ from
    the ground. `roads` paints its strip with `sand_a` (3 % of a 2x2 straight), `roads_stone` with `farm` variation 1 (7 %).
- **Settlement models** (2026-11-05): a slot's building stands at its anchor cell's centre (RPFM's `MapScale::world_position`: with
  raw = world / scale + 4, the centre is column * 6, row * 8 raw units, odd columns 4 up) at 0.405 world units a model unit: every
  settlement and port model has a ground decal (`ProjectedDecalV2`, 5.51 x 5.72 model units: `model_bounds`) the size of the slot's
  footprint (the anchor and its six neighbours) for hexes 1.1 model units a side, and the map's hexes are regular, 0.4457 world units a
  side. The game turns each slot's building by an integer of the runtime slot (+8) times 60 degrees (`FUN_10b29540`, placing with
  `FUN_10b23a80`); the startpos stores no turn (`REGION_SLOT`'s numbers are the same on every slot; `esf_leaves`), nor do the map's
  slot positions (a slot's several `SLOT_POSITIONS_BLOCK` cells are candidates, not a direction: `slot_positions`). Not found: what sets
  it. `roman_city_minor_1`'s decal is 5.72 x 5.51 (turned 90 degrees from the others'), so the turns differ by model.
  **RenderDoc, capture A (2026-11-19, `campaign_settlement_turns`: the rigid instances matched to the slots and pieces by position):**
  a port's building is turned by its anchor hex's coast rotation (`SPRAWL_HEX_MAP_DATA` field 14) in sixths, as the sprawl (9 of 9);
  the main and secondary slots' anchor hexes hold no rotation (all 0) and their buildings stand at every multiple of 60 degrees, with
  no relation to the roads near them found (40 main, 9 secondary matched). **Traced (Ghidra, 2026-11-19):** the display reads the turn
  from the slot's `SETTLEMENT_EXPANSION_SLOT` (+8, times 60 degrees; fn 0x10b29540), which a new campaign sets once (fn 0x10a4c230 via
  0x10a31320, from 0x10a7d1e0) and saves (`SLOTS_ARRAY`: a u32 slot index, then the slot's string and u32 turn; empty in the
  startpos): a port's is the first direction i (fn 0x10a67bc0's order: (c, r+1), (c+1, r+odd), (c+1, r-1+odd), (c, r-1), (c-1,
  r-1+odd), (c-1, r+odd)) whose neighbour and the next are water sprawl cells, else 0 (9 of 9 of capture A's ports); a main or
  secondary slot's is a draw of the campaign model's shared state (+0x1c7c, `x * 0x343fd + 0x269ec3`, `min((x >> 16) * 6 / 0xffff,
  5)`; main, then the secondaries, in each settlement's order), seeded by the startpos's `RandSeed` (a normal new single-player campaign
  takes no other seed: fn 0x10768f50, its override only from replay / debug starts) and shared with every other draw of the campaign's
  start: defined by the startpos, but not reproducible from it (an unknown number of draws before the first settlement, and between
  settlements draws whose number depends on the game's data: fns 0x10a7cda0, 0x10a56c50). A save holds the drawn turns. Per
  settlement (fn 0x10a7d1e0): first every sprawl hex in its map data's hash order draws once (+0x5c, 0 .. 20) and, without a road
  shape, once more for its turn (fn 0x10a315f0; a hex with one keeps its road rotation), then the slots as above. Seen and not
  explained: two turn-1 captures of one campaign (frames 6628 and 64369) show Londinium's and Lindum's settlements turned differently
  (the whole model: flag, buildings, trees). The
  walls and gatehouses are as the editor turns them (72 of 73); the connecting towers half a turn from the reading above (204 of
  204: corrected); `sprawl_edge_0` (no shape, stored turn 0) stands at every angle too, as the land slots.
- **Sprawl pieces at run time** (2026-11-05, `FUN_10af6ae0`, from `FUN_10b29d90`): a runtime sprawl hex with a level (0: none) gets
  on water `sea_sprawl_navy_dock` (one hex: renderer.md), else `sea_sprawl_edge_<coast shape>` for shapes 3, 7, 15, 31 or
  `sea_sprawl_default`;
  on land `sprawl_edge_<shape digits>` (`sprawl_edge_0` without edges) or `sprawl_abandoned_hex`; turned by a byte of the hex times
  60 degrees (`DAT_11b2b7d8` = 1.0471976). The levels and shapes are the runtime sprawl's (`SPRAWL_GROWTH_CONTROLLER`,
  `settlement_expansion_expand_sprawl_into_next_slot_chance`, `..._upgrade_slot_sprawl_chance`): grown by chance, not in the
  startpos. The startpos's `SPRAWL_HEX_MAP_DATA` fields (RPFM's `world/writer/regions.rs`): column, row, in a footprint, in a zone,
  the map's two edge masks, water, the road mask (edges to other sprawl cells), its shape and rotation, the zones' slots, the coast
  mask (edges to water), its shape and rotation.
- **Sprawl and walls drawn** (2026-11-05): the runtime piece chooser takes the piece's shape and turn from fields of the sprawl hex,
  and the startpos stores them per cell: on land the road shape and rotation (fields 9, 10: `sprawl_edge_1`, `_13`, `_14`, `_135`...),
  on water the coast's (13, 14; Attila has no `sea_sprawl` display rows: none drawn). Only the level is runtime (0: none built). The
  editor draws a piece on every zone cell (not a footprint's) of a linked slot, at the start's level ("Settlements at the start",
  "Levels"; the building's tier plays no part), turned clockwise by its sixths (RPFM's neighbour order runs clockwise from the next
  row, north). Later turns raise them (`SPRAWL_UPGRADE_CONTROLLER::upgrade_land_slot_sprawl`: per update one random hex of a slot's
  area below level 3 goes up one while the area's levels sum below round(3 x its cells x min((building level + 1) x 0.25, 1)).
  Walls (`FUN_10aecb70`, `FUN_10af7850`): a major settlement's main slot's wall walk (`SLOT_WALL_ARRAY`, in order), each cell
  `wall_<shape>` of the directions to the walk's neighbours (RPFM's `EdgePiece::from_mask`), `gatehouse_` where the
  map's road edges cross it, `river_gatehouse_` its river edges, `_inverse` when the edge before its turn ((turn + 5) % 6) leads into
  the main zone (a straight `14` turned half a turn instead; the side by the RenderDoc captures, 2026-11-21: V2's Aberffro and
  capture A's Rome draw `wall_13` where the earlier "out of" gave `wall_13_inverse` at the same turn, the reverse too, and every
  straight `14` half a turn from it; only `wall_13` and the gatehouses carry a flag, the `Cloth` block `flag1_lod01`, drawn in the
  owner's `faction_banners` colours); the wall's cells hold no sprawl. Towers (`tower`, `end_tower`,
  `FUN_10af7610`) not drawn. Checked against the game's turn-1 screenshots of Rome and Neapolis (a city filling its zone, walled).
- **Settlement sprawl** (2026-11-05, read, not drawn): the startpos's `SETTLEMENT/SETTLEMENT_EXPANSION_MANAGER/
  SETTLEMENT_EXPANSION_MAP_DATA` (its region's key) holds per slot `SLOT_MAP_DATA` (u32 index: 0 the main slot, 1 the port, then the
  secondary ones; u16 column, row; 65535 unset) with `SLOT_FOOTPRINT_ARRAY`, `SLOT_ZOE_ARRAY` and `SLOT_WALL_ARRAY` hex cells, and
  `SPRAWL_BLOCK` (21 701 cells on `main_attila`) of `SPRAWL_HEX_MAP_DATA`: u16 column, u16 row, then
  - field 2 bool (6 048 set), field 3 bool: in the settlement's area (13 702), field 10 u32: the slot it belongs to (a bit: 1 to 64);
  - fields 4 to 9: a road through the cell: 4 and 5 edge masks, 7 their union, 8 a canonical pattern (1, 5, 9, 21...) and 9 its
    rotation: 7 = rotl6(8, 9) on all 2 948 cells with one (9, 18, 36 the straight ones as in `HEX_MAP_DATA`'s road byte);
  - fields 11 to 13: the coast piece (RPFM: the edges to water cells, outside every campaign region), its shape (1, 3, 7, 15, 31) and
    rotation: 11 = rotl6(12, 13) on all 1 524 cells.
  The pieces' models: `campaign_settlement_display_building_ids` rows with `sprawl_piece_type` and `sprawl_piece_level` (1 to 3) by
  culture or subculture (`barbarian_sprawl_edge_12_lvl1`, `roman_sprawl_edge_12_lvl1`...; walls `wall_12`, towers
  `AP_barbarian_connecting_tower`). The neighbour order is RPFM's (`coords.rs`: direction 0 is (0, +1), then clockwise). Not drawn:
  the pieces a settlement shows are its runtime sprawl's (above).
- **Settlements at the start** (2026-11-21; Ghidra, notes in `%TEMP%\wce_scratch\settle_re\NOTES.md`; checked on RenderDoc captures
  A, C, E, F, G and Ares with `settlement_cells_check`): a new campaign builds each settlement (fn 0x10a7d1e0) from its expansion map
  (`SETTLEMENT_EXPANSION_MAP_DATA`'s `SLOT_MAP_DATA`: index, cell, footprint, zone and wall arrays, then a mask: the slots its zone
  touches, a bit an index).
  - Linked slots: the main slot and the port, then one step a secondary slot with a building (in the region's slot order), each step
    a slot the linked ones' masks name, not linked yet, drawn from the shared random state (fn 0x10a7cda0, 0x10a57e60): two new
    campaigns differ. The j-th secondary building stands at the j-th linked slot's anchor (fn 0x10a56c50, 0x10a420a0), not at its own
    index. Capture A: the slots whose anchor the game drew are as many as the secondary buildings in 34 of 42 settlements (the rest
    far off, undrawn); which ones matches no rule (lowest index, highest, a seeded draw: each 30 - 50 %). The editor: the game's walk
    with the draw on a seed of the region's key (`cities::expansion_order`).
  - Sprawl: every cell of a linked slot's zone but the footprints, at the level below ("Levels"); the game's paths between the slots
    (fn 0x10a57080, not decoded) fill a few cells of other zones (Rome's slot 5).
  - Walls (only where fn 0x10a60880 holds, `SETTLEMENT_EXPANSION_MANAGER::has_walls`: the region is its province's `m_capital`; the
    startpos's `CAMPAIGN_MAP_DATA/PROVINCES_DATA/PROVINCE_DATA_ARRAY`, each `PROVINCE_DATA` the province's key, then its capital's region
    key, then its regions; `main_attila`: 62, the same cities as the `_major_` buildings; the editor reads them, `cities::province_capitals`,
    else the db's `region_to_province_junctions.is_capital`, else the `_major_` names): the outer edge of the zones of the main
    slot, the port and every linked slot: each secondary slot with a building, in the region's order, empty ones passed over, moves
    the wall a step (`SETTLEMENT_EXPANSION_MANAGER::expand_into_active_secondary_slots`, when its area fits); a wall cell between two
    linked zones is none. The ring is traced at run time (`SETTLEMENT_EXPANSION_INFO::setup_wall`): over the union of the active
    slots' `SLOT_WALL_ARRAY` hexes, one outer contour from the first hex of the greatest column, looking south with that hex's outside
    mask 4, turning clockwise (a non-wall neighbour's direction goes into the outside mask; on a wall hex the next look starts a sixth
    clockwise of the way back), recording only hexes of the sprawl map, until it looks south-east from the start; the last entry of a
    hex wins (`set_wall_info`). `draw_walls`: one piece a hex, none on sea, at level 0, with no wall-edge neighbour in the sprawl map or
    all of them next to the sea; `_inverse` where the outside bit (rot + 5) % 6 is clear (the straight `1_4` turned half a turn
    instead; gatehouses too); towers only on the N, NE, SE links, halfway between the centres, at their mean height + 0.01, turned by
    the edge (half a turn when the outside bit is clear); `end_tower` where some, not all, links lead next to the sea; walls at the
    elevation + 0.01, variation `m_variation_id % count`. Building sets (`find_building_set`): one set, the faction's if it has rows,
    else the subculture's, the culture's, the default; a missing piece from the default set only; a slot's by its building's creator. Capture A, the five walled cities the game and the editor linked alike: 22 / 24,
    21 / 25, 26 / 29, 25 / 27, 15 / 16 of the game's wall cells (by its models' index counts) are the editor's. Gates (fn 0x10a7c5c0):
    where the cell has road or river edges (field 7), a road's where it has road edges (field 4), not only where a road crosses.
    Walls, gates and towers are of level 1 (fn 0x10af4df0).
  - The ground under a settlement: no separate decal layer (fn 0x10b21950 draws slots, sprawl, walls, sieges, blockades and
    aqueducts); the decals are the pieces' own (each sprawl piece's one-hex `ProjectedDecalV2`, the slot models' and the empty slots'
    5.51 x 5.72), so a missing piece is a missing decal.
  - A linked slot without a building draws its culture's `empty_slot` piece (fn 0x10b29540 -> 0x10af68c0: `roman_slum`, the model
    `roman_farm_01`). Every secondary slot linked holds a building (one step a building), so only a main slot or a port can be one;
    Attila's start has none (`cities_check`: 0 slots without a building).
  - Levels (fns 0x10a56c50, 0x10a56d10, 0x10a1bd60): each step after the first levels the zones of the slots linked so far, before it
    links its own; in a capital a cell whose slot is linked draws `1 + [r < 0.75] + [r' < 0.1]` and keeps the highest. A zone draws
    once a later step: the main slot's and the port's every step, the last linked slot's never (all level 1). Capture A (by the
    pieces' index counts, `roman_sprawl_edge_14_lvl2` 1176, `_lvl3` 915...): Rome, Mediolanum, Lugdunum, Ravenna and Londinium each
    have one zone at level 1, the others at 2 and 3. Minor settlements: all level 1.
  - A wall's cell keeps its sprawl (Rome: a `_lvl2` piece and a wall on one cell), its shape traced again from the cell's road and
    river edges and the wall's two (fn 0x10a7c610): a straight wall's cell holds `sprawl_edge_14`, a river gate's `_1245`.
  - Paths (fn 0x10a56d10 -> 0x10a57080 -> 0x10a4cfe0, then the check fn 0x10a7b990 -> 0x10a465c0): a flood from the step's zone over a
    list of hexes (`*set + 0xdc`) with a step limit (`DAT_11d2f7c4`), traced back from the farthest node by direction bits; its cells
    and the list it was given are not identified yet. Capture A: they add none to four cells a settlement (Rome: four south of slot
    3, in slot 5's zone, drawn with only the one-hex decal box, index count 36). Not drawn by the editor.
- **Farmland** (2026-11-05): `campaign_maps/<map>/dynamic_resources.esf` (`CAMPAIGN_DYNAMIC_RESOURCES`, version text `20141114153252`
  on `main_attila_map`): `REGION_RESOURCE_INFO_BLOCK` groups (u16 0xfe00 + a `REGIONS_BLOCK` index; 182), each with
  `REGION_RESOURCE_INFO_AREAS_BLOCK` groups (a building superchain, u32 level 1..3, an upgrade group; 531: all `att_sch_agriculture`,
  317 `farmland_mediterranean`, 214 `farmland_northern`) holding `REGION_RESOURCE_AREAS_BLOCK` u16 arrays of hex cells (col, row; row 0
  the south edge: their region byte is the block's region). The engine reads them in `FUN_10bfce40` / `FUN_10c009a0` / `FUN_10c013a0`
  (an area: +4 the superchain, +8 the level, +0x18 the group, +0x14 its cell lists). Linux build (2026-12-08): a region gets a
  dynamic resource for each such block whose superchain one of its buildings has and whose level is at most that building's level
  (`building_levels.level`: `generic_1` 0, the `_2`s 1; `REGION_DYNAMIC_RESOURCES_MANAGER::REGION_DYNAMIC_RESOURCES_MANAGER` tries
  the building's level down to 0; main_attila: 17 of 531 blocks, 721 tiles). It is not the whole block: a new campaign
  (`REGION_DYNAMIC_RESOURCE::on_new_game`) picks one of its cell lists at random and explores 4 or 8 random cells of it (50 % each;
  tweakers `NUM_EXPLORATION_POINTS_ON_AREA_CREATION_MIN` / `_MAX`), none in the settlement's zone of effect, within the fill
  threshold of the building's level (`AREA_PERCENT_FULL_THRESHOLD_LEVEL_1..3`: 90, 95, 100 %), then one growth update
  (`REGION_DYNAMIC_RESOURCE_AREA::begin_exploration`, `::update`: random neighbours, `CHANCE_TO_OPEN_EXPLORATION_POINT`,
  `CHANCE_TO_DEVELOP_NEW_HEX`, capped by `AREA_PERCENT_FILL_LEVEL_CAP_BUILDING_LEVEL_0..3`: 85, 90, 95, 100 %), all from the
  campaign's shared random state; later turns grow it. Each explored cell has the tile under its centre take the block's group
  (`CAMPAIGN_TERRAIN_DISPLAY::change_resource_tile`): grass, mud and snow tiles (`grass_03\1x1` -> `farmland_northern\1x1`, a tile
  of 100 % `farm` variation 0: striped fields, dark olive like the grass).
  - The seeding in detail (Linux build, 2026-12-08). Per region (`REGION_DYNAMIC_RESOURCES_MANAGER::REGION_DYNAMIC_RESOURCES_MANAGER`):
    for each of its settlement's buildings with a superchain, for each level from the building's (`building_levels.level`) down to 0,
    the region's first block of that superchain and level (`dynamic_resource_info_for_superchain_and_level`) becomes a resource (two
    buildings of a superchain give it twice). `on_new_game` passes each resource the level of the settlement's first building of the
    superchain. A resource picks one of the block's cell lists (`generate_indices_list`: a shuffled index list, its first);
    `begin_exploration`: 4 or 8 cells (`NUM_EXPLORATION_POINTS_ON_AREA_CREATION_MIN` / `_MAX`, a draw below 51 of 101 the minimum), the
    first of a shuffled list of the unexplored ones, each taken when the fill with it, `round(cells / list * 100)`, stays within the
    building level's threshold and it is outside the zone of exclusion. `update`: `|building level - fill level| + 1` tries (fill level
    0 up to 90 %, 1 up to 95 %, 2 up to 100 %); each a draw of 101: below `CHANCE_TO_DEVELOP_NEW_HEX` (100) a neighbour of an explored
    cell (the explored in a shuffled order, the six neighbours shuffled) in the list, unexplored and outside the zone is explored, and
    the chances move by `HEX_DEVELOPED_HEX_DEVELOPMENT_CHANCE_REDUCTION` (5) and `HEX_DEVELOPED_EXPLORATION_POINT_CHANCE_INCREASE` (5);
    else below the two chances' sum (`CHANCE_TO_OPEN_EXPLORATION_POINT` 10) a random unexplored cell outside the zone opens; past the
    building level's fill the area shrinks instead (not at a start). `can_update`: the fill below `AREA_PERCENT_FILL_LEVEL_CAP_*`.
    The generator is the campaign's (`m_rand`: `x * 0x343fd + 0x269ec3`, the high 16 bits used). The zone of exclusion
    (`position_is_in_settlement_zoe`): the settlement's `m_zone_of_exclusion`, started from the main slot's and the port's slot zones
    (`SETTLEMENT_EXPANSION_MANAGER::campaign_process_setup_initial_zoe`, made one piece by `SETTLEMENT_ZOE_CONTROLLER::expand_to_contain`)
    and grown as slots link.
  - The editor (`roads::seed_farmland`): the same steps with the same generator on a fixed seed (`FARM_SEED`), regions in their
    `REGIONS_BLOCK` order: one possible start (DEVIATION: the game's farmland differs from one new campaign to the next). The zone of
    exclusion: the cells of the zones of the slots linked at the start and the slots' footprints (an approximation). The growth's
    neighbour search is the plain reading (the game's loop also looks at the neighbours' neighbours; not decoded). `main_attila`: 19
    resources, 110 cells, 73 tiles (every cell of the 17 blocks reached: 731 cells, 483 tiles).
- **Forests**: `campaign_maps/<map>/display/trees/trees.campaign_tree_list` (packs only): u32 version 3, f32 bounds (0, 0, 678.5,
  556.14 on the main map: x east, z north over the whole map, not square to its cells), u32 models, per model a u16-length path and a
  u32 count of 15-byte trees (f32 x y z, u8 0/1, u8 0..5, u8 15). By the bounds all but 6 of 17 576 sampled trees stand on land
  (`campaign_tree_fit`). BOB plants them from `trees.png` and `tree_database.xml` in `raw_data/EmpireDesignData/campaign_maps/<map>`
  (not in the public kit; CAIME's templates have them). The image is `2 x columns` by `2 x rows + 1` pixels, the tile map's size. Hex
  (c, r), from the west and the south, has the colour of pixel (2c, height - 1 - c mod 2 - 2r) and its centre at x = c * width /
  (columns - 1), z = (r + (c mod 2) / 2) * height / (rows + 1/2) of the bounds. A colour that is a `TREE_TYPE`'s (`red`, `green`,
  `blue`) gives the hex one tree: any of the models directly in `spring_folder`, as often as each other, up to 0.2 of the centre each
  way, any of the six turns, all seasons, the first byte 1 with `can_be_removed = 'true'` (farmland clears it). Sea, roads and towns
  stop none. It holds for every tree of `main_attila_map`, `cha_attila_map` and `bel_attila_map` (427,033;
  `campaign_tree_image_check`), but for that byte on 132 of them. Folders that differ by season are in Rome 2's database alone: a tree
  a folder, with its seasons, is an assumption there. The models (`rigidmodels/campaign/vegetation/*`, material CampaignVegetation,
  vertex format Uk12: f16 (position, u), (normal, v)) are drawn by `rigidcampaignvegetation.hlsl`: the instance's position plus its
  vertices times 0.4 turned by its angle and leaning towards the camera; the diffuse's alpha cut at 0.5. **Settled by RenderDoc
  (2026-11-19, capture A, `campaign_tree_angles`):** the shader's instance is (x, y, z, angle) in the world's units; the angle is the
  list's second byte times 60 degrees (every clump drawn, 0 off a sixth); the position is the list's plus 0.4 times the model's first
  mesh's pivot (`v_pivot`), not turned (exact for every tree matched one to one). The diffuse follows the season: the models name
  `<base>_diffuse.dds`, the game's spring frame binds `<base>_sp_diffuse.dds` (the packs have `_sp`, `_au`, `_wi`, `_sn`, `_br` beside
  the plain one; a texture without them, `pine_tree_diffuse.dds`, drawn plain); its `s_dissolve_map` is `commontextures/dissolve.dds`
  (`campaign_frame --textures`). The suffixes (`MESH_V5_PARAMS::process_header`, on the campaign map): each of `_sp`, `_su`, `_au`,
  `_wi` (`get_season_shortname`) inserted before `_diffuse` loads, when the file exists, into the season's slot
  (`TEXTURE_PARAM_DIFFUSE_SP` .. `_WI`), `_sn` into `TEXTURE_PARAM_DIFFUSE_SNOW`, `_br` into `TEXTURE_PARAM_DIFFUSE_BURN` (burnt
  trees); the packs have no `_su`. Which slot a frame binds (summer without `_su`, snow) is the draw's: not traced.
- **Heights of props and trees**: y is the ground's in the world's units: the LF's metres x 5/128 x the world's units a cell, plus the
  relief of the tile there (the LF alone misses the kit's props by 0.56 at the median).
- **Props' seasons**: `prop_marker.markers`' `seasons` / the `.terry`'s `ECSeasonMask`: main_attila_map's `fallen_leaves` and
  `fallen_leaves_medium` (7 838 decal patches) are autumn's alone, many animals spring's or winter's (`campaign_prop_seasons`); the
  game's spring frame draws no leaves. The view draws the props of its season (2026-11-19; the effects already were).

## The campaign's start: the startpos and its figures (2026-11-21)

What the game reads of a campaign's start and how it draws its armies, agents and navies (moved from docs/plans/startpos_editing.md and
docs/plans/campaign_tilemap.md, 2026-11-22; captures: docs/re/renderer.md, "The campaign map"). The settlements: "Campaign maps" above.

### The startpos (`CAMPAIGN_STARTPOS/CAMPAIGN_ENV/CAMPAIGN_MODEL/WORLD`)

- Characters: `FACTION_ARRAY/FACTION/CHARACTER_ARRAY/CHARACTER`, their faction the FACTION they sit under. [0] `LOCOMOTABLE`
  ([0] Coord2d world x, y; [1] / [2] hex column / row; [3] facing, pi in 574 of 578), [1] id, [2] `CHARACTER_DETAILS` ([5] faction
  key, [16] agent type), [3] type (Attila's start: 337 `general`, 240 `colonel` (garrison commanders), 1 `spy`), [4] force id.
  Off the map: (0, 0) (59 in Attila, 155 in TDD). In a settlement: on its primary slot's cell. A faction leader: `CHARACTER` [28] 4,
  [29] true.
- Armies and navies: `FACTION/ARMY_ARRAY/MILITARY_FORCE`: [0] id, [1] commander, [6] `UNIT_CONTAINER/UNITS_ARRAY/UNIT` ([1]
  `UNIT_RECORD_KEY`[0] the unit key, [4] / [5] men now / max), [7] the residence it stands in, [19] navy. No position of its own:
  its commander's. Garrisons are forces led by a `colonel`, hung off `REGION/SETTLEMENT/GARRISON_RESIDENCE`. An army's legacy:
  `MILITARY_FORCE_LEGACY` [5].
- Thrones: its `FACTION` record has a `CAMPAIGN_EFFECT_BUNDLES` record between the id and the key (a reader of Attila's layout takes
  every faction for the rebels).
- Regions: `REGION` [14] owner faction id, [31] unowned; slots `REGION_SLOT_MANAGER/.../REGION_SLOT` with `BUILDING_BASE` ([1]
  key, [4] owner faction key) when built.
- Coordinates (RPFM `coords.rs` `MapScale`): the kit's `startx` / `starty` are hex cells (1016 x 720 on `main_attila_map`); world
  x = col W / (cols - 1), y = row 8 sy + (odd col ? 4 sy : 0), sy = H / (rows 8 + 4), W x H `map_data.esf`'s theatre (678.5 x
  556.144). The same world frame as `wce_terrain_io::attila::cities`.
- The kit's tables: `start_pos_characters` (ID, Type, faction, startx / starty, portrait_id = art set, override_general_unit, ...),
  `start_pos_land_units` (general, unit_type, soldiers %), `start_pos_naval_units`, `start_pos_settlements` (primary_building,
  port_building, building1..5), `start_pos_regions` (owning_faction), `start_pos_character_to_settlements`, `start_pos_factions`.
  Garrison units are derived from the buildings, not stored.
- Thrones' starting rebels are not in the startpos: the campaign scripts raise them for the player (`vik_starting_rebellions.lua`'s
  `CreateStartingRebels` calls). Their faction is the one whose key ends `rebels_<culture>` (ASSUMPTION, by V2's colours).

### The models

- Character -> art set (`start_pos_characters.portrait_id`; agents with none: `campaign_character_art_sets` by agent type, faction,
  culture, subculture, sex) -> `campaign_character_arts` rows by level / age / season / faction leader -> `uniform` (land),
  `sea_uniform` (army at sea), `navy_uniform` (admiral) -> `agent_uniforms.filename` ->
  `variantmeshes/variantmeshdefinitions/<f>.variantmeshdefinition`. Skinned (`rome_man`, agents `rome_man_game`); idles from the
  campaign animation tables (`animations/campaign_animation_tables/`, set -> fragment -> clips: `sword_general`, `champion_male`).
  Ships the same way (`campaign_ship_civ_army` / `_fleet` / `_agent`, animated). The general stands on foot (the horse only in the
  walk); his banner is a separate 3D UI piece (`ui/3dui/models/<skin>/army_banner_*`, `ARMY_FLAG_SCALE` 0.65).
- Who the map shows: the characters who lead a force or stand alone (not on a settlement's cell, nor an army's: a horde's family);
  garrison commanders never. The art set's row by faction leader, season (`winter` rows in winter), rank 0 (all at a start), adult; land,
  at sea (an army standing on water: its `sea_uniform`) or navy (`navy_uniform`, afloat on the sea's level). A model unit is a world unit
  (capture T2). The scale: `CHARACTER_MODEL_SCALE` 1.0 on land, `SHIP_MODEL_SCALE` 0.45 at sea, that times 0.4 for a port's
  garrison commander (`CHARACTER_RENDER_DETAILS::base_character_scale`), times the animation's model scale: the walk info's
  `scale` (`CAMPAIGN_ANIMATION_SETS_WALK_INFO`, `LOCOMOTION_ANIMATION_STATE::find_animation`) while walking, 1.0 when idle.
- An army's banner (captures A and T0): the campaign flagpole and its legacy emblem's `banner_decorator` (`MILITARY_FORCE_LEGACY` [5]
  -> `military_force_legacy_emblems`; none: `nomadic_emblem_07`, the DLLs' fallback), the faction's skin's models else the default's;
  all at one point, scale 0.65 (`ARMY_FLAG_SCALE`), unturned: on land the general's weapon bone (`battle_skeletons.weapon1_node`,
  `bn_weapon_01`) as posed, 0.2 over it (`ARMY_FLAG_Y_OFFSET`; `CHARACTER_RENDER_DETAILS::render_character`), none in the SETTLE
  stance (the captures' 0.40 west, 0.11 south, 0.80 up was that bone in the idle pose; Thrones' other point its skeleton's). Agents
  and fleets carry none (T2's spy; a fleet's sail is its flag).
- Faction colours (Thrones, V2): standards and figures take `rigid_faction_colours` = the faction's `faction_uniform_colours` and its
  `faction_banners` primary. The game permutes the first four colours per mesh by the variant mesh's `mask0..3`.
  Settlement flags (the wall pieces' `Cloth` blocks) take the owner's `faction_banners` primary, secondary, tertiary and black on
  Thrones (V2). Attila: every channel of every settlement model is the owner's banner primary (`CAMPAIGN_SETTLEMENT_DISPLAY`,
  `CAMPAIGN_BUILDING_RENDER_OBJECT::set_colour`; Thrones' tertiaries are all black, so V2 could not tell), and a faction without both
  colour rows draws white (the game's colour group, `FACTION_COLOUR_GROUP_MANAGER`, holds six: `faction_uniform_colours` primary, secondary, tertiary, then `faction_banners`' three;
  no black; which the cloth reads: not traced).

## Terrain layers in a newer Terry's project (Warhammer III, `nuln_map_reduced_wh1`, 2026-11-07)

A `.terry` project has a `QTU::TerrainMap` per type (`Height`, `Blend8`, `GroundType`), each with an ordered list of
`QTU::TerrainMapLayer`: `id`, `name`, `visible`, `opacity`. Each layer is a file beside the project, `<name>.<type>.<id>.tif`, all 1280 x 1280
for this 16 x 16 tile (LZW). Decoded:

| Type | Pixel | Nothing there | Seen in the example |
|---|---|---|---|
| Height | 32-bit float | 0 | base almost all 0 (1 638 043 of 1 638 400). River -30 .. 32, hills at 35, 50, 60, 70: round offsets |
| Blend8 | 8 weights, one byte each | all 0 | sums of 255 where painted; base almost empty, `Streets` covers 25% of the tile |
| GroundType | one byte | 16 | `Roads` is 8 (road in our `GROUND_TYPES`), `River` 6, 7, 8 |

So: **height layers add, blend layers go over what is below by their weights, a ground type layer replaces where it is not 16**, and
`opacity` scales a layer. A hidden `Guide` layer (`visible="0" opacity="0"`) shows layers are used as drafts too. ASSUMPTION: the composition
is read from the data, not checked against what Terry itself builds (docs/plans/procedural_roads.md, "Open", Phase 0). There is no sign of
masks or blend modes in the project file.

## Open

- The campaign render modes' use in the game: a geometry-layer tile (0x100) under a texture-only one (0x600), the sea added under a
  coast (0x300). The editor leaves the 0x100 ones out and draws the rest whole.
- Where the game's 736 normal chunks come from (and an encoder for them).
- The falloff models' formulas (`Radius Sin`, `Radius Sin Sin`) and `OpSimpleChannel0`'s properties.
- The BCA generator: the deployment masks (none in Thrones' kit: their file name is a runtime string, `deployment_mask.png` assumed), the
  y of its entities (the terrain's height), its errors file (none written for the oracle).
