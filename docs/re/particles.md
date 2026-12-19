# VFX particles (precipitation and effects)

Status: traced from 2026-10-07 on (the sections are dated). Sources: `particle_vfx_*.hlsl` disassembly (sm_4_0),
the rain and snow battle dumps (`Attila (2).DMP`, `Attila (3).DMP`), `scripts/re/dump_cbs.py --array=512`.

## From weather file to emitters

- `.environment` `WEATHER definition_name` -> `weather/weather_definitions.xml` `WEATHER_DEFINITION vfx1`
  (e.g. `rain heavy_daytime` -> `weather_vfx_rain_heavy_daytime`, `snow stormy` -> `weather_vfx_snow_storm`).
- `vfx/<vfx1>.xml` (UTF-16) is usually empty itself and holds `vfx_references`: each `<vfx inst_name vfx_ref=library ...>`
  instantiates a library effect and overrides per emitter `enable`, tint min/max, ... The same library can be
  referenced twice (rain_heavy_daytime: `vfxref_153` and `more_rain`, both enabling `rain_heavy_BTL_daytime_only`):
  the dump has two identical emitter-constant rows (54, 55) for it.
- Library file: `<emitters>` (emitter type + ~60 `property`/`ranged_property`, curves as
  `name,colour;t,v;t,v|name2,...`), `<behaviour_chains>` (shader fragment modifiers: `vs_translation_velocity_v2`,
  `vs_colour`, `vs_cell_texture`, `vs_vertex_alpha`, `ps_texture`, `ps_lighting`, ...), `<effect_render_stacks>`
  pairing emitters with behaviour chains.

## GPU pipeline (game shaders)

Particle state lives in textures (float4 2D arrays, width `g_particle_instance_tex_width` = 1024):

| Layer | Contents |
| --- | --- |
| t1[0] | x emitter-instance id (-1 = dead), y random seed (0..1), z sub-step count, w 0 |
| t1[1] | position xyz, w spawn time (emitter clock) |
| t1[2] | velocity xyz, w lifetime |

Passes:
1. **spawn** (`particle_vfx_spawn` vs40_main + ps_main): one point per new particle (CPU vertex: COLOR0 = emitter
   instance id, seed, sub-steps; COLOR1 = position, spawn time; COLOR2 = velocity, lifetime). The VS takes a free slot
   from the end of the sorted-data texture (`g_sorted_data_tex_width^2 - 1 - vertex_id`, .y = slot) and writes the
   point there; the PS integrates the sub-steps (0.2 scaled) and writes the 3 targets.
2. **simulation** (`particle_vfx_simulation` ps_main_simulation): per-texel update.
3. **count / sort** (`particle_vfx_count`, `prepare_sortdata_cs`, `gpu_sort(_cs)`): alive particles sorted, written
   to `g_tex_sorted_data` (.y = particle slot); `g_num_alive_particles` (dump: rain 8426, snow 43816).
4. **draw** (`particle_vfx_main` vs40_main / gs_main / ps_main): VS by SV_VertexID over the sorted list
   (index `num_alive - vertex_id`), GS expands quads.

Emitter instance texture `g_emitter_instances` (width 256): layer 0 .w = emitter clock (particle age = clock - spawn
time); layer 2 = tint rgb + intensity (w > 0.01 required); layer 3 .x = emitter-constants index, .y = scale;
layer 4 = rotation quaternion (follow modes).

Emitter constants texture `g_tex_emitter_constants` (2D array, layer = emitter-constants index, 8 rows):
u = age / lifetime; v = 0.0625 + 0.125 * (row + random): the min/max curve pair is interpolated by the particle's
random seed with bilinear filtering. Rows 0-1 scale (xy), 2-3 colour, 4-5 ?, 6-7 alpha.

## Emitter constants (cbuffers, [512] per emitter-constants index)

Verified on `rain_heavy_BTL_daytime_only` (rows 54, 55 in the rain dump):

| Constant | Source |
| --- | --- |
| ps_sim_gravity_params | GravityAmount min, max; EffectedByWindFactor; WindVarianceFactor |
| ps_sim_following_emitter_params | x mode (3 = RecycleClipped: wrap in box around the emitter), yzw RecycleClippedBox |
| ps_sim_turbulence_params | TurbulenceStart, TurbulenceEnd, VectorFieldScale, ? |
| ps_sim_deceleration_params | DecelerationStartTime?, DecelerationAmount? (zero when Deceleration=false) |
| ps_sim_game_logic_params | x != 0: collide with terrain / sea surface |
| vs_culling_distances | ParticleCullDistances x,y,z,w: fade in between x..y, fade out z..w (camera distance, scaled) |
| vs_translation_params (gs) | vs_translation_velocity_v2: pivot_x, pivot_y, orientation_mode, velocity_stretch_mul |
| vs_atlas_texture_params | 1/atlas_cells_x, 1/atlas_cells_y, u, v of atlas_cell |
| vs_cell_texture_params (uint) | number_of_cells_x, number_of_cells_y, cell, randomize_cell |
| ps_lighting_legacy_params | x legacy_lighting?, z = emissive, w = directionality |
| ps_lighting_params | average_size, additive_blend_mul, small_particles, large_particles (the PS divides by small + large: all-zero gives NaN = black particles) |
| vs_rotation_params | vs_rotation initial_rotation min/max, rotation_over_life min/max |
| behaviour_mask (uint) | x = fragment bits; y = diffuse slice in the texture array; z = normal slice; w = view id (30, = cb_vfx.g_view_id) |

