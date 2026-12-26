# Weather, lighting, VFX and shader files

The files the weather tool reads and writes, as surveyed for the weather plan (2026-10-06; docs/plans/weather.md). The attribute schema of
every element is `docs/re/xml_schema.tsv`; what each attribute drives is `docs/re/environment_to_shader.md`; the VFX runtime is
`docs/re/particles.md`; which file a battle picks is `docs/re/variation_db.md`.

## Battle environments (`weather/**/*.environment`)

Text XML, ASCII, CRLF; 488 files in `data.pack`, more in TDD's `tdd_pack6_weather`. Elements: `LIGHTING`, `POST_PROCESSING`, `FOG`,
`DEPTH_OF_FIELD`, `HDR`, `WEATHER`; `SCENE_NODE_LIST > WEATHER_SCENE_NODE > SKY_DOME > SKYGEN`; `CLOUD_PLANE_MESH > CLOUD >
CLOUD_ELEMENT` (near and far planes, about 60 cloud elements per file); `SUN_MESH`.

Value syntax: plain floats and bools, `rgb(r,g,b)`, `argb(a,r,g,b)`, `variance(a,b)`, `euler(a,b,c)`. The game writes 6-decimal floats and
`'` quotes; an unedited file must save byte for byte.

## Warhammer III's environments (`<environment_file>`)

Warhammer III's 87 `.environment` files (the campaign's too: `weather/campaign/<map>/*.environment`), as surveyed 2026-12-25. Text XML,
CRLF, tabs, 6-decimal floats, `"` quotes in 65 files and `'` in 22.

- The root `environment_file` has a `serialise_version` (11 in 72 files, 9 in 14, 10 in one), `environment_prefab`, `post_processes`
  and, in version 11, `time_of_day`. Its children are the components, each with a `serialise_version` of its own: `lighting`, `sunsky`,
  `sun_mesh`, `fog`, `tone_mapping`, `post_processing`, `bloom`, `ssao`, `depth_of_field`, `weather`, `near_cloud_plane_mesh`,
  `far_cloud_plane_mesh`, `terrain_environment_data`, `audio`, `material_overrides`. A file has those of its version (`bloom` and
  `terrain_environment_data` from 11, `material_overrides` from 10). `legacy_fog` and `legacy_hdr` hold Attila's `FOG` and `HDR`
  settings beside the new `fog` and `tone_mapping`; six files of version 9 have `hdr` instead.
- A colour is a child element of its component: `<sun_colour r="1.000000" g="0.917647" b="0.847059"/>` (some with `a`).
- `component_common accumulate` is in several components; what it does is not known.
- Unlimited distances are written out in full (`3402823346297367662189621542912.000000`).
- `material_overrides`: `override key` (a material) with `parameter name data`, the data being the bytes of a value.
- `<lighting_file>` is the `.lighting` form (5 files, versions 1, 3 and 9): the same components without the sky and clouds.
- `<environment_group_file>` (`.environment_group`, 167 files, battles): several environments by `time_of_day` in one file. The editor
  does not open it; a weather definition's rename writes the names in it.
- `weather_definitions.xml` is as Attila's, with an `audio` attribute on some definitions.

## Weather definitions (`weather/weather_definitions.xml`)

One `WEATHER_DEFINITION_GROUP` of `WEATHER_DEFINITION` rows (name, `type`, `severity`, `vfx1` / `vfx2` precipitation, wind gusts,
vegetation wind); Attila 25, Rome II 13. The engine loads this path only: a mod's copy replaces it. An environment's
`WEATHER@definition_name` names an entry here, case as written. The type enum and the value ranges: docs/re/particles.md, "Weather
definition type and ranges"; who reads them: "Who reads a definition". Old .environment files carry `WEATHER_DEFINITION_REF`,
`WEATHER_DEFINITION_GROUP` / `WEATHER_DEFINITION` and `WEATHER_PARTICLE_DEFINITION` elements of their own (an older layout) that the
game ignores (same doc, "Elements the engine has no class for").

## Campaign and porthole lighting (`.lighting`)

