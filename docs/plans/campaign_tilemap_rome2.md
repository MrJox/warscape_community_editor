# Rome 2's campaign tilemap rendering: plan

Rome 2's grand campaign map (`terrain/campaigns/main_rome_map`, its built form: Rome 2 has no Terry) drawn in the Terrain tool as the
game draws it, the way Attila's, TDD's and Thrones' were (docs/plans/campaign_tilemap.md): the game's frame and the editor's at the same
camera, compared pass by pass. Written 2026-12-01; the Attila plan's tools (the capture reader, `campaign_frame`, `cb_dump`,
`scripts/campaign_compare.py`, `terrain_cam_game`) are reused.

Marks: **V** verified (data, disassembly, code), **H** hypothesis, to be checked.

## Where it stands (2026-12-01)

The map opens and draws with Attila's campaign path where it fits and Rome 2's battle renderer elsewhere. Known shortcuts:
- The sea: Rome 2's battle ocean (`ocean.hlsl`, forward), the campaign water switched off for Rome 2 (`renderer/ocean.rs`, `campaign`).
- The lighting: `light_grid.xml` is not read; the map takes `environment/<season>.lighting` (`wce_terrain_tool` `tool.rs`, the
  lighting's fallback). No cubemap on Rome 2's campaign.
- The world (z stretch), lens, camera limits, far ground, fog of war, shroud, borders, forests, settlements and armies: Attila's rules,
  none checked on Rome 2.
- Settlements: some sprawl models are missing from the packs; no aqueducts.
- The campaign normal chunks: Rome 2 ships a campaign set and a battle set (`terrain/campaigns/main_rome_map/normals`); which one the
  editor reads on the campaign map is not checked.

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

(Filled as the phases go.)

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
