# Three Kingdoms' battle renderer: what differs from Attila's

`wce_render` knows the game from its files (`RenderGame::ThreeKingdoms`). Its passes are Attila's; this file records what 3K does
otherwise.

## The shader containers (fxc version 5)

`fxc/` of `data.pack`: 3 467 files, 3 461 of them container version 5 (6 are version 4), Attila's signature 0x075BCD15. Version 5 keeps
version 4's header (defines, source timestamp, includes) and then lists its shaders: a u32 count, then a u32 size and a DXBC blob each.
Pixel, compute, hull and domain shaders have one; 613 vertex shaders have two, the second a small variant (no `SV_Position` output;
what the game uses it for is not traced). rpfm_lib reads and writes it (`Fxc::extra_shaders`; all 3 467 write back byte for byte); the
renderer creates the first blob. All of them reflect (shader model 5.0, `SHEX`).

## Shader names

Attila: `dx11_[<defines>]sm_3_0_<family>.hlsl_<stage>_[<stage>30_]<entry>`. 3K:
`dx11_<family>.hlsl_[<defines>]sm_5_0__<stage>_[<stage>40_]<entry>`, 282 families. The defines that matter are `enable_shadows_` (and
`enable_point_shadows_point_shadows_hardware_gather_5_0_` for the point lights). `game::three_kingdoms_shader_names` lists the 3K names
that may hold an Attila name, the shadows variant first; the shader library reads the first a pack has (`ShaderLibrary::set_names`),
the passes keep asking by Attila's name.

Renamed beyond the pattern:

| Attila | Three Kingdoms |
|---|---|
| `rigidcommon` (vertex, hull, domain) | `rigidstandard` |
| `weightedcommon` | `weighted` (also `fx__weighted`) |
| `rigidcommon ps30_shadow` | `fx__rigidcommon ps40_shadow` (no texture, no alpha test) |
| `rigidcommon ps30_shadow_alpha_test` | `rigidstandard ps40_shadow_alpha_test` (discards by `t_base_colour_map`'s alpha) |
| `weightedcommon ps30_shadow` | `fx__weighted ps40_shadow` (discards as well); `weighted ps40_shadow_noclip` for the opaque materials |
| `pointlight*falloff ps30_slm_highdef`, `_skinlm_highdef` | `ps40_slm`, `ps40_skinlm` |
| `hdr_to_screen ps30_main_high` | `ps40_main_sm40` |
| `rigidprojecteddecal ps30_diffuse`, `_parallax` (and `_bugged`) | `ps40_diffuse_main_standard`, `ps40_parallax_main_standard` |
| `gaussianblur *_wide` | without `_wide` |
| `ps30_alpha_blend_40` | `ps40_alpha_blend` |

Attila's shaders that have no 3K file, their passes built otherwise in 3K:

- **Terrain:** `rigidterrain` has `blend1/4/8_battle[_lq]`, `terrain_to_gbuffer_battle_ss[_lq|_no_far]`, `global_blend*`,
  `custom_geom_gbuffer[_blend]`; no `vs30_geom` / `terrain_composite` / `shadow`. `rigidterrainblend`: `vs40_main`, `vs40_shadow`,
  `ps_terrain_material[_global]`, `ps_depth_pass`.
- **Tone mapping:** `hdr_tone_mapper` keeps `ps_blur_x/y`, `ps_high_pass_luminance_cutoff`, `vs40_main_hdr`, `cs_upsamplecombine`; the
  luminance statistics and the tone mapper itself are elsewhere (`autoexposurecs` computes them: `cs_compute_tone_mapper_brightness`).
- **SSAO:** compute shaders (`ssao cs50_collect`, `_sweep`, `_new_*`, `_downsample_depth`).
- **Battle fog:** `battlefog ps40_main_extinction` and `_inscattering` (`_lq`) instead of `ps30_main`.
- **MSAA depth resolve:** `ps_resolve_<n>x_closest` / `_farthest`.
- Particles (`particle_vfx_*` compute shaders), OIT (`vfx_composition_*mboit*`), reflections blur, god rays, MLAA, the depth of field.

## Tone mapping (from the shaders' code)

No luminance pyramid, black / white points or S-curve as Attila's: three passes, all drawn by the renderer (`post_3k.rs`). The first
runs where the environment's `tone_mapping` has `auto_exposure='true'` (48 of the release's 56 `.environment` files, none of its 50
`.environment_group`): `g_use_auto_exposure` is 1 in the captured battle (evening_04, `true`) and 0 in a captured campaign (`false`).

1. **Auto exposure** (`autoexposurecs cs_compute_tone_mapper_brightness`, one group of 32 threads). Thread i < `g_used_focal_points`
   averages the luminance (Rec. 709: 0.2126, 0.7152, 0.0722) of `t_light_accumulation` along a cross of `g_focal_cross_radius` texels
   (a row and a column) around focal point i (`g_focal_points[i].xy`, uv); thread 0 averages the points' averages: `avg`. With the
   previous exposure `prev` (`g_auto_exposure_output_buffer[0]`, a 4-byte structured UAV kept across frames):
   - `prev <= 1e-6` (the first frame): 1.
   - else `want = clamp(sqrt(2^g_target_exposure / avg), b - c, b + c)` (b `g_tone_mapping_brightness`, c
     `g_max_relative_correction`); `t = saturate(|want - prev| / ((1 - g_sensitivity) * prev))`; `x = prev + t * (want - prev)`;
     rising: `min(x, prev + dt * g_adaptation_speed.y)`, falling: `max(x, prev - dt * g_adaptation_speed.x)` (dt `g_delta_time`).
   The focal points are the engine's (the captured ones: "The game's values" below). In the game the exposure starts at 1 and gets to
   the picture's in seconds. The renderer takes that at once in a first frame, after a cut and for another environment.