The campaign set as surveyed 2026-11-16 (docs/plans/campaign_environment.md; how the game picks and blends the files: docs/re/renderer.md,
"The campaign map", "Lighting and weather"). No database table names a campaign lighting, sky or cloud file; `campaign_vfx_*` are UI /
event effects. No campaign storm system.

- `.lighting` = `SCENE_ENVIRONMENT` with `LIGHTING`, `FOG`, `POST_PROCESSING`, `DEPTH_OF_FIELD`, `HDR`, `WEATHER`: the battle blocks
  less every scene node (no sky dome, clouds, sun mesh). `WEATHER@definition_name` names `weather_definitions.xml`'s `C_*` entries,
  whose `vfx1` are the `*_camp` precipitation VFX. Campaign files use DOF (`use_DOF='true'`).
- `terrain/campaigns/<map>/environment_collection.xml`: `ENVIRONMENT_COLLECTION@global_lighting`, `ENVIRONMENT_SPHERES/SPHERE`
  (`lighting x y z inner_radius outer_radius`, in the `.terry`'s units). main_attila 11 spheres (global `europe_sp`), TDD's
  rom_third_age 9 (global `lighting/europe.lighting`, bare stems), cha 7, Thrones' vik 3. BOB writes it from the `.terry`'s
  `ECEnvironmentVolume`s (docs/re/terry.md, "Campaign maps").
- `terrain/campaigns/<map>/lighting/<climate>_<season>[N].lighting`: main_attila 4 climates (desert, england, europe, med) x 4 seasons
  x {none, 1..4}, plus `global.lighting`; TDD the same set (most byte-identical); Thrones `{bri,ire,scot}_<season>`; cha region stems.
  Also `lighting/environment_map.dds` (512², DXT1).
- Rome 2: no collection; `light_grid.xml` (`ENV_GRID width=2 height=5`, four `SEASON` blocks of 10 files) and
  `lighting/<season>/<season>_{00..04,10..14}.lighting`, looked up bilinearly.
- The skybox: `campaign_maps/<map>/display/skybox/campaign_skybox.rigid_model_v2` (an RMV2 dome, material `default_dry`,
  `campaign_skybox_diffuse.dds`) and `cubemap.dds` (1024², RGBA16F, 11 mips). Attila (main, bel, cha), TDD, Thrones; Rome 2 has no
  cubemap.
- Placed atmosphere: the kit's 310 `ECVFX` with season masks, built into `particle_emitter_marker.markers` (seasonal
  `weather_attila_campaign_clouds_*`, `campaign_mountain_cloud`, rain / snow / storm spots, lake fog, leaves, blossom...).
  `campaign_display_emitter_marker.markers` has no reader in the DLL (a leftover).
- Leftovers: `terrain/campaigns/<map>/environment/{spring,summer,autumn,winter}.lighting` (`terrain.pack`) and
  `rigidmodels/skybox/default_campaign_*.lighting` (`models.pack`) are old euler-format files (`sun_direction`, `light_colour`,
  `hdr_*`...) that nothing in the game loads; every file of the maps' `lighting/` folders has the new set. `default.environment` (a
  full battle-style sky, identical in Attila, TDD, Rome 2): no campaign reader found (a hypothesis, not checked; the Linux build's
  strings name only `Weather\default\default.environment`, the battle weather's fallback in
  `WEATHER_AUTO_GENERATOR::pick_environment_file`, and `Weather/frontend/frontend.environment`). The weather plan's
  survey (2026-10-06) took the `environment/` files for the campaign's lighting; the campaign survey (2026-11-16) corrected it.
- Porthole / UI lighting: `porthole/**.lighting`, same format.

## No keyframes

Every `.environment` and `.lighting` is a static snapshot. Change over time comes from the engine's cross-fade between environments
(`start_lighting_environment_cross_fade`; linear on every field, docs/re/renderer.md), the wind gust curves of `weather_definitions.xml`
and the per-particle curves of the VFX (`ranged_property`).

## VFX (`vfx/*.xml`)

UTF-16 LE with BOM, CRLF (one shipped file has an odd byte count and is carried as is). `shader_library` (`fx/particle_vfx_library.hlsl`),
`emitters`, `behaviour_chains`, `effect_render_stacks`; `property`, `ranged_property` (curves), `modifier`, `texture_property`;
`vfx_references` to library effects (e.g. `library_vfx_weather_snow`). Weather VFX: `att_bel_weather_*`, `weather_vfx_*`,
`campaign_clouds_*`, `campaign_mountain_cloud`. The VFX tool (`wce_vfx_tool`, docs/plans/vfx_tool.md) edits these files.