behaviour_mask.x bits: 0x1 vs_rotation, 0x2 vs_colour, 0x4 vs_cell_texture, 0x8 animated texture, 0x10 vs_vertex_alpha,
0x100 vs_translation (GS billboard, z = restriction), 0x200 vs_translation_velocity_v2 (GS, z = orientation_mode 0..4),
0x800 vs_translation_screen_space (GS uses the particle position as clip-space xy; quad scaled by the viewport aspect),
0x10000 ps_colour, 0x20000 ps_texture diffuse, 0x40000 normal map, 0x200000 ps_lighting, 0x400000 ps_alpha_crush
(params: sharp_transition, alpha_crush min, max, variation), 0x800000 soft edge, 0x1000000 ps_fog.
Lens effects (library_vfx_camera_effects): snowflakes_loop is a main-pass screen-space emitter (row 393 in the snow dump,
EmitterRotation x = 90 puts its spawn disk in the screen plane); the water drops are distortion-pass (view 12, normal map only).

`wce_assets`' `vfx_check` example (`"<definition>" rows.txt`) builds the emitters of a weather definition and compares every row with the
dump (`dump_cbs.py <dmp> cb_vfx_emitter_constants --array=512`). Result (2026-10-07): `rain heavy_daytime` -> row 55,
`rain heavy` -> row 54, `snow stormy` -> row 45 (= 265): every component matches except behaviour_mask.y, the runtime
texture-array slot. Note: dump arrays must be read row by row (`Dump.read` fails across memory-region boundaries;
ps_lighting_params straddles one).

The emitter property schema with defaults (fn 0x17ee510, "Emitter Properties") is printed by `scripts/re/schema.py 0x17ee510`;
fn 0x17c1c20 copies the named properties into the emitter descriptor.

Spawn PS (per sub-step of 0.2 * dt): velocity += gravity (lerp min..max by seed, * -0.01962), wind
(wind_velocity + wind_variance_dir * WindVarianceFactor) * EffectedByWindFactor drag, central/rotational force,
vector-field turbulence; mode 3 wraps the position into the box around the emitter.

## Pixel shader output and sorting

- The main PS outputs premultiplied colour (its fog lerps towards fog colour * alpha): blend ONE / INV_SRC_ALPHA.
- `particle_vfx_simulation` ps_main writes the sort keys (distance to camera, linear slot; 1e6 for dead slots).
- `particle_vfx_gpu_sort` ps_main is one bitonic step on an RG32F texture: g_compop_direction_swap = k/2,
  g_compop_dist = j, g_compop_dist_coord2 = (j mod W, j / W), g_ascending_order = 1. Fullscreen VS = one triangle (Draw 3).
- Free slots for spawning are the tail of the sorted list (dead keys sort last), so the order per frame is
  simulate -> keys -> sort -> spawn -> draw (new particles are drawn from the next frame).
- `g_tex_vector_field` (3D) is `vfx/textures/turbulence.dds` (string next to the variable name in the DLL).
- Dump: cb_vfx_shared has instances 256/512/1024 and 256/1024/1024 (emitter / particle / sorted widths).

## Editor implementation (`wce_assets`, `wce_render`)

`wce_assets`' `vfx_def` (XML), `vfx_constants` (rows above + curve texture), `weather_vfx` (definition -> active emitters), and
`wce_render`'s `particles` (GPU passes with the game shaders; 512^2 or 256^2 slots by the effects level, docs/re/graphics_options.md).
Verified: every emitter constant. Assumptions (not yet
traced in the DLL, marked in the code):
- CPU emission: rate from EmissionRateCurve (min/max lerp), SpawnAreaBox = centred box size, SpawnSpread = elevation,
  SpawnArc = azimuth, StartTime < 0 pre-warms with the spawn shader's 0.2 s sub-steps. Alive counts agree with the
  dumps (rain 3000/s * 1.4 s * 2 references = 8400 vs 8426 alive).
- Curve texture, colour rows (`EFFECT_BEHAVIOUR_MANAGER::evaluate_colour_curve`): 256 columns at t = x / 256; `lerp_time` is one
  range (t0, t1) for both rows: start -> mid over [0, t0], mid held to t1, mid -> end over [t1, 1] (each span + 1e-4, the fraction
  clamped to 0..1); without a `lerp_time` range (0, 1), the mid colour throughout. Row 0 the min colours, row 1 the max. The editor
  bakes them so (`vfx_constants::colour_point`).
