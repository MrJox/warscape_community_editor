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
walls, forests by season, fog of war and its clouds, the sky in the fog, war borders), its colours within 3 - 13 % but for one land
patch; done in detail under Progress, left under Open. Phases 1 - 3 and 5 - 7 are mostly done for A; 4 (ground), 8 (figures) and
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
frames, `gfx cloud_shade 0.55514,0.88579`, `gfx settled_exposure on`); an editor RenderDoc capture of A through
`rd_capture_editor.py` (3.3 GB, 67 000 draws: read it with `rd_tonemap_inputs.py` / `rd_around_draw.py` / `rd_cb_range.py`, not the
whole-frame reader).

- **Brightness:** with the game's clouds A's HDR scene is 1.15 of the game's on land, 1.3 on the open sea before these fixes; the
  final image within 3 - 13 % on the sea, the forests and the clouds, but one land patch south-east of Rome 34 % brighter. The G-buffer's
  gloss (`gbuffer_channel_1.w`) is 0 in the editor where the game has 20 (ground) and 70 (forests).
- **Fog of war:** the shroud's clouds over the unexplored land a little lighter than the game's. The fog's read finds no line of sight
  of Rome's characters on Rome 2 (`visible: 0 characters'`); the texture still matched the game's 98.5 %.
- **The coast past the rings:** north of Corsica (F1) the ground stands as land with a stepped edge where the game is under clouds;
  not explained (the coast cells of land tiles are not it).
- **Settlements:** Neapolis at F1 a dark blob; the sprawl's ground decals not compared; the slots' turns as Attila's (DEVIATION).
- **Not looked at yet:** C close up (walls' pieces, ports, flags), L1 (lakes, the Nile), M (cliffs, snow), S (ships), W (winter:
  the season's files are read, the view not compared), the virtual-texture terrain path (`ps30_geom_vtex`), the campaign normal
  chunks, the camera limits (Rome 2's tilt follows the zoom: C 31.9, A 35.6, F1 49.9 degrees).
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