2. **Bloom** (the battle capture, events 5789 - 5973, at 1920 x 1080):
   - `hdr_tone_mapper ps_high_pass_luminance_cutoff` at full size: `c * saturate(luma(c) - max(g_bloom_threshold, 0)) *
     g_bloom_strength` (`bloom_buffer`; the capture: 3.0 and 0.1).
   - Five levels, 960 x 540 down to 60 x 33 (each halved, rounded down). Per level: `depthoffield cs_downsample` (one bilinear sample
     at the output texel's centre, 32 x 32 groups) from the level above, then `ps_blur_x` and `ps_blur_y` at that size.
   - Back up, `hdr_tone_mapper cs_upsamplecombine` (32 x 32 groups): `max(A, B)` at B's size. A is the level below (bilinear), B this
     level's blurred target. Four dispatches, 120 x 67 to 960 x 540.
   - `hdr_to_screen` reads the 960 x 540 result as `g_hdr_rgb_bloom_texture`.
   - Samplers: point for the high pass and the blurs, linear for the compute shaders and the bloom in `hdr_to_screen`, all clamped.
3. **`hdr_to_screen ps40_main_sm40`**: `c = hdr + bloom`; `e = g_use_auto_exposure ? exposure : g_tone_mapping_brightness`, `k = e^2`,
   `L = luma(c)`, `w = 1 / g_tone_mapping_burn - 0.999`; `c *= (k L (1 + k L / w) / (1 + k L)) / L` (an extended Reinhard, 0 where L =
   0); `c = saturate(c * g_brightness) ^ g_inv_gamma_output`; `p = colour_matrix * (c, 1)` (rows 0 to 2); the output is `lut_1(p) *
   lut_weights[0] + lut_2(p) * lut_weights[1] + lut_3(p) * lut_weights[2]` (`lut_weights`: three floats at a 16-byte stride), or the
   `lut_secondary_*` set where `screen_stencil_texture` has bit 128. `overscan` scales the texture coordinates (1),
   `require_distortion_composition` adds the distortion offsets (1 in the captured battle; the renderer has no distortion target for
   this game yet and sends 0); `camera.g_screen_size` = (w, h, 1 / w, 1 / h).

The LUTs: `lut/<post_processing@lut_texture_file>.dds`, uncompressed 32 x 32 x 32 volume textures (B8G8R8A8); 21 of the 71 files are a
`<name>_rec.dds`, and 12 names have only that one (`over1` to `over5`, `blue3`, `morn1`, ...): it is taken for them. The renderer takes
the environment's `lut_texture_file` at weight 1 (the capture's weights: 1, 0, 0) and builds the colour matrix from `post_processing`'s
brightness, contrast, saturation and hue as for Attila; a table that is not there is replaced by `lut/default.dds`. 11 of the release's
56 `.environment` files name one of the 12. The game takes the name as a key of its variation database (`battle_lut_textures`), whose
table for the records mode is the `_rec` one and for the romance mode another; the renderer does not ask it. What the game uses the
other two slots and the secondary set for (a blend between environments) is not traced.

## Textures and samplers

Attila's shaders give a texture and its sampler one name (`s_sky`, `g_hdr_rgb_texture_sampler`); 3K's name them apart: `t_<x>` /
`s_<x>` (12 288 pairs in the packs), `<x>_texture` / `<x>_sampler`, `<x>` / `<x>_sampler`. The shader library adds the Attila-style
names of each 3K texture to its slots (`shader_lib::texture_aliases`), so the passes bind as they do for Attila.

## Light scales

