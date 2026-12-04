# Rome 2's campaign tilemap rendering: plan

Rome 2's grand campaign map (`terrain/campaigns/main_rome_map`, its built form: Rome 2 has no Terry) drawn in the Terrain tool as the
game draws it, the way Attila's, TDD's and Thrones' were (docs/plans/campaign_tilemap.md): the game's frame and the editor's at the same
camera, compared pass by pass. Written 2026-12-01; the Attila plan's tools (the capture reader, `campaign_frame`, `cb_dump`,
`scripts/campaign_compare.py`, `terrain_cam_game`) are reused.

Marks: **V** verified (data, disassembly, code), **H** hypothesis, to be checked.

## Where it stands

2026-12-01, at the start: the map drew with Attila's campaign path where it fit and Rome 2's battle renderer elsewhere (the battle
ocean, no `light_grid.xml`, Attila's rules for the rest, none checked on Rome 2).

2026-12-02: captures A - W taken and read; at A's camera the frame lines up with the game's (lens, world, lighting, sea, Rome and its
walls, forests by season, fog of war and its clouds, the sky in the fog, war borders, trade routes, cloud shadows); the final image's
brightness 9 % over the game's at A (median of 60-pixel blocks; exposure and light constants the game's; the sea the game's at the
capture's texture size and scene time; the land's light from the normals; at full texture quality, against a screenshot, the land is
4 % under); done in detail under
Progress, left under Open. Phases 1 - 3 and 5 - 7 are mostly done for A; 4 (ground), 8 (figures) and
9 (weather) not compared; 10 done.

## Phases

### 0. Captures (the user)