- Scale rows (verified 2026-10-28, baker fn 0x182c3c0 -> fn 0x182ba40, descriptor: UseSingleScale +0x14c, Start +0x154/+0x158, Mid +0x160/+0x164,
  End +0x16c/+0x170, MidPointTime +0x178, Variation +0x180): with UseSingleScale, Mid and End are set to Start (x and y stay separate, no
  copy of x into y), so the scale is constant over the life. Row 0 = curve * (1 - |Variation|), row 1 = curve * (1 + |Variation|), z and w 0;
  each row is 256 entries (RGBA16F) at t = i / 256, start -> mid for t < MidPointTime, mid -> end from it on (not clamped); the VS blends the
  rows by the particle's seed (v = 0.0625 + 0.125 * seed) and multiplies by the emitter instance's scale. Rome 2's CPU sim agrees
  (`vfx_rome2/sim.rs`: size = v + (k v - v) * random, single scale = start only). Visible case: `snow_BTL_detail` (and the ash weathers, which
  reuse `library_vfx_weather_snow`) has Start 0.05, Mid / End 1.0 with UseSingleScale: 0.05 for the whole life, not growing to 1.0.
- Emitter instance tint = middle of the reference's tint range; camera-following emitters sit at the camera.
- Wind: verified, see "Wind" below (`wce_render` `wind.rs`).
- Rigid emitters: their point lights (the fires', the storms' lightning) and debris ("Placed effects" below). The soft-edge property
  name is verified (`soft_factor`, "Spawn code" below).

Properties repeat per graphics quality (`quality="0"` base, `"1"`/`"2"` lower-quality overrides such as
`Enable=false` at quality 2 or fewer particles at quality 1); the editor reads the variant of the effects level (`vfx_def::set_quality`,
docs/re/graphics_options.md). Verified extra rows:
deceleration ranges are copied even with Deceleration=false; vs_animated_texture = bit 0x8, atlas/cell rows as
vs_cell_texture (no_cells_xy), params (cell_blend, loop, row_restricted, randomize_row), params1 (no_loops, row_restriction).
`vfx_check` result: rain heavy_daytime, rain heavy, rain stormy, snow stormy, snow gusty, dry desert storm all match.
Particle diffuse maps are 1024^2 DXT5 with 11 mips (glow_cells_a, flame_cells_v1), so the texture array is a plain copy.

## Wind (2026-10-08, solved)

Traced in the DLL and checked against all three dumps (`wce_render` `wind.rs`):
- Weather definition (loader fn 0x1738a60, defaults fn 0x1704210): +0x1c type, +0x20 severity, +0x24 vfx1, +0x30 vfx2,
  +0x3c wind_size_min (0), +0x40 max (1), +0x44 wind_gust_size_variation (0.5), +0x48 wind_gust_duration (2),
  +0x4c wind_gust_duration_variation (0.5), +0x50 wind_gust_interval (3), +0x54 wind_gust_probability (1),
  +0x58 wind_gust_curve (4), +0x5c wind_vegetation_multiplier (0). The older names in .environment files
  (wind_gust_prob, _rampup, _max, _size_variety, _time_variety, _falloff_div, wind_particle_multiplier) are not read.
- WEATHER block (environment +0x2178): +0x2c wind_dir_random, +0x30 wind_dir_degrees, +0x34 snowing_intensity.
  wind_dir_random (fn 0x175d940): degrees = rand16 * 360/65535 once per battle. Direction (fn 0x17958b0) = (cos, sin).
- Gusts (fn 0x18dfd30, WEATHER node +0x7a0 size, +0x7a4 duration, +0x7a8 strength, +0x7ac cooldown, +0x7cc start):
  strength = min; when t > start + duration and cooldown <= 0: if rand <= probability, size = (rand * size_var +
  1 - size_var) * (max - min), duration = (rand * dur_var + 1 - dur_var) * wind_gust_duration, start = t; cooldown =
  interval either way. During a gust strength = min + exp(-0.5 * ((x - 1) * curve)^2) * size, x = (t - start) / duration
  (x doubles when engine var +0x2a74990 is set; 0 in every dump), otherwise cooldown -= dt. Dry dump: size 0.0968,
  duration 1.31, strength 0.1, cooldown 1.27 (all within the formulas for "dry breezy").
- Shaders (fn 0x18ee0c0): wind = direction * strength; g_wind = running average over 60 s (node +0x80c), blended with
  the previous period's average, length clamped to 1; g_wind_offset += g_wind * dt; g_snowing_intensity = WEATHER
  +0x34; g_weather_type = definition type (WT_NONE 0, WT_RAIN 1, WT_SNOW 2); g_season_type and g_snow_mask from the
  battle (snow dump: 3 and 1). wind_VS (fn 0x1923990): direction, gust_start_time = start + duration of the last gust,
  vegetation multiplier, h/v strength 0.91 / 0.08. cloud_plane_VS.g_wind_alignment = atan2(dir.y, dir.x) (fn 0x191e430;
  unused by the shader).