- **The sun**: the file's linear colour times `lighting@sun_colour_scale` (10 000 to 105 000 in the release's 56 `.environment` and 50
  `.environment_group` files), no further factor (Attila's has 5 000), as the capture has it ("The game's values" below).
- **The ambient cube**: the file's six colours, linear, times `ambient_cube_hdr_scaler`, whatever `use_custom_ambient_cube_colours`
  says: the files store the generated cube (the capture's six faces are exactly these; `sky.rs`, `apply_engine_ambient`).
- **The sky dome** (`ps40_skygen`, which applies no scale of its own) is drawn only for an environment with `render_skydome='true'` (2
  of the release's) or without a prefab's sky model. An assumption: `lighting@sky_colour_scale` (51 000 to 300 000; 0 in
  `default.environment`) over 80 000 (`environment_apply::TK_SCALE_UNIT`) stands where Attila's sky light factor (1 to 5) does.

When no Three Kingdoms weather is selected, `Renderer::tk_default_environment` uses `weather/editor_default.environment`.
This gives the sample scene the game's `3k_sky_blue_1` sky. The fallback `weather/default.environment` has a black sky
and no prefab. The packed building folders include ships, mountains and individual roof pieces. For its flat test
ground the Three Kingdoms sample map picks freestanding structures such as city gates, market stalls, tents and wells.
It skips untextured blockouts without a companion `.wsmodel`. These choices affect only the sample map.

In `render_check` the first draw on a GeForce RTX 4070 Super sometimes produced different normals from later draws
on the same device. The depth, colour and specular targets matched. This was not seen on the Radeon adapter.
The check exercises the first draw separately, then compares two new renderers after the device has drawn the scene.
The normal and gloss target and the final pixels must both match exactly. The cause of the first-use difference is open.

## Fog

`battlefog` `ps40_main_extinction_lq` multiplies the lit scene, `ps40_main_inscattering` adds the fog's light (`passes.rs`,
`pass_fog_3k`; what they read: "Battle fog" below). The constants of `fog` come from the file's `fog` component, those of `fog_legacy`
from its `legacy_fog` (distances and strengths 0 in every file of the release). `g_fog_density_constant` is the file's density squared,
`g_fog_density_height` twice its height density squared. The view's fog amount scales both: they stand in the exponent, so 0 is no fog.
A view from higher over the ground than the game's camera goes (90 m, `battle_cameras`) has it thinned by as much as it is higher, like
the views past the game's far plane: otherwise a large tile seen from above is all fog.

## Constant buffers

Bound by name, as for Rome 2. Some are named otherwise: `camera` is Attila's `camera_VS_PS` (the library declares and binds it under
Attila's name, `shader_lib::attila_cbuffer_name`); `fog` / `fog_legacy`, `tint_colours`, `dynamic_light_PS`, `environment_PS`,
`vegetation_params` and others have none and are set under 3K's names, those that a ported pass reads. `camera` is 944 bytes (Attila's
576): it adds previous-frame matrices (`prev_view_projection`, `prev_inv_view`, `prev_camera_position`), the times (`prev_time_in_sec`,
`real_time_in_sec`, `update_time_in_sec`) among others; the variables the renderer writes keep their names. `shader_info` (wce_d3d11,
`WCE_GAME_KEY=three_kingdoms`) prints every shader's.

## Models

RMV2 versions 7 and 8 (rpfm_lib reads them) are drawn (`wce_formats::rigid_model::drawn_version`): the static meshes' vertices are
written back in version 6's 32-byte layout, which the 3K vertex shaders read with the same semantics; the skinned ones in version 8's
(32 bytes for two bones, 36 for four: a colour after Attila's elements), whatever version the file has. `rigidstandard vs40_main` takes
the instance as Attila's rows POSITION1..7 (1 to 3 the world rows) plus POSITION8 (xyz) and POSITION9 (x), which it only passes on to
pixel shaders that do not read them (`ps40_gbuffer`): the rigid layout aliases them onto the last row.

The materials are physically based: `ps40_gbuffer` samples `t_base_colour_map`, `t_material_map`, `t_colour_mask_map`, `t_normal_map`
(rpfm_lib's `TextureType::BaseColor` 27 and `MaterialMap` 29). The model cache puts the base colour in the diffuse slot and the
material map (linear) in the specular slot where a material has no Attila texture (`model_cache::pbr_kind`); the shader library finds
those slots under Attila's names. The G-buffer it writes (o0, o1, o2 and o5.x, the pixel's object id) is not Attila's packing: the
editor's G-buffer debug views, which read it as Attila's, show nothing right for 3K. The models' shaders write no z / w channel (3)
(`rigidstandard ps40_gbuffer` declares no o3): the game reads its depth from the depth-stencil, and the renderer copies that into the
channel for its passes (`fill_depth_channel`), once the geometry is drawn and again with the waters.

An object has no opacity: a building's record in the tile files has none, and `rigidstandard ps40_alpha_blend` puts out the base
colour's alpha only. An object that the editor's `opacity` makes see-through in Attila is drawn solid (`DrawSet::never_faded`).

120 models (118 props, 2 of the buildings' folder) hold the meshes of their destroyed state beside the intact one's
(`piece01_destruct02_lod01`, `piece01_destruct01_lod01`): only the lowest state is drawn (`model_cache::keep_intact_state`). A
building's destroyed pieces are files of their own.

A `.wsmodel` (XML, `wce_formats::wsmodel`) names a rigid model and a `.xml.material` file for each of its meshes, whose textures take
the place of the rigid model's own (`s_xml_base_colour` or `s_xml_diffuse`, `s_xml_normal`, `s_xml_mask`, `s_xml_surface_map`); the
material's own shader draws the mesh where the renderer knows it ("Material shaders" below). 308 rigid models are shared by `.wsmodel`s
of different materials (the coats of the horses, the flags), so a model is told from another by the path it was asked for by, not its
rigid model's. Of the 1,693 rigid models of `rigidmodels/buildings/`, 1,298 have a `.wsmodel` beside them, which gives them its
materials; so do 706 of the other 1,356 of `rigidmodels/`. The `.wsmodel` beside 93 more (the campaign's trees in their seasons) names
another rigid model and is not taken.

## Material shaders

An `.xml.material` names a shader, `shaders/<name>.xml.shader`: a list of techniques (one a pass: shadow, G-buffer, point light
shadow), each with its vertex and pixel shader's entries and its full state. The compiled files are
`dx11_shaders__<name>.xml.hlsl_sm_5_0__vs_<entry>.fxc` and `..._enable_shadows_sm_5_0__ps_<entry>.fxc`. `shaders/<name>.xml` is the
node graph the shader was generated from.

- A material's texture slot `s_xml_<x>` is `t_xml_<x>` in the compiled shader (its sampler `s_xml_<x>`), its parameter `<x>` is
  `sp_<x>` of the cbuffer `shader_params`, whose layout is another in every shader.
- What a material leaves out has its default in the graph: the nodes `NODE_CONSTANT_TEXTURE`, `NODE_CONSTANT_FLOAT` ... with a
  `CustomName` (`XmlMaterial::parse_graph`). Of the 90 materials of `rigid_rgb_mask` one leaves out three normal strengths and
  `random_uv`; their default is 1.
- A texture is a file (`<source>`) or a key (`<asset>`) of the asset variation database's namespace `battle_texture`, which has a file
  for each climate: `glb_rock_base_colour_1` is one of the subtropical, temperate or arid mountains'. The renderer takes the file of
  the scene's climate, and the temperate one in a climate the database does not know, as the
  ground's textures do. The database's `default` has the subtropical rocks, and for the ground only `default_base_colour.dds`.

`renderer/xml_material.rs` draws a mesh with its material's shader for the shaders of `MATERIAL_SHADERS`, whatever its rigid model's
material type is; the others are drawn as their rigid model's material type, with the textures that type knows (TerrainBlend, which 3K
has no shader for, as the default material). A shader can join the list when its G-buffer pass takes nothing but the rigid instance,
the material's textures and `shader_params`; one that needs more (the campaign's shroud, the ground's textures) needs that bound first.
The battle maps' water and the dark in the mines' pits are in the list too ("Water" below).

| Shader | Models | What it does |
|---|---|---|
| `rigid_rgb_mask` | 95 | rocks, cliffs, the mountains round a battle: three tiling base colours, normals and surface maps at uv x `tiling_scale` + the instance's POSITION5.yz x `random_uv`, laid over each other by the mask's red, green and blue; the model's own normal map and occlusion on top |
| `rigid_rgb_mask_assetdb` | 17 | the same without `random_uv` (POSITION5.yz is added as it is), the nine tiling textures keys of the database |
| `rigid_rgb_mask_assetdb_terrain_blend` | 3 | cliffs and rock debris: that with two tilings, the first where the other shader has its third, and the ground laid over it by the mask's blue |

No rock shader has a base colour texture: drawn as their material type, these meshes are white or have the textures of the rigid model
itself. The G-buffer technique's states are the rigid meshes' (cull back, less or equal, stencil 1); shadows are cast by the rigid
meshes' shadow shader, the masks having no alpha. A texture is read in the format its file has, as in the game's draws: base colours,
masks and occlusion maps are DX10 files that say sRGB (one occlusion map is a DXT1 file, linear), normals and surface maps are linear.
A surface map is metalness, roughness, nothing, occlusion. Nine normals, surface maps and occlusion maps the game's materials name are
in no pack; a flat normal, a rough surface and white stand in.

The light's shader takes the ambient light times the smaller of the surface map's occlusion and the SSAO. In eleven of the 643 surface
maps under `rigidmodels/` the occlusion is 0 all over (`3k_set03_red_columns`, `3k_palace_roof`, `3k_districtwall_set_03_white` ...):
what has them is black where the sun does not reach, as the towers on the walls of a Han city.

The `_terrain_blend` shaders (rocks, cliff faces, the cities' canals; TerrainBlend by their rigid models) have a G-buffer pass of their
own, `ps_main_terrain_blend`, which lays the ground's textures over the mesh: by the mask's blue, or for `rigid_default_terrain_blend`
where the vertex colour's alpha is low. The renderer does not draw the ground's share yet: the three models of the table have
`rigid_rgb_mask_assetdb`'s shaders, the others the default material's, and end on the ground with a hard edge.

In a capture 12 of 48 instances of `rigid_rgb_mask_assetdb` have a POSITION5.yz, the others and all 60 of `rigid_rgb_mask` 0. Where the
game takes it from is not known; the renderer sends 0, so such rocks have the same texture at another place. The game's samplers have a
mip bias of -2 in these draws (48 of 48), the renderer's none: its rocks are softer.

`xml_material_check` (wce_render) goes through every `.wsmodel` of the packs: each texture and parameter the listed shaders read must
be given and be in the packs, in every climate. It also counts the models that are still without a colour, by shader: the campaign's
water most of all.

## Water

The materials of water have the shaders `water`, `battle_dynasty_waterfall_01`, `water_vtx` (the battle tiles' rivers), and the
campaign's `campaign_water` and `campaign_small_river`, which are not drawn yet. Each but the last has one technique,
`SVT_DEFERRED_OPAQUE_GBUFFER`: `vs40_main` and `ps_main_deferred_opaque_gbuffer`, cull back, less or equal, depth written, stencil 1,
no blending. There is no shadow technique: water casts none. The pixel shader lights the water itself and writes the G-buffer's normal,
colour and material and the light buffer.

In a capture of the campaign the draws come after the directional light and a half-size copy of the lit scene, and before the fog. What
the pixel shader reads beside its material:

| Input | In the game | In the renderer (`water_3k.rs`) |
|---|---|---|
| `g_refraction_texture` | the half-size copy | the same (`water_refraction`) |
| `gbuffer_channel_1_texture` | a copy of the normals | the same |
| `gbuffer_channel_4_texture` | a copy of the depth-stencil | the depth channel |
| `t_environment_array` | the scene's probe | the same |
| `t_world_spherical_harmonics` | a 1 x 1 stand-in, on the campaign | the scene's grid ("World spherical harmonics" below) |
| `t_cloud_shadow` | the environment's | the same, white without one |
| `t_shroud` ..., `t_ink_...` | the fog of war | off |
| `t_dynamic_shadows` | the sun's cascades (the `enable_shadows` variant) | none: the variant without shadows |

`water` is the shader of the city canals, of the lake round a Nanman city and of the river at the Red Cliffs. A canal's water is a
plane of four vertices that have a position and a uv only (vertex format 8); the renderer adds what the shader reads beside them: the
normal up, the tangent along x, white.

It is also the shader of the flat surfaces in the object files, the water of farms, marshes, salt pans and rice fields
(`CUSTOM_MATERIAL_MESH_LIST`). They have positions only. The vertex shader takes what
a battle river's vertex has, and the pattern goes by the place in the world. ASSUMPTION: the normal is straight up.

The dark in the pits of the strip mines is such a surface too, with the shader `battle_terrain_holes` and its one technique,
`SVT_DEFERRED_ALPHA`: the depth tested and not written, One / InvSrcAlpha. Its colour is the material's `fog_colour`, black, in the
scene's fog, its opacity the distance from the surface to what lies under it over `pixel_depth_fade` (2 or 8). ASSUMPTION: it is drawn
after the fog.

`battle_dynasty_waterfall_01` lifts its model onto the map's low resolution height map in the vertex shader; the renderer's instances
are on the ground already, so its scale is 0 here.

`water_vtx` takes the 48-byte vertices of a tile's river model as they are: the position and 1, four floats (across x 0.1, along, the
tile's u, v), the normal, tangent and bitangent, a colour. The pixel shader's uv is the first two floats times `uv_scale`; an
instance's POSITION6.x turns the flow round (times 1 - 2x).

A tile's river model names its material itself. The renderer draws every river with the battle rivers' (`materials/battle_river`),
which 47 tiles name. The other rivers look different in the game: ten tiles, the temples and the river mouths among them, name the
campaign's `campaign_water_plane_default`, Changban `battle_water_red_cliffs` (the shader `water`), `dynasty_subtropical_01` a
waterfall's.

## Cuts in the ground

The canals of a Han city, the rice fields' water and the mines' pits lie under the level of the ground, and the object files cut it
open over them (`TERRAIN_STENCIL_TRIANGLE_LIST`). The game draws the cuts' triangles, which lie 0.1 over the ground, with
`dx11_rigidterrain.hlsl_sm_5_0__vs_vs_stencil` and no pixel shader. ASSUMPTION (not captured): what it does them with the depth. The
renderer (`ground_cuts_3k.rs`) draws them into the depth buffer before the ground, which is left out under them so and still covers
them where it is in front, as a hill does. After the ground it puts back the depth of the models that are seen in a cut.

## Lighting

`directionallight ps40_slm_highdef` (shadows variant) reads the G-buffer channels 1 to 4, `t_shadow` (a screen-space shadow mask, 2D:
3K resolves its cascades into it first, `screen_space_shadows`: "Shadows" below), `t_ssao`, `t_cloud_shadow`, `t_fog_of_war_mask`,
environment probes (`t_environment_array`, a cube array weighted by `environment_PS`) and spherical harmonics
(`t_world_spherical_harmonics[_array]`, `lighting_VS_PS.g_use_spherical_harmonics*`), with `g_ambient_fudge_factor` (the file's
`ambient_fudge_factor`). The renderer (`passes.rs`, `directional_light`) binds the shadow mask, the environment's cloud shadow texture
with a wrapping sampler (it scrolls and tiles; white for an environment without one), a probe baked from the scene, at weight 1
("Environment probes" below), and the harmonics once their grid is made ("World spherical harmonics"; the ambient cube until then).
Not drawn yet: the SSAO and the fog of war (white).

## Anti-aliasing

3K's `gfx_aa`: 0 off, 1 FXAA, 2 TAA, 3 TAA high, 4 / 5 MSAA 2x / 4x (Attila's 2..4 are MSAA). Read as Attila's, the default 2 made a
multisampled G-buffer whose resolve shaders 3K lacks (nothing reached the one-sample targets). Until 3K's anti-aliasing is ported the
renderer draws it with one sample and no MLAA.

## Terrain (from the shaders' reflection, `dx11_rigidterrain*.fxc`)

3K's battle ground is drawn as Attila's, in screen space over its geometry's depth, but with 3K's PBR texture arrays (what the renderer
gives each pass: "The battle tile terrain pass" below):

1. **Blend.** `vs40_blend` + `ps40_blend{1,4,8}_battle` (one per number of the tile's textures; `_lq` variants).
   - Textures: `t_normal_map`, `t_blend0_map` (+ `t_blend1_map` for blend8), `t_alpha_map`, `t_overlay_color_map`, `t_lf_normal_map`,
     `t_base_colour_array`, `t_normal_roughness_occlusion_array`, the mid-distance detail colour and NRO maps, `t_depth_r32f_texture`,
     `t_derivatives_map`.
   - Constant buffers: `camera`, `vs_height_map_cb` (224 bytes: LF/HF height scales, `g_layer0..3_texture_index`,
     `g_layer0..3_blend_params_index` and the battle's sizes), `ps_height_map_cb` (304 bytes: mid/near distance details, normal scales,
     far blend, the grid transform and colours, `g_tile_aabb`, `g_lf_height_range`), `ps_texture_array_cb` (29 248 bytes:
     `g_blend_pixel_scale_array[400]`, `g_near_and_mid_distance_params[400]`, `g_layer_exempt_groups`, `g_global_blend_indices[1024]`,
     `g_global_blend_season_offset`).
2. **Resolve.** `vs40_terrain_to_gbuffer` + `ps40_terrain_to_gbuffer_battle_ss` (`_lq`, `_no_far`): `t_terrain_base_colour_map`,
   `t_terrain_normal_map` and `t_terrain_material_map` (the blend pass's targets), the far albedo and normal, depth, into the G-buffer.

A tile's `blend0.dds` (and `blend1.dds`) RGBA hold the weights of its variation's texture set's 8 textures (`red0` .. `alpha1`), which
sum to 255 per pixel. The textures are `terrain/textures/battle/<climate prefix>_<name>[_<season>]_base_colour.dds` and
`..._normal_roughness_occlusion_map.dds`: `ard`, `cld`, `sbt`, `tem`, `dyn_tem`, `dyn_sbt`, `nanman`, else `gen_<name>`. 246 of the 789
battle tiles use more than 4 texture groups, so Attila's 4 x 4 blend model can't hold 3K's ground.

## The game's values (the battle capture: a RenderDoc capture of a custom siege of Chang'an at deployment, vanilla)

Read from the replay: the constant buffers of every draw binding these blocks. A dump of them as floats shows a whole number as a tiny
one, not as 0 (1 as 1.4e-45, 17 as 2.4e-44): read the words of an `int` as whole numbers.

- `tone_mapping`: `g_tone_mapping_brightness` 1.8, `g_tone_mapping_burn` 0.04 (the environment's, evening_04), `g_use_auto_exposure` 1.
  In a campaign whose file has a burn of 0 the game sends 0.05 (one sample; the renderer does the same).
- `Auto_exposure_cb`: `g_target_exposure` -2.5, `g_adaptation_speed` 0.08 / 0.08, `g_max_relative_correction` 0.2, `g_sensitivity` 0
  (all the environment's), `g_used_focal_points` 17: the centre (0.5, 0.5), then 16 on a circle of radius 0.15 (in uv) from (0.65, 0.5)
  in steps of 22.5 degrees; `g_focal_cross_radius` 5.
- `colorimetry_VS_PS`: brightness 1, gamma 2.0 (inverse 0.5).
- `hdr_to_screen_PS`: `colour_matrix` rows (0.8617 0.0617 0.0617 0) (0.0609 0.9609 0.0609 0) (0.0082 0.0082 0.9082 0) (0 0 0 1),
  `lut_weights` 1 0 0, `overscan` 1, `require_distortion_composition` 1.
- `lighting_VS_PS` (the directional light, event 5104): `sun_direction` (0.918, -0.397, 0), `sun_colour` (50 000, 29 299, 16 723): the
  environment's sun scale times the linear colour; ambient cube faces 0.04 .. 0.26; `g_ambient_fudge_factor` 2; spherical harmonics on
  (`g_use_spherical_harmonics` 1, 9 terms, fadeout 16; `_array` 0); `g_apply_environment_specular` 1 (3K's shader does not read it);
  `g_skin_enable` 1; `environment_PS` one environment, weight 1.

## The battle tile terrain pass (the battle capture, events 451 to 667)

`terrain_3k.rs` draws the ground as the game does, in three steps. The shaders are matched to 3K's `.fxc` files by their DXBC checksums
(all of the family `dx11_rigidterrain.hlsl_sm_5_0__`):

| Pass (events) | Vertex shader | Pixel shader |
|---|---|---|
| Geometry (451) | `vs_vs41_geom_new` | `ps_ps_depth` |
| Blend (601 to 648) | `vs_vs40_blend` | `ps_ps40_blend8_battle` |
| Resolve (667) | `vs_vs40_terrain_to_gbuffer` | `ps_ps40_terrain_to_gbuffer_battle_ss` |

The `_lq` and `_no_far` files of the resolve hold the same blob. After them the game draws the shroud (703 to 750) and the grass (from
783).

**Geometry.**

- Slot 0 is the grid vertex, POSITION0 (the game's `R16G16B16A16_FLOAT`; the renderer's grid has `R32G32B32_FLOAT`), slot 1 per
  instance POSITION1..3, the world rows.
- `ps_depth` writes the distance from the camera along the pixel's ray (`viewz`), which the blend reads as `t_depth_r32f_texture`:
  `world = camera_position + normalize(v1 - camera_position) * depth.y`; an orthographic camera (`g_frustum_points[7].w` not 0) takes
  the frustum points instead. A small shader of the editor's own (`ZW_PS`) first writes the depth channel the editor's passes read, and
  the stencil mark.
- The game's vertex shader also reads the battle's LF (`t_low_res_height_map`, 512 x 512 R16_UNORM) for the ground beyond the tiles:
  `vs_height_map_cb` has `g_height_map_lf_scale` 4000, `_hf_scale` 1, `_vertical_offset` 20, `g_world_dimensions` 16384^2,
  `g_lf_uv_offset` 0.5, `g_battle_size` (64, 64), `g_battle_full_size` (892, 703), `g_battle_position` (310, 475),
  `g_lf_terrain_z_scale_factor` 1, `g_far_terrain_scale` 1. The renderer's grids carry their heights already.

**Blend**, a box of 36 indices per tile into three buffers (base colour, normal, material), added up where the stencil is marked.

- The instance row, 100 bytes:
  - TEXCOORD0.xyzw, TEXCOORD1.xyzw: the slices of the tile's eight textures in `t_base_colour_array` and
    `t_normal_roughness_occlusion_array`, in the order of its variation's texture names (the Han city tile: 0 10 9 20 21 22 7 8 for
    grass0 stones1 forest0 city1 city2 city3 dirt0 dirt1; unused slots 0);
  - TEXCOORD2.xyz, TEXCOORD3.xyz: the tile's box, min and max;
  - TEXCOORD4: x the tile's turn, 0 to 3 quarters clockwise seen from above (all four are there; the pixel shader turns the maps' uv
    and the normal by it: with 0, u runs along x and v along z); y 3 on every tile, not read by this shader; z 1 for the textures' near
    repeat, 0 for the far one (seen on the tiles further out);
  - TEXCOORD5.xyzw, TEXCOORD6.xyzw: the eight textures' rows of `g_blend_pixel_scale_array` and `g_near_and_mid_distance_params`.
- `ps_texture_array_cb`: a row of `g_blend_pixel_scale_array` is (near repeat in metres, far repeat in metres, mid-distance strength,
  0), and of `g_near_and_mid_distance_params` four more floats of the climate's texture record (the record's floats 2, 3, 6 and 0, 1,
  4, 5 in `wce_scene::render_scene::TkArray`). Setting the second value to 0 removes mid-distance detail and makes the ground
  about twice as bright.
- `ps_height_map_cb`: `g_mid_distance_details` (51.2, 194.56, 3, 2), `g_mid_distance_normal_strength` 1, `g_mid_distance_slope` (0.8,
  0), `g_normal_scales` (0.5, 1, 1).
- Textures: the tile's normal map, `t_blend0_map` and `t_blend1_map` (its weights, 4 + 4 channels), `t_overlay_color_map`,
  `t_lf_normal_map`, the climate's mid-distance detail maps and the two arrays. The game makes the arrays for each battle from its
  tiles' texture names (the captured cold climate's: 23 slices), so their order means nothing; the renderer uses the newest array in
  the scene. The derivatives map is neutral in the renderer.
- `t_alpha_map` is the tile's fade over its border (docs/re/battle_maps.md, "Tile seams"): its red times 1.1 less 0.1 weighs all three
  targets, and below 0 the pixel is left out. The resolve divides by the sum of the weights so neighbours cross-fade. The renderer
  uses these maps at all distances. Attila and Rome 2 use baked colours for distant tiles.
- The shader goes through the eight textures: the weight from blend0 or blend1 (channel order 3 2 1 0, then 4 5 6 7); where it is over
  0 the slice and the row, uv = world xz over the near or the far repeat; the sample's alpha is a height for the height blend.

**Resolve**, a full-screen quad (POSITION, TEXCOORD at 12, COLOR `B8G8R8A8_UNORM` at 20) that turns the three buffers into the
G-buffer. The game also gives it the battle's far maps (`t_far_albedo` and `t_far_normal`, 8192^2), blended in from 800 to 1 000 m
(`g_far_blend_range`, `g_far_tile_distance` 1500). The renderer has none and sets the distances out of reach.

A terrain without this game's material (the editor's own ground, a tile whose material fails) is drawn as a plain ground by a shader of
the editor's own (`PLAIN_PS`).

## Environment probes (the battle capture)

- `t_environment_array` is a render target: 512 px, 10 mips, 108 slices (18 cubes), R16G16B16A16_FLOAT. It is used only as a
  pixel-shader input (21 events) and never written in the frame, so it is filled earlier: a run-time bake.
- No pack ships the cubes. `commontextures/game_hdr_cubemap.dds` (1024 px, 11 mips, A16B16G16R16F) is another landscape (blue sky,
  snowy mountains), about 100x brighter, and correlates under 0.31 with any face.
- The weather file asks for the bake: `<lighting auto_gen_cubemap_set='true'>`, with the sky from
  `environment_prefab='prefabs\3k_sky_evening_3.bmd'` (evening_04).
- Cube 1, decoded, is the battle's scene seen from one point: the frame's sunset sky, outfield hills, trees, blossom trees, fences.
  Face means 0.02 - 0.08 (the top is the sky). 15 of 18 cubes have a +y mean of 0.038 - 0.039 (cube 3 0.007, cubes 0 and 11 about
  0.035) and different ground, so these are most likely 18 points of one scene.
- Mips: each is exactly the 2x2 box mean of the one above (GenerateMips), not a roughness convolution.
- BMD 35 `LIGHT_PROBE`: position, radius f32, is_primary bool, height_mode, meta_tags. settlement_city_han_a: small_walled has none,
  medium has one (radius 700, not primary). Where the 18 points sit is open.
- The renderer's (`probe_3k.rs`): one cube of the same size above the battle's centre, drawn from the scene, a face a frame, and again
  15 frames after the last change of the scene, its loading models, the weather or the fog switch. Its faces have the weather's whole
  fog.
- Weights: every one of the 21 draws reading the array (the directional light, the water, the transparents) has `environment_PS` count
  1, index 1, weight 1. The battle blends nothing: one cube lights everything, so where the other 17 stand does not change this frame.
  The renderer's one cube at weight 1 is the same.
- The cube has the trees' shadows on its ground. The renderer's faces have none: its cascades are the main view's.
- Sky (cube 1 against `skyboxes/tex/3k_sky_evening3_diffuse.dds`): the sky pixels (elevation over about 15 degrees) fit u = azimuth / 2
  pi (atan2(z, x)), correlation 0.58; 0.5 + that, the dome UVs' reading, gives -0.20 and the sunset glow opposite the sun
  (`sun_direction` (0.918, -0.397, 0): the sun toward -x, the glow on -x). The probe's sky is 0.2 of the linear panorama (median; per
  channel 0.25, 0.17, 0.20).

## Shadows (the battle capture, event 5079)

- The directional light's `t_shadow` (R8_UNORM, the view's 1920 x 1080) is written by a compute shader, `screen_space_shadows.hlsl`
  `cs` with `enable_shadows` (32 x 32 groups), into `t_rw_shadow`. It reads `t_dynamic_shadows` and `t_static_shadows` (2048 x 2048 R32
  arrays of 3 slices), the depth (`gbuffer_channel_4_texture`) and `camera`, `shadowmap_PS`, `lighting_VS_PS`, `sss`.
  `parallel_split_shadowing` only has a full-screen VS and `ps_copy_previous_static_shadows_data`.
- Per pixel: the world position from the depth, the cascade by its view depth (clip w) against `g_split_distances` (the capture's 0.1,
  70, 250, 650, 650; `g_iSplitCount` 3), `g_amHardSplit[i]` to the slice's [0, 1] uv and depth (outside: lit), a 4 x 4 comparison
  filter (four `gather4_c`, sum / 15) in the dynamic slice, times the static one when `g_static_shadows_enabled` (1 in the capture),
  the next cascade blended in over `g_fFadeRange.x` (0.1) of the cascade, the last faded out over `.y` (0.2). With `sss_enabled` (on)
  and the pixel not already under 0.02, a 16-step screen-space march toward the sun (contact shadows).
- The renderer (`shadow_3k.rs`) runs the shader on its own cascades (Attila's 2 x 2 atlas, read as a one-slice array); no static
  shadows and no contact shadows.
- The sea (`ocean`) and the water planes (`waterplane`) are drawn with their `enable_shadows` variants, which sample the two arrays
  themselves, also by `gather4_c`: they get the same view of the atlas (`tk_shadow_atlas`). With an empty slot everything up to the
  shadow range is in the shade.
- The cascades are scaled to the visible depths by 3K's `shadow_map_depth_buffer_analysis` (`analyse_depth`). Its
  `ps40_downsize_store_data` has no material bits: it takes the texture size from `gbuffer_channel_1_texture`, the depth from
  `gbuffer_channel_4_texture`, and leaves out depth 1 only. With the first slot empty the size is 0, every read gives 0 and the
  cascades shrink to nothing: no shadows.

## Trees (the battle capture)

- Branches and leaves: `rigidbranchcommon_v3` / `rigidleafcommon_v3` `vs40_main` (the same code as in `rigidbranch_v3` and
  `rigidleaf_v3`), `rigidbranch_v3` / `rigidleaf_v3` `ps40_gbuffer`; their shadows are `rigidbranch_v3` / `rigidleaf_v3` `vs40_shadow`
  / `ps40_shadow` (the common files have no shadow entries). The vertex is Attila's 60-byte tree vertex (POSITION6 read as four halves,
  .xy used); the instance is 108 bytes: TEXCOORD0..2 the world rows, TEXCOORD3..5 the second (untilted) rows, TEXCOORD6 (tint seed, 1,
  burn).
- Both draw with CULL_BACK (all 28 tree draws; front clockwise). 3K's leaf cards are two-sided in the mesh: every card twice, the
  normals opposite (maple_h: half the leaf normals face out). Drawn two-sided, the far copy wins about half the pixels and its normal
  faces away from the sun: a black crown.
- The leaf pixel shader writes RT0 as the normal's angles ((pi - acos y) / pi, (atan2 + pi) / 2 pi), RT1 = base colour / alpha x the
  tint (`tint_colours`, three rows picked by the seed) x a vertex term from POSITION7.w, RT1.w = POSITION1.y x 0.1, RT2 = the material
  map, .w 132 (bit 128: the light's foliage path, wrap diffuse by `g_vegetation_wrap_lighting_bias`). `vegetation_params.g_leaf_params`
  (0, 0.5, 1, 0) sets the dissolve test.
- Billboards: `rigidtreebillboard`, `tree_billboard_constants.g_num_billboard_faces` 4 (the shaders divide by it), the textures
  `t_tree_billboard_base_colour` / `_normal` / `_material_map`, `tint_colours` = the material's tint. The pixel shader's other inputs:
  POSITION7.x the burn (0; it takes `t_diffuse_burn_map` where the burn beats the dissolve noise), `g_billboard_cull_camera_position`
  and `g_leaf_params.x` the fade near the camera (with x 0, as the game's leaves have it, no fade), `t_dither_map` its dither.
- The billboard meshes (`generated_billboard`, material 89, vertex format Billboard, 12 bytes: f16 corner x across / y up, w 1, and f16
  uv) are a fan over the tree's outline (pine_t: 12 corners, 30 indices). Their block keeps the indices before the vertices (pine_t:
  index offset 1788, vertex offset 1848, past the block's stated size 1840): rpfm_lib reads the two in the offsets' order.
- Seasons and burn: a tree's colour map `<x>_base_colour.dds` has its variants beside it as `<x>_<au|br|...>_base_colour.dds` (Attila:
  `<x>_<tag>_diffuse.dds`).
- The leaf pixel shader writes SV_Target3 (its screen motion, .xy), the editor's z / w channel, which no pass may take for the leaves'
  depth: 0 / 0 without the last frame's matrices, a river over a lotus leaf turned black. `fill_depth_channel` writes over it.

## Sky (the battle capture, event 5332)

- The sky is the environment prefab's one prop: `skyboxes/skydome_base.rigid_model_v2` scaled 900, drawn into the light buffer after
  the fog with `rigid_skydome_02`'s `vs40_main` and the `ps_skybox` of its material, `rigid_skydome_01`. The renderer: `sky_3k.rs`.
- The pixel shader raises the linear panorama to 2.2 again, times `sp_sky_tint`, `sp_sky_brightness`, `g_cubemap_sun_colour_scale` (the
  file's `sky_colour_scale`) and 0.000019, and blends two cloud layers over it. It samples the panorama at u = v2.x - 0.5 (the shift by
  the sun's azimuth).
- Every sampler wraps but `s_sky`, which is clamped; the material's have the graphics options' filter (4x anisotropic in the capture).
  `t_xml_diffuse_toponly` is the panorama a second time, seen from below: read at (0.000012 x, 0.00005 z + 0.5), blended in from a
  height of about 10 000 up, so overhead it runs over the picture's edge.
- `fog.g_fog_mode` is 1 here (an integer; 0 at the fog passes): the battle fog is marched along the view ray over the sky, lit by the
  world spherical harmonics. The game's pixel (960, 40): 0.058 0.019 0.014 after the panorama and the clouds, 0.059 0.041 0.070 in the
  end; the purple is the fog's light. The renderer along the same view ray, with the battle frame rotated by -90 degrees: 0.0600
  0.0411 0.0702.
- The sun's disc (`sun.hlsl`, the file's `sun_mesh`) is its picture times `sun_colour` and `sun_VS.g_sun_brightness_factor`, the file's
  `sun_brightness_factor`: 0.001 in `blue_01`, 1 in `evening_04`, whose `sun_scale` is 0.
- A campaign sky's material (`3k_campaign_sky_*`) lists five panoramas in its `s_xml_diffuse`, separated by `;`: night, morning, noon,
  evening, night. The renderer takes the one nearest to the hour the campaign's light is read at (16: the evening's).

## World spherical harmonics (the battle capture)

- `lighting_VS_PS.g_use_spherical_harmonics` is 1, `_array` 0, `g_spherical_harmonic_terms` 9, `_fadeout` 16, `g_playable_area_bounds`
  (-1024, -1024, 1024, 1024) and `g_world_bounds` +- 8192, at the directional light, the fog's in-scattering and the sky.
- `t_world_spherical_harmonics`: 15 x 15 R16G16B16A16_FLOAT, not written in the captured frame; no pack holds it. Cell (i, j) is the
  3 x 3 texel block at (3i, 3j), term k at (k % 3, k / 3). Cell i is the light at i / 5 of the bounds along x (j along z); the shaders
  blend cells i and (i + 1) % 5 bilinearly and fade to the ambient cube outside the bounds (over `_fadeout`).
- The basis (`directionallight`'s loop): term k times P_k(n) = 1, x, y, z, zx, yz, xy, 3z^2 - 1, x^2 - y^2. The result replaces the
  ambient cube. The fog and the sky take it at n = (0, 1, 0).
- The values: DC 0.08 - 0.13 red over the cells (cell (2, 2): 0.1272 0.0533 0.0417). The game's 18 probe cubes projected as irradiance
  (A_l x Y_lm onto P_k) match the cells to 11 - 13 % at 0.40 - 0.42 of it, and no turn of the axes fits better.
- The renderer's (`sh_3k.rs`): 25 cubes of 32 px, 10 m over the ground at the cells' points, one cube a frame (in the frames that draw
  one, 2.7 ms of CPU time more over settlement_city_han_a/small_walled) once the environment probe is whole, and again after every new
  probe; their projections scaled by 0.41. The sample points and the scale are assumptions: the game's code for them is not traced.
- The scale against the weather files: straight up, the light of cell (2, 2) over settlement_city_han_a/small_walled is 0.90 to 0.97 of
  the ambient cube's top face stored in the file, in its colour, under ten weathers (`evening_01` and `_04`, `morning_01`, `night_01`,
  `blue_01` and `_03`, `overcast_01`, `overcast_03_rain`, `fog_01`, `snow_01`).

## Battle fog (the battle capture, events 5291 and 5299)

- `battlefog ps40_main_extinction_lq` multiplies the light, then the `enable_shadows` `ps40_main_inscattering` adds the fog's own.
- `t_volume_noise` is `commontextures/noise3d.dds` (128^3 R8) and `t_2d_noise` `commontextures/noise_perlin_octave.dds` (512^2 BC1, 10
  mips), byte for byte; the sky binds the same two. The in-scattering takes the mean of 16 samples of the volume noise along the ray
  into the fog's density: with the slot empty the fog's light is missing near by and at mid range, not far away.
- The in-scattering reads the cascades (`t_dynamic_shadows`, `t_static_shadows`) by `ld` at slice = cascade, so the renderer gives it
  its atlas in every slice of an array (`tk_shadow_slices`); without shadows it draws the variant that reads none. Its in-scattering is
  then 0.95 - 1.4 of the game's, more where its extinction is stronger too (transmittance 0.43 - 0.84 of the game's at mid range).
- Open: the fog's height. `fog.g_fog_height_bottom` / `_top` are 6.65 / 246.65 in the game over a city whose ground is at 48 m; the
  file (`terrain_relative_height_fog`) has 0 / 240, which the renderer sets as they are. The rule for the offset is not traced.

## Terrain shadows (from the shaders' reflection)

- 3K has no `rigidterrain` `vs30_shadow_new` / `ps30_shadow` (Attila's terrain casters). Its `vs41_shadow_new` reflects as
  `vs41_geom_new`: POSITION0..3 (the grid vertex and the instance's three world rows), the same variables of `vs_height_map_cb` and
  `ps_height_map_cb`, `view_projection` alone of `camera`. The renderer draws it with geom_new's layout and writes the clip z / w.
- Which pixel shader the game pairs with it is not traced: none of `rigidterrain`'s is named for shadows, and `ps_depth` writes the
  distance along the pixel's ray.

## Orthographic views (from the shaders' code)

With `camera.g_orthographic` set (`g_frustum_points[7].w`), `ps_depth` writes the world's y and `ps40_blend8_battle` takes the pixel's
x and z from `g_frustum_points` 0, 1 and 3. The editor's Top-down view sets both (`set_tk_orthographic`): without them the blend goes
along rays from the eye and lays the tile's blend maps down enlarged and curved. The cascades of such a view are fitted without the
light-space perspective (`shadow_fit::fit`).

## Projected decals (from the shaders' code, the technique files and the props' data)

- `rigidprojecteddecal vs40_main` takes eight instance rows (Attila's six): POSITION1..3 the box's world rows, POSITION4..6 their
  inverse (the pixel shader takes the G-buffer's point into the unit box with them and discards outside |0.5|), POSITION7 (u scale, v
  scale, opacity, -), POSITION8 (a colour multiplier, a flag byte / 255: bit 0 the decal's own normal replaces the surface's, bit 1 the
  tiled alpha).
- The box's v runs along -z, where Attila's `_bugged` shaders run it along +z over TEd's negative z scale. 3K's decal props have
  positive determinants (all 1141 read in a sample of its tiles and prefabs), so the shader takes their boxes as they are.
- `ps40_diffuse_main_standard` and `ps40_parallax_main_standard` read `t_base_colour`, `t_material_map` (`<name>_material_map.dds`,
  written to the G-buffer's material target), `t_parallax_normal`, `gbuffer_channel_4_texture` and `t_gbuffer_normals_copy`. 144 of the
  packs' 147 decals have a material map; the renderer leaves the other three out.
- `shaders/techniques/rigid_projected_decal_*.technique` give the states: back faces, depth greater or equal without a write, colour
  and material over the G-buffer by the source alpha, the normal target written without blending (the shader has mixed it), no alpha
  written. The stencil picks the ground (`_terrain_only`: 9 of mask 15), the objects (`_gbuffer_only`: 17 of 31) or both
  (`_terrain_and_gbuffer`: any of mask 24). The techniques for the ground use the `_alpha_blend_mult_dest_alpha` shaders: the opacity
  times 1 - the normal target's alpha. The renderer uses the standard shaders and one receiver bit for ground and buildings.
- A prop of a BMD holds the decal's properties: `decal_tiling` (0 for over half of them, else 0.1 to 1), `tile_alpha_channel`,
  `decal_override_gbuffer_normal` (true for nine of ten), `decal_parallax_scale`, `decal_apply_to_terrain` / `_gbuffer_objects`,
  `alpha` and `tint` (255 in all of the sample). The editor's scene does not carry them: every decal is drawn once over its box, white,
  with its own normal.
- No capture with a projected decal in it has been read: the pass is not compared with the game's.