`scripts/re/rome2_campaign_capture.ps1`: `prepare` (backs up `preferences.script.txt`, texture quality 0: Rome 2 is 32-bit and runs out
of address space with RenderDoc otherwise), `launch` (Rome2.exe under RenderDoc, no mod list so vanilla packs only; F12 captures, the
same key takes Steam's screenshot), `restore`, `list`. Captures go to `D:\renderdoc\camp_rome2_frame<N>.rdc`, renamed after by view.

Settings: as the Carthage captures' (every quality 5, 1920 x 1080 windowed, AA off, SSAO, grain, DOF high) but `gfx_texture_quality 0`:
only texture mips are reduced, as in Attila's captures (texture-bound sizes in them are the lowest level's, not the data's).

The game: the grand campaign as Rome, turn 1 (a save kept there for retakes), the camera still when capturing.

| Name | View | For |
|---|---|---|
| A | Rome and the Tiber's mouth, default middle zoom and tilt | the frame: world, lens, passes, constants; ground, campaign sea, river, forests, settlements, borders, armies |
| C | Rome close, zoomed in fully | walls, sprawl, port, flags, roads, banners |
| F1 | all the way out over Italy, looking down | far ground, LOD rings, cascades |
| F | the same zoom tilted to the horizon | horizon, sky, haze |
| G | unexplored land past the Alps (Gaul / Germania) | fog of war, lighting away from Italy |
| E | the map's edge (the Atlantic past Hispania) | shroud, open sea |
| L1 | Egypt: the Nile delta or Alexandria, middle zoom | `light_grid.xml` (desert), rivers and lakes |
| L2 | Britannia or northern Germania, middle zoom | `light_grid.xml` (north) |
| M | the Alps, middle zoom | cliffs, mountain texturing, snow |
| S | a fleet at sea (an agent if one is in view) | ships, the sea around them |

Optional: weather (rain, storm) or a winter turn if one comes; one view on a smaller campaign (Caesar in Gaul). A, C and F first if time
is short.

Taken 2026-12-01 (`D:\renderdoc\camp_rome2_<name>_frame<N>.rdc`, Steam screenshots `Documents\214950_20261201*.png`): A 11535,
C 12478, F1 14280, G 17829, E 20838, L1 26753, L2 29686, M 31604, S 35270, W 38939 (winter, turn 2, an army selected near Velathri).
F was not taken: Rome 2's camera tilts with the zoom alone, and F1 already shows the horizon. On turn 1 every view away from Rome
(G, E, L1, L2, M) is under the fog of war's clouds; their constants and G-buffers still read. Extracts:
`%TEMP%\wce_scratch\campcmp\cap_r2<name>` (`rd_campaign_frame.py`, `campaign_frame`: 119 of 119 shaders named on A).

### 1. Reading the captures

`rd_campaign_frame.py` on each (its key events are found by constant buffer names: check they hold on Rome 2's engine, which is a
generation older); `campaign_frame`'s shader names from Rome 2's fxc set. The frame written into docs/re/rome2_renderer.md, "The
campaign frame": passes, targets, forward vs deferred, what the sea, terrain and overlay draw with.

### 2. The world and the lens

The hex stretch (Attila's 2 / √3), the FOV, near / far, the camera limits from Rome 2's `campaign_variables`, against A and F.

### 3. Lighting and sky

`light_grid.xml` read and interpolated as the game does (bilinear, **H**), checked at A, G, L1, L2; the sky without a cubemap; fog and
haze; tone map constants.

### 4. Ground

The terrain passes and their constants, the far ground and horizon (F1, F), the LF normals (which chunk set), cliffs and mountains (M),
roads and farmland.

### 5. Water

The campaign sea's shader (A, E, S) replacing the battle ocean on the campaign map; rivers and lakes (A, L1).

### 6. Forests, props, settlements

Forests and props (A, M); settlements, walls, ports, flags (A, C); what the game draws where the packs lack sprawl models.

### 7. The overlay

Borders, sea borders, trade routes, shroud, fog of war (A, E, G).

### 8. Armies, fleets, agents

Figures, banners, ships and their colours (A, C, S), read and drawn only (startpos editing stays deferred).

### 9. Weather

Only if a weather capture comes.

### 10. Version 3 rigid models

`rigidmodels/buildings/greek_agora_main_hall_big/greek_agora_main_hall_big_piece01_destruct01.rigid_model_v2: rmv2: version 3
(expected 5 or 6)`: the model cache refuses every version but 5 and 6 (`wce_formats::rigid_model::drawn_version`), so the model is
reported and left out. rpfm_lib decodes version 3. On Attila the `greek_agora_*` models are placeholders the game does not draw
(docs/re/renderer.md, "Uk54 / Uk56 / Uk57"). To do: which game and packs this one comes from, what its blocks hold (material, vertex
format, textures), whether the game draws it (`empire.retail.dll`'s reader, or a capture); then either draw version 3 or skip it
quietly as the game does, with the version check saying which.

## Open

Tools for what follows (2026-12-02): scripted runs only through `%TEMP%\wce_scratch\py\run_capped.ps1` (a job object, 20 GB); the
scripts in `%TEMP%\wce_scratch\r2c` (`mk.py` writes one per capture camera: Rome's faction, the fog of war on, `wait_loaded`, 80
frames, `gfx cloud_shadows on` and the capture's own `gfx cloud_shade` offset from its constants, `gfx settled_exposure on`;
`ratio.py` the block ratios of two images); an editor RenderDoc capture through `rd_capture_editor.py` (3.2 GB, 67 000 - 100 000
draws: read it with `rd_tonemap_inputs.py` / `rd_around_draw.py` / `rd_cb_range.py` / `rd_draw_vertices.py`, not the whole-frame
reader).

- **Brightness (2026-12-02, fifth round):** the final image at A 9 % over the game's (median of 60-pixel blocks, cloud shadows on;
  17 % before this round's sea check). Split:
  - Exposure is the game's. In the capture's frame the editor's points are (-1, 0.1, 1.447, 28.0), the game's (-1, 0.097, 1.446,
    27.98) (`luma` logs the whole target now). The light's constants (sun colour, ambient cube, log Y limits) are within 0.5 %.
  - The difference is in the light buffer before the tone map (`hdr_dump`; block means +16 %, block medians +7.5 %).
  - The sea matches once two things match the capture.
    - **The texture size.** These captures were taken at texture quality 0, so the game bound `campaign_water_lf_normal.dds` at
      256 x 256 (the file is 1024: two mips dropped). The editor binds 1024. At quality 0 the model textures also come out at
      64 x 64; the game's rule for which mips it drops is not known.
    - **The scene time.** The sea's two normal samples scroll with `time_in_sec` (`waterplane.hlsl` campaign, disassembled), and how
      much a frame glitters swings with it. In editor captures at A, the 99th percentile of the near sea's luminance is 16 from 0 to
      0.13 s, 2.2 from 1 to 2 s and 4 at 4 s. `capture` started its clock at 0; it now takes a start time (`capture WxH file frames
      start`), and the scratch `mk.py` passes each capture's own `time_in_sec` (A: 37.628 s).
    - Result at A, with the 256 copy (a loose file in the scratch project only) and the game's time: the near sea's luminance
      percentiles (50, 90, 99, 99.9) are 1.61, 1.78, 2.43, 4.14 against the game's 1.68, 1.90, 2.52, 4.14. The glints start to fall
      on the game's pixels (correlation 0.20, against 0.01 at time 0). The final image's median is +9 %.
    - Where the sea's light comes from at A (RenderDoc's shader debugger, the game's brightest near-sea pixel): the sun is behind the
      camera, so the 1-degree sun disc term is 0. The pixel is the water's lit colour (sun times N.L times 0.4 times 0.004) plus the
      ambient cube's reflection; the environment cube samples black there.
  - The land's albedo is within 8 %, its light 15 - 36 % over the game's. The cause is the normals: the game's shading normals lean
    west of its own geometry (mean x -0.085 over the land, from the depth buffer), as the normal chunks have it. The editor read the
    chunks' x the other way round (Progress, "LF normals' x").
  - A screenshot at full texture quality (the user's, turn 1, 2026-12-02; its camera fitted from 8 features to 8.7 px RMS: eye
    208.90, 9.82, 278.98; pitch 0.645 rad, yaw 0.021): the land 4 % under the game's (median of 60-pixel blocks, the UI left out). The
    game's sea there is darker and its glints smaller than the editor's, but the screenshot's scene time and cloud shade are not
    known, so the sea is not compared.
  - Left: the plain south-east of Rome, where the game's forest is wider and the road lies elsewhere (trees and roads, not light),
    and the town east of it (its layout, Settlements).
- **Relief:** the terrain's LF normals come from the campaign chunks, both channels turned (Progress). At A, the editor's shading
  normals less its geometry's follow the game's by 0.57 in x and 0.59 in z. The editor responds to the chunks about half as strongly
  as the game: its G-buffer follows the chunks' A by 0.22 where the game's follows them by 0.58. It reads them at their second mip, the
  game through its virtual texture. Open: why x needs turning. The blend shader (`ps30_blend`, disassembled) reads the LF map as
  x = +A, z = -G; the chunks' A follows the LF's own slopes; the editor's own LF normals from the heights (`normal_texel`: A = nx,
  G = -nz) follow that reading. Yet the editor's G-buffer x follows the game's only with the chunks' A turned. If the cause is in the
  editor's Rome 2 path, an LF edit on Rome 2 (normals made from the heights) would be lit turned in x too. Not checked on Attila.
  Measured 2026-12-03 (A, the shading normals less the depth's geometry, 16-pixel blocks of land, against the game's): the LF's own
  slopes (no chunks) +0.24 in x, the chunks with A as shipped +0.26, A turned +0.46 (z 0.44 - 0.47 in all three). So the shipped A
  and the heights' x (`normal_texel`: A = nx, G = -nz, the shader's x = +A, z = -G) agree with each other and both trail the game:
  the turn is not the chunks' but somewhere on the editor's side that both share, or in the measure (the geometry from the depth).
  The game's side has nothing more to give: its blend shader reads x = +A. At A the turned chunks also shade a dark diagonal band
  across the plain south-east of Rome that the game's frame has not, and the shipped A does not draw: the residual favours the turn,
  this plain does not.
- **Sea floor in the G-buffer (2026-12-03):** the editor does draw it: its sea tiles' ground at the bed, through Rome 2's terrain path
  (F1: where the game has a floor, the editor's depth is within 0.0001 of it). Rome 2 has no sea pass (`ps_sea_geom` is not in its
  packs). Where the game has none, the far open sea (its depth at 1 there), the editor still has its bed; left as it is (the forward sea
  covers it).
- **Fog of war (2026-12-03):** the game draws no tree on land the player has not explored: Rome 2's captures of unexplored land only (E, G,
  L2, M) have no tree draw, those over explored land (A, C, F1, S, W) 500 - 1 400 instances, whatever the camera's height (F1 at 26.8
  draws 1 427). The fizzle shader (`ps30_gbuffer_alpha_test_shroud_fizzle_oblique_tris`, disassembled) only darkens by the shroud, never
  discards: the trees are left out before drawing. The editor now does the same (Progress). Left:
  - L1: the far coast at the top is clear in the editor, fogged to the horizon in the game. (Its rivers no longer stand over the
    clouds: Progress, "Rivers"; its town and palms are gone: Progress, "Models under the fog".)
  - F1: the fog over the land 5 - 12 % bluer, its contrast higher.
  - The shroud's texture matched the game's 98.5 %. The fog's read finds no line of sight of Rome's characters (`visible: 0
    characters'`).