- VFX (fn 0x18f8b10): wind_velocity = (wind.x, 0, wind.y) * 20 (engine var +0x2a787c8). wind_variance_dir (fn 0x18e51e0):
  angle += (2 rand - 1) * dt * 5 (var +0x2a776a8), mod 2 pi; vector = (cos, 0, sin) * approx_sqrt(|v|^2), where
  approx_sqrt halves the float bits around 1.0 (gives 5.954 for 5.624 and 7.416 for 7.393, as in the dumps).

## Weather definition type and ranges (2026-12-19)

- One file: the engine names `Weather\weather_definitions.xml` and no other weather XML (Attila, Rome II and Thrones'
  `empire.retail.dll`); a mod's copy replaces the game's. No definition name is in the DLL; no DB table names one.
- `type` is the enum `WEATHER_TYPE_NEW` (parser fn 0x16c6940, tables 0x1da5dd0 / 0x1da5dbc): `WT_NONE` 0, `WT_RAIN` 1, `WT_SNOW` 2,
  `WT_DUST` 3, or the display names `None`, `Rain`, `Snow`, `Dust`; anything else gives -1. The seven `WT_DRY_BREEZE`, `WT_DRY_GUSTY`,
  `WT_DRY_FOGGY`, `WT_WET_GUSTY`, `WT_WET_STORMY`, `WT_SNOW_GUSTY`, `WT_SNOW_STORMY` (display `Dry breezy` ... `Snow stormy`) are the
  older enum `WEATHER_TYPE` (fn 0x16c68e0). The DLL's `weather_type` string sits with the battle setup's properties (climate, season,
  time_of_day), not in `WEATHER_SCENE_NODE`'s property list, so the node's `weather_type` attribute in .environment files is not read
  (see "Elements the engine has no class for"). Same two enums in Rome II and Thrones.
- `g_weather_type` (weather_shared) is declared by 1228 of Attila's 5443 compiled shaders and read by 1002: the building families
  (`rigidstandard`, `rigidambientmap*`, `rigidwith*`, `rigidtileddirtmap*`, their `fire` variants), `rigidterrain` and the tree shaders
  (`*_v3`). Every one only tests `g_weather_type == 1`: rain scrolls a streak texture over the surface and makes it wetter. Snow (2) and
  dust (3) draw as none (0) in every shader; the snow on the ground is `g_snow_mask` and the precipitation is the definition's VFX.
  No shipped definition uses `WT_DUST` (the desert ones are `WT_NONE` with dust VFX).
- The property list (fn 0x1738a60) gives the editor ranges: `severity` int 0 to 2; `wind_size_min`, `wind_size_max` 0 to 2;
  `wind_gust_size_variation`, `wind_gust_duration_variation`, `wind_gust_probability`, `wind_vegetation_multiplier` 0 to 1;
  `wind_gust_duration`, `wind_gust_interval`, `wind_gust_curve` no range.

## Who reads a definition (2026-12-19)

- The current definition: fn 0x173bff0 on the environment's WEATHER block (+0x2178) returns `group.definitions[index]` (fn 0x162d6b0,
  array at group +0x2c), where the index is the WEATHER block's "Definition" choice (block +0x4c, made in its constructor fn 0x1703f80
  from the group's names; fn 0x173c010). How `definition_name` text becomes that index, and so whether case matters, was not traced.
- Callers of fn 0x173bff0: the gusts (fn 0x18dfd30) and wind_VS (fn 0x1923990), the shader constants (fn 0x18ee0c0, `g_weather_type`),
  the VFX (fn 0x18f8b10), and three small virtuals of the battle scene (vtable slots +0x19c, +0x1a0, +0x1c8 of the table at rva
  0x1cd0100):
  - +0x19c (fn 0x18f8af0) returns `type`; +0x1a0 (fn 0x18f8ad0) returns `severity`.
  - +0x1c8 (fn 0x18f47e0) returns a weather condition: `WT_RAIN` 3, or 4 when severity > 1; `WT_SNOW` 5, or 6 when severity > 1;
    anything else (none, dust, -1) 0 when severity is 0, else 1. So severity 1 and 0 are the same for rain and snow here, and dust is
    none. 2 is never returned.
- Their callers (virtual calls found by the slot displacement, so some may be other classes with a slot at the same offset):
  fn 0xc59a0 copies type, severity and the condition, with many other battle values, into an indexed table of engine values (ids 0x21,
  0x4e, 0x22; the table's readers were not followed); fn 0x1efc10, which also posts sound-system events (32-bit hashes) at battle
  start, stores severity (its object +0x3d8; use not followed); fn 0x15db94d passes the condition to fn 0x16165e0 (not followed).
  The shaders read the type only (rain or not, above). No reader of severity changes what is drawn.

## Elements the engine has no class for (2026-12-19)

The scene loader builds objects by element name; these names are not in Attila's, Rome II's or Thrones' `empire.retail.dll` at all (as
text or UTF-16), so the game skips them and their attributes:
- `WEATHER_DEFINITION_REF` (27 files: `weather/frontend/` and some `lt_rome/`). None of them has a `WEATHER` element, so in the game they
  get no definition from the file.