The curves of a property are its text: `<curve>|<curve>...`, a curve `<name>,<colour>;<key>;<key>...` in any order of the keys, a
key `t,value`.

**Three Kingdoms** (665 files): the same elements, one emitter list, chain list, stack list and reference list a file, other properties.
What the text of its curves (7,606 texts, 24,708 curves, 39,962 keys) says more:

- A key is `t,value` (7,096 keys), `t,value,in,out` (17,112) or `t,value,in,out,x,y,x,y` (15,754). `in` is how the curve arrives at the
  key, `out` how it leaves it: the first key's `in` and the last one's `out` are nearly always `linear` (in 5,797 and 5,751 of 5,837
  curves). The four numbers are the tangents at both sides, `-0.05,0.0,0.05,0.0` in all but a few. The game's reader
  (`Three_Kingdoms.exe`, the curve reader its effect files go through) gives a key without them `linear`, `linear` and those same
  tangents.
- The interpolations are a table in the executable, 14 words: `linear`, `step`, `step_next`, `exp1` (base 1.41), `exp3` (base 3),
  `log1`, `log3`, `sine` (fade in), `sine_recip` (fade out), `s`, `s_inv`, `bezier_q`, `bezier_c`, `spline`. How each runs is not
  decoded.
- After the last curve comes `:` and a list of the axes, in every text: `:x,1;0,1|y,0;2,3|z,0;4,5` is each axis' name and a flag, then
  its curves by their place in the text (`x_min` 0, `x_max` 1). With flag 0 the two curves are the same in 9,247 of 9,265 pairs, with 1
  they differ in 2,606 of 3,088; whether the game then reads one of them only is not known. One file has `x,0;0.75`.
- 4,272 curves have their keys out of t order.
- `<vfx>` has `spawn_on_terrain` and `ref_spawn_speed` too; a reference has `rot_x`, `rot_y`, `rot_z`, and `start_time_min` and
  `start_time_max` in place of `start_time`; `render_params` has `receive_fog`, `enable_trail_mode` and `enable_simple_lighting`.

## Shaders (`data.pack/fxc/*.fxc`)

5,443 files (DX11 and GLSL). Each is a CA header followed by a standard DXBC blob with an RDEF chunk.
- CA header: magic `0x075BCD15`, the define list (`ENABLE_SHADOWS`, `SM_5_0`, ...), the include list with hashes.
- RDEF gives constant buffer and resource names, offsets and types through `D3DReflect` (dump: `fxc_dump`, `docs/re/shaders/`).
- File names are `<defines>_<source>.hlsl_<stage>_<entry point>`, e.g. `dx11_sm_5_0_rigidstandard.hlsl_ps_ps30_gbuffer`. The include
  lists name the pipeline modules: `gBuffer`, `lighting`, `sky`, `fog`, `weather`, `wind`, `parallel_split_shadowing`, `sm5shadows`,
  `hdr_tone_mapper_shared`, `colorimetry`.

## Database tables

Battle: `battle_weather_types`, `battle_weather_effects`, `battle_sky_types`, `battle_climate_weather_descriptions`,
`battles_to_battle_sky_types_junctions`. Campaign: `seasons`, `campaign_vfx_descriptions`, `campaign_vfx_lookups`. Not edited (scope
decision 2026-10-08: only `warscape_asset_variation_db`, docs/re/variation_db.md).

## Checking the renderer's inputs

No whole-frame comparison with the game (a battle frame has too much other content, and battles cannot be started from the command line).
The game's own shaders run, so what is checked are their inputs: constant buffer values from a full memory dump of the game in a battle
(Task Manager > Create dump file; RenderDoc runs the 32-bit game out of memory unless it loads few packs at low texture settings,
docs/re/water.md), read by `scripts/re/dump_cbs.py` and compared with what the editor
computes from the same file (`wce_render` example `env_vs_dump`); render target formats, pass order and sampler states from the same dump.
