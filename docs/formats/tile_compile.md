# Compiling a TEd project into an exported tile

`wce_tile_io::attila::compile` turns the model of a TEd project (`attila.ted_project`) into the documents of an exported tile
(`attila.tile_binary`), which that format's writer turns into bytes. Plan and status: docs/plans/tile_roundtrip.md, Phase 2 step 4. It
follows TEd's own export (Ghidra, `TEd.AssemblyKit.exe`): stage A, the logic TEd writes, comes first; BOB's stages follow.

Check: `tile_decompile_check` (gates `tile_decompile`, `tile_decompile_all`) decompiles every tile folder of the packs, writes and reads
the project back, compiles it, and compares each document with the binary's, byte for byte and field by field. With `WCE_COMPILE_KIT=1`
it compiles the kit's raw tile instead (TEd's own project): the direct test of the export, where the kit is the shipped version (its
nested groups add their text's rounding, up to 6.5e-5 on a building's position).

## Exactness

The shipped binaries were exported from TEd's floats in memory, finer than tile.ted's `%.6f` text: some of their values come from no
text (an exact 180 degree turn has no euler whose float sine is 0). The check accepts what the text cannot carry (user, 2026-10-22): a
position axis within 4 ulps or 1e-6, a quaternion component within 1e-5; everything else must be identical. Known exceptions, each counted
by name: buildings whose binary quaternion is not unit (TEd's matrix was not a pure rotation; 6 in 3 TDD tiles), starting damages no level
gives with the current building data (an older model's levels; 49), and legacy lists the project carries as files.

## Layers

An instance exports with its layer's `export_type`; a `LayerExportType_Normal` layer inside another layer exports with that one (the
kit's escalation layers hold their content in normal sub-layers: "Gates and Towers", "Capture_Points").

## Arithmetic

- A value is read from its text as `sscanf` does (f32). World matrices are `QTU::TedEntity::world_transform`'s
  (`wce_tile::world_transform::ted_world_matrix_f32`: the euler to rotation `FUN_100af1e0`, the parent's times the local, in f32).
- The x87 runs at 53-bit precision: TEd's intermediate results are doubles, rounded to f32 where the code stores a float.

## Building lists (`Ted::BMDExporter::export_`)

- `building_list` from the buildings of the normal layers, `building_list_<layer name in lower case>` from each separate layer
  (`LayerExportType_Separate`; a list even when the layer is empty); off and escalation layers are not in the lists. The buildings in the
  scene's order; record version 12.
- Position (`Ted::transform_to_game_tile_space`): x = world x * 0.5, y = world y, z = extent - world z * 0.5 (extent = the entry's height
  cells * 128).
- Orientation: the world matrix's quaternion, `FUN_00474030` (Shoemake's method on TEd's `MATRIX_44`, whose element (r, c) is at r + 4 c:
  the transpose of the row-major matrix of `ted_world_matrix_f32`).
- Starting damage from `destruction_level` ({level, min 0, max levels - 1}; levels = the most destructs over the building's pieces in its
  `.cs2.parsed`): without the building's `destruct_thresholds` (`battlefield_buildings`) level / max; with them 0, 1 at max, else
  threshold[level - 1].
- `on_fire` = `burn`; `weak_point`, `ai_breachable`, `dockable`, `indestructible`, `toggleable` from the instance (defaults false, true,
  true, false, false); `start_disabled` false, `position_type` 2 (`lf_relative`), the instance's scale (1 without one; a single number
  for all three axes; TEd's own export writes 1, it has no building scale).
- `lite`: the building's position inside a `LiteBuildingZone` of a normal layer (the main list only).

Measured over the packs (1,654 tile folders, 4,063,006 buildings): keys and every flag identical; positions identical or within the
text's precision; quaternions within 1e-5 but the 6 not unit; every `building_list_<layer>` byte-identical.

## Markers

The instances of the normal layers in the scene's order, one record each, grouped by key in `MARKER_TABLE` order (docs/re/ted_export.md:
a string key hashed, a number key its own hash; a hash table from 13 slots growing to 2 n + 1). TEd writes no file without records (the
empty ones of the legacy campaign river tiles are carried by the project). The version to write is an option (the check passes the
binary's; TEd's current ones: props 9, emitters 9, lights 3, the rest 1).

| File | From | Record |
| --- | --- | --- |
| `prop_marker.markers` | `ProjectedDecalInstance`, `SIMPLE_MESH_INSTANCE`; key the model | rows: the world rotation in the binary's frame (F R^T F, F = diag(1, 1, -1)) times half the scale (a decal: its magnitude, version 5 signed; a model: F times it signed); translation (x / 2, y / 2, extent - z / 2); `is_decal`; `unknown_69` = a model named `water_plane`; seasons (decals 15), the visibility flags (decals all on); a decal's parallax, tiled and half scale (version 5: magnitudes) |
| `particle_emitter_marker.markers` | `VFXInstance`; key `vfx` | the rotation transposed, translation (x / 2, y, extent - z / 2); 6 zero bytes; autoplay, use_in_outfield, visibility, half the scale, seasons |
| `point_light_marker.markers` | `POINT_LIGHT_INSTANCE`; key the name | (x / 2, y, extent - z / 2), radius, colour, colour scale, `unknown_32` 1, animation, colour min, random offset, falloff |
| `ai_hint_polyline_marker.markers` | `AI_HINT_POLYGON_INSTANCE`; key the hint type's number | the polygon's world points (x / 2, extent - z / 2); a closed one repeats its first point |
| `ai_separator_marker.markers` | `AISeparatorInstance`; key the type (`PALT_NONE` 0, `PALT_GENERIC` 1, `PALT_FORT` 2, by name) | the points |
| `ai_hint_polyline_list_marker.markers` | `SiegeAINodeInstance` / `SiegeAIEdgeInstance` (area 21, intersection 22, wall area 26, entry 30, street 23, area connection 27, wall 28, palisade 40) | a polyline per `SIEGE_AI_POLYGON_INSTANCE` under it |

## definition.xml

`BATTLE_MAP_DEFINITION`: `bmd_type` 1, `terrain_type` 3, `base_terrain_width` / `height` = (cells + 2) * 256 (25.6 for a campaign tile,
f32, `%.6f`), `disable_outlines` false, and `climate`: TEd's preview climate when it exported, not in the project; the decompiler carries
the shipped file and the compiler takes the climate from it, else `default`. TEd's BMD XML layout: single quotes, two spaces between
attributes, a space before `/>`, CRLF.

## The logic XML files

TEd's layouts per file (CRLF, single quotes; the outline files and zones without indentation, deployment with tabs); numbers `%.6f` of the
f32, the capture point lists trimmed (`512.19342`), the facing with one decimal at least (`1.0,-0.0`).

- `go_outlines.xml`, `non_terrain_outlines.xml`: an `OUTLINE` per `GO_REGION_POLYGON_INSTANCE` / `NOGO_REGION_POLYGON_INSTANCE`, its
  world points (x / 2, extent - z / 2) on one line. Written only when there are some (no tile ships an empty one).
- `zones.xml`: per `ZONE_POLYGON_INSTANCE` a `TRANSFORMED_BATTLEFIELD_ZONE_TEMPLATE`: the template (`zone_name` ZONE_POLYGON_INSTANCE,
  the points, an empty `ENTITY_FORMATION_TEMPLATE`) and an identity `Transformation` (all 1,909 of the packs are so).
- `deployment_areas.xml`: per alliance (by id) its `deployment_area`s (the `DeploymentZonePolygonInstanceGroup`s: id, category), a
  `boundary` per polygon under it (type, points) and the `orientation`: the facing direction + 1.570796, less 6.283185 above pi (f32,
  TEd's literals: the kit's 0, 1.570796, 4.712389 are the packs' 1.570796, 3.141592, 0). The boundaries are clipped to the playable area,
  the tile less 32.5 m on every side (all 777 files of the packs keep inside it), by Sutherland-Hodgman against y >= 32.5, x <= width -
  32.5, y <= height - 32.5, x >= 32.5 in that order, an edge from the previous point to the current: the kit's tiles give the packs'
  files, 6 of 9 byte for byte (the others 2 ulps off on a cut point).
- `capture_location_list.xml`: per `CaptureLocationInstance` of the normal layers (the escalation layers' are in their BMDs): radius
  (half TEd's circle, 0 for a polygon), the flag's position, players, type (`CAPTURE_LOCATION_MAJOR` / `MINOR`), the point list (a
  circle's centre or the polygon's points), the key, the facing as (cos f, -sin f), and `building_list`: the indices (in the main list,
  `;` separated) of the buildings whose `capture_location` property is the capture location's `name` (TEd's towers and gates name the
  capture location they belong to). The kit's tiles give the binaries' links this way, the escalation BMDs' included. A circle's point is
  its `CaptureLocationPolygonInstance`'s position (the kit's sit off their capture location: (-7, 0, -3) and the like); every number of
  the point list keeps a decimal (`492.5,576.0`).
- `vegetation_exclusion.xml` (4 encampments; TEd writes it when the location has `/encampments/`, `FUN_005002d0`): the box of the
  buildings' bounds as the editor has them loaded (each building's cached world box, `FUN_00413dc0`, to tile space and padded,
  `FUN_005029d0`, then joined, `FUN_00502a50`). The collision and render models' boxes do not give the shipped ones (the editor's
  render state and the pad are not known), so the decompiler carries the file.