- `WEATHER_PARTICLE_DEFINITION` (6 files) and the older definition attributes (`wind_gust_rampup`, `wind_gust_max`, `wind_gust_prob`,
  `wind_gust_falloff_div`, `wind_gust_size_variety`, `wind_gust_time_variety`, `wind_particle_multiplier`, the `particle_*` ones).
- `WEATHER_SCENE_NODE@weather_type`, `lightning_strike_interval`, `lightning_sheet_interval`, `lightning_light_scale`,
  `lightning_exposure_scale`, `precipitation_land_height`, `precipitation_sea_height`: the node's property list (rva 0x1da74dc) is
  `dummy_property` and `Enabled` only. (The `weather_type` string in the DLL belongs to the battle setup's properties, with `climate`,
  `season`, `time_of_day`.)

What `WEATHER_SCENE_NODE` is: the battle's weather and sky object (class-name getter fn 0x18f47b0, vtable rva 0x1cd0100, whose
entries return the type, severity and condition above). It owns the `SKY_DOME` (sky, sun, clouds); the wind gusts (fn 0x18dfd30,
state from node +0x7a0), the weather shader constants (fn 0x18ee0c0) and the precipitation effects (fn 0x18f8b10) are its methods,
driven by the definition the `WEATHER` block chooses. Its own data from the file is only `Enabled` (bool at node +0x14; the
in-engine editor binds it in fn 0x18f61a0); all 487 game files set it `true`. Not traced: what `Enabled='false'` changes. No method
of the node's vtable tests +0x14 directly; the test, if any, is in a caller.

`WEATHER_DEFINITION_GROUP` is a class, but the engine builds exactly one: a member of the battle's weather object (its constructor
fn 0x17042e0, called only from fn 0x16ef0e0), which loads `Weather\weather_definitions.xml` itself (fn 0x1760b70). The name is not
registered with the scene loader (only `WEATHER_DEFINITION` is, fn 0x16c3790), so the group that 22 old .environment files carry
(`weather/lt_rome/`, seven definitions `Dry breezy` ... `Snow stormy` in the old attribute names) is ignored. Those files have no
`WEATHER` element; their `WEATHER_DEFINITION_REF` names the capitalised definitions.

## Non-custom ambient cube

Dry dump values appear only in cbuffer copies (no stored source object), so they are built per frame. Solved since: docs/re/renderer.md,
"Non-custom ambient cube: solved".

## Distortion pass (heat haze, lens water drops)

scene_view_type 1 emitters have behaviour_mask.w = 12 and draw with `particle_vfx_main` ps_distortion into an RGBA8
buffer cleared to (127, 127)/255: output rg = normal.xy * 0.5 + 0.5, a = particle alpha (alpha blended); diffuse is
usually empty, the normal map (behaviour_mask.z, bit 0x40000) drives it. The composite is the ENABLE_DISTORTION build of
hdr_to_screen ps30_main_high: uv += (distortion.xy - 0.498039) * 0.02. Verified rows: lens water drops 391/392
(snow dump). The editor saves the buffer next to `--shot` images as `<shot>.distortion.png`.

## Sea colour overlay (naval foam; 2026-11-26, Ghidra and the shaders' DXBC)

scene_view_type 2 (SeaColourOverlay: `library_vfx_naval_bow_foam`, the foam of `naval_vfx_oar_splashes`) draws into a screen-sized
texture the battle sea reads; nothing else draws them.

- View id 3 (fn 0x1189b8c0 maps scene_view_type 0, 1, 2 to 30, 12, 3; fn 0x1188fb10 the other way). Two "Sea::Colour Overlay" views
  are made with the battle's Sea Display (fn 0x1177c1f0, ctor fn 0x116d0e00): id 3 holds the particles, id 4 the battle UI's indicators
  (the Indicator Node, fn 0x116ddea0: `ps30_main_to_overlay`).
- Target: RGBA8 UNORM (fn 0x117582b0), the screen's size (the screen texture ctor fn 0x11700a10, scale 1 x 1), cleared to (0, 0, 0, 0),
  no depth buffer. One target: ps_overlay's second output (normal * 0.5 + 0.5, times alpha) goes nowhere.
- States (VFX_SHADER_BASE fn 0x117d00d0, variant `_sea_overlay` = ps_overlay, which is ps_main plus that second output): the main
  pass's blend (one, inverse source alpha, premultiplied) and rasterizer, depth off (no test, no write).
- The ocean material (fn 0x1177fe10) binds the id-3 view's target as `colour_overlay_texture_sampler` and the id-4 view's as
  `ui_colour_overlay_texture_sampler` while the view is active, else the device's 1 x 1 (0, 0, 0, 0) texture for both. Only
  `ocean.hlsl` declares them.