- **The coast in the fog (F1):** mostly fixed (Progress, "Far coasts"): the stepped bands were the sky, seen through a gap in the far
  ring's ground, not the sea. Left: a few wedges beside cliffs (2 428 pixels at F1, 13 127 before), and the fogged land's coast is
  stepped by cells where the game's is smooth.
- **Settlements:** Neapolis at F1 a dark blob: not a wrong colour (the editor's G-buffer after the decals is the texture's, the light
  right), but another layout. The editor draws the brown `slot_town_underlay` (paving, gardens, the plaza circle) over a wide
  footprint south-east of the town; the game's town is more compact, its plaza about 70 pixels further north, its paving grey (the
  grey `edge_<shape>_lvl<n>` decals). The slots' places and turns are Attila's rule (DEVIATION). Measured 2026-12-03 (F1, both
  depths): the editor's plaza 2.66 world units (about 7 rows of cells) south of the game's, x the same; Rome's own layout (walled, A)
  matches. Not the slot's anchor cell: Rome 2's `SLOT_POSITIONS_BLOCK`s hold several cells for some slots (899 for 633), but
  Neapolis's take one (its first or last cell drew the same town). The cause (2026-12-03): the temple's slot. Neapolis
  (`rom_italia_samnium`) has two secondary slots its first slots' masks name, 2 at (328, 364) and 3 at (328, 367); the game's temple
  stands at 3, the editor's at 2. Rome 2 links them as Attila does, a draw from the campaign's shared random state (fn 0x109d89f0,
  Attila's 0x10a7cda0: state at +0x1bec, `n * (x >> 16) / 0xffff`, one step a secondary building; candidates fn 0x109d5040), so a
  new campaign differs and no rule from the data gives the game's choice. Across the captures the game took the higher candidate in
  both regions with a choice (Samnium, Calabria): a coincidence (one in four). Left as Attila's seeded draw (DEVIATION).
- **Compared (2026-12-03), C, L1, M, S** (final image, median of 60-pixel blocks): C +9 %, L1 +7 %, M 0 % (-11 % before the trees),
  S +10 %, W +6 % (`mk.py`'s `w1`: winter, its capture's camera). C's camera is not the game's (Camera). W was taken later in the
  campaign: an army of Rome's stands there and the land round it is revealed, where the editor's start has it under the fog; its fog
  and figures are not comparable. Not compared: the virtual-texture terrain path (`ps30_geom_vtex`: the game's terrain, 426 draws at A,
  its normals from a runtime cache).
- **Camera:** the Total War camera now follows Rome 2's rule (Progress, "Camera's tilt and distance"). Left: C (fully zoomed in over Rome)
  fits no reading: its tilt 0.556 below the horizon gives by the rule an eye 8.5 over the ground, the capture's is 6.1, and the
  `camera_heightmap.png` only adds height; the height map not drawn from. Traced 2026-12-03 (fn 0x107979f0's disassembly): the helper
  fn 0x116c4710 is the CRT's `pow`; the fraction is `g = pow(t, 0.7)` of the zoom state t (constant at 0x1179f344), the tilt and the
  distance both linear in g (so the tilt-distance pairing the editor uses holds whatever the exponent; the exponent is how fast a
  scroll zooms), and the pivot moves forward along the heading by 4 g (0x117979f8) as it zooms in. None of it explains C: by the look
  point at the screen's centre (the game's depth) C's distance is 10.64 at tilt 0.557, where the rule's 16.2 would put the pivot 2.9
  under the ground; the other captures sit 0 - 4.7 under. Not explained: one guess is a frame taken while the camera still eased
  toward its pose (the editor's `shown_pitch` eases too).
- **Version 3 rigid models** (Phase 10): done (Progress).

## Progress

- **The frame (capture A):** shadow cascades (one 4096 atlas), the terrain on the virtual texture (`rigidterrain` `vs41_geom` /
  `ps30_geom_vtex`, then `ps30_terrain_to_gbuffer_ts` and a page-touch pass), decals, the custom meshes, rivers, `campaignborder`,
  the models (`rigidstandard` `_shroud` variants), skinned figures, SSAO, the light, `battlefog`, the refraction copy, SSR, lakes
  (`ps30_campaign_lake`), the sea (`ps30_campaign_high_water_quality`, one draw), the shroud plane, the fog of war's clouds as VFX
  (`vfx_gaul_campaign_clouds_summer_light`), waves, the tone map, DOF, lens flares.
- **World and lens:** the hex stretch holds (the terrain patches' instance z scale 1.1547 times x, 0.3339 a step). Near 1, far 500,
  the vertical fov **1.2** rad (Attila's 1.4): `MapFacts::campaign_fov_mrad`. The camera tilts with the zoom (C 31.9 degrees, A 35.6,
  F1 49.9); Rome 2's `campaign_variables` has no camera rows.
- **Lighting:** `light_grid.xml` (fn 0x11791ea0 in Attila's DLL, the same lookup): the season's `width x height` files, bilinear at the
  camera's eye, the grid's points at its cells' centres over the map's `.terry` extent (w x h cells of 0.33391: 678.5 x 481.2), row 0
  north; the eye's z is the stretched world's and the bounds' is not. Blended as the spheres are (colour and scale apart). The sun colour
  against the ten captures within 0.2 % (red, green), 2 % (blue); A's fog and ambient within 0.5 %.
- **Sea:** Rome 2's own campaign water (forward; its inputs `campaign_water_lf_normal.dds`, `cloud_shade.dds` at world x z * 0.01 plus
  the moving offset, the LF heights, the sky cube); the battle ocean it fell back to drew black cells and the sea bed.
- **Settlements:** a sprawl row with a `building_level_key` only for a settlement with that building (Rome took the Aurelian sprawl);
  Rome 2's major settlements by `building_instance_key` `rom_Settlement_Major` (walls again). The sprawl's footprints are projected
  decals (`edge_<shape>_lvl<n>`, `*_underlay`) under the houses.
- **Forests:** the tree list's last byte is the seasons mask; Rome 2's list holds every season's clumps.
- **The faction list:** Rome 2's `FACTION_INFOS` has a text after the key; read as Attila's, its secession factions were playable and
  the default faction (the borders were `rom_athens_secession`'s).
- **Memory (master too):** a campaign terrain's patch buffer was 257² vertices whatever its grid; Rome 2's far ground goes by tiles
  (no blocks without the baked ground's pass), 124 000 terrains to the far plane: past the card's 24 GB and into the system's (93 GB).
  The patch is its grid's side now (a power of two, at most 256): 10 GB for the whole run.
- **Decals:** Rome 2's campaign draws them before any model, into the terrain's targets; the models take none (the sprawl's
  footprints painted the houses dark).
- **Fog of war:** the editor's texture against the game's `s_shroud` 98.5 % exact. The shroud plane's vertex shader reads the LF as
  `s_low_res_height_map` through `lf_block_cb` around `camera_position`; its pixel shader takes `g_shroud_sun_colour` (the sun colour's
  largest channel x (1.360, 1.4935, 1.781)), `g_shroud_alpha_multiplier` 0.5, the depth as `s_readable_depth_sampler`, one draw (Attila
  two). The terrain resolve keeps the fog on a campaign map, with the campaign's detail, noise and slope. The models draw with the
  `_shroud` variants (`ps30_gbuffer_shroud`, `ps30_gbuffer_alpha_test_shroud_fizzle_oblique_tris`).
- **Sky and fog:** `battlefog`'s colour is mostly `s_sky` at the view ray clamped to the horizon. Rome 2's campaign sky cube ("Sky
  Small CubeMap Only", 128) and environment cube (256) are the same in every capture (Rome, Egypt, winter); made by elevation from
  capture A (DEVIATION: their source, the sky system's defaults, fn 0x11583560, not traced). The battle's sky generation over the
  campaign's lighting files (no sky) made them black: the far land fogged black.
- **Sea:** the reflection's base black on a campaign map (the game's 0.05 - 0.5; the mirrored sky lit the sea); `s_lf_height` a mask
  the engine makes (0 over the Mediterranean), bound black (DEVIATION: its blobs at the map's edges); the light's cloud shade at the
  campaign's scale 0.01 and w 0.998 (`gfx cloud_shade` sets a capture's offset).
- **Version 3 rigid models (Phase 10):** `greek_agora_main_hall_big_piece01_destruct01` is the same file in Rome 2's
  `models2_rome2.pack` and Attila's `models2.pack`: version 3, Uk54 / Uk56 / Uk57 blocks without textures, which the game draws
  nothing of (docs/re/renderer.md). Versions 1 and 3 are now nothing to draw, as a blank placeholder (`placeholder_version`), not an
  error, in the model cache and the weather tool's sample map.
- **Stances:** Rome 2's startpos has `DIPLOMACY_MANAGER` / `DIPLOMACY_RELATIONSHIP` without the `OLD_`: war borders red again.
- **Borders and trade routes (2026-12-02):** drawn on the hexes' height (a · √3 · (rows + 0.5), 556.14392), not `map_data.esf`'s
  555.09: every border curve was 0.01 - 3.6 off, now A's 1114 exact. Rome 2 draws every faction's trade routes, yellow when the
  player's, red at war, else white (A, F1, L1, W exact; docs/formats/campaign_borders.md); `MapFacts::campaign_all_trade_routes`. The
  long red sea border across the Tyrrhenian (game A, top left) is drawn. `scripts/re/rd_draw_vertices.py`, `trade_routes_check`.
- **Figures in the fog (2026-12-02):** with the fog of war on, a character the player does not see (its point outside the fog's
  visible bitmap) is not drawn, the player's own always (A, F1: the armies under the clouds gone). Attila's figures too (its game
  hides them the same way).
- **Cloud shadows (2026-12-02):** the comparison runs had none: Rome 2's `gfx_cloud_shadows` is off by default in the editor (the
  captures' game had it on), and the `capture` command's restart put the cloud shade's offset back to 0 after `gfx cloud_shade`.
  `gfx cloud_shadows on|off`; the offset `gfx cloud_shade` sets is where a capture starts it again. A's land darkens in patches as the
  game's.
- **LF normals from the chunks (2026-12-02):** Rome 2's campaign ships no `lf_normal.dds`; its normal map is in 736 chunks
  (`terrain/campaigns/main_rome_map/normals/normal_N.dds`, Attila's battle layout over the 8128 x 5764 LF). The editor drew the LF's own
  slopes, without the map's relief (A: the game's G-buffer normals show the ridges and valleys, the editor's only the tiles' detail).
  Now put together at their second mip (4064 x 2882), G turned (the chunks' z is south minus north: it followed the LF's slopes by
  -0.51, now +0.51; x +0.46). The map context also looked for the file under the list's label (`main_rome_map (game files)`).
- **Army standards and ships (2026-12-02):** Rome 2's army banner is its standard (`MapFacts::campaign_standard_banner`): the pole, the
  general's straps, the crossbar and the top, unturned and unscaled, each instance at the standard's point plus the piece's pivot
  (captures A, C, F1, S, W, L1: six armies). On land at Attila's banner point (0.403 west, 0.128 south of the army), the pole's foot
  0.437 over the army's ground (the general's instance stands about 0.90 over its ground: through A's camera its feet are 30 pixels under
  that point); at sea on the army's own point, the pole's foot 0.137 under the transport, and armies at sea carry it too. The top is
  `_general` on land, `_generic` at sea (A's army in Rome is not the faction leader's and has the general's top). The campaign's ships
  are drawn at 0.45 (`campaign_ship_scale_milli`: every skinned instance at the sea's level in A, S and L1); the editor drew them at 1,
  twice the game's size. At A the standards' crossbars and tops now stand where the game's do.
- **Mountains (2026-12-02):** the game draws a campaign tile's terrain from its `mesh.rigid_model_v2` (A: the draw over the ridge north-east
  of Rome has `mediterranean_mountains/large_short_30_l`'s 10 502 triangles; its instance 0.00261 world units a mesh unit across, 0.01304
  up: the mesh's y in metres; `vs_height_map_cb` LF scale 9.2868, offset 0.4826). That tile's `hf_height_map.data` has every block, but
  0 under the mountain (2 630 of 423 936 samples set): the decompile now takes the mesh's heights wherever the height map is off the mesh
  by more than 1 m on average, and rasterises a mesh that spans half the height map's grid at half its spacing (Rome 2's: 576 x 736
  samples at spacing 8, the mesh 2304 x 2944; at 8 the mountain went into a quarter of the tile). The decompiled tiles carry a stamp
  (`.wce_decompile`): older ones are made again. Against the game's terrain depth at A (136 points around the ridge): mean difference
  0.23 -> 0.08 world units, worst 1.18 -> 0.82 (the rest at the coast, the game's sea bed). Changed 2026-12-04: the mesh's
  vertices are read as the game draws them (rpfm scaled them by their alpha, up to 1.2 % towards the origin: docs/formats/rome2_tiles.md,
  "Heights"), from all its blocks, and the rule also needs more than 0.5 % of the covered samples left at 0 off the mesh (348 campaign
  tiles; it had caught the big battle cities, whose height maps are complete). To check: the ridge at A against the game again, with
  the unscaled mesh.
- **Camera's tilt and distance (2026-12-03):** with the game's limits on, the Total War camera ties its tilt to its height on Rome 2
  (`MapFacts::campaign_camera_coupled`, `Lens::campaign_coupled`): the height above the ground decides the zoom fraction f, the
  distance 68 + f (8 - 68) and the tilt 1.421 + f (0.421 - 1.421) below the horizon (fn 0x107979f0). At F1's height (26.8) it gives
  F1's tilt (0.872); `editor_check` checks both ends and F1.
- **Standards' cloth (2026-12-03):** drawn as the game's 3D UI after the tone map (`renderer/banner_cloth.rs`: `rigidtextureblendwind`
  `vs30_main` / `ps30_3dui_dynamic_hdr` into the final image, the scene's depth LessEqual). Its layers, matched in the packs by their mips'
  hashes against capture A's: `ui/3dui/textures/default/flag_heavy_diffuse`, the faction's `<flags_path>/mon_banner` (Rome 2's paths
  start `data/`), `army_banner_strength`, `army_banner_border_heavy` (no mips in the packs), `army_banner_attrition`,
  `army_banner_stance_ambush`, the normal `flag_heavy_normal` with `commontextures/flag_normal_1` / `_2`. Its colours the faction's
  banner's primary and secondary (`faction_banners`). The band's height is 0.0225 a unit (A: Rome's armies of 3 and 10 units, 0.0675 and
  0.225); the startpos reader now finds `UNIT_CONTAINER` by its name (Rome 2's is not [6]: every army read 0 units). The cloth stands
  0.538 over its standard's foot, as the crossbar. Its model's vertices (`TextureComboVertexWind`) as rpfm_lib decodes them, the byte
  vectors back to 0 .. 1 (A's first vertex matches). `fake_ui_light_direction` is the camera's forward turned 0.733 rad about y
  (ASSUMPTION: one capture's value). `MapFacts`: none (the standards are `campaign_standard_banner`'s). Every army's cloth is
  `heavy`: the campaign's cloth (fn 0x10b380c0) loads `army_banner_flag_heavy` whatever the army, its layers by fns 0x10b36e30 /
  0x10b36f60 (the light, medium and general models are another table's, fn 0x112b8b30); its wind offset is a draw on the army's
  seed (`(seed * 0x343fd + 0x269ec3) >> 16` / 65535).
- **Standards' tops (2026-12-03):** the top is the army's legacy emblem's decorator (`military_force_legacy_emblems`, Attila's banner
  rule: fn 0x112b8b30 takes the force's model name, else `army_banner_standard_top_general`), not `_generic` at sea and `_general` on
  land: capture A's tops are `rome_emblem_12` (774 indices; the force at sea, `rome_emblem_navy_12`) and `rome_emblem_17` (6096; on
  land, `rome_emblem_army_17`), each instance 0.538 over the pole's foot plus the model's pivot (the old 0.738 and 0.634 were the
  wrong models' pivots taken off). Rome 2's startpos holds the emblem at `MILITARY_FORCE_LEGACY` [3] (Attila's [5]): every army read
  none.
- **The white line over the sea (2026-12-03):** not the ships' rigging but a crack in the sea bed, the editor's alone (A, C): the open
  sea's ground (`uncovered_ground`, cells no tile covers) had no skirt, and along a sea tile's west edge (cell x 606, both at the
  same depth) rounding left single pixels to neither; the sea over them showed the sky. It is skirted now, at full detail (A: 72
  one-pixel holes in the line's box -> 0). The sea's own chunks also lose their T-junctions (`ocean.rs` `chunk_vertices`: a vertex
  between two of a coarser neighbour's is moved onto the first; flat, nothing else moves); that alone did not close this line.
- **Models under the fog (2026-12-03):** the town, palms and piers L1 showed through the clouds were not forest trees but a settlement's
  slot buildings and sprawl (a resource's grove, a port's piers, the walls) and the props list's palms
  (`rigidmodels/campaign/vegetation/palm_light`), all on shroud texels at 64 (hidden); the game's instances there are the terrain's,
  the lakes' and the rivers' only. With the fog of war on, the props, the settlements' slots, sprawl and aqueducts and the tiles' own
  models (`MapView::set_hidden_models`) are now left out where the faction has not explored, each at its own point, as the trees. A
  settlement is not hidden whole: its main slot can be explored where its other slots are not.
- **F1's white dots (2026-12-03):** the same, over the land: the far ring's grounds with heights of their own (`ground_with`: the far
  relief, the sea bed) had no skirt, and the sky showed through single pixels where two met. Skirted: F1's one-pixel holes in the
  depth 1 359 -> 64 (every dot was one), A's 97 -> 34. Taken back the same day (DEVIATION, the dots are back): a skirted 256-cell
  ground is 258 cells, past the campaign patch's 256, and split in four patches it doubled the draws (main_emperor from 49 units up:
  102 000 -> 200 000, the shadows 30 ms more). The open sea's skirt (the white line by the ships) is kept in the rings only: past them
  its large grounds at full detail cost the terrain blend 22 ms. That view: 139 ms a frame -> 100 ms on the GPU.
- **Baked ground on Rome 2 (2026-12-03):** the map context's ground ring and blocks (`ContextRequest::bake_ground`) were off on Rome 2,
  its renderer having no pass for a baked material: its far ground went by tiles to the far plane, each material with a full-screen
  composite, and past the rings the LF ground took one plain colour a climate (whichever tile loaded first: brown or green by the run).
  `terrain_rome2.rs` draws the baked boxes straight into the composite's targets behind Rome 2's own `vs30_blend` (`BAKED_BOX_PS`: its
  `ps30_blend` up to the maps, the LF normal through `lf_block_cb`; the gloss the first slot's, as Attila's baked pass). main_emperor
  from 49 units up: 102 000 draws -> 9 900, the GPU 100 ms -> 40 ms (25 ms live, about 6 fps -> 27); the far land the tiles' colours.
  Capture A's view within 0.43 of 255 of before. `terrain_settle` waits for the borders before the figures (they are read for the
  borders' faction: a script's shot after `terrain_faction` missed them). The Tile and Cinematic tools' Rome 2 contexts bake too
  (not checked against a battle).
- **The lines across the map (2026-12-03):** the props' horses (`rigidmodels/campaign/fauna/campaign_default_horse_*`, two-bone
  `Weighted`), drawn as sticks. The skinned pass set the bone palette's size (`variant_animation_size`) only when it made the texture, and a
  constant is dropped while no loaded shader declares its buffer: made on the first frame with a skinned model (the fauna, before any
  figure), before the weighted shaders loaded, it kept zeros, every bone read texel 0 and each vertex lay between two bones' points. Set
  every frame now. `examples/animated_prop_check.rs` poses an animated prop on the CPU.
- **Rivers (2026-12-03):** Rome 2's campaign rivers are only in the overlay: every `rigidriver` draw of captures A and L1 goes to the
  overlay's target (read by the light and the sea), none after the shroud plane. The editor drew them forward again after it, over the
  fog's clouds (L1). The overlay's own rivers were dark: Rome 2's shader reads its normal map as `s_normal_map` (Attila's `s_normal`,
  left unbound), the game's `terrain/textures/battle/default/river_normal.dds`; it also takes `s_shroud`, and `g_vertical_offset` 1.
  The Tiber at A is now as bright as the game's.
- **Trees under the fog (2026-12-03):** with the fog of war on, the props leave out a tree where the faction's shroud texture is under
  halfway from hidden to explored (`CampaignShroud::explored`), as the game does (Open, "Fog of war"). M: 65 357 trees near the camera ->
  1 680, the image's median 11 % under the game's -> 0 %.
- **Far coasts (2026-12-03):** the stepped bands along F1's fogged coasts were holes in the ground: nothing was drawn, and the sky
  showed through. Three causes:
  - Past the nearer rings (37 units), the far ring laid a sea tile's ground as a flat rectangle on the bed. It was cut out of the
    land's ground, whose edge stayed on the LF, 50 m higher: a gap at every coast. Without a sea pass (`MapFacts::campaign_sea_pass`:
    Rome 2) the land's ground takes the sea tiles, its points over them at the bed.
  - Each ground rectangle judged a point on its edge by its own edge cells, so two neighbours disagreed. A point is now at the bed only
    when every cell it touches is the sea, those past the rectangle too.
  - Rome 2's cliffs (`custom_geom_mat`) are twice as tall as the editor drew them. The game's instance rows scale y as x, and the shader
    doubles it, so a coast's cliff drops 51 m from the land's LF to the sea's bed (`MapFacts::campaign_custom_y_milli`: 2000; Attila
    1000). Their albedo is the game's `campaign/cliff/0_su` (`MapFacts::campaign_custom_albedo`; the editor had Attila's
    `rock_b/3_su`).
  The holes at F1: 13 127 pixels -> 2 428. The coasts' cliff meshes are the `cliff_custom` placements (F1's 1 745 instances line up with
  them at whole-cell offsets by turn); the `sea` tiles' models are flat patches (y 0, a skirt to -10).
- **LF normals' x (2026-12-02):** Rome 2's normal chunks are read with their A turned as well as their G. At A, the game's G-buffer
  normals less its geometry's (from the depth buffer) follow the chunks' A by +0.56 and their G by -0.48, best at the chunks' own place
  (no offset within 12 units closer). The editor's followed A by -0.30. Tried against the game's residual: both channels turned 0.57 x,
  0.59 z; only G turned (before) 0.13, 0.58; only A turned 0.57, 0.18; neither 0.12, 0.18. The land's mean shading x is now -0.056
  (game -0.131, geometry -0.046; before -0.016). `hdr_dump` writes the G-buffer's channels (`g0` - `g2`) for this comparison.
- **Tile normals (2026-12-02):** a decompiled tile's own `normal.dds` (BOB's, carried from the packs; the game binds it as the tile's
  `s_normal_map`) is its material's normal map over the tile, where the editor made one from the heights: the mountains' slopes are
  shaded as the game's (A: the G-buffer normals over the ridge north-east of Rome now as strong as the game's). Its rows and z sign are
  taken from how it follows the heights' normals.