## Escalation BMDs (`bmd_data_escalation<n>.bin` and `.xml`)

A file per `LayerExportType_Escalation<n>` layer (n 1 to 3), written even when the layer is empty: rpfm_lib's `Bmd` (version 6 unless
the binary's is passed: 4 and 5 drop the civilian lists), built through serde_json and checked by deserialising it.

- Buildings: the building list's records as `Building` version 3 (`BBPT_LF_RELATIVE`, the transform zero, `lite` false, the other
  properties false).
- Props (`PropMarker`, version 2, or 1 for older files; the version is an option like the markers'), particle emitters
  (`ParticleEmitterMarker`): the markers' records of version 9 (the same frames). Grouped by key in `MARKER_TABLE` order, like a markers
  file, but a BMD keeps no record order: the decompiler places the groups in an insertion order that gives the file's order back (below).
  A prop's `allow_in_outfield` is the water-plane flag (the markers' `unknown_69`: TEd's flags word, bit 3); an emitter's snow and
  destruction flags are the instance's `visible_*` ones.
- Capture locations of the layer (one set), linking (by `capture_location`) into the layer's own buildings; no-go regions (`non_terrain_outlines`); zones
  (`zones_template_list`: `ZONE_POLYGON_INSTANCE`, the points, an empty formation template, an identity transform); civilian deployment
  zones.
- TEd's garbage: the PROP serialiser (`FUN_004d38e0` binary, `FUN_004d4a10` XML) reads `snow` and `destruction` into locals it never
  sets, and a model's decal fields (`FUN_00502c60`) are members its export never sets (`17479188480.0` and the like in the XML). They are
  written as 0; the check counts the bytes that differ by name.
- The XML twin (`BATTLE_MAP_DEFINITION_DATA`): the same data in TEd's XML names (`PROP` > `marker` with `decal_params_*`,
  `PARTICLE_EMITTER` > `marker` version 4, `BUILDING` with the properties as attributes, `CAPTURE_LOCATION` with `building_indices`
  repeating `index`), `%f` floats, tabs, single quotes, CRLF. Every vanilla escalation BMD has one; TDD's packs drop all BMD twins.

**Insertion order** (`marker_insertion_order`). Linear probing fills the same slots whatever the order, so the file's group order gives
each key its final slot; a key must be inserted after the keys between its home slot and its own. The table's growth re-inserts the
keys it held in their slot order, so that order is the full smaller table's, which must be reachable in turn: the search draws orders
level by level (favouring keys near their home in the smaller table), with a simulated annealing over insertion orders where that finds
none. All 759 prop and emitter lists of the packs' escalation BMDs (the Python prototype, whose dump truncates 2 lists' long keys) and
the kit's own order for western_city_b and eastern_city_b reproduce.

## civilian_deployment.bin