- ocean.hlsl (DXBC): the vertex shader projects the rest point at water level (`g_vs_sea_info.z`) by view_projection, xy * (0.5, -0.5);
  the pixel shader samples the overlay at xy / w + 0.5 and fades it out over the screen's bottom tenth (1 - smoothstep of
  saturate((y / w - 0.4) * 10)). The foam's colour and amount become the overlay's by its alpha: `lerp((0.4, 0.5, 0.6, foam),
  overlay, overlay.a * fade)`, then lit and blended as the sea's own foam.
- Not settled: the views' draw order. The editor draws the overlay just before the sea (`ParticleSystem::draw_sea_overlay`), from the
  particles the last simulation step left and this frame's camera.
- The campaign map binds both overlays to its sea materials too (fn 0x11922550), but its sea is drawn with waterplane, which has no such
  sampler: the campaign's scene_view_type 2 emitters (the clouds'
  `cloud_heavy`) are simulated and drawn nowhere (RenderDoc, docs/re/renderer.md).

## Emission rate (verified 2026-10-08, Ghidra)

- fn 0x11829530(desc, emitter_life, age, f): t = clamp(age / life, 0, 1) (fmod when EmissionLoopAnim, desc +0x2d0);
  each curve is baked to 128 entries (t * 127, linear between entries; a single-key curve is a tagged pointer to one
  float); rate = max(0, lerp(min(t), max(t), f)). life <= 0 uses the first entries.
- fn 0x1188e240 (continuous emitter): accum += min(dt, 0.1) * rate * owner[+0xb4] * owner[+0x78]^2; particles spawn
  while accum >= 1. Instance: +0xdc emitter life, +0xe0 age, +0xf8 accumulator, +0xfc cached rate, +0x100 f.
- f is random per emitter instance, not per frame: the two live lens-snowflake emitters in the snow dump have
  f = 0.71 and 0.95 (rates 21.1 and 28.4 /s, owner multipliers 1, emitter at the origin with a 90 degree X rotation).
- Burst gate (solved 2026-10-08): fn 0x1180c680 sets instance +0xf4 = 1 while timer (+0x104) <= length (+0x10c),
  else 0; after length + interval (+0x108) the timer restarts and fn 0x1180bf70 re-rolls interval from BurstInterval
  and length from BurstIntervalLength (no gate when the interval is 0). fn 0x1188e240 spawns floor(+0xf4 * floor(accum))
  and still removes floor(accum). The lens snowflakes have BurstInterval 1..5 s and BurstIntervalLength 0.1..0.2 s, so
  they come in ~0.15 s bursts every 1-5 s; both snow-dump instances were between bursts (timer 2.48 / 2.46, length
  0.14 / 0.13, interval 4.74 / 3.39, gate 0). That is the frequency difference against the game.
- fn 0x1188e240 either accumulates or spawns per call; not modelled (the rain dump's live count matches accumulating
  every frame, accumulator 9.025 at rate 3000 is unexplained).

## Spawn code (decoded 2026-10-08)

Reproduced for the placed effects ("Placed effects" below); the weather's emitters keep the approximations of "Editor implementation".
Emitter update fn 0x1895130: per spawned particle (LCG 0x343fd / 0x269ec3 on instance +0xc0):
- Position fn 0x1183fa30: with a mesh spawn source it picks a random point on a triangle (barycentric folding), otherwise
  fn 0x1183f4a0 builds an offset from three parts that are ADDED: a ring (angle lerp(desc +0x198, +0x19c) * pi/180,
  radius lerp(min, max) of the curve at desc +0x1b8 times the emitter scale), a box (curve vector at desc +0x1e8, each axis
  times (rand - 0.5) times scale) and the fixed SpawnPosition (desc +0x188..+0x190, times scale); this is rotated by the
  desc quaternion (fn 0x1183ee00, from axis/angle) and then by the instance orientation (+0x30..+0x3c). The editor chooses
  box OR ring and uses a four-value inner/outer radius lerp; the game uses one lerp(min, max) and adds both.
- Direction and rotation fn 0x1180d730: EmitterRotation euler (desc +0x2ac..+0x2b4, degrees) becomes q = qz * qy * qx
  (X first); the particle direction is the normalised SpawnDirection rotated by that, speed = lerp(desc +0x12c, +0x130).
- Per particle: lifetime from fn 0x11835b50 = lerp(desc +0x74, +0x78) + instance +0xa0; angular and scale ranges at
  desc +0xd8/+0xdc, +0xe4/+0xe8, +0xf0/+0xf4 and mass-like +0x314/+0x318 (times scale^3).
- Several spawn batches can run per update (list at DAT_12a63570); fn 0x1188e240 fills it, which is the
  accumulate-or-spawn alternation that would explain the rain dump's accumulator of 9.025 (still not reproduced).
- Verified from the game's vfx XML: soft-edge property is `soft_factor`; `legacy_lighting`, `ParticlesFollowTerrain`,
  `ParticlesLocalSpace` exist (always false in the shipped files).

## Placed effects (tile VFX, 2026-10-18)

- **Data.** `VFXInstance` (vfx, scale, position / orientation, seasons, autoplay, use_in_outfield). The corpus places 18 effects
  (`enviro_vfx_fire_loop` 28.9k, chimney smokes, mists, fire + smoke, mountain clouds, swarms, braziers, volcanoes). BOB writes the
  Normal layers' instances to `particle_emitter_marker.markers` (42 on western_city_b/small: rotation, position, flags, the scale halved:
  tile scale / unit_scale, 0.4 -> 0.2) and the escalation layers' to the bmd_data_escalation files (the 322 fires of that tile).
  `vfx/<name>.xml` is vfx_references to libraries (or, `enviro_mountain_cloud`, `enviro_vfx_sand_drift`, its own emitters).
- **Emitters** (decoded, fn 0x1188e240 continuous, fn 0x1181bdc0 spawn, fn 0x1183fa30 / 0x1183f4a0 position, fn 0x1183f1a0 direction,
  fn 0x11835b50 lifetime; the descriptor is the property list of fn 0x117c1c20, each value at its property's offset + 4: ParticleLifeTime
  +0x74, SpawnSpeed +0x12c, SpawnSpread +0x138, SpreadMethod +0x144, SpawnPosition +0x188, SpawnArc +0x198, SpawnAreaCurve +0x1b8,
  SpawnAreaBox +0x1e8):
  - emission: accum += min(dt, 0.1) * rate * owner +0xb4 * owner +0x78^2, rate = lerp(emission_min(t), emission_max(t), f) with f per
    instance; floor(gate * floor(accum)) particles spread evenly over the frame (t_i = last + dt (i + 1) / n);
  - per particle, the instance's generator (+0xc0) in this order: lifetime lerp(ParticleLifeTime) + instance +0xa0; arc angle
    lerp(SpawnArc) degrees (x = cos, z = sin: fn 0x119eb652 returns (sin, cos), x takes lane 1); radius lerp(inner, outer) where inner / outer = lerp(curve min, curve max, the instance's area blend +0xd8)
    (fn 0x117ba420; the curve time is age / LifeTime, wrapped with SpawnAreaLoopAnim); then the shared generator (DAT_11da7408) for the
    box: size per axis (fn 0x117ba1a0, the same blend) * (rand - 0.5); offset = (ring + box) * owner +0x78 * (owner +0x70 * instance
    +0x70), turned by the emitter's quaternion (EmitterRotation with the spin), + SpawnPosition * scale, turned by the instance's;
  - direction: SpreadMethod: elevation lerp(SpawnSpread) degrees above the horizon, azimuth rand16 * 2 pi / 65535 (fn 0x1183b120:
    (cos az cos el, sin el, -sin az cos el)); otherwise away from SpawnPosition; speed lerp(SpawnSpeed) * scale (+ the owner's velocity).
  - The vertex shader multiplies ParticleCullDistances by the emitter instance's scale (layer 3 .y) and drops particles whose tint
    alpha (layer 2 .w) is <= 0.01.
- **Lights.** Rigid emitters (`burst_rigid`, `continuous_rigid`) whose RigidModelFile is under `point_lights/` spawn a model with a
  StaticPointLight mesh (6 such models; the material holds the light's name and pivot). The rigid model render (fn 0x117f9800) submits
  each light mesh through the lighting node's named-light method (vtable +0x60, fn 0x118dc650): index of the name in
  `lighting/lights.xml` (14 POINT_LIGHTs: red, green, blue, radius, falloff, animation ANIMATION_RADIUS_SIN / _SIN_SIN, animation_x / y,
  colour_min, colour_scale, shadow; none sets shadow), position = rigid matrix * pivot, radius scale = the matrix's x axis length (the
  rigid's ParticleScale curve * the effect's scale), a per-instance phase (render context +0x30). Building models carry no lights.
- **Editor** (`particles.rs`): world instances after the weather's emitters (constants rows: weather, then each loaded effect's
  emitters; emitter instances 256 per texture row), the decoded spawn, CullDistances.w stops spawning, the instance's tint = the middle of
  the reference draws (below); effect lights go into the point light pass, their radius times the emitter's distance fade (below).
  The weather spawn is unchanged (spawn_dump identical).
- **Verified assumptions** (2026-10-18):
  - Reference draws (fn 0x1181a930 -> fn 0x117f1860): per placed effect and reference, from the shared generator, one scale
    lerp(scale_min, scale_max) (into each emitter instance's +0x70: the owner's +0x70 is the effect's), then one blend for the tint
    (all four channels, lerp(tint_min, tint_max)), one for the particle lifetime bias (+0xa0) and one for the emitter lifetime bias (added
    to its LifeTime, +0xdc); every emitter of the reference shares them. The editor draws them so (the weather keeps the middles: its
    references have equal bounds).
  - The owner (the effect instance, ctor fn 0x117cfbc0: +0x70 = 1, +0x74 = -1, +0x78 = 1, +0xb4 = 1, +0xb8 = 1, velocity +0x48 = 0;
    setters: vtable +0x3c -> +0x70, +0x50 -> +0x78, +0x60 -> +0xb4): an effect placed at a transform (fn 0x1046c320) gets +0x70 = the
    transform's scale and +0x78 = 1; the marker path (fn 0x10407e90 -> records of 0x40: effect, position, rotation, scale = marker
    +0x5c, autoplay +0x54) was not followed to the setter calls, so the editor uses that pattern: owner scale = the effect's scale,
    +0x78 = +0xb4 = 1.
  - The ring: fn 0x119eb652 (the CRT's sincosf) returns (sin, cos); x takes the cosine.
  - Seeds: all 509 vanilla emitters have RandomSeed -1 (random per instance in the game); the editor seeds from the entity id.
  - The rigid light's phase is 0 (verified 2026-12-10 in the Linux build): every VFX fire light flickers in sync, each with its
    definition's pattern. The rigid emitters submit each rigid through `add_either_rigid_instance<SIMPLE_RIGID_BODY>`, which builds a
    fresh `RIGID_PARAMS` with `m_light_offset` 0 (the render context's +0x30 above) and `m_alpha` = the rigid's alpha;
    `RIGID_SCENE_NODE_V2::add_instance` passes `m_light_offset` as the phase (`instance_random_offset`) of
    `LIGHTING_NODE::add_point_light_definition_instance` (the named-light submit), only when `m_is_light_enabled`. The battle's other
    rigid draws (entities, buildings, ships, siege pieces, flags) set it to 0 as well. (The map's POINT_LIGHT_INSTANCEs' phase is
    different: `light_phase` in `wce_tile_editor/src/tile_document/view.rs`.) Still open: the game's use of the marker's season mask.
  - The light's radius scale is the rigid matrix's x axis length times `m_alpha`. For an emitter that is not a projected decal, a
    rigid's alpha is the emitter instance's distance fade (`RIGID_EMITTER_INSTANCE::update_particle_alpha`; decal emitters use the
    `VFX_RIGID_ALPHA_*` tweakers over the rigid's life instead). The fade (`EMITTER_INSTANCE::emitter_distance_culling`, also inlined in
    the rigid emitters' `update`) is from the camera distance d and `CullDistances` (x, y, z, w) times s = the effect instance's scale *
    the emitter instance's scale, with b = `VFX_FAR_DISTANCE_CULLING_BIAS` (0): 0 for d < x·s; (d − x·s) / (y·s − x·s) up to y·s;
    1 up to z·s + b; then 1 − (d − z·s − b) / (w·s − z·s) down to 0 at w·s + b; beyond that the emitter is completely culled (no rigids
    drawn). With x = y (most fire lights: 0, 0) there is no fade in. Of the 33 vanilla point-light emitters, the battle fires fade out
    over their last 50-150 m (`library_vfx_fire_smoke_loop` 250-400, `library_burning_flora` 350-500 at quality 0), and the
    `library_burning_*` and `burning_ground*` lights are off within 5·s of the camera and fade in to 15·s (35·s and 50·s at qualities 1
    and 2, from 0).
- **Rigid bursts** (fn 0x11895130): a burst at T makes round(lerp(RigidsPerBurst)) rigids spread over lerp(BurstIntervalLength), each
  living lerp(RigidLifeTime); the next burst is at T + lerp(BurstInterval) + length (Bursts of them unless InfiniteBursts). The fires'
  light keeps one rigid alive (64 s interval and life); the storm lightning (`library_vfx_weather_rain` lightning_point_light: 1-3
  rigids of 0.1-0.15 s every 30-60 s, ParticleScale 400 -> 400 -> 0.2, `vfx_lightning` 4.85 / 4.85 / 5.0, radius 1: a 400 m flash 10 m
  above the camera) is enabled only by `weather_vfx_rain_storm_camp` (the campaign's `C_rain stormy`). The editor draws the weather's
  lights at the camera as well.
- **Seasons.** BOB writes VFXInstance's seasons as a mask into the marker (+0x60, 15 = all four; every corpus instance has all four).
  The editor draws an effect only in its seasons (the terrain look's su / au / wi). The game's check of the mask was not traced.
- **Rigid particles with other models** (debris, mud, splinters, icons, the blood and impact decals of action effects; no tile or
  battle weather effect uses them): each rigid is a physics body (fn 0x11829920: velocity * owner +0x38, orientation quaternion, angular
  velocity, placed by fn 0x1184cf80) of the engine's rigid simulation, not traced further. The editor draws the placed effects' debris
  rigids as ballistic models (`effect_rigids`; assumptions in docs/re/buildings.md, "Collapses between levels"); the decal and icon rigids are not drawn as the game does.