rpfm_lib's `CivilianDeploymentFile` (version 1): the normal layers' `CivilianDeploymentZone`s (kind = `civilian_type`, size =
`civilian_amount`, the polygon's points). Written when there are zones; 154 tiles ship it empty and 1,245 not at all, so the decompiler
carries an empty one.

## civilian_shelter.bin

rpfm_lib's `CivilianShelterFile` (version 1): the normal layers' `CivilianShelter`s, each its target and its position as (x / 2,
extent - z / 2) (rpfm's `area` min and max; the position from the world matrix, the target moved by its rotation), and a capacity:
`max_shelter_capacity`, u32::MAX without one. The kit's TEd has no such attribute (EmpireUtility knows the name). Of the packs'
24,070 shelters 91 % carry u32::MAX; the others come from CA's or TDD's own tools, so the decompiler writes the attribute when the file
has a capacity. Written when there are shelters; an empty shipped file is carried by the project. BOB writes none.
Checks: from the kit's raw tiles, the shipped files on 15 of 35 settlements (the first difference of 19 of the 20 others a capacity); from the
decompiled projects, every shipped file of 36 settlement tiles (vanilla and TDD) byte for byte.

## Stage B: BOB's Tile processor (`attila::bob_tile`, `attila::ati_dxt`)

**In the compile** (`attila::stage_b`): `compile` with `CompileContext::stage_b` adds stage B's files to the exported tile, read back
through `attila.tile_binary` (maps, documents, files): `bob_tile::textures` and `terrain_mesh::terrain_files` (but the two DDS BOB leaves
in the raw folder). It needs the kit's `raw_data` (`_settings.xml`, the linking tiles, the db tables and the buildings' raw height-map
meshes) and a model lookup (`stage_b::pack_models`: the game's packs, for the water planes). A building without its raw height-map mesh
becomes a note (BOB itself then writes no `hf_height_map.data` nor `terrain_outlines.xml`).

Against the shipped packs (`tile_decompile_check` with `WCE_COMPILE_KIT=1 WCE_COMPILE_STAGE_B=1`), the kit's raw tiles give byte-identical
textures on most tiles (20 tiles of five families: blend 16, index 15, normal 13 of 19, ground types 19 of 19; none on the two
atlantic_mountains tiles, whose kit is not the shipped version). The meshes, CHMF and outlines never match there: CA's pipeline writes terrain blocks of another type (66, a 164-byte header,
fewer vertices) and CRLF outline files. The kit's BOB is the reference for those, and the oracles match it.

BOB's own intermediates (`final_heights.dds`, `final_alpha.dds`, `tile_normal.tga`) are not inputs: BOB rebuilds them from TEd's raw files
(deleted, a fresh run writes them again, every output the same). Check: `bob_tile_check <raw tile> <BOB's working tile>` against a fresh
run (`~/wce_re/scripts/bob_tile.sh Tile <tile>`).

- **Blend and index maps** (`TOOLDATABUILDER::convert_blend_map`, `FUN_10027430`): the 16 weights as `IMAGE::convert` makes them
  (x the f32 of 1 / 65535: 514 / 65535 x 255 truncates to 1); per group the sum of its variations x 255 truncated (blend), and
  (0 w0 + 0.33333 w1 + 0.66666 w2 + w3) / sum x 255 truncated (index); group red, green, blue, alpha to R, G, B, A.
- **Ground types** (the same function): per pixel of the tile without its 128-pixel border the strongest group of the blend map (ties to
  red, green, blue, alpha) as its `ground_type_from_texture_group`, a colour of `ground_type_map.png`'s palette over it. Written by
  `IMAGE::save_raw_to_file`: L8, no mips.
- **Normal map** (`FUN_10012a00` -> `FUN_10021300`, `calculate_normal`; written as `tile_normal.tga`): the heights in metres (the
  16-bit samples x the f32 of 1 / 65535, x scale + min height), per pixel the Sobel gradients (x: 1 0 -1 / 2 0 -2 / 1 0 -1, y its
  transpose, samples clamped at the edges) / 9, (gx, gy, 1 / normal strength) normalised, each component (n + 1) x 0.5 x 255 truncated
  (R x, G y, B z, A 255). All in f32: the x87 runs at 24-bit precision here (a Direct3D device's FPU setting, most likely), unlike the
  blend compression (one pixel of terrain_rolling_hills_med/2x2/ae tells them apart).
- **`normal.dds`** (`FUN_10087420`): each pixel to (B 0, G y, R 255, A x), DXT5 like the others; none for a flat map (every pixel 127,
  127, 255: the variation's `normal_common` becomes `terrain/textures/common/flat_normal.dds`).
- **Final heights** (`final_heights.dds`, R32F, `cells x 128 + 1` square): the height map without its one-cell border, in metres as
  above, times the tile's influence (`final_alpha.dds`), TEd's `WS_SCENE_NODE_TERRAIN_EDITOR_V2::build_hf_influence_map`
  (Warscape.AssemblyKit.dll). Per cell, each side is 1 when a cell of the tile lies past it, else 0; a corner is 1 when its cell exists
  or its two sides differ. Per sample, `lerp(i, a, b)`: in the first half of the cell (`i < (k + 1) / 2`) from side a to 1,
  `t = clamp(i - 2, 0, 5000) / ((k + 0.5) / 2)`, `(1 - a) t + a`; in the second half the same from side b with `k - i`. The value is
  `v = lerp_y x lerp_x x lerp_y(lerp_x(corners above), lerp_x(corners below)) x 2.1`, the influence `(1 - 1 / powf(e, v^2)) / 0.9878448`
  (e as the f32 2.7182817). Cells overlap on their shared edges; the later cell wins.
  - **Tile links in the influence** (ToolDataBuilderDll `FUN_10013a40` calls the builder, `bob_tile::InfluenceLinks`). These links
    count: their tile set has a `linking_tile` in `_settings.xml`, and their test is `TLT_EQUALS`.
    - `links`: the links without `no_offline_blend` (sea links always).
    - `extra`: the sea links, plus the links to the tile's own set on a tile that tiles with itself (`FUN_10016250`). Such a tile is
      1 x 1 with exactly two blending non-sea links on opposite sides, and both their linking tiles start with its location.
    - Link points are inverted to rows down: `(x, height - 1 - y)`.
    - A point of `links` outside the tile, or on its first row or column (BOB tests `< 1`), opens the side of the cell it touches.
    - With `extra` points, BOB builds a second map without `links`. Every side starts at 0. The extra points set the sides and corners
      they touch, and then these rules apply:
      - a corner whose two sides are 1 is 1;
      - left, up and up-right set gives right (and the mirror);
      - an inner side next to a corner of 1 is 1.

      The influence is the larger of the two maps.
    - The final heights and `final_alpha.dds` use the full influence. The mesh's vertex alpha uses the one built without `links`
      (BOB's mesh pass passes false).
  - **The link blend** (`FUN_10015fd0`, after the influence, before the meshes; `attila::tile_links`). It runs on links with a linking
    tile, `TLT_EQUALS` and no `no_offline_blend`, sea links first. A tile that tiles with itself goes first to
    `apply_straight_self_tiling` (`FUN_10016410`, `tile_links::straight_self_tiling`); when that applies, nothing else is blended.
    - **Straight self tiling.** The two blending links must lie on opposite sides. Count the non-sea `TLT_EQUALS` links (with
      `no_offline_blend` too) and note any sea one. The source is the tile's own field when both links' linking tiles end with its
      variation's location.
    - For each column i (links left and right) or row i (above and below): t = `clamp(i x (1 / blend), 0, 1)` (x87, rounded to f32),
      and the line eases into its mirror:
      - left and right, two links and no sea: `(1 - t) c[j][i] + c[j][size - i] t` from a copy of the source, then every row
        averaged with its mirror row from a copy of the result;
      - left and right otherwise: `f[j][size - i] t + (1 - t) s[j][i]`, on the live field;
      - above and below: with two links in all (two such, no sea), first each row averaged with its mirror column into both; then
        `(1 - t) s[i][j] + f[size - i][j] t`.
    - Exact: river_shallow/1x1_blend/aa and roads/1x1_straight/aa (two links), sea_coast/1x1/1x1_aa (sea links). No vanilla tile
      links above and below, so that branch is unchecked.
    - For each link, the rotations 0 to 3 (`FUN_10015610`):
      - rotate the link's `base_x`, `base_y` in the linking tile's size (`TILE_MAP::rotate_in_tile_space`: (x, y), (h-1-y, x),
        (w-1-x, h-1-y), (y, w-1-x));
      - if a link target is next to the link point, skip unless a target is at (link x + rx, link y - ry);
      - the cell is the rotated base plus the inverted link point, and must lie in the tile;
      - load the linking tile's `final_heights.dds` (`height_map_0` when it is the tile itself; png first, / 65535), turned by the
        rotation.
    - The region (`FUN_100148a0`): for each side of the cell the inverted link point lies past, two triangles over a `blend_size`
      strip along that side, weight 1 on the edge and 0 inside (or the 4-point `blend_quad`). Before the right or bottom strip, the
      cell's corner moves back by `max((blend / 128 - 1) x 128, 0)`.
    - Every whole sample of the region's box widened by 1 gets a weight from the first triangle that contains it (`FUN_10014520`):
      the three edge signs agree, then barycentric weights (`FUN_100140b0`: areas from 3D cross products, square roots and products
      in double, the inverse area rounded to f32) all within [-0.0001, 1.0001].
    - It then becomes `(1 - w) h + L w`, where L is the linking field at `((x - x0) k mod W, (y - y0) k mod H)` (u32 arithmetic,
      `k = 128 / raw_data_tri_density`).
  - Byte for byte, final heights and meshes:
    - terrain_rolling_hills_med/2x2/ae;
    - river_start_shallow/2x2_small_bl/aa: its river link opens the influence; the blend gate fails;
    - sea_coast/2x2_bt_inner/2x2_aa: sea and sea_coast links, both maps, two blends.
- **`hf_height_map.data`** (`FUN_10089b80`): not the final heights but the terrain mesh (below) rasterised ("Rasterize final
  heightmap", `FUN_1001bf20`), the buildings' height meshes raised into it (`FUN_1008a700` -> `WARSCAPE::rasterise_max_heights`;
  "Height map mesh file ... is missing" when a `.cs2` lacks), written by `COMPRESSED_HEIGHT_MAP::convert` (Warscape.AssemblyKit.dll
  0x104ac240): CHMF 5, the field's min and max in metres, each sample `(h - min) / (max - min) x 65535` truncated (SSE), one region,
  the encoder of `wce_formats::chmf`. The rasteriser (`terrain_mesh::rasterise`): a field of zeros the final heights' size; per
  triangle (a, b, c) in order, the samples of its box in whole metres (truncated, widened by one below) whose barycentric weights are
  all within [-0.0001, 1.0001] get `(c.h w + b.h v) + a.h u` (`v = (d20 d11 - d21 d01) / det`, `w = (d21 d00 - d20 d01) / det`,
  `u = (1 - v) - w`, all f32 as BOB's SSE orders them) at row `size - 1 - z`. Byte for byte on terrain_rolling_hills_med/2x2/ae
  (no building stamps; BOB's min of -7e-14 included) and farm_western/1x1/aa (31 stamps).
- **Building stamps** (BOB_Tile `FUN_1000bb10` builds the list, ToolDataBuilderDll `FUN_1008a700` stamps it): every
  `BUILDING_INSTANCE` of tile.ted (document order, any layer) whose `battlefield_buildings` row has `height_map_mesh` 1 (23 keys:
  the global grounds, ruins, display walls, a bridge, a swamp), its mesh from `models_building.cs2_file` under the kit's `raw_data`
  (any case). The matrix is TEd's world matrix (`QTU::TedEntity::world_transform`, f32) with its x and z rows halved. The mesh
  (`FUN_1008a2f0`): the CS2's meshes with a string attribute starting `height_map_mesh` (`class_rigidINFO height_map_mesh01`), moved
  by their scene node (identity in the vanilla grounds; the ruins' nodes are translated), renumbered into one list
  (`wce_formats::cas2`, `terrain_mesh::HeightMesh`). `WARSCAPE::rasterise_max_heights` (`terrain_mesh::rasterise_max_heights`, SSE
  f32): per triangle moved by the matrix, the samples of its truncated box widened by one (clamped to the field less its last row
  and column; field row z, not flipped) inside it by the crossing rule over (a c), (b a), (c b) take the height interpolated by the
  sub-triangle areas (`|cross| / 2 / area`) when it is not below theirs.
  - **Without the kit's tables** (`terrain_mesh::building_stamps`): the flag of a key no `raw_data/db/battlefield_buildings.xml` has
    comes from the packs' `battlefield_buildings_tables` (`height_map_mesh`, a mod's rows first). The packs lack `cs2_file`, and no pack
    file holds the height-map meshes (a `.cs2.parsed` keeps only `collision3d`: the grounds' is the same size, `ruin_floor_1`'s is not,
    29 against 68 faces), so a key without a `models_building.xml` row takes `<key>.cs2` (any case) from under a `raw_data`'s `art`, the
    projects' (the art resources' working tree) first, the first with a height-map mesh (the Attila kit has copies, `bridge_stone_1` in
    `bridges` and `global/bridges`). All 41 keys of the Attila and Thrones kits are named so. hornburg's `hf_height_map.data` is BOB's
    either way; generic_northmen_port/small (323 stamps), pyramids/8x8_aa (80) and osgiliath_small_08 (1647) the same with and without
    the tables. TDD's packs flag `hd_gate_entrance`, which no kit row and no CS2 has: left out with a note, as BOB leaves it.
- **Terrain mesh** (`TILE_RAW_DATA::build_base_mesh`, `FUN_10019750`; `attila::terrain_mesh`): the surface of `mesh.rigid_model_v2`
  and the CHMF's source.
  - A vertex per final-heights sample: x, z in metres from the near corner, the height of the field's row `size - 1 - z`, the normal
    `calculate_normal` there (the normal map's Sobel, f32). BOB's vertex is also written with the final alpha (the RMV2's w).
  - A flag per vertex: 0 (locked) near the edge, where the cell of x - 1, x + 1, z - 1 or z + 1 (rounded down) is off the tile: the
    border, and the column and row next to the far edges (BOB's asymmetry); and every 16th sample both ways; and where
    `protection_map.dds` (TEd's painted R32F, `cells x 128` square) is above 0.5, vertex (x, z) reading its row z - 1. 2 (free)
    elsewhere. (3: the fringe's top row, which only moves along the edge; 1 and 4 are campaign flags.)
  - The grid: per square, row by row, (x, z) (x, z + 1) (x + 1, z) and (x, z + 1) (x + 1, z + 1) (x + 1, z).
  - `TRIANGLE_MERGER` (the tweaker `terrain_enable_triangle_merge`, default on; `FUN_10003140`): passes 1 ..= 50 (max(trunc(120 /
    6), 50)) of a longest edge of pass x 2.4 m; after 4 passes in a row without a change it skips 10. Each pass rebuilds per vertex its
    triangles, then tries every vertex in index order: a free vertex may go when each neighbour's normal is within the angle
    (|n . n'| >= cos of `_settings.xml`'s `triangle_decimation_angle_factors0`, 20 degrees: degrees x 3.1415925 x f32(1 / 180),
    `fcos`) and its height within 3 m; its targets are the neighbours (per triangle, in corner order, repeats kept) for which every
    remapped triangle keeps its locked corners (a triangle collapsing onto a free target must have no corner below 2), is not thin
    (the sine of its angle at the first corner, in the ground plane, >= 0.1), has no edge over the pass's length and is not turned
    over (`(c.z - a.z)(b.x - a.x) - (b.z - a.z)(c.x - a.x) <= 0`); the first target not free wins, else the nearest (MSVC's
    insertion sort, stable; an introsort past 32 candidates, not ported). The collapse appends the vertex's triangles to the target's,
    renames it, zeroes the degenerate ones.
  - The fringe (`FUN_10017120`, `terrain_mesh::add_fringe`; before the merger): per edge (z = 0, z = max, x = 0, x = max) the edge's
    vertices again 10 m lower (BOB's vertex +0x78 = 1), then per square two upright triangles into the grid list (top t, bottom b:
    z = 0 (t i, t i+1, b i) (t i+1, b i+1, b i); z = max (t i+1, t i, b i) (t i+1, b i, b i+1); x = 0 (t j, b j, t j+1)
    (t j+1, b j, b j+1); x = max (t j, t j+1, b j) (t j+1, b j+1, b j)). The tops are the surface's vertices (locked); a bottom's
    flag is 1 at the corners and where x and z are multiples of 16, else 4 (moves only into a 4 or a 1): the bottom row decimates
    along the edge. The thin test measures upright triangles in their own plane, the height step does not apply to flags 1 and 4.
  - `mesh.rigid_model_v2` (`terrain_mesh::rmv2`): the merged list (surface then fringe, in order) cut into blocks by the
    `MESH_SPLITTER` (`FUN_10004970`): a block takes triangles until it holds 65,000 vertices or more, and the triangle that filled
    it starts the next block again (its loop only advances while there is room); a block's vertices numbered by first use (the
    vertex list cleaner), each f16 x, height, z, alpha (rounded to nearest; the alpha of the influence's row z, unflipped, where
    the height is row `size - 1 - z`: BOB's), u16 indices. Header: `RMV2` 6, 1 LOD, zero skeleton name; the LOD's block count,
    vertex and index bytes, offset 0xa0, distance 70; per block its type 0x61, size, header 0xa8, vertex count, index offset and
    count, the whole mesh's f32 bounds, `rigid_default` (BOB leaves the rest of its 32 bytes uninitialised), `TerrainBase<k>`, 32
    zeros, the tile's metres x and z, samples per row, 1, 16, the block's count of surface indices; then its vertices, indices.
  - `outfield_mesh.rigid_model_v2`: the same from the same final heights with a grid of 16 (near-edge band 16, the "every n-th
    sample" lock and the fringe's kept bottoms at multiples of 2048), built first (`process_tile_internal`).
  - Exact against fresh BOB, the uninitialised name tails masked: terrain_rolling_hills_med/1x1/aa and /2x2/ae, farm_western/1x1/aa
    (all three terrain files) and western_city_b/small (both meshes, 8 blocks, 9.4 MB; BOB writes no CHMF there: two display walls'
    meshes are missing from the kit). Entry point `terrain_mesh::terrain_files` (the kit's `raw_data` for the linking tiles,
    `building_stamps` and `decimation_angle` from the kit, a model resolver for the water planes); check
    `terrain_mesh_check <raw tile> <BOB's working tile> <kit raw_data>` (it resolves models from the game's packs).
- **Masked and large tiles** (`terrain_mesh::Grid`).
  - **The tile size** is the variation's `raw_data_tri_density` T: samples per subtile (128; the kit's mountains 32, all masked).
    - The height map has a border of one subtile (T samples), and the final heights are `cells x T + 1` square.
    - Vertices are in metres: `sample x f32(128 / T)`.
    - The outfield's step is `1 << ((T == 128) + 3)`: 16, or 8.
    - The CHMF's spacing is `128 / T`. The rasteriser walks whole metres and writes sample `trunc(m / (128 / T))` (row: `trunc((h -
      z) - 1)` on the x87); several metres share a sample and the last one wins.
    - The water planes' samples are scaled the same way.
    - Tile links and self tiling use T as their tile size.
    - The protection map stays 128 per subtile, and BOB indexes it by sample.
  - **The mask** (`mask='0011…'`, subtiles row by row from the bottom; `TILE::subtile_masked_valid` rejects anything outside the
    tile first):
    - The influence (`FUN_104bdde0`): an invalid subtile writes nothing, and sides and corners come from the neighbours' validity.
    - Flags: a vertex is locked when the subtile of `floor((x ± s) / T)` or `floor((z ± s) / T)` is invalid, then (masked) when that
      of `(x ± s) / T` or `(z ± s) / T` (truncated) is. The step is at most T.
    - Squares: one is left out when its corner (x, z)'s subtile (metres / 128, truncated) is invalid, and (x + s, z)'s is too in the
      same subtile column, or (x, z + s)'s is, in the same column (both clamped to the last subtile).
    - The fringe (`FUN_10017120`): per valid subtile (rows from the bottom, x inner), per side (left, right, below, above) whose
      neighbour is invalid, its T + 1 vertices each pushed again:
      - BOB pushes the grid vertex's pointer twice, so the top is a second index of the same vertex, flag 3;
      - then a copy 10 m lower, flag 0.

      Triangles per step: left (t j, t i, b i) (t j, b i, b j); right (t i, t j, b i) (b i, t j, b j); below (t j, b i, t i) (t j,
      b j, b i); above (t j, t i, b i) (b j, t j, b i). The duplicated tops stay apart in the RMV2 (2,080 identical vertices on
      river/4x4_y_l1_r0_b3).
    - The outline filter reads the mask with the field's y (rows from the top) and the entry's size; with T < 128 its 1 / 256 no
      longer matches the subtiles.
  - Exact: river/4x4_y_l1_r0_b3/aa (masked, T 128, a river and links) and atlantic_mountains/small_round/aa (masked, T 32), in every
    terrain file, the final heights and alpha too.
- **The river** (`FUN_1001c610`; `attila::river`): the meshes' last block, type 90 (Rome 2's: type 48, below).
  - **Reading the splines** (`FUN_10011a20`): `river_spline0.xml`, `river_spline1.xml`, … up to the first missing file (the
    unnumbered `river_spline.xml` is not read).
    - Each `SPLINE` is a segment: POINT0..3, and at each end (POINT0 and POINT3) `foam_amount`, `alpha_fade`, `flow_speed` and
      `width`.
    - Numbers go through `CA::UniString::parse(float &)` (CALibs, `river::ca_parse_f32`). It works in f32: integer digits as
      `v x 10 + d`, each fraction digit `d x s + v` with s multiplied by 0.1 per digit, the exponent by repeated multiplies. It is not
      correctly rounded: 100.731 comes out an ulp below `strtof`, and that shifts the river's total length.
    - z becomes `((-((z + 128) - half)) + half) - 128`, with half = `(height + 2) x 128 / 2`.
  - **The spline** (`UTILITYDLL::SEGMENTED_SPLINE_3`, cubic Béziers, f32 SSE):
    - Basis rows (`FUN_106975d0`): (-1, 3, -3, 1), (3, -6, 3, 0), (-3, 3, 0, 0), (1, 0, 0, 0). Point j's weight is
      `((t^3 r0 + t^2 r1) + t r2) + r3`; the sum is `((P0 w0 + P1 w1) + P2 w2) + P3 w3`. The tangent uses (3t^2, 2t, 1, 0); t^3 is
      `(t t) t`.
    - A repeated end point becomes the midpoint of its neighbours.
    - A segment's length (`FUN_1037acb0`): sqrtss of the tangent summed for t = 0, 1/1000, … while below 1 (t accumulated in f32),
      times the step. Totals and starts are accumulated.
    - `find(u)`: the first segment whose share (length / total) holds u. The segment's own parameter is `(u total - start) / length`.
  - **Sampling** (`optimise_spline`, density 20, tolerance 0.02):
    - n = `floor(total x 20 + 0.5)` (x87, rounding down). Points k / (n - 1) are computed on the x87.
    - Starting from [0], keep (i - 1) / (n - 1) where the unit direction from the last kept point to point `last` and the one from
      i - 1 to i have a dot below 0.98. Then push 1.
    - Merge in 0, 1/8, …, 6/8 (7 values), sort, and `std::unique` without the erase: the tail keeps its values, so with 0 in both
      lists the last sample, 1, comes twice.
  - **Tessellation** (Warscape `WS_SCENE_NODE_DYNAMIC::tesselate_river_spline`):
    - Per sample u: the segment's parameter, clamped to [0, 1], lerps `(e1 - e0) c + e0` of alpha, width, flow (and foam, not
      written).
    - Five vertices across, b / 4 on the x87. The offset is `s = (hw - -hw) c + -hw` along the tangent's ground direction normalised,
      turned left (x + s dz, z - s dx).
    - Vertex: x, y, z, flow, c x width, u x total, alpha, c.
    - The editor's own rivers (`wce_river_height` or `wce_river_shader` on their `SplineRiverInstance`, `river::editor_rivers`; the
      export's compile keeps both, `project_files::to_ted_for_compile`): the last value is
      2 + the foam (0 to 1) instead of c (`river::MARKED_FOAM_BASE`, `tessellate_marked`), for the editor's river shader
      (docs/re/water.md); the game's shader never reads c. The Assembly Kit's rivers keep BOB's bytes. A decompile reads the
      foam back and marks the river again.
    - Triangles per square: (next c, this c, next c + 1) and (this c, this c + 1, next c + 1).
  - **The block**: vertices numbered by first use, 8 f32 each.
    - Header: 0x5a, size, 0x50, vertex count, index offset, index count.
    - The river's bounds, y fixed at -0.1 / 0.1 (`FUN_100228f0`).
    - `rigid_default` in 32 bytes (tail uninitialised).
    - The LOD header's block count and byte totals include it.
  - **Rome 2's block** (`conventions::RiverFormat`; no Rome 2 BOB, read from its packs' 283 blocks): type 48, the same header, rows
    and triangles (the samples at 0, 1/8 .. 6/8 and the kept turns are there); the vertex x, y, z, flow, c, u (0 to 1 along), alpha,
    and the foam (0.1 nearly everywhere, TEd's default; ASSUMPTION: lerped as the other values).
  - **A decompiled tile's rivers** (`stage_b::stage_b_files`): the stage's fingerprints hold `ground`, the terrain's inputs without the
    rivers. When only the rivers changed, the carried meshes are kept with their river block made again in the game's format
    (`river::with_river_block`: the other blocks as they were, the LOD header's counts and byte totals adjusted), the variation keeps
    the database's height range, and `hf_water_map.data` is made again. Rome 2's meshes are not the port's format (its terrain blocks
    are type 0x42, 16-byte vertices), so a river edit keeps the game's terrain. Checked with `tile_workflow_check`
    (`WCE_WORKFLOW_RIVER=1`) on Rome 2's and Attila's river tiles: the meshes the same but their river block.
- **`hf_water_map.data`** (`FUN_10089b80`): written only when there is a river or a water plane (BOB deletes it otherwise).
  - The field (the final heights' size) starts at -1000.
  - The river's triangles are rasterised into it as the terrain's are (row `size - 1 - z`).
  - Then the water planes (`TOOLDATABUILDER::rasterized_water_planes`, `FUN_10088960`; `river::rasterise_water_planes`) overwrite it:
    - Every `SIMPLE_MESH_INSTANCE` of tile.ted (BOB_Tile collects them all, key and world matrix) is a plane. The scale is applied as
      rotation x scale: an assumption, since the vanilla planes are not rotated.
    - Its model comes from BOB's VFS: the game's packs, e.g. `rigidmodels/buildings/water_plane/water_plane.rigid_model_v2` in
      models2.pack.
    - In the model: the first LOD's first block, which must be type 83 (else BOB stops); the pivot at block + 0x4b4 before version 6,
      + 0x274 after; 12-byte vertices whose first 8 bytes are f16 x, y, z, w; u16 indices.
    - Per row of the matrix, `t = ((m0 px + m1 py) + m2 pz) + m3`. A vertex row is `((r0 x + r1 y) + r2 z) + t w`; x and z are
      halved.
    - Per triangle (idx1, idx2, idx0 as a, b, c), every whole (x, z) of the truncated box widened by one that passes the crossing
      rule over (c, b), (a, c), (b, a) gets `(a.y ua + b.y ub) + c.y ((1 - ua) - ub)` on the x87. The weights are areas from 3D
      cross products (y = 0) and fsqrt; ua is rounded to f32. The value is stored at row z, unflipped.
  - CHMF as the heights.
  - Exact on river_start_shallow/2x2_small_bl/aa (one 50x plane over the river) and river/2x2_lt_tr/aa (the river alone).
- **`tile.agf`** (BOB's "Create tile agf"; `bob_tile::tile_agf`): `##<folder>`; `#all` (entities and files, sorted together);
  `#entities` only when the tile has buildings (`battle/buildings/<key>` per building key of tile.ted, sorted); `#files` (the nine
  outputs the Tile processor declares, BOB_Tile `FUN_100095b0`, written or not: blend, ground_types, hf_height_map, hf_water_map,
  index, mesh, normal, outfield_mesh, terrain_outlines; and `mesh<x>x<y>.rigid_model_v2` per cell but 0x0, sorted); each section
  closed by a blank line, `#files` by two; then per file `##<file>:<file>` and two blank lines. The folder is the entry's location
  and the variation, with `/`. Byte for byte on 4 tiles.
- **`terrain_outlines.xml`** (`FUN_10088790` -> `FUN_100877d0` -> EmpireUtility `no_go_outlines_from_heights`;
  `attila::terrain_outlines`): not `nogo.png` (its writer, `FUN_1002a1a0`, is another action), the steep areas of the final heights:
  - No-go samples (`HEIGHTFIELD_OUTLINE_DATA_PROVIDER`, `FUN_10037df0` / `FUN_10a82a10`): the normal by central differences (the
    sample itself past the edges) at 2 units per sample (the tile database's `unit_scale`, whatever the sample density), no-go where
    its upright part is below sin(90 - 30) degrees (`MAXIMUM_PASSABLE_SLOPE_ANGLE_DEGREES`, a tweaker of default 30; `fsin`), f32.
  - Blurred (`BLUR_OUTLINE_DATA_PROVIDER::blur(3, 0.1)`): a separable triangle kernel (3 - |i|) / 3 x 1 / 3 across then down,
    clamped, set above 0.1.
  - Traced (`OUTLINE_CALCULATOR::compute_outlines`): row by row, an unmarked set cell starting an outline (2 x 2 case 1, or 9 with
    its upper left cell traced) not inside an outline found before is walked by the marching squares table (EmpireUtility
    0x10df6980: move, three edge points, the cells marked with the outline's number; saddles 6 and 9 by the previous step), the
    points merged when in line (`add_point`), until it closes or w h / 4 steps; kept when wider or taller than 6 cells.
  - Simplified (`OUTLINE_SIMPLIFIER::simplify`, in units of 2 per cell): 3 passes at error 0.99 lookahead 10; 1 at 3.0 growing the
    area only; 1 at 1.0. Per outline (not left unchanged by a pass of the same call), from each kept point the target among the next
    `lookahead` (from two ahead, the last point never) whose skipped points lie within the error of the shortcut (point to segment)
    and on an allowed side, with the least error (ties to the later), taken when `is_valid_outline`: the shortcut crosses no kept
    segment, no edge of the outline from the target on, no edge of an outline whose box it touches (Cyrus-Beck), crossings measured
    along the edge (`LINE_2::intersects` with the edge as the line: an end of the edge is no crossing).
  - Written (`EMPIRE_OUTLINE_LIST::save_to_xml`): `<OUTLINE_LIST>\n`, per outline `<OUTLINE>\n`, `<position x='%f' y='%f'/>` per point
    (x, rows - y, in samples), `</OUTLINE>\n`; `</OUTLINE_LIST>\n`.
  - **Go outlines** (ToolDataBuilderDll `FUN_100877d0`; `terrain_outlines::cut_go_outlines`):
    - BOB reads the tile's `go_outlines.xml` through its VFS: TEd's export, or the packs' copy (tiles4.pack for the kit's
      settlements). In the round trip it is stage A's (`compile::go_outlines`, each `%.6f` read back by CA's parser).
    - Each point goes into the field's space by the inverse of the output transform: (2 x, -2 y + 2 h), with h the rows.
    - EmpireUtility `FUN_100c0eb0` (a TBB `TBB_HEIGHTFIELD_OUTLINE_RASTERISE` per outline) then clears the no-go samples inside it,
      before the blur:
      - The outline's box is clipped to (0, 0)-((w - 1) 2, (h - 1) 2), and the samples are `[floor(min / 2), floor(max / 2))` both
        ways (round-down `fistp`).
      - The rows are cut into TBB chunks of 64 from the first row. In each chunk, y = rows into the chunk x 2 + the first row's y,
        then + 2 per row; x starts at the first column's and goes + 2 per column; all f32.
      - Inside test (`FUN_10a81810`): crossings over the edges (first, last), (first, second), …. An edge counts when y lies in
        [low, high) and the point is left of it.
  - **The subtile filter** (`FUN_100886f0`): after simplifying, an outline stays only when every point's subtile,
    `(int)(x x f32(1 / 256))`, passes `subtile_masked_valid`. That means inside the tile, and in the mask on a masked tile (read
    with the field's y, as BOB does: see "Unverified in stage B"). So outlines touching the right or bottom edge (2 (w - 1)) are
    dropped.
  - Byte for byte on dense_forest_rugged/8x8/ac (28 outlines), sea_coast/2x2_bt_inner/2x2_aa,
    settlement_nordic_cities/nordic_city_c/minor (three go regions, two edge outlines dropped) and the gentle tiles (empty).
- `ground_type_map.PNG` (upper case) is BOB's too (Windows); the project carries such a file as is, stage B reads it.
- **DDS** (`write_dds_ATI_compressor`): levels down to log2 of the larger side truncated (8 for 384), each the 2 x 2 box of the one above
  ((sum + 2) >> 2, the last row and column clamped); header flags 0xa1007, the first level's size, caps 0x401008.
- **ATI's DXT5 compressor** (`ATI_TC_ConvertTexture`, statically linked; `ati_dxt`): the 2008 ATI_Compress, ported from AMD
  Compressonator's legacy codec and corrected where the 2008 binary differs:
  - the colour part runs on the x87 under `/fp:precise` (each expression in double, rounded to float where stored);
  - its ramp searches are SSE2 (`FUN_101e5940`, `FUN_101e54a0`): the nearest ramp point by `cvtps2dq` (ties to even) clamped to the
    ends, the errors in four lanes summed (l0 + l2) + (l1 + l3), no early exit; the colour index vector the same way;
  - the alpha part is single float operations (the x87's stored results are the f32 ones);
  - a float endpoint becomes a byte through int (`(BYTE)256.0f` = 0: an all-255 alpha block is written 0, 255).
- Measured: blend, index, normal and ground types byte for byte on farm_western/1x1/aa, terrain_rolling_hills_med/1x1/aa and /2x2/ae
  (40 m of relief), blend, index and ground types on western_city_b/small (BOB stops before its normal map: the kit lacks its buildings'
  height-map meshes), but 2 colour blocks of western_city_b/small's index (of 133,000): the 2008 refinement reads, for the padding of
  a 4-colour group, error and colour slots it never writes (its stack), so a stale NaN can stop a refinement pass in rare blocks.

### Unverified in stage B (ported from the RE, no oracle yet)

These paths follow the decompiled code but no BOB run has exercised them; check them when a tile that uses them turns up.

- **Straight self tiling, links above and below** (`tile_links::straight_self_tiling`, the vertical branch): no vanilla 1 x 1 linking
  tile links that way. The left-and-right branches are exact on river_shallow/1x1_blend, roads/1x1_straight and sea_coast/1x1.
- **Straight self tiling from another tile's heights**: when the links' linking tiles don't end with the tile's own variation, BOB
  loads the first one's `final_heights` instead of the tile's own field. Not seen in the kit.
- **Water plane scale order**: the instance's `scale` is applied as rotation x scale (`compile::instances`). TEd's `world_transform`
  for scaled entities was not reverse-engineered; the vanilla planes are unrotated, where the order doesn't matter.
- **Water plane models of RMV2 version 6+** (pivot at block + 0x274): only the version-5 `water_plane.rigid_model_v2` was tried. A
  plane whose first block isn't type 83 makes BOB stop the remaining planes; we do the same, untested.
- **Link blend with a 4-point `blend_quad`**: no vanilla link has one.
- **Link blend with `height_map_0`** (a linking tile that is the tile itself, outside self tiling): the PNG path, / 65535, untested.
- **The DXT5 residual**: a few blocks in 10^5 differ (5 on dense_forest_rugged/8x8/ac, 3 on river/4x4_y_l1_r0_b3, 2 of
  western_city_b/small's index). BOB is deterministic (two runs, same bytes); the port gives the same blocks in double or in float
  (x87 precision is not the cause); the blocks are ordinary gradients that BOB fits slightly worse (squared error 232 against 230 on
  river/4x4 block (304, 304)). So the codec's search starts from state left on the stack by an earlier block (uninitialised arrays,
  the stale NaN above); modelling it needs that leak found in the compressor's code.
- **Masked tiles in the link blend**: `FUN_10015610` skips a link whose cell fails `subtile_masked_valid(x, h - y - 1)`; ported, but
  the masked oracle's links all fall in valid cells.
- **Go outline chunks**: TBB cuts the rows into chunks of `max(rows / ((threads x 5 + 5) x 4), 64)` rounded down to 64, and each chunk
  restarts the f32 y accumulation. We assume 64 (any thread count up to dozens on a tile this size); with no worker threads BOB runs
  the range in one piece.
- **Go outline space**: the field's origin (0, 0), spacing 2 and bounds ((w - 1) 2, (h - 1) 2) come from `FUN_1000b360` and the output
  transform; the provider's own bounds accessors were not decompiled. Exact on the one go-region oracle.
- **Mask orientation in the outline filter**: BOB passes the field's y (rows from the top) to `subtile_masked_valid`, whose rows count
  from the bottom; we do the same. The masked oracle's mask (0011 1111 1111 0011) is symmetric top to bottom, so the orientation is
  unchecked.
- **Building stamps at density 32**: `rasterise_max_heights` writes by the stamp matrix's metres; whether BOB scales them to the
  32-per-subtile samples was not checked (no mountain tile has stamps in the oracle set).
- **Rivers, water planes and tile links at density 32**: scaled by the RE (`128 / T`), but the density-32 oracle has none.
- **Unmasked tiles with density other than 128**: none in the kit. The unmasked fringe keeps its sample-index modulus.
- **`optimise_spline` edge cases**: degenerate segments (repeated control points) and splines of 3 samples or fewer; the vanilla
  rivers have neither.

## Stage C: BOB's Vegetation processor (`attila::stage_c`)

`stage_c::stage_c_documents` runs the vegetation port (`wce_tile::vegetation`, docs/re/vegetation.md) on the project's model: its
tile.ted and entry are written as TEd text and read back by `wce_tile`'s readers (`TedScene`, `TileEntry`), so the generator sees what
BOB reads; the height and blend maps come from the model (`vegetation::tile_inputs_from`). The kit gives the parameters
(`working_data/BattleTerrain/vegetation`, `max_grass.xml`), the tile database's `_settings.xml` (the links that blend) and, through the
packs (`stage_b::PackIndex`), whether a tree model exists. Campaign tiles get none (BOB's processor makes nothing for them).

Per generation category, in the parameters' order and named as they name it (`ROME_Atlantic`, `default`, `outfield_tents` ...):

- **`<category>.tree_list.bin`** (version 3): the generated trees and the static ones (`VEGETATION_INSTANCE`s inside an exclusion polygon,
  converted per climate). The models in the order of BOB's tree map (`FUN_10044a10`): a chained hash table of 4 bucket lists, the key
  hashed from its last byte back (each signed byte shifted 0, 8, 16, 24, 0 ... bits, xored into 0xf73a51c9), appended to its bucket;
  before an insert that would pass one entry per bucket the table grows to 2 n + 1 (`FUN_10044660`, the entries moved bucket by bucket
  in order). Keys go in in path order (the list's MSVC sort); written bucket by bucket. An empty category's list is not written
  (`FUN_10033450`; BOB's rule `DeleteEmptyClimateTreeLists` then deletes a stale one).
- **`<category>_procedural_bmd_data.bin`** and its XML twin: a `BATTLE_MAP_DEFINITION_DATA` v6 with one empty capture location list, the
  generated props and decals (`PROPS`, marker v2) and VFX (`PARTICLE_EMITTERS`, v4), each grouped by key in `MARKER_TABLE` order (the
  table of TEd's markers files, `compile::marker_table_order`). The binary's flag bytes are not the twin's booleans: every prop has
  `decal_tiled` 64 (a decal 0), `is_fauna` 0, `snow` 0 and `destruction` 8, where the twin says tiled (props), not fauna, snow and
  destruction. A prop's `decal_parallax` and `decal_scale` are BOB's stack (pointers): written 0, masked by the check. A decal's matrix
  is BOB's full 4 x 4 product, scale times rotation times translation with every zero term summed in (`generate::decal_matrix`), which
  decides the sign of its zeros; its last column is written 0, 0, 0, 1.
- **`default.grass_list.bin`** (version 1): the keys in the tree map's order, positions as BOB's f16 (to nearest, ties toward zero).

Check: `stage_c_check -- <game> <oracle working_data> [filter]` against fresh BOB (`~/wce_re/scripts/bob_veg.sh`). On the 13 oracle
tiles every file is byte for byte but two kinds: the 1 x 1 tiles' grass, where BOB under Wine is off on an f32 tie (the packs agree with
us: 8 of 8 1 x 1 grass lists), and the ROME_Med files of three oracles made with the props test file (`WCE_VEG_PARAMS` with that file:
the tree lists byte for byte, the BMDs too with the props' stack fields masked).

## Carried outputs (`attila::carry`)

A decompiled project only approximates BOB's inputs (the heights from the CHMF, the blend map from the DDS, no river splines or
vegetation seeds), so BOB's outputs made from it are not the shipped ones. The decompiler therefore carries them in the project, with
fingerprints (FNV-1a over what each group is made from, `fingerprints.txt`), and the compile writes a group back as it is while its
fingerprint is unchanged, and makes it otherwise (noted). A group the binary had no file of stays without one while unchanged.

| Folder | Group | Files | Made from |
| --- | --- | --- | --- |
| `decompiled_terrain/` | textures | `blend.dds`, `index.dds`, `ground_types.dds` | the entry, the blend and ground type maps |
| | terrain | `normal.dds`, `tile.agf`, the two meshes, `hf_height_map.data`, `terrain_outlines.xml` | the entry, the other maps, the buildings, the go outlines, the rivers |
| | water | `hf_water_map.data` | the entry, the rivers, the simple meshes (the water planes) |
| `decompiled_vegetation/` | trees | `*.tree_list.bin`, the older `*.tree_list` | the entry, heights, blend map, seeds, exclusion polygons, the static trees |
| | procedural | `*_procedural_bmd_data.*`, the per-climate `*particle_emitter_marker.markers` | the same without the static trees |
| | grass | `*.grass_list.bin`, `*.grass_list` | the entry, heights, blend map, grass seed |

A made group drops the packs' older files of its kind (BOB writes none). Campaign tiles' vegetation is always carried. Files the decompiler
carries that no stage makes go out as they are (`compile::carried_into_export`): `vegetation_exclusion.xml`, empty civilian files and
markers, legacy building lists, `sound_emitter_list.xml`, `tree_random_seed.xml`, `loading_screen_radar.jpg`. A decompiled project that
carries no `definition.xml` came from a binary without one (campaign tiles), and the compile writes none.

The sea and lake tiles have no blend map of their own: their variation names a common 32 x 32 one. Such a tile gets no
`ground_types.dds` (they ship none), and the vegetation generator can't read it: its carried vegetation files are written as they were,
noted.

Measured with `tile_decompile_check` (`WCE_COMPILE_STAGE_B=1 WCE_COMPILE_STAGE_C=1 WCE_COMPILE_MISSING=1`) on 34 tiles of farms,
settlements, rivers, sea coasts, encampments and campaign tiles: every file of the binary is compiled, none is added, and every stage-B
and stage-C file is byte for byte. `WCE_STAGE_B_REGEN=1` / `WCE_STAGE_C_REGEN=1` drop the fingerprints (as after an edit): the
regenerated source list's trees come back from the decompiled instances within 1 mm (farm_western/1x1: 2,400 of 2,400; 1,397 exact,
the rest tile.ted's text on y).
