//! The battle renderer, built from the game's own shaders. Pass order and shader choices follow the game; anything not yet confirmed
//! against it is marked ASSUMPTION.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use wce_d3d11::*;
use wce_foundation::math::{Float3, Float4x4, inverse, look_at_lh, translation};
use wce_foundation::wce_prof;
use wce_scene::camera::Camera;
use wce_scene::environment::{EnvironmentParams, GraphicsOptions, ThreeKingdomsFog};
use wce_scene::render_scene::{EntityId, KindIndex, RenderScene};
use windows_core::Interface;

use crate::RenderError;
use crate::cbuffers::{ConstantBuffers, Var};
use crate::environment_apply::{apply_environment, set_fog_3k_amount};
use crate::files::{Files, shared_reader};
use crate::gpu_timer::GpuTimer;
use crate::model_cache::{MeshKind, ModelCache, RigidInstance, TEX_SLOTS, TextureCache};
use crate::particles::{Frame, ParticleSystem};
use crate::render_target::RenderTarget;
use crate::shader_lib::{FileReader, GameShader, ShaderLibrary, bind_shader};
use crate::wind::WindSim;

mod decals;
mod draws;
mod editor;
use self::editor::Outlined;
pub mod game;
mod grass;
mod ground_cuts_3k;
mod lights;
mod ropes;
mod skinned;
pub use self::editor::{SurfaceGrid, SurfaceHit};
mod banner_cloth;
mod blend_mesh;
mod campaign_overlay;
mod cloth_flags;
mod dof;
mod nis;
mod nis_coef;
mod ocean;
mod oit;
mod painted;
mod passes;
mod post;
mod post_3k;
mod probe_3k;
mod reflection;
mod sh_3k;
mod shadow_3k;
mod shadow_baked;
mod shadow_fit;
mod shared;
mod shroud;
mod sky;
mod sky_3k;
mod states;
mod targets;
mod terrain;
mod terrain_3k;
mod terrain_custom;
mod terrain_rome2;
mod tile_params;
mod water;
mod water_3k;
pub mod xml_material;

pub(crate) use draws::SceneDraws;
pub(crate) use post::{DepthRange, ToneMap};
pub(crate) use shared::SharedResources;
pub(crate) use sky::{CloudLayer, EnvCube, SkyCube, SunGpu};
pub(crate) use states::States;
pub(crate) use targets::{GBuffer, PostTargets, ShadowMap, Target, depth_target, make_target};

// Shader choices: the highest-quality dx11 variants.
/// The global snow normals every shader with snow reads (s_snow_normals): the weather node loads them (fn 0x118ce490).
pub(crate) const SNOW_NORMALS: &str = "commontextures/snow_normal.dds";
pub(crate) const SKY_VS: &str = "dx11_sm_3_0_skydome.hlsl_vs_vs30_main";
pub(crate) const SKY_GEN_PS: &str = "dx11_sm_3_0_skydome.hlsl_ps_ps30_skygen";
pub(crate) const SKY_PS: &str = "dx11_sm_3_0_skydome.hlsl_ps_ps30_main";
pub(crate) const RIGID_VS: &str = "dx11_sm_4_0_rigidcommon.hlsl_vs_vs30_main";
pub(crate) const RIGID_GBUFFER_PS: &str = "dx11_sm_3_0_rigidstandard.hlsl_ps_ps30_gbuffer";
pub(crate) const RIGID_GBUFFER_ALPHA_PS: &str = "dx11_sm_3_0_rigidstandard.hlsl_ps_ps30_gbuffer_alpha_test";
pub(crate) const TILED_DIRT_GBUFFER_PS: &str = "dx11_sm_3_0_rigidtileddirtmapmesh.hlsl_ps_ps30_gbuffer";
pub(crate) const TILED_DIRT_GBUFFER_ALPHA_PS: &str = "dx11_sm_3_0_rigidtileddirtmapmesh.hlsl_ps_ps30_gbuffer_alpha_test";
pub(crate) const DIRT_GBUFFER_PS: &str = "dx11_sm_3_0_rigidwithdirtmesh.hlsl_ps_ps30_gbuffer";
pub(crate) const DIRT_GBUFFER_ALPHA_PS: &str = "dx11_sm_3_0_rigidwithdirtmesh.hlsl_ps_ps30_gbuffer_alpha_test";
pub(crate) const AMBIENT_MAP_GBUFFER_PS: &str = "dx11_sm_3_0_rigidambientmapmesh.hlsl_ps_ps30_gbuffer";
pub(crate) const AMBIENT_MAP_GBUFFER_ALPHA_PS: &str = "dx11_sm_3_0_rigidambientmapmesh.hlsl_ps_ps30_gbuffer_alpha_test";
pub(crate) const TREE_BRANCH_VS: &str = "dx11_sm_3_0_rigidbranchcommon_v3.hlsl_vs_vs30_main";
pub(crate) const TREE_BRANCH_PS: &str = "dx11_sm_3_0_rigidbranch_v3.hlsl_ps_ps30_gbuffer";
pub(crate) const TREE_LEAF_VS: &str = "dx11_sm_3_0_rigidleafcommon_v3.hlsl_vs_vs30_main";
pub(crate) const TREE_LEAF_PS: &str = "dx11_sm_3_0_rigidleaf_v3.hlsl_ps_ps30_gbuffer";
pub(crate) const TREE_BILLBOARD_VS: &str = "dx11_sm_3_0_rigidtreebillboard.hlsl_vs_vs30_main";
pub(crate) const TREE_BILLBOARD_PS: &str = "dx11_sm_3_0_rigidtreebillboard.hlsl_ps_ps30_gbuffer";
pub(crate) const TERRAIN_BLEND_VS: &str = "dx11_sm_3_0_rigidterrainblend.hlsl_vs_vs30_main";

/// A placed model's ropes (MeshKind::Rope): `rope.hlsl`'s rigid technique, a strip along each rope turned to the camera in view space,
/// shaded as a cylinder (uv x across it).
pub(crate) const ROPE_VS: &str = "dx11_sm_3_0_rope.hlsl_vs_vs30_main_rigid";
pub(crate) const ROPE_GBUFFER_PS: &str = "dx11_sm_3_0_rope.hlsl_ps_ps30_main_gbuffer_rigid";

/// The TerrainBlend meshes with their own textures. The game draws them with ps30_null_gbuffer instead, from the terrain's virtual texture
/// (the ground's colour under the building), which the editor doesn't build.
pub(crate) const TERRAIN_BLEND_GBUFFER_PS: &str = "dx11_sm_3_0_rigidterrainblend.hlsl_ps_ps30_gbuffer";

pub(crate) const FIRE_GBUFFER_PS: &str = "dx11_sm_3_0_rigidstandardfire.hlsl_ps_ps30_gbuffer";
pub(crate) const FIRE_GBUFFER_ALPHA_PS: &str = "dx11_sm_3_0_rigidstandardfire.hlsl_ps_ps30_gbuffer_alpha_test";
pub(crate) const TILED_DIRT_FIRE_GBUFFER_PS: &str = "dx11_sm_3_0_rigidtileddirtmapfiremesh.hlsl_ps_ps30_gbuffer";
pub(crate) const TILED_DIRT_FIRE_GBUFFER_ALPHA_PS: &str = "dx11_sm_3_0_rigidtileddirtmapfiremesh.hlsl_ps_ps30_gbuffer_alpha_test";
pub(crate) const DIRT_BURN_GBUFFER_PS: &str = "dx11_sm_3_0_rigidwithdirtburnmesh.hlsl_ps_ps30_gbuffer";
pub(crate) const DIRT_BURN_GBUFFER_ALPHA_PS: &str = "dx11_sm_3_0_rigidwithdirtburnmesh.hlsl_ps_ps30_gbuffer_alpha_test";
pub(crate) const AMBIENT_MAP_FIRE_GBUFFER_PS: &str = "dx11_sm_3_0_rigidambientmapfiremesh.hlsl_ps_ps30_gbuffer";
pub(crate) const AMBIENT_MAP_FIRE_GBUFFER_ALPHA_PS: &str = "dx11_sm_3_0_rigidambientmapfiremesh.hlsl_ps_ps30_gbuffer_alpha_test";

/// The texture the engine binds as `s_fire_map` of the rigid materials (empire.retail.dll sets it up with the blood map); sampled
/// linear (its samplers have no sRGB).
pub(crate) const FIRE_MAP: &str = "commontextures/vfx_fire_diffuse.dds";

/// The G-buffer sub-passes, in drawing order: the material they draw, alpha-tested or not, burning or not, vertex and pixel shader, GPU
/// timer label. rigidtileddirtmapmesh and rigidambientmapmesh have no vertex shader of their own: rigidcommon's. A burning instance (the
/// engine's render flag 0x200: a building on fire, or TEd's `burn`) draws with its material's fire variant, which chars the colour by
/// POSITION6.x (the burn amount) with embers from `s_fire_map`.
pub(crate) const GBUFFER_PASSES: [(MeshKind, bool, bool, &str, &str, &str); 22] = [
    (MeshKind::Standard, false, false, RIGID_VS, RIGID_GBUFFER_PS, "gbuffer opaque"),
    (MeshKind::Standard, true, false, RIGID_VS, RIGID_GBUFFER_ALPHA_PS, "gbuffer alpha-tested"),
    (MeshKind::TiledDirtmap, false, false, RIGID_VS, TILED_DIRT_GBUFFER_PS, "gbuffer tiled dirt"),
    (MeshKind::TiledDirtmap, true, false, RIGID_VS, TILED_DIRT_GBUFFER_ALPHA_PS, "gbuffer tiled dirt alpha-tested"),
    (MeshKind::Dirtmap, false, false, RIGID_VS, DIRT_GBUFFER_PS, "gbuffer dirt"),
    (MeshKind::Dirtmap, true, false, RIGID_VS, DIRT_GBUFFER_ALPHA_PS, "gbuffer dirt alpha-tested"),
    (MeshKind::AmbientMap, false, false, RIGID_VS, AMBIENT_MAP_GBUFFER_PS, "gbuffer ambient map"),
    (MeshKind::AmbientMap, true, false, RIGID_VS, AMBIENT_MAP_GBUFFER_ALPHA_PS, "gbuffer ambient map alpha-tested"),
    (MeshKind::Standard, false, true, RIGID_VS, FIRE_GBUFFER_PS, "gbuffer burning"),
    (MeshKind::Standard, true, true, RIGID_VS, FIRE_GBUFFER_ALPHA_PS, "gbuffer burning alpha-tested"),
    (MeshKind::TiledDirtmap, false, true, RIGID_VS, TILED_DIRT_FIRE_GBUFFER_PS, "gbuffer burning tiled dirt"),
    (MeshKind::TiledDirtmap, true, true, RIGID_VS, TILED_DIRT_FIRE_GBUFFER_ALPHA_PS, "gbuffer burning tiled dirt alpha-tested"),
    (MeshKind::Dirtmap, false, true, RIGID_VS, DIRT_BURN_GBUFFER_PS, "gbuffer burning dirt"),
    (MeshKind::Dirtmap, true, true, RIGID_VS, DIRT_BURN_GBUFFER_ALPHA_PS, "gbuffer burning dirt alpha-tested"),
    (MeshKind::AmbientMap, false, true, RIGID_VS, AMBIENT_MAP_FIRE_GBUFFER_PS, "gbuffer burning ambient map"),
    (MeshKind::AmbientMap, true, true, RIGID_VS, AMBIENT_MAP_FIRE_GBUFFER_ALPHA_PS, "gbuffer burning ambient map alpha-tested"),
    (MeshKind::TreeBranch, false, false, TREE_BRANCH_VS, TREE_BRANCH_PS, "gbuffer tree branches"),
    (MeshKind::TreeLeaf, false, false, TREE_LEAF_VS, TREE_LEAF_PS, "gbuffer tree leaves"),
    (MeshKind::TreeBillboard, false, false, TREE_BILLBOARD_VS, TREE_BILLBOARD_PS, "gbuffer tree billboards"),
    (MeshKind::CampaignVegetation, false, false, CAMPAIGN_VEGETATION_VS, CAMPAIGN_VEGETATION_PS, "gbuffer campaign forests"),
    (MeshKind::TerrainBlend, false, false, TERRAIN_BLEND_VS, TERRAIN_BLEND_GBUFFER_PS, "gbuffer terrain blend"),
    (MeshKind::Rope, false, false, ROPE_VS, ROPE_GBUFFER_PS, "gbuffer ropes"),
];

/// The blended forward shaders of the faded instances (opacity below 1: the engine's render flag 0x2000, docs/re/buildings.md), per
/// material: lit and fogged in one pass, the diffuse alpha times the opacity (POSITION4.w) as the alpha.
pub(crate) const FADED_PASSES: [(MeshKind, &str); 4] = [
    (MeshKind::Standard, "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_rigidstandard.hlsl_ps_ps30_alpha_blend_40"),
    (MeshKind::TiledDirtmap, "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_rigidtileddirtmapmesh.hlsl_ps_ps30_alpha_blend_40"),
    (MeshKind::Dirtmap, "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_rigidwithdirtmesh.hlsl_ps_ps30_alpha_blend_40"),
    (MeshKind::AmbientMap, "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_rigidambientmapmesh.hlsl_ps_ps30_alpha_blend_40"),
];

pub(crate) const DIR_LIGHT_PS: &str = "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_directionallight.hlsl_ps_ps30_slm_highdef";

/// The sun on skin pixels (`SKIN_STENCIL`): G-buffer channel 2 not squared, channel 3 the skin mask.
pub(crate) const DIR_LIGHT_SKIN_PS: &str =
    "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_directionallight.hlsl_ps_ps30_skinlm_highdef";

/// The environment specular pass (DEFERRED_ENVIRONMENT_SPECULAR_SHADER, full resolution; the game runs their MSAA variants) and its blurs.
pub(crate) const ENV_SPECULAR_PS: &str =
    "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_environment_specular_light.hlsl_ps_ps40_standard_lighting_model_full_res";
pub(crate) const REFLECTION_BLUR_X_PS: &str = "dx11_sm_4_0_reflections_blur.hlsl_ps_ps40_main_blur_x";
pub(crate) const REFLECTION_BLUR_Y_PS: &str = "dx11_sm_4_0_reflections_blur.hlsl_ps_ps40_main_blur_y_fullres";

/// gfx_screen_space_reflections 1: the half resolution entries (the same code as the full resolution ones, at half the size).
pub(crate) const ENV_SPECULAR_HALF_PS: &str =
    "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_environment_specular_light.hlsl_ps_ps40_standard_lighting_model";
pub(crate) const REFLECTION_BLUR_Y_HALF_PS: &str = "dx11_sm_4_0_reflections_blur.hlsl_ps_ps40_main_blur_y";
pub(crate) const TM_DOWN_LUMA: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_downsample_image_store_luma";
pub(crate) const TM_LUMA_STATS: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_hdr_luma_to_quarter_size_luma_stats";
pub(crate) const TM_STATS_DOWN: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_downsample_quarter_size_luma_stats";
pub(crate) const TM_POINTS: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_determine_black_and_white_points";
pub(crate) const TM_HIGH_PASS: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_high_pass_luminance_cutoff";
pub(crate) const TM_BLUR_X: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_blur_x";
pub(crate) const TM_BLUR_Y: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_blur_y";

/// The game's live path (dump: constant_tone_mapping_buffer = 0); linear out.
/// Rome 2's luminance statistics: in log Y (CIE log Y xy), from a quarter-size image.
pub(crate) const TM_R2_DOWN: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_downsample_image";
pub(crate) const TM_R2_LOG_Y: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_hdr_rgb_to_hdr_cie_log_y_xy";
pub(crate) const TM_R2_STATS: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_hdr_cie_log_y_xy_to_quarter_size_log_y_stats";
pub(crate) const TM_R2_STATS_DOWN: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_downsample_quarter_size_log_y_stats";
pub(crate) const TM_TONE_MAP: &str = "dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_basic_tone_mapper";
/// Thrones of Britannia's cloud shadows (fn 0x117c3680): the texture (UNORM: created with flags 0x180, without the sRGB bit 0x2000),
/// cloud_shade_battle_scale and cloud_shade_battle_speed.
pub(crate) const CLOUD_SHADE_TEXTURE: &str = "terrain/textures/common/cloud_shade.dds";
pub(crate) const CLOUD_SHADE_BATTLE_SCALE: f32 = 0.0005;
pub(crate) const CLOUD_SHADE_BATTLE_SPEED: f32 = 50.0;

/// Thrones of Britannia's film grain texture (fn 0x117d7da0; UNORM: created with flags 0x280, without the sRGB bit 0x2000).
pub(crate) const GRAIN_TEXTURE: &str = "commontextures/grain.dds";

/// Thrones of Britannia's god rays (gfx_god_rays): the sky mask towards the sun (renderer shader 2), its wide blurs (gaussian blur
/// shaders 10 and 11, fn 0x11745a90's order).
pub(crate) const GOD_RAYS_PS: &str = "dx11_sm_3_0_hdr_god_rays.hlsl_ps_ps30_god_rays";
pub(crate) const GOD_RAYS_BLUR_X_PS: &str = "dx11_sm_3_0_gaussianblur.hlsl_ps_ps30_gaussian_horizontal_blur_r_channel_wide";
pub(crate) const GOD_RAYS_BLUR_Y_PS: &str = "dx11_sm_3_0_gaussianblur.hlsl_ps_ps30_gaussian_vertical_blur_r_channel_wide";

/// MLAA (gfx_aa 1): its three passes, the shader model 4 ones (mlaa_pass1_sm4 .. mlaa_pass3_sm4).
pub(crate) const MLAA_EDGES_PS: &str = "dx11_sm_4_0_mlaa_ps_4_0.hlsl_ps_mlaa_pixelshader_seperatinglines";
pub(crate) const MLAA_LINE_LENGTH_PS: &str = "dx11_sm_4_0_mlaa_ps_4_0.hlsl_ps_mlaa_computelinelength_ps";
pub(crate) const MLAA_BLEND_PS: &str = "dx11_sm_4_0_mlaa_ps_4_0.hlsl_ps_mlaa_blend_ps";

/// Tessellation (gfx_tesselation): rigidcommon's `gbuffer_displacement_sm5` technique (fn 0x116e80f0) before the material's ps30_gbuffer, and
/// the tweakers rigid_tesselation_factor and rigid_tesselation_displacement_scale (their defaults).
pub(crate) const TESS_VS: &str = "dx11_sm_5_0_rigidcommon.hlsl_vs_vs30_displacement";
pub(crate) const TESS_HS: &str = "dx11_sm_5_0_rigidcommon.hlsl_hs_hs_main_sm5";
pub(crate) const TESS_DS: &str = "dx11_sm_5_0_rigidcommon.hlsl_ds_ds_main_sm5";

/// Rome 2's hull and domain shaders (the same stages, compiled without a shader model in their names; its rule is Attila's, fn 0x11560510).
pub(crate) const TESS_HS_ROME2: &str = "dx11_default_rigidcommon.hlsl_hs_hs_main_sm5";
pub(crate) const TESS_DS_ROME2: &str = "dx11_default_rigidcommon.hlsl_ds_ds_main_sm5";
pub(crate) const TESS_FACTOR: f32 = 5.0;
pub(crate) const TESS_DISPLACEMENT_SCALE: f32 = 0.4;

/// The game's per-sample (`_ms`) variant of a one-sample pixel shader: shader model 4.1 (the shadow-filtered sm_5_0 ones keep theirs),
/// `ps30_` techniques as `ps41_`, and the `_ms` suffix (e.g. `dx11_sm_3_0_battlefog.hlsl_ps_ps30_main` ->
/// `dx11_sm_4_1_battlefog.hlsl_ps_ps41_main_ms`).
pub(crate) fn ms_name(name: &str) -> String {
    format!("{}_ms", name.replace("_sm_3_0_", "_sm_4_1_").replace("_sm_4_0_", "_sm_4_1_").replace(".hlsl_ps_ps30_", ".hlsl_ps_ps41_"))
}

/// With MSAA, the G-buffer pixel shader of a pass (docs/plans/msaa.md): the game's `_ms` techniques turn the alpha into a coverage mask
/// (`oMask`, `g_num_of_samples`; docs/re/vegetation.md): the alpha-tested rigid materials' `ps41_gbuffer_alpha_test_ms`, the trees' and
/// grass's `ps50_..._ms`. The opaque passes keep theirs (nothing to cover).
pub(crate) fn gbuffer_ms_ps(kind: MeshKind, alpha_tested: bool, ps: &str) -> Option<String> {
    match kind {
        MeshKind::TreeLeaf => Some("dx11_sm_5_0_rigidleaf_v3.hlsl_ps_ps50_gbuffer_ms".to_owned()),
        MeshKind::TreeBranch => Some("dx11_sm_5_0_rigidbranch_v3.hlsl_ps_ps50_gbuffer_ms".to_owned()),
        MeshKind::TreeBillboard => Some("dx11_sm_5_0_rigidtreebillboard.hlsl_ps_ps50_gbuffer_ms".to_owned()),
        MeshKind::CampaignVegetation => Some("dx11_sm_4_1_rigidcampaignvegetation.hlsl_ps_ps41_gbuffer_ms".to_owned()),
        _ => alpha_tested.then(|| ms_name(ps)),
    }
}

/// MSAA's depth helpers (resolve_depth_buffer.hlsl, DEPTH_BUFFER_RESOLVE_SHADER): the one-sample depth into the MS one where the stencil is
/// set, and the MS depth resolved to its farthest sample (per sample count).
pub(crate) const ANTIRESOLVE_DEPTH_PS: &str = "dx11_sm_3_0_resolve_depth_buffer.hlsl_ps_ps_antiresolve_with_fixed_stencil";
pub(crate) const RESOLVE_DEPTH_PS: [&str; 3] = [
    "dx11_sm_5_0_resolve_depth_buffer.hlsl_ps_ps_resolve_2x",
    "dx11_sm_5_0_resolve_depth_buffer.hlsl_ps_ps_resolve_4x",
    "dx11_sm_5_0_resolve_depth_buffer.hlsl_ps_ps_resolve_8x",
];

/// Order-independent transparency (gfx_alpha_blend 1): the leaves' and the grass's forward-lit OIT shaders (the shadowed variants, as the
/// directional light's), and the resolve.
pub(crate) const OIT_LEAF_PS: &str = "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_rigidleaf_v3.hlsl_ps_ps30_forward_lit_oit";
pub(crate) const OIT_GRASS_PS: &str =
    "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_rigidgrass.hlsl_ps_ps30_forward_lit_oit_grass";
pub(crate) const OIT_RESOLVE_PS: &str = "dx11_sm_5_0_oit.hlsl_ps_ps50_sort_alpha_fragments_resolve_colour";
/// The tweakers OIT_TREE_MIN / MAX_DISTANCE and OIT_GRASS_MIN / MAX_DISTANCE (the same defaults): the leaves and the grass whose distance
/// is within them are the OIT's, the rest the G-buffer's (fn 0x117f3780; game units).
pub(crate) const OIT_RANGE: (f32, f32) = (0.0, 25.0);
/// The fragments the OIT's list holds, per pixel of the view (fn 0x11766000).
pub(crate) const OIT_FRAGMENTS_PER_PIXEL: u32 = 10;

/// The film grain's state: the generator, the time since its last move, its offset (`hdr_to_screen_PS.grain_tex_offset`).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Grain {
    pub seed: u32,
    pub since: f32,
    pub offset: [f32; 2],
}

pub(crate) const TO_SCREEN_PS: &str = "dx11_sm_3_0_hdr_to_screen.hlsl_ps_ps30_main_high";

/// The same shader compiled with ENABLE_DISTORTION: uv += (distortion_sampler.xy - 0.498) * 0.02 (heat haze, lens drops).
pub(crate) const TO_SCREEN_DISTORT_PS: &str = "dx11_enable_distortion_sm_3_0_hdr_to_screen.hlsl_ps_ps30_main_high";

/// ENABLE_DEPTH_OF_FIELD variants: a 25-tap blur (sample_data_5x5) scaled by 1 - exp(-(z - min(focus, 500))^2 / focal^2), result =
/// lerp(frame, blurred, blur_kernel_scale).
pub(crate) const TO_SCREEN_DOF_PS: &str = "dx11_enable_depth_of_field_sm_3_0_hdr_to_screen.hlsl_ps_ps30_main_high";
pub(crate) const TO_SCREEN_DOF_DISTORT_PS: &str =
    "dx11_enable_distortion_enable_depth_of_field_sm_3_0_hdr_to_screen.hlsl_ps_ps30_main_high";
pub(crate) const FOG_PS: &str = "dx11_sm_3_0_battlefog.hlsl_ps_ps30_main";

/// Stencil bit 7: the pixels projected decals may paint. With decals drawn, the game's G-buffer writes 129 (bit 7 | 1) for the ground,
/// the TerrainBlend meshes and the buildings and props (RenderDoc 2026-11-15, wce_decal_test; coast.rdc's models at 1 were at the lowest
/// settings, which draw no decals). The tents, walls and tables standing in a road's tall box stay clean because the game refits the box
/// to the ground under it first (`wce_tile::decal_refit`). Trees and ropes stay at 1 (not captured). The other stencil tests leave the
/// bit out (`STENCIL_LOW`).
pub(crate) const DECAL_RECEIVER: u8 = 0x80;

/// The stencil bits below the decal bit: what the lights, the fog and the terrain's resolve compare.
pub(crate) const STENCIL_LOW: u8 = 0x7F;

/// The stencil of skin pixels, which only the skin lighting draws. The engine registers its lighting by model, each with a number (default 0,
/// slm 1, ulm 2, skinlm 3; REFLECTION_LIGHTING_SHADER, fn 0x116e4b60) and its lights compare with mask 3, so its skin is stencil 3 (**ASSUMPTION**:
/// read from those, not captured). Here bit 1 marks the terrain (`TERRAIN_STENCIL`), so skin has a bit of its own; compared with `STENCIL_LOW`
/// it isn't 1, so the standard lighting leaves it, and the tests of all geometry (`States::ds_geometry`) compare bit 0.
pub(crate) const SKIN_STENCIL: u32 = 0x41;

/// The terrain surface's and the TerrainBlend meshes' stencil: 2 (the terrain pixels the blend boxes and the resolve take), and decals.
pub(crate) const TERRAIN_STENCIL: u32 = 2 | DECAL_RECEIVER as u32;
pub(crate) const SHADOW_VS: &str = "dx11_sm_3_0_rigidcommon.hlsl_vs_vs30_shadow";
pub(crate) const SUN_VS: &str = "dx11_sm_3_0_sun.hlsl_vs_vs30_main";
pub(crate) const SUN_PS: &str = "dx11_sm_3_0_sun.hlsl_ps_ps30_main";
pub(crate) const SSAO_PS: &str = "dx11_sm_3_0_ssao.hlsl_ps_pixel_resolve";
pub(crate) const SSAO_BLUR_X_PS: &str = "dx11_sm_3_0_ssao.hlsl_ps_pixel_blur_x";
pub(crate) const SSAO_BLUR_Y_PS: &str = "dx11_sm_3_0_ssao.hlsl_ps_pixel_blur_y";

/// The tone mapping, fog and ambient occlusion shaders not every game has ([`game::RenderGame::has_post_shaders`]).
const POST_SHADERS: [&str; 9] =
    [TM_POINTS, TM_TONE_MAP, TM_DOWN_LUMA, TM_LUMA_STATS, TM_STATS_DOWN, FOG_PS, SSAO_PS, SSAO_BLUR_X_PS, SSAO_BLUR_Y_PS];
pub(crate) const CLOUD_VS: &str = "dx11_sm_3_0_cloud_plane.hlsl_vs_vs30_main";
pub(crate) const CLOUD_PS: &str = "dx11_sm_3_0_cloud_plane.hlsl_ps_ps30_main";
pub(crate) const SHADOW_PS: &str = "dx11_sm_3_0_rigidcommon.hlsl_ps_ps30_shadow";

/// An alpha-tested rigid caster's (its material's alpha mode 1): `vs30_shadow` with this, which discards where its diffuse's alpha is
/// under 0.5 (RenderDoc, TDD's marsh: the game casts `swamp_plant`, `swamp_flower` and `swamp_reed` so, their diffuse bound; drawn opaque,
/// each flat plant's quad cast a square).
/// The game's Depth Buffer Analysis (`analyse_depth`).
pub(crate) const DEPTH_ANALYSIS_STORE_PS: &str = "dx11_sm_3_0_shadow_map_depth_buffer_analysis.hlsl_ps_ps30_downsize_store_data";
pub(crate) const DEPTH_ANALYSIS_DOWN_PS: &str = "dx11_sm_3_0_shadow_map_depth_buffer_analysis.hlsl_ps_ps30_downsize_data";

pub(crate) const SHADOW_ALPHA_PS: &str = "dx11_sm_3_0_rigidcommon.hlsl_ps_ps30_shadow_alpha_test";

/// The tree casters: their vertex shaders (wind, LOD blend) and alpha-tested pixel shaders (the leaves' also dissolve).
/// `g_refraction_depth` of the light and the water refraction on the campaign map (RenderDoc, capture A; the battle's 0.75).
pub(crate) const CAMPAIGN_REFRACTION_DEPTH: f32 = 36.0;

/// A campaign's tree clumps (`MeshKind::CampaignVegetation`): the game's G-buffer pair (capture A draws `ps41_gbuffer_ms` with MSAA).
pub(crate) const CAMPAIGN_VEGETATION_VS: &str = "dx11_sm_3_0_rigidcampaignvegetation.hlsl_vs_vs30_main";
pub(crate) const CAMPAIGN_VEGETATION_PS: &str = "dx11_sm_3_0_rigidcampaignvegetation.hlsl_ps_ps30_gbuffer";

/// The dissolve map the game binds for the campaign's tree clumps (capture A, `campaign_frame --textures`).
pub(crate) const CAMPAIGN_DISSOLVE_MAP: &str = "commontextures/dissolve.dds";

pub(crate) const TREE_SHADOW_PASSES: [(MeshKind, &str, &str); 4] = [
    (MeshKind::TreeBranch, "dx11_sm_3_0_rigidbranchcommon_v3.hlsl_vs_vs30_shadow", "dx11_sm_3_0_rigidbranchcommon_v3.hlsl_ps_ps30_shadow"),
    (MeshKind::TreeLeaf, "dx11_sm_3_0_rigidleafcommon_v3.hlsl_vs_vs30_shadow", "dx11_sm_3_0_rigidleafcommon_v3.hlsl_ps_ps30_shadow"),
    (MeshKind::TreeBillboard, "dx11_sm_3_0_rigidtreebillboard.hlsl_vs_vs30_shadow", "dx11_sm_3_0_rigidtreebillboard.hlsl_ps_ps30_shadow"),
    (
        MeshKind::CampaignVegetation,
        "dx11_sm_3_0_rigidcampaignvegetation.hlsl_vs_vs30_shadow",
        "dx11_sm_3_0_rigidcampaignvegetation.hlsl_ps_ps30_shadow",
    ),
];

/// Memory dump: sun_VS.g_world_view translation = view rotation * to_sun * 7600.
pub(crate) const SUN_DISTANCE: f32 = 7600.0;

/// The sun mesh's half-size (sun object +0x80 = 2000 in the dry dump; sun_VS: corner = v.xy * g_sun_scale). Cross-checked with the occlusion
/// total of fn 0x1927460: int(k / w * 960) * int(k / w * 540 * aspect) with k = 0.1 * 2000 and view depth 431.6 gives the dumped 153664.
pub(crate) const SUN_MESH_SIZE: f32 = 2000.0;

/// The sky and environment cubes.
pub(crate) const SKY_CUBE: u32 = 256;

/// The cascaded shadow atlas: 2048^2, four 1024^2 quadrants (the layout of the game's g_split_uv_texture_bounds).
pub(crate) const SHADOW_SIZE: u32 = 2048;

/// Rome 2's cascades at a gfx_shadow_quality (ShadowMapView fn 0x11456060, docs/re/graphics_options.md): the tile's side, how many, and
/// their lengths (game units, from the camera's near; table 0x118ff698's battle rows, fn 0x114765e0). None at 0: no shadows (nor the
/// baked map). Levels 1 and 2 are the game's 2048 x 1024 atlas of two tiles, 3 its 2048 x 2048 with one tile unused; the editor keeps
/// the 2 x 2 layout at the tile's size (the same texels a cascade).
pub(crate) fn rome2_cascades(level: i32) -> Option<(u32, usize, [f32; 4])> {
    match level {
        ..=0 => None,
        1 | 2 => Some((1024, 2, [30.0, 120.0, 160.0, 160.0])),
        3 => Some((1024, 3, [15.0, 40.0, 120.0, 160.0])),
        _ => Some((2048, 4, [15.0, 35.0, 90.0, 200.0])),
    }
}

/// Attila's cascades at a gfx_shadow_quality (`SHADOW_MAP_VIEW::options_setup`): the map's side, how many, and the split table's row
/// (`SPLIT_DISTANCES_QUALITY`). None at low (0): no sun shadows. Medium (1): two in a 1024 map, each a 512 x 1024 half, row 0
/// (SDQ_HIGH); high (2): three in 2048 (its quadrants, the fourth unused), row 1; ultra (3, and extreme, its copy): four, row 2.
pub(crate) fn attila_cascades(level: i32) -> Option<(u32, usize, usize)> {
    match level {
        ..=0 => None,
        1 => Some((1024, 2, 0)),
        2 => Some((2048, 3, 1)),
        _ => Some((2048, 4, 2)),
    }
}

/// The cascades' rectangles in the atlas (uv: x0, y0, x1, y1; `options_setup`'s viewports): quadrants, or with two cascades the
/// map's halves side by side (a split's side divided by 2 across and 1 down). Rome 2 keeps its quadrants (`rome2_cascades`).
pub(crate) fn shadow_bounds(count: usize, rome2: bool) -> [[f32; 4]; 4] {
    if count == 2 && !rome2 {
        [[0.0, 0.0, 0.5, 1.0], [0.5, 0.0, 1.0, 1.0], [0.0, 1.0, 0.5, 1.0], [0.5, 1.0, 1.0, 1.0]]
    } else {
        passes::SHADOW_BOUNDS
    }
}

/// Rome 2's water technique (0 low, 1 medium, 2 high, 3 ultra) at a gfx_water_quality: low to level 2, then medium, high and ultra (the
/// water planes, fn 0x1147db20). The sea (fn 0x1147dbf0) takes ultra at 5 only with its coast amplitude mask in place, else high (a
/// capture at Extreme drew high).
pub(crate) fn rome2_water(level: i32, sea: bool) -> i32 {
    match level {
        ..=2 => 0,
        3 => 1,
        4 => 2,
        _ => {
            if sea {
                2
            } else {
                3
            }
        }
    }
}

/// Rome 2's planar water reflection is drawn from gfx_water_quality 3 (fn 0x11455f10: its view only above 2).
pub(crate) const ROME2_REFLECTION_LEVEL: i32 = 3;

impl Renderer {
    /// Rome 2's sun shadows are drawn (the editor's switch, and gfx_shadow_quality above 0).
    pub(crate) fn rome2_shadows_on(&self) -> bool {
        self.settings.shadows && rome2_cascades(self.settings.shadow_quality).is_some()
    }

    /// The sun's shadows are drawn: the editor's switch, and a shadow level with cascades (none at 0 in either game).
    pub(crate) fn sun_shadows_on(&self) -> bool {
        if self.game == game::RenderGame::Rome2 {
            self.rome2_shadows_on()
        } else {
            self.settings.shadows && attila_cascades(self.settings.shadow_quality).is_some()
        }
    }
}
pub(crate) const READBACK_RING: usize = 4;

/// The view's corners in the frame of `vp` (the shaders' frame, game units), `g_frustum_points`: the near plane's bottom left, bottom
/// right, top right and top left, then the far plane's.
fn frustum_points(vp: &Float4x4) -> [f32; 32] {
    let inv = inverse(vp);
    let mut out = [0.0; 32];
    for (i, z) in [0.0f32, 1.0].into_iter().enumerate() {
        for (j, (x, y)) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().enumerate() {
            let p = inv.transform_point(Float3::new(x, y, z));
            out[(i * 4 + j) * 4..][..3].copy_from_slice(&[p.x, p.y, p.z]);
        }
    }

    out
}

/// Three Kingdoms' orthographic view (`vp`: the shaders' view-projection). Its terrain shaders have a branch for one: `ps_depth` then
/// writes the world's y instead of the distance along the pixel's ray, and `ps40_blend8_battle` takes the pixel's x and z from the
/// frustum's points 0, 1 and 3 (their disassembly).
fn set_tk_orthographic(cbs: &mut ConstantBuffers, vp: &Float4x4) {
    // The last row of an orthographic projection is (0, 0, 0, 1).
    let ortho = vp.m[3][..3].iter().all(|v| *v == 0.0);
    if ortho {
        cbs.set_f("camera_VS_PS", "g_frustum_points", &frustum_points(vp));
    }

    // After the points: the flag is the last one's w.
    cbs.set_f("camera_VS_PS", "g_orthographic", &[if ortho { 1.0 } else { 0.0 }]);
}

/// Compiles a helper shader.
pub(crate) fn compile(source: &str, name: &str, entry: &str, target: &str) -> Result<Vec<u8>, RenderError> {
    wce_d3d11::safe::compile(source, name, entry, target).map_err(|message| RenderError(format!("{name} shader: {message}")))
}

/// An input element.
pub(crate) fn element(
    semantic: &'static std::ffi::CStr,
    index: u32,
    format: DXGI_FORMAT,
    slot: u32,
    offset: u32,
    instanced: bool,
) -> InputElement {
    InputElement::new(semantic, index, format, slot, offset, instanced)
}

/// skydome.hlsl vs30_main declares POSITION0 (xyz) and an unused TEXCOORD0 (xy); it is aliased onto the position.
pub(crate) fn sky_layout() -> Vec<InputElement> {
    vec![element(c"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0, false), element(c"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, false)]
}

/// STANDARD_RIGID_MESH_VERTEX (32 bytes) + 7 float4 per instance. Byte vectors are BGRA ("X/Z swapped"). Three Kingdoms' rigid vertex
/// shaders also take POSITION8 (xyz) and POSITION9 (x), which they only pass to pixel shaders that do not read them (`rigidstandard
/// ps40_gbuffer`): they alias the last instance row (Attila's shaders ignore elements they do not declare).
pub(crate) fn rigid_layout() -> Vec<InputElement> {
    let mut el = vec![
        element(c"POSITION", 0, DXGI_FORMAT_R16G16B16A16_FLOAT, 0, 0, false),
        element(c"TEXCOORD", 0, DXGI_FORMAT_R16G16B16A16_FLOAT, 0, 8, false),
        element(c"NORMAL", 0, DXGI_FORMAT_B8G8R8A8_UNORM, 0, 16, false),
        element(c"NORMAL", 1, DXGI_FORMAT_B8G8R8A8_UNORM, 0, 20, false),
        element(c"NORMAL", 2, DXGI_FORMAT_B8G8R8A8_UNORM, 0, 24, false),
        element(c"COLOR", 0, DXGI_FORMAT_B8G8R8A8_UNORM, 0, 28, false),
    ];

    for i in 1..=7 {
        el.push(element(c"POSITION", i, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, (i - 1) * 16, true));
    }

    el.push(element(c"POSITION", 8, DXGI_FORMAT_R32G32B32_FLOAT, 1, 96, true));
    el.push(element(c"POSITION", 9, DXGI_FORMAT_R32_FLOAT, 1, 96, true));
    el
}

/// The inputs of `rope.hlsl`'s rigid vertex shader: a rope vertex ([`crate::model_cache::ROPE_STRIDE`] bytes, f32: POSITION0, NORMAL0,
/// TEXCOORD0..2) and the rigid instance (POSITION1..7, as [`rigid_layout`]).
pub(crate) fn rope_layout() -> Vec<InputElement> {
    let mut el = vec![
        element(c"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0, false),
        element(c"NORMAL", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 12, false),
        element(c"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 24, false),
        element(c"TEXCOORD", 1, DXGI_FORMAT_R32G32_FLOAT, 0, 32, false),
        element(c"TEXCOORD", 2, DXGI_FORMAT_R32G32_FLOAT, 0, 40, false),
    ];

    for i in 1..=7 {
        el.push(element(c"POSITION", i, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, (i - 1) * 16, true));
    }

    el
}

/// The inputs of the tree vertex shaders (rigidbranchcommon_v3, rigidleafcommon_v3), from their code: the Tree vertex
/// ([`crate::model_cache::TREE_STRIDE`] bytes: POSITION0 position, 1 LOD position, 2..4 normal / tangent / bitangent, 5 uv, 6 the two LOD
/// weights, 7 colour and wind weight; bytes 48..52 unused) and the instance (TEXCOORD0..2 the world rows for the position, tilted to the
/// terrain; TEXCOORD3..5 the untilted rows for POSITION1, from the rigid instance's POSITION5..7 (the draw set's gather puts them there);
/// TEXCOORD6 (tint and wind seed, 1 - dissolve, burn) = the rigid instance's POSITION4).
/// Rome 2's shaders read the same values in another order: TEXCOORD3 (.xy: tint and wind seed, 1 - dissolve; no burn), TEXCOORD4..6 the
/// LOD position's rows.
pub(crate) fn tree_layout(game: game::RenderGame) -> Vec<InputElement> {
    let h4 = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let mut el = vec![
        element(c"POSITION", 0, h4, 0, 0, false),
        element(c"POSITION", 1, h4, 0, 8, false),
        element(c"POSITION", 2, h4, 0, 16, false),
        element(c"POSITION", 3, h4, 0, 24, false),
        element(c"POSITION", 4, h4, 0, 32, false),
        element(c"POSITION", 5, DXGI_FORMAT_R16G16_FLOAT, 0, 40, false),
        element(c"POSITION", 6, DXGI_FORMAT_R16G16_FLOAT, 0, 44, false),
        element(c"POSITION", 7, h4, 0, 52, false),
    ];

    // The semantic indices in order: the position's rows, then (Attila) the LOD position's rows and the values, (Rome 2) the values and the
    // LOD position's rows.
    let rome2 = game == game::RenderGame::Rome2;
    for i in 0..7 {
        let offset = match (rome2, i) {
            (_, 0..=2) => i * 16,
            (false, 3..=5) | (true, 4..=6) => 64 + (i - if rome2 { 4 } else { 3 }) * 16,
            _ => 48,
        };
        el.push(element(c"TEXCOORD", i, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, offset, true));
    }

    el
}

/// The inputs of rigidtreebillboard's vertex shaders: the Billboard vertex ([`crate::model_cache::BILLBOARD_STRIDE`] bytes: POSITION0
/// the corner, TEXCOORD0 the uv) and the instance's POSITION5 .. 7 (filled by the draw set's gather: TEXCOORD1 position and 1 - dissolve,
/// TEXCOORD2 facing, tint seed and size, TEXCOORD3 burn).
pub(crate) fn billboard_layout() -> Vec<InputElement> {
    vec![
        element(c"POSITION", 0, DXGI_FORMAT_R16G16B16A16_FLOAT, 0, 0, false),
        element(c"TEXCOORD", 0, DXGI_FORMAT_R16G16_FLOAT, 0, 8, false),
        element(c"TEXCOORD", 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 64, true),
        element(c"TEXCOORD", 2, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 80, true),
        element(c"TEXCOORD", 3, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 96, true),
    ]
}

/// The campaign tree clumps' layout (`rigidcampaignvegetation` vs30_main / vs30_shadow, as capture A binds it): the vertex's f16 (position,
/// u) and (normal, v), the instance's (x, y, z, angle) from POSITION4's place in the rigid instance (`DrawSet::gather` writes it).
///
/// Three Kingdoms' (`rigidcampaignvegetation` sm 5.0 vs40_main; its disassembly) reads POSITION1.xyz the position, POSITION2
/// (variation, angle, scale) and COLOR0.w a sway weight: the position from POSITION4's place, POSITION2 from POSITION5's and COLOR0
/// from POSITION6's, which `DrawSet::gather` fills for a clump ((0, angle, 0.4, 0); zero: no sway).
pub(crate) fn campaign_vegetation_layout(game: game::RenderGame) -> Vec<InputElement> {
    if game == game::RenderGame::ThreeKingdoms {
        return vec![
            element(c"POSITION", 0, DXGI_FORMAT_R16G16B16A16_FLOAT, 0, 0, false),
            element(c"NORMAL", 0, DXGI_FORMAT_R16G16B16A16_FLOAT, 0, 8, false),
            element(c"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 80, true),
            element(c"POSITION", 1, DXGI_FORMAT_R32G32B32_FLOAT, 1, 48, true),
            element(c"POSITION", 2, DXGI_FORMAT_R32G32B32_FLOAT, 1, 64, true),
        ];
    }

    vec![
        element(c"POSITION", 0, DXGI_FORMAT_R16G16B16A16_FLOAT, 0, 0, false),
        element(c"NORMAL", 0, DXGI_FORMAT_R16G16B16A16_FLOAT, 0, 8, false),
        element(c"POSITION", 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 48, true),
    ]
}

/// The view of a cube face.
pub(crate) fn face_view(face: usize) -> Float4x4 {
    let dirs = [
        Float3::new(1.0, 0.0, 0.0),
        Float3::new(-1.0, 0.0, 0.0),
        Float3::new(0.0, 1.0, 0.0),
        Float3::new(0.0, -1.0, 0.0),
        Float3::new(0.0, 0.0, 1.0),
        Float3::new(0.0, 0.0, -1.0),
    ];
    let ups = [
        Float3::new(0.0, 1.0, 0.0),
        Float3::new(0.0, 1.0, 0.0),
        Float3::new(0.0, 0.0, -1.0),
        Float3::new(0.0, 0.0, 1.0),
        Float3::new(0.0, 1.0, 0.0),
        Float3::new(0.0, 1.0, 0.0),
    ];
    look_at_lh(Float3::default(), dirs[face], ups[face])
}

/// A viewport.
pub(crate) fn viewport(x: f32, y: f32, w: f32, h: f32) -> D3D11_VIEWPORT {
    D3D11_VIEWPORT { TopLeftX: x, TopLeftY: y, Width: w, Height: h, MinDepth: 0.0, MaxDepth: 1.0 }
}

/// How far the game's battle camera sees (scene units).
const GAME_VIEW_DISTANCE: f32 = 13_000.0;

/// How high over the ground Three Kingdoms' battle camera goes (game metres; `battle_cameras`' `max_height_*`, 90 in every row).
const TK_CAMERA_MAX_HEIGHT: f32 = 90.0;

/// A campaign map's far plane (its world's units; RenderDoc, camp_attila 2026-11-16).
const CAMPAIGN_FAR: f32 = 500.0;

/// The camera a scene is drawn from, which a click must look through too. A campaign map's far plane is the game's, 500 of its world's
/// units (RenderDoc, camp_attila: near 1, far 500), whatever the view streams to: the skybox stands 460 units round the camera.
fn seen_camera(scene: &RenderScene, mut camera: Camera) -> Camera {
    if scene.campaign {
        let units = if scene.game_units > 0.0 { scene.game_units } else { 1.0 };
        camera.zfar = camera.zfar.max(CAMPAIGN_FAR / units);
    }

    camera
}

/// The engine's default white cube (resources +0x654, made in fn 0x11736040): `s_sky` on the campaign map.
const WHITE_CUBE: &str = "commontextures/default_white_cubemap.dds";

/// What one frame needs besides the scene: the camera and the time (from the clock).
#[derive(Clone, Copy, Debug, Default)]
pub struct ViewParams {
    pub camera: Camera,
    pub time_s: f32,
}

/// What the renderer shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum View {
    #[default]
    Final,
    HdrRaw,
    Albedo,
    Normal,
    Specular,
    Depth,
    SkyCube,
    Bloom,
    Quarter,
    ToneMapped,
    Ao,
}

/// What the last frame submitted (all views: camera, shadow cascades, environment cube).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawStats {
    pub items: usize,
    pub batches: usize,
    pub models: usize,
    pub waiting_models: usize,
    pub views: u64,
    pub instances: u64,
    pub draw_calls: u64,
    pub triangles: u64,
    pub camera_instances: u64,
    pub camera_triangles: u64,
    pub shadow_instances: u64,
    pub shadow_triangles: u64,
    pub terrain_patches: u64,

    /// The game-shader terrain over the frame's views: the terrain entities walked, their patches tested against a view and the patch
    /// instances drawn.
    pub terrain_entities: u64,
    pub terrain_tested: u64,
    pub terrain_drawn: u64,
}

/// What the renderer draws and how: the editor's graphics options, overlays and the battle state the weather shaders read.
#[derive(Clone, Debug)]
pub struct RenderSettings {
    /// Multiplies every LOD distance (the editor can trade detail for speed).
    pub lod_scale: f32,

    /// Models at LODs of choice: one (the LODs window's look at it), or all of them (the Unit tool's).
    pub lods: crate::draw_set::LodChoice,

    /// LOD items smaller than this many pixels (radius) are not drawn.
    pub min_pixels: f32,

    /// The auto exposure settles every frame (scripts: comparisons with a capture's settled frame; the game's capture A took 3.8 s a
    /// frame, the editor's scripted 1/60 s, at the exposure's speed 0.02 still on its way from the map's first view).
    pub settled_exposure: bool,

    /// LOD items smaller than this many shadow-map texels (radius) cast no shadow.
    pub shadow_min_texels: f32,

    /// Fixed-step runs (screenshots, regression, recording): GPU readbacks wait for their data instead of using it a frame later when it
    /// happens to be ready, so frame N is the same every run. Set together with a fixed-step clock.
    pub deterministic: bool,
    pub fog: bool,
    pub shadows: bool,
    pub clouds: bool,
    pub ssao: bool,
    pub lens_flare: bool,

    /// gfx_vignette: the lens-flare vignette pass. (Like the C++ editor, the vignette draws whatever this says: the pass tested its shader.)
    pub vignette: bool,

    /// gfx_depth_of_field: ENABLE_DEPTH_OF_FIELD hdr_to_screen when use_DOF.
    pub depth_of_field: bool,

    /// gfx_distortion: the distortion composite.
    pub distortion: bool,

    /// gfx_shadow_quality: the cascades (`attila_cascades`, `rome2_cascades`).
    pub shadow_quality: i32,

    /// gfx_water_quality: the water planes' and the sea's pixel shaders (the engine's `water_low` .. `water_ultra`; Rome 2's extreme is
    /// ultra).
    pub water_quality: i32,

    /// gfx_building_quality, gfx_unit_quality, gfx_tree_quality: the first LODs of some models are switched off at the low levels; Rome 2's
    /// building level sets the buildings' LOD distances (`draw_set::LodQuality`).
    pub building_quality: i32,
    pub unit_quality: i32,
    pub tree_quality: i32,

    /// gfx_sky_quality: the sky cube's size (`sky::SKY_CUBE_LARGE`, 256 at 0).
    pub sky_quality: i32,

    /// gfx_screen_space_reflections: the environment specular pass off at 0 (the directional light adds the specular then), its
    /// buffers at half size at 1, full size at 2.
    pub reflections: i32,

    /// gfx_grain: the film grain (Thrones of Britannia's hdr_to_screen ENABLE_GRAIN variants).
    pub grain: bool,

    /// gfx_cloud_shadows: the clouds' shade over the sun (Thrones of Britannia's directional light).
    pub cloud_shadows: bool,

    /// gfx_god_rays: the sun's rays (Thrones of Britannia's HDR_GOD_RAYS views, added by hdr_to_screen).
    pub god_rays: bool,

    /// gfx_aa: 1 is MLAA (`pass_mlaa`); 2..4 are MSAA 2x, 4x, 8x (`msaa_samples`, docs/plans/msaa.md).
    pub aa: i32,

    /// gfx_alpha_blend: above 0 the near leaves and grass are drawn with order-independent transparency (`pass_oit`); AOIT (2) as the
    /// standard OIT (1).
    pub alpha_blend: i32,

    /// gfx_tesselation: the meshes with a displacement map are drawn tessellated in the G-buffer pass.
    pub tessellation: bool,

    /// gfx_effects_quality: the effects' quality variant (0 best .. 2) and the particles' capacity (`particles`).
    pub effects_quality: i32,

    /// gfx_texture_filtering: the materials' and the terrain's "quality" samplers, trilinear or anisotropic 2^n (fn 0x1177f410).
    pub texture_filtering: i32,

    /// Editor only: the scene is drawn at this fraction of the target's size (0.5 .. 1) and enlarged with NVIDIA Image Scaling (`nis.rs`)
    /// with this sharpness (0 .. 1); 1 draws it at the target's size, as before.
    pub render_scale: f32,
    pub sharpness: f32,

    /// The game view: the scene as the game shows it, without the editor's overlays (markers, polygons, the grid), the selection outline
    /// and the tint; overlays are not picked either.
    pub game_view: bool,

    /// The scene cut out of its surroundings: the final image's alpha is 0 where no geometry is, and no weather falls before it (the Unit
    /// tool's unit cards).
    pub cut_out: bool,

    /// The editor view's fog, a factor of the environment's distance and height fog strengths (1: as the game draws it). A deviation from
    /// the game's look the user allowed (2026-11-02): from high over a map the fog washes everything out. Never in the game view.
    pub fog_amount: f32,

    // Editor overlays: a line grid on y = 0, and the entities whose bounds are outlined (yellow, on top).
    pub show_grid: bool,
    pub grid_step: f32,
    pub grid_half_extent: f32,
    pub selection: Vec<EntityId>,

    /// Mesh entities laid over with `tint_colour` (RGBA, 0..1; alpha = how strong): an editor view filter (the tile tool's freeform
    /// instances), drawn over the game's shading.
    pub tinted: Vec<EntityId>,
    pub tint_colour: [f32; 4],

    /// The selection outline's colour (RGBA, 0..1) and width in pixels.
    pub selection_colour: [f32; 4],
    pub selection_outline_px: f32,

    /// The entities that belong with the selection (the tile tool's buildings of a capture location), outlined as it is in a colour of
    /// their own, under its outline.
    pub linked: Vec<EntityId>,
    pub linked_colour: [f32; 4],

    /// Changes when an open vfx/ or weather/ XML is edited: the particles reload.
    pub vfx_revision: u64,

    /// The effects whose files changed since the renderer last looked (`vfx/<name>.xml` -> `name`), with `vfx_revision`: only the
    /// placed effects that read them are read again. `vfx_changed_all`: not known, all are. The renderer empties both.
    pub vfx_changed: Vec<String>,
    pub vfx_changed_all: bool,

    /// The particles' clock runs at this rate (1 the game's, 0 paused): the VFX tool's playback.
    pub particle_time_scale: f32,
    pub cloud_seed: u32,

    /// The battle's wind (a key of `wind_levels_tables`, `calm_westerly` .. `storm_westerly`): it picks the sea's surfaces and whitecaps.
    pub sea_state: String,

    /// The leaves near the camera are drawn even if the leaf shaders of a mod (The Dawnless Days') cut them (`leaf_cut.rs`).
    pub near_leaves: bool,

    // Battle state the engine feeds the weather shaders (not part of the environment files).
    /// wind_dir_random: the battle's random direction comes from this seed.
    pub wind_dir_seed: u32,

    /// weather_shared.g_season_type (snow dump: 3 in winter; a summer capture: 1). Unread by every shader; a scene with a vegetation season
    /// sets it.
    pub season: i32,

    /// weather_shared.g_snow_mask (the battle map has snow).
    pub snow_cover: bool,
    pub view: View,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            lod_scale: 1.0,
            lods: crate::draw_set::LodChoice::default(),
            min_pixels: 0.75,
            settled_exposure: false,
            shadow_min_texels: 2.0,
            deterministic: false,
            fog: true,
            shadows: true,
            clouds: true,
            ssao: true,
            lens_flare: true,
            vignette: true,
            depth_of_field: true,
            distortion: true,
            shadow_quality: 3,
            water_quality: 3,
            building_quality: 3,
            unit_quality: 3,
            tree_quality: 3,
            sky_quality: 3,
            reflections: 2,
            effects_quality: 3,
            grain: false,
            cloud_shadows: false,
            god_rays: false,
            aa: 0,
            alpha_blend: 0,
            tessellation: false,
            texture_filtering: 3,
            render_scale: 1.0,
            sharpness: 0.5,
            game_view: false,
            cut_out: false,
            fog_amount: 1.0,
            show_grid: false,
            grid_step: 10.0,
            grid_half_extent: 200.0,
            selection: vec![],
            tinted: vec![],
            tint_colour: [0.0; 4],
            selection_colour: [1.0, 0.82, 0.24, 1.0],
            selection_outline_px: 2.0,
            linked: vec![],
            linked_colour: [0.0; 4],
            vfx_revision: 0,
            particle_time_scale: 1.0,
            vfx_changed: vec![],
            vfx_changed_all: false,
            cloud_seed: 1,
            sea_state: "calm_westerly".to_owned(),
            near_leaves: false,
            wind_dir_seed: 1,
            season: 0,
            snow_cover: false,
            view: View::Final,
        }
    }
}

impl RenderSettings {
    pub fn apply_graphics_options(&mut self, o: &GraphicsOptions) {
        self.vignette = o.vignette;
        self.ssao = o.ssao;
        self.distortion = o.distortion;
        self.depth_of_field = o.depth_of_field > 0;
        self.shadow_quality = o.shadow_quality;
        self.water_quality = o.water_quality;
        self.building_quality = o.building_quality;
        self.unit_quality = o.unit_quality;
        self.tree_quality = o.tree_quality;
        self.sky_quality = o.sky_quality;
        self.reflections = o.reflections;
        self.effects_quality = o.effects_quality;
        self.grain = o.grain;
        self.cloud_shadows = o.cloud_shadows;
        self.god_rays = o.god_rays;
        self.aa = o.aa;
        self.alpha_blend = o.alpha_blend;
        self.tessellation = o.tessellation;
        self.texture_filtering = o.texture_filtering;
    }
}

/// The view being drawn (camera, cascade or environment face): what culling and the overlay use.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CameraState {
    /// Of the main camera (the overlay pass).
    pub main_view_proj: Float4x4,

    /// Set by set_camera: what pass_gbuffer culls with.
    pub view_proj: Float4x4,
    pub eye: Float3,

    /// The angular size of one pixel (tangent); an orthographic view's as from [`Self::distance`].
    pub px_ratio: f32,

    /// An orthographic view's one distance for size culling and the models' detail (`draw_set::ortho_distance`); `None`: everything has
    /// its own.
    pub distance: Option<f32>,

    /// Game units per scene unit (`RenderScene::game_units`). Culling, LODs and the overlay work in scene units; what the game's shaders
    /// see (the camera constants, instance matrices, terrain, decals, lights, particles) is scaled by this ([`game_view`] and the others).
    pub units: f32,

    /// Game units per scene unit of the tile content (the terrain, its resolve, the tiles' grass): `RenderScene::terrain_units`, else
    /// `units`. A campaign map's tiles are drawn in their database's units (0.2), its models, sky, fog and shadows in the campaign
    /// world's ([`Self::units`]); the passes of the tile content take the camera's constants in theirs ([`Renderer::in_tile_units`]).
    pub terrain_units: f32,

    /// `RenderScene::z_stretch` (1: none).
    pub z_stretch: f32,

    /// `RenderScene::campaign`: the frame's constants the game sets otherwise on its campaign map.
    pub campaign: bool,

    /// The last main camera given to `set_camera` (scene units: the view, the projection, the eye, the viewport, the time), for
    /// [`Renderer::in_tile_units`].
    pub last: Option<(Float4x4, Float4x4, Float3, u32, u32, f32)>,

    /// What `camera_VS_PS` was last given (game units): the view, the view-projection and the eye (the terrain moves them with its LF
    /// frame for its draws, then puts them back).
    pub cb_view: Float4x4,
    pub cb_view_proj: Float4x4,
    pub cb_eye: Float3,

    /// The shadow cascades' matrices as uploaded (`g_amHardSplit`, game units around the render origin).
    pub shadow_splits: [f32; 64],

    /// The cascades' ends as uploaded (`g_split_distances`, game units, a 16-byte stride).
    pub split_distances: [f32; 17],

    /// The render origin (scene units, y 0): what the shaders get (the camera, instances, terrain, decals, lights, the sea, the effects) is
    /// relative to it, the scene and culling stay absolute. Far from the scene's own origin (a map context, a whole campaign map away from
    /// the open tile) float32 positions of 10^5 lost the depth's and the ground textures' precision: the terrain swam as the camera moved.
    /// It stays within ORIGIN_REACH of the camera, on that grid.
    pub origin: Float3,
}

/// The near plane follows the camera's clearance over the ground: a quarter of it, less what the tallest buildings take, between the
/// camera's own near plane and NEAR_MAX (scene units). A 24-bit depth's precision goes with near / distance^2: at 1 unit, the terrain 8 km
/// away was placed to several units, and the terrain blend pass, which takes its positions back from the depth, and the sea, which compares
/// depths at the shore, flickered as the camera moved.
const NEAR_FRACTION: f32 = 0.25;
const NEAR_MARGIN: f32 = 60.0;
const NEAR_MAX: f32 = 100.0;

/// How far the camera goes from the render origin before it moves, and the grid it moves on (scene units). Within about this much of
/// the origin, as a game battle is of its own, the terrain blend pass takes its positions back from the depth precisely enough: 4 km
/// away (the 16 km grid this was) the ground slid a few pixels against the buildings' stone floors as the camera moved. A multiple of the
/// LF's samples and normal texels (32, 64), the alpha maps' texels (4), and with the terrain layers' tilings rounded to whole divisions
/// of it (tiling: the climates' 9, 40.1, 620 and 1200.1 m become 9.007, 40.53, 608 and 1216, at most 1.9 % off) the ground's patterns do
/// not move when the origin does.
pub const ORIGIN_REACH: f32 = 1216.0;

/// The patterns the terrain's resolve and the grass lay by world position, whose repeats do not divide the origin's grid (rounding them to
/// it, as `tiling` does, would put the 550 of the mid-distance detail 10 % off): the game units after which they all repeat
/// (`Renderer::ground_shift`). Attila's detail at 550 and 4; with snow, its normals at world xz * 0.0005 and * 0.07 too (2000, 100 / 7);
/// Rome 2's detail at 400 and noise at 1000.
const GROUND_REPEAT: f32 = 1100.0;
const GROUND_REPEAT_SNOW: f32 = 22000.0;
const GROUND_REPEAT_ROME2: f32 = 2000.0;

/// A terrain layer's tiling (`blend_pixel_scale`, game units) rounded to a whole division of the origin grid (`grid`, game units).
pub(crate) fn tiling(scale: f32, grid: f32) -> f32 {
    if scale <= 0.0 { scale } else { grid / (grid / scale).round().max(1.0) }
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            main_view_proj: Float4x4::IDENTITY,
            view_proj: Float4x4::IDENTITY,
            eye: Float3::default(),
            px_ratio: 0.001,
            distance: None,
            units: 1.0,
            terrain_units: 1.0,
            z_stretch: 1.0,
            campaign: false,
            last: None,
            cb_view: Float4x4::IDENTITY,
            cb_view_proj: Float4x4::IDENTITY,
            cb_eye: Float3::default(),
            origin: Float3::default(),
            shadow_splits: [0.0; 64],
            split_distances: [0.0; 17],
        }
    }
}

/// A world -> view matrix of the scene as the shaders get it (world and view space in game units): the translation times `s`.
pub(crate) fn game_view(v: &Float4x4, s: f32) -> Float4x4 {
    let mut g = *v;
    for row in g.m.iter_mut().take(3) {
        row[3] *= s;
    }

    g
}

/// A perspective projection for a view space in game units: near and far times `s` (the fourth column), the same depth and NDC as `p` gives
/// the scene's view space, w the game units' view depth.
pub(crate) fn game_proj(p: &Float4x4, s: f32) -> Float4x4 {
    let mut g = *p;
    for row in &mut g.m {
        row[3] *= s;
    }

    g
}

/// A world -> clip (or shadow texture) matrix of the scene for world positions in game units: `m * scaling(1 / s)`.
pub(crate) fn game_clip(m: &Float4x4, s: f32) -> Float4x4 {
    let mut g = *m;
    for row in &mut g.m {
        for v in row.iter_mut().take(3) {
            *v /= s;
        }
    }

    g
}

/// A scene world matrix for the shaders: relative to the render origin `o`, in game units.
pub(crate) fn rel_world(m: &Float4x4, o: Float3, s: f32) -> Float4x4 {
    let mut w = *m;
    (w.m[0][3], w.m[1][3], w.m[2][3]) = (w.m[0][3] - o.x, w.m[1][3] - o.y, w.m[2][3] - o.z);
    game_world(&w, s)
}

/// A scene world matrix (an instance's, an effect's) in game units: the whole matrix times `s` (models drawn `s` times larger, positions `s`
/// times farther).
pub(crate) fn game_world(m: &Float4x4, s: f32) -> Float4x4 {
    let mut g = *m;
    for row in g.m.iter_mut().take(3) {
        for v in row.iter_mut() {
            *v *= s;
        }
    }

    g
}

/// The frame counter and the frame time, from the times the frames were drawn at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameClock {
    pub frame: u64,

    /// The time of the last frame; negative before the first.
    pub last_time: f32,
    pub dt: f32,
}

impl Default for FrameClock {
    fn default() -> Self {
        Self { frame: 0, last_time: -1.0, dt: 0.016 }
    }
}

/// The renderer: the game's passes over a set of GPU subsystems.
pub struct Renderer {
    /// The game whose renderer this is.
    pub(crate) game: game::RenderGame,

    /// The entities of the kinds a pass looks for every frame.
    pub(crate) kinds: KindIndex,
    pub(crate) dev: ID3D11Device,
    pub(crate) ctx: ID3D11DeviceContext,
    pub(crate) files: Arc<dyn Files>,
    pub(crate) cbs: ConstantBuffers,
    pub(crate) lib: ShaderLibrary,
    pub(crate) shader_failures: Vec<String>,
    pub(crate) errors: Vec<String>,

    /// The material texture slots of each pixel shader (by address).
    pub(crate) ps_slots: HashMap<usize, [Option<u32>; TEX_SLOTS]>,

    pub(crate) textures: Arc<TextureCache>,
    pub(crate) models: ModelCache,
    pub(crate) gpu_timer: GpuTimer,
    pub(crate) states: States,

    /// Bytes of the GPU's own video memory (0 unknown): the game's presets choose the texture quality by it.
    pub video_memory: u64,

    /// The render scale's upscaler, the scene's image at its size, and whether NIS failed (the scale is then off).
    nis: nis::Nis,
    scaled: Option<RenderTarget>,

    /// The film grain (gfx_grain).
    grain: Grain,

    /// The cloud shade's offset (g_cloud_shade_params.xy): moved with the wind by seconds * cloud_shade_battle_speed / 4096, kept in 0..1.
    cloud_shade: [f32; 2],

    /// Where the offset starts again at [`Self::restart_temporal`] (a capture's): 0, or what [`Self::set_cloud_shade`] set.
    cloud_shade_start: [f32; 2],

    /// The effects quality the definitions were read with.
    effects_applied: Option<i32>,
    nis_failed: bool,
    pub(crate) res: SharedResources,

    /// The main view's targets (the environment cube's while its faces render), and the post-processing ones.
    pub(crate) gbuffer: GBuffer,
    /// The sample count `gbuffer` was made with (the MSAA setting asks for it; 1 when the device refused).
    pub(crate) gbuffer_samples: u32,
    pub(crate) post: PostTargets,
    pub(crate) shadow_map: ShadowMap,
    pub(crate) baked: shadow_baked::BakedShadow,
    pub(crate) dof: dof::DofTargets,

    /// The scene's climate, lower case (`rome_med`).
    pub(crate) climate: String,

    /// Three Kingdoms' textures that its materials name by a key (`xml_material`).
    pub(crate) asset_textures: xml_material::AssetTextures,
    pub(crate) draw_lists: SceneDraws,
    pub(crate) skinned: skinned::SkinnedDraws,
    pub(crate) ropes: ropes::RopeDraws,
    pub(crate) vertex_cloths: cloth_flags::ClothDraws,

    /// The tile databases' render parameters, per kind (`tile_params`).
    pub(crate) tile_params: HashMap<&'static str, tile_params::TileParams>,
    pub(crate) camera: CameraState,
    pub(crate) clock: FrameClock,
    pub(crate) draw_stats: DrawStats,
    pub(crate) sky: SkyCube,
    pub(crate) env: EnvCube,
    pub(crate) reflection: reflection::WaterReflection,
    pub(crate) sun: SunGpu,
    pub(crate) cloud_layer: CloudLayer,
    pub(crate) wind: WindSim,
    pub(crate) tonemap: ToneMap,
    pub(crate) depth_range: DepthRange,

    /// This frame shows a view unrelated to the last one (`cut_view`): the exposure snaps and the read-backs (exposure points, depth
    /// range) wait for this frame's data instead of using an earlier view's.
    pub(crate) cut: bool,

    /// This frame's snowing intensities: the weather's, and with snow regions the snowy cells' (at least the weather's); the one the
    /// shaders have now (weather_shared.g_snowing_intensity).
    pub(crate) snow_weather: f32,
    pub(crate) snow_region: Option<f32>,
    pub(crate) snow_bound: f32,

    /// The scene's turn of the battle's frame (`RenderScene::world_yaw`, degrees), for the wind.
    pub(crate) world_yaw: f32,

    /// A campaign map's sky inputs this frame (`RenderScene::campaign_sky`): `s_sky` (the engine's white cube) and `s_environment`
    /// (the map's cubemap.dds). None: the sky and environment cubes the renderer makes.
    pub(crate) campaign_cubes: Option<(Option<ID3D11ShaderResourceView>, Option<ID3D11ShaderResourceView>)>,

    /// The `rigid_config_PS.g_unlit` last set (the campaign skybox draws unlit).
    pub(crate) unlit_bound: bool,

    /// Three Kingdoms' `tint_colours` as last set (a tree's material tint; white for every other mesh, which its rigid shaders share).
    pub(crate) tk_tint_bound: [f32; 12],
    /// Three Kingdoms' sky: the environment prefab last resolved, its model and material (`sky_3k.rs`).
    pub(crate) tk_sky: Option<sky_3k::TkSky>,

    /// A campaign map's shroud plane's resources.
    pub(crate) shroud: shroud::ShroudGpu,

    /// A campaign map's overlay (the rivers drawn flat, read by the lighting and the sea).
    pub(crate) overlay: campaign_overlay::OverlayGpu,

    /// Rome 2's standards' cloths' models (`RenderScene::banner_cloths`).
    pub(crate) cloth: banner_cloth::ClothGpu,
    pub(crate) particles: ParticleSystem,

    /// Rome 2's effects (its own particle system and per-effect shaders).
    pub(crate) vfx_rome2: crate::vfx_rome2::Rome2Vfx,

    /// The scene (address, revision) the particles' placed effects were gathered from.
    pub(crate) vfx_scene: (usize, u64, u32, u32, u32, u32),

    /// How far the scene's carried effects were followed (`RenderScene::carried_since`).
    pub(crate) vfx_carried: u64,

    /// `RenderSettings::vfx_revision` the placed effects were read at.
    pub(crate) vfx_world_revision: u64,
    pub(crate) editor: editor::EditorGpu,
    pub(crate) painted: painted::PaintedGpu,
    pub(crate) water: water::WaterGpu,
    pub(crate) terrain: terrain::TerrainGpuState,
    pub(crate) ground_cuts: ground_cuts_3k::GroundCutsGpu,
    pub(crate) decals: decals::DecalGpu,
    pub(crate) lights: lights::LightGpu,
    pub(crate) grass: grass::GrassGpu,
    pub settings: RenderSettings,

    /// The game shaders whose failure was reported: asked for again (every frame), `None` at once, without a message made and searched for.
    shaders_reported: std::collections::HashSet<String>,

    /// Three Kingdoms' tone mapping resources (post_3k.rs) and default environment, once asked for.
    tk_post: post_3k::ThreeKingdomsPost,
    tk_default_env: Option<EnvironmentParams>,
    /// The environment's 3K battle fog (`fog` component), which `pass_fog` draws with 3K's shaders, and how much of it the view shows.
    tk_fog: Option<ThreeKingdomsFog>,
    tk_fog_amount: f32,
    /// The environment's cloud shadow texture when it has a cloud shadow (Three Kingdoms' `cloud_shadow_uv_scale` not 0).
    tk_cloud_shadow: Option<String>,
    /// Three Kingdoms' environment probe (probe_3k.rs).
    tk_probe: probe_3k::TkProbe,
    /// Three Kingdoms' world spherical harmonics (sh_3k.rs).
    tk_sh: sh_3k::TkWorldSh,
    tk_shadow: shadow_3k::TkShadowMask,

    /// When the caches last gave back what nothing draws (`release_unused`).
    released_at: Option<std::time::Instant>,
}

/// An immutable buffer.
pub(crate) fn immutable_buffer(dev: &ID3D11Device, data: &[u8], bind: D3D11_BIND_FLAG) -> Option<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: data.len() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: bind as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    dev.create_buffer(&desc, Some(data)).ok()
}

/// A dynamic (CPU-written) buffer.
pub(crate) fn dynamic_buffer(dev: &ID3D11Device, bytes: usize, bind: D3D11_BIND_FLAG) -> Option<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: bind as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    dev.create_buffer(&desc, None).ok()
}

/// The bytes of floats.
pub(crate) fn f32_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// An immutable texture of one subresource, and its view.
pub(crate) fn immutable_srv(dev: &ID3D11Device, w: u32, h: u32, fmt: DXGI_FORMAT, data: &[u8]) -> Option<ID3D11ShaderResourceView> {
    let td = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: fmt,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };

    let pitch = (data.len() / h.max(1) as usize) as u32;
    dev.create_texture_2d(&td, Some(&[InitData::new(data, pitch)])).and_then(|tex| dev.create_shader_resource_view(&tex, None)).ok()
}

/// A 1x1 texture of one colour.
pub(crate) fn solid_srv(dev: &ID3D11Device, fmt: DXGI_FORMAT, texel: &[u8]) -> Option<ID3D11ShaderResourceView> {
    immutable_srv(dev, 1, 1, fmt, texel)
}

/// Binds one sampler to every sampler slot of a pixel shader.
pub(crate) fn ps_samplers(ctx: &ID3D11DeviceContext, s: &GameShader, smp: &Option<ID3D11SamplerState>) {
    for &slot in s.samplers.values() {
        ctx.ps_set_samplers(slot, std::slice::from_ref(smp));
    }
}

/// Unbinds the first `n` pixel shader resources.
pub(crate) fn null_ps_srvs(ctx: &ID3D11DeviceContext, n: usize) {
    ctx.ps_set_shader_resources(0, &vec![None; n]);
}

impl Renderer {
    /// A renderer on a device, reading the game's files from `files`.
    ///
    /// # Errors
    ///
    /// Fails if the helper shaders don't compile.
    /// A second renderer of the same device and files that shares `other`'s loaded models and textures, with its own frame state:
    /// exposure adaptation, sky and environment cubes, wind, particles, targets. For drawing the scene a second way at the same time (the
    /// Weather tool's split compare, gallery and sky strips) without disturbing `other`'s temporal state.
    ///
    /// # Errors
    ///
    /// As `new`.
    pub fn new_sharing(other: &Renderer) -> Result<Self, RenderError> {
        let mut r = Self::new(&other.dev, &other.ctx, other.files.clone())?;
        r.textures = other.textures.clone();
        r.models = other.models.sharing();
        r.settings = other.settings.clone();
        Ok(r)
    }

    pub fn new(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, files: Arc<dyn Files>) -> Result<Self, RenderError> {
        // Which GPU renders matters for reproducing pixels (two adapters: results differ between them).
        let mut video_memory = 0;
        if let Ok(dxgi) = dev.cast::<IDXGIDevice>() {
            // SAFETY: plain queries of the device's adapter.
            unsafe {
                if let Some(info) = dxgi.GetAdapter().and_then(|a| a.cast::<IDXGIAdapter1>()).ok().and_then(|a| adapter_info(&a)) {
                    wce_foundation::log::info(format!("GPU: {}", info.name));
                    video_memory = info.video_memory;
                }
            }
        }

        let reader = shared_reader(&files);
        let textures = Arc::new(TextureCache::new(dev, reader.clone()));
        let game = game::RenderGame::of(files.as_ref());
        let models = ModelCache::new(dev, reader, textures.clone(), game);
        let particle_files = files.clone();
        let supported = game != game::RenderGame::Rome2 && files.game().is_none_or(|g| g.draws_particles());
        let particles = ParticleSystem::new_for(dev, ctx, Box::new(move |path: &str| particle_files.read(path)), supported);
        let vfx_files = files.clone();
        let vfx_rome2 = crate::vfx_rome2::Rome2Vfx::new(dev, ctx, Box::new(move |path: &str| vfx_files.read(path)));

        let mut cbs = ConstantBuffers::default();
        let mut lib = ShaderLibrary::new(dev);
        if game == game::RenderGame::ThreeKingdoms {
            // the first of the game's candidate names that a pack has, else the asked-for name (its error then says what was asked)
            let name_files = files.clone();
            lib.set_names(Box::new(move |name: &str| {
                // a name of 3K's own form (post_3k.rs asks for some) is read as it is
                std::iter::once(name.to_owned())
                    .chain(game::three_kingdoms_shader_names(name))
                    .find(|n| name_files.exists(&format!("fxc/{n}.fxc")))
                    .unwrap_or_else(|| name.to_owned())
            }));
        }

        // Faction colours: white = no tint on the test map.
        cbs.declare("variant_animation_size", 16, &BTreeMap::from([("g_animation_texture_width".to_owned(), Var { offset: 8, size: 8 })]));
        cbs.declare("rigid_faction_colours", 64, &BTreeMap::from([("faction_colours".to_owned(), Var { offset: 0, size: 60 })]));
        cbs.set_f("rigid_faction_colours", "faction_colours", &[1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0]);
        // Three Kingdoms' rigid G-buffer shaders multiply the base colour by a three-point gradient of `tint_colours.g_tint_colours`
        // (picked by the instance's tint value). White: the base colour as it is.
        cbs.declare("tint_colours", 48, &BTreeMap::from([("g_tint_colours".to_owned(), Var { offset: 0, size: 48 })]));
        cbs.set_f("tint_colours", "g_tint_colours", &[1.0; 12]);
        // Its trees' `vegetation_params.g_leaf_params` (a RenderDoc capture, every tree draw: 0, 0.5, 1, 0): .y the leaves' alpha test
        // in the shadow pass (at zero every texel casts), .x / .z a fade by the camera's distance.
        cbs.declare(
            "vegetation_params",
            32,
            &BTreeMap::from([
                ("g_billboard_params".to_owned(), Var { offset: 0, size: 16 }),
                ("g_leaf_params".to_owned(), Var { offset: 16, size: 16 }),
            ]),
        );
        cbs.set_f("vegetation_params", "g_leaf_params", &[0.0, 0.5, 1.0, 0.0]);
        Ok(Self {
            game,
            dev: dev.clone(),
            ctx: ctx.clone(),
            files,
            kinds: KindIndex::default(),
            cbs,
            lib,
            shader_failures: vec![],
            errors: vec![],
            ps_slots: HashMap::new(),
            textures,
            models,
            gpu_timer: GpuTimer::new(dev, ctx),
            states: States::new(dev),
            video_memory,
            nis: nis::Nis::default(),
            effects_applied: None,
            grain: Grain::default(),
            cloud_shade: [0.0; 2],
            cloud_shade_start: [0.0; 2],
            scaled: None,
            nis_failed: false,
            res: SharedResources::new(dev)?,
            gbuffer: GBuffer::default(),
            gbuffer_samples: 1,
            post: PostTargets::default(),
            shadow_map: ShadowMap::new(dev, SHADOW_SIZE),
            baked: shadow_baked::BakedShadow::default(),
            dof: dof::DofTargets::default(),
            climate: String::new(),
            asset_textures: Default::default(),
            draw_lists: SceneDraws::default(),
            skinned: skinned::SkinnedDraws::default(),
            ropes: ropes::RopeDraws::default(),
            vertex_cloths: cloth_flags::ClothDraws::default(),
            tile_params: HashMap::new(),
            camera: CameraState::default(),
            clock: FrameClock::default(),
            draw_stats: DrawStats::default(),
            sky: SkyCube::new(dev),
            env: EnvCube::new(dev),
            reflection: reflection::WaterReflection::default(),
            sun: SunGpu::new(dev),
            cloud_layer: CloudLayer::default(),
            wind: WindSim::default(),
            tonemap: ToneMap::new(dev),
            depth_range: DepthRange::default(),
            cut: false,
            snow_weather: 0.0,
            snow_region: None,
            snow_bound: 0.0,
            world_yaw: 0.0,
            campaign_cubes: None,
            unlit_bound: false,
            tk_tint_bound: [1.0; 12],
            tk_sky: None,
            shroud: shroud::ShroudGpu::default(),
            overlay: campaign_overlay::OverlayGpu::default(),
            cloth: banner_cloth::ClothGpu::default(),
            particles,
            vfx_rome2,
            vfx_scene: (0, u64::MAX, 0, 0, 0, 0),
            vfx_carried: 0,
            vfx_world_revision: 0,
            editor: editor::EditorGpu::default(),
            painted: painted::PaintedGpu::default(),
            water: water::WaterGpu::default(),
            terrain: terrain::TerrainGpuState::default(),
            ground_cuts: ground_cuts_3k::GroundCutsGpu::default(),
            decals: decals::DecalGpu::default(),
            lights: lights::LightGpu::default(),
            grass: grass::GrassGpu::default(),
            settings: RenderSettings::default(),
            released_at: None,
            shaders_reported: Default::default(),
            tk_post: Default::default(),
            tk_default_env: None,
            tk_fog: None,
            tk_fog_amount: 1.0,
            tk_cloud_shadow: None,
            tk_probe: Default::default(),
            tk_sh: Default::default(),
            tk_shadow: Default::default(),
        })
    }

    /// Every 10 s: the models and textures nothing has drawn or asked for in a minute go (a map context streamed
    /// across a large map kept every chunk's models on the GPU before).
    fn release_unused(&mut self) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(10);
        const IDLE: std::time::Duration = std::time::Duration::from_secs(60);
        let now = std::time::Instant::now();
        if self.released_at.is_some_and(|t| now.duration_since(t) < EVERY) {
            return;
        }

        self.released_at = Some(now);
        let (models, textures) = (self.models.evict_idle(IDLE), self.textures.evict_unreferenced(IDLE));
        if models + textures > 0 {
            wce_foundation::log::info(format!("released {models} model(s) and {textures} texture(s) nothing draws"));
        }
    }

    // ---- Public accessors.

    /// Mesh and terrain entities that are ready to draw.
    pub fn draw_count(&self) -> usize {
        self.draw_lists.entities + self.draw_lists.terrain_entities
    }

    /// Their LOD 0 meshes (terrain: patches).
    pub fn mesh_count(&self) -> usize {
        self.draw_lists.meshes + self.draw_lists.terrain_meshes
    }

    /// The cloud shade's offset (`g_cloud_shade_params.xy`, 0..1), which then moves on with the wind (scripts: a capture's clouds); also
    /// where a capture starts it again (the `capture` command restarts the frame's clock, which put the clouds back at 0).
    pub fn set_cloud_shade(&mut self, at: [f32; 2]) {
        self.cloud_shade = [at[0].rem_euclid(1.0), at[1].rem_euclid(1.0)];
        self.cloud_shade_start = self.cloud_shade;
    }

    pub fn draw_stats(&self) -> &DrawStats {
        &self.draw_stats
    }

    /// The game shaders that couldn't be loaded (name: reason), newest first: the editor shows them where a pass would otherwise silently draw nothing.
    /// The game it renders as (its shaders and passes).
    pub fn render_game(&self) -> game::RenderGame {
        self.game
    }

    pub fn shader_failures(&self) -> &[String] {
        &self.shader_failures
    }

    pub fn sun_visibility(&self) -> f32 {
        self.sun.visibility
    }

    pub fn wind(&self) -> &WindSim {
        &self.wind
    }

    pub fn cloud_sprites(&self) -> usize {
        self.cloud_layer.planes.iter().map(|p| p.count as usize).sum()
    }

    /// The tone mapper's black / white points as last read back, and how many reads there were.
    pub fn points_readback(&self) -> ([f32; 4], i32) {
        (self.tonemap.debug_points, self.tonemap.debug_maps)
    }

    pub fn luma_black(&self) -> f32 {
        self.tonemap.luma_black
    }

    pub fn luma_white(&self) -> f32 {
        self.tonemap.luma_white
    }

    /// A target of the last frame, for comparing with a capture's: `hdr`, the lit HDR image before the tone map (the light
    /// accumulation: the lighting, the water, the fog, the shroud and the effects added; RGBA half floats), or `zw`, the scene's depth
    /// as the passes read it without MSAA (channel 4's z / w as f32; with MSAA none: the depth lives in the D24S8, which doesn't copy
    /// out), or `g0` / `g1` / `g2`, the G-buffer's first three channels without MSAA. Width, height, the bytes a texel and the texels
    /// row by row.
    pub fn read_target(&self, which: &str) -> Option<(u32, u32, u32, Vec<u8>)> {
        let (w, h) = (self.gbuffer.w, self.gbuffer.h);
        let (bytes, texels) = self.read_texels(which, [0, 0, w, h])?;
        Some((w, h, bytes, texels))
    }

    /// [`Self::read_target`]'s targets at one pixel of the viewport's image (`image`: its size; the targets are smaller at a render scale
    /// under 1), for setting a frame's values beside a game capture's. `None` outside the image or before the first frame.
    pub fn read_pixel(&self, (x, y): (u32, u32), image: (u32, u32)) -> Option<String> {
        if x >= image.0 || y >= image.1 {
            return None;
        }

        let scaled = |v: u32, from: u32, to: u32| (u64::from(v) * u64::from(to) / u64::from(from)) as u32;
        let at = [scaled(x, image.0, self.gbuffer.w), scaled(y, image.1, self.gbuffer.h), 1, 1];
        let value = |which: &str| Some(format!("{which} {}", texel_text(which, &self.read_texels(which, at)?.1)));
        let mut out = vec![value("hdr")?];
        if self.gbuffer.ms.is_some() {
            out.push("zw, g0, g1 and g2 are there without MSAA only (gfx aa 0)".to_owned());
        } else {
            out.extend(["zw", "g0", "g1", "g2"].into_iter().filter_map(value));
        }

        Some(out.join(", "))
    }

    /// The texels of a rectangle (x, y, width, height) of one of [`Self::read_target`]'s targets: the bytes a texel, the texels row by row.
    fn read_texels(&self, which: &str, [x, y, w, h]: [u32; 4]) -> Option<(u32, Vec<u8>)> {
        let (src, format, bytes) = match which {
            "hdr" => (self.gbuffer.hdr.tex.clone()?, DXGI_FORMAT_R16G16B16A16_FLOAT, 8u32),
            "zw" if self.gbuffer.ms.is_none() => (self.gbuffer.channels[3].tex.clone()?, DXGI_FORMAT_R32_FLOAT, 4),
            // The G-buffer's first three channels (normal and gloss, sqrt albedo, specular), without MSAA only.
            "g0" | "g1" | "g2" if self.gbuffer.ms.is_none() => {
                let i = usize::from(which.as_bytes()[1] - b'0');
                (self.gbuffer.channels[i].tex.clone()?, DXGI_FORMAT_R8G8B8A8_UNORM, 4)
            }
            _ => return None,
        };
        let sd = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ as u32,
            MiscFlags: 0,
        };
        let staging = self.dev.create_texture_2d(&sd, None).ok()?;
        let rect = D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
        self.ctx.copy_subresource_region(&staging, 0, [0; 3], &src, 0, Some(&rect));
        let ms = map_read(&self.ctx, &staging, 0, true)?;
        let row = w as usize * bytes as usize;
        let mut out = Vec::with_capacity(row * h as usize);
        for y in 0..h as usize {
            out.extend_from_slice(ms.row(y, row)?);
        }
        Some((bytes, out))
    }

    pub fn engine_ambient_faces(&self) -> String {
        self.env.ambient_faces.iter().map(|f| format!("({:.6} {:.6} {:.6}) ", f[0], f[1], f[2])).collect()
    }

    /// Forgets what it keeps of the scene it drew last (its decals): the next scene may be another one at the same address, which it would
    /// take for that one (the thumbnails make each preview's scene in the same place, and showed the decals of the one before).
    pub fn forget_scene(&mut self) {
        self.decals.built = false;
    }

    /// Starts the clock, exposure and lighting over for a capture or a thumbnail.
    pub fn restart_temporal(&mut self) {
        self.clock.frame = 0;
        self.clock.last_time = -1.0;
        self.tonemap.luma_black = ToneMap::BLACK;
        self.tonemap.luma_white = ToneMap::WHITE;
        self.env.valid = false;
        // Live edits keep the old probe and harmonics until the new bake is ready. A capture must start without either:
        // its first light pass runs before the first face of the new probe is drawn.
        if self.game == game::RenderGame::ThreeKingdoms {
            self.tk_probe.forget();
            self.tk_sh.forget();
        }
        // What moves with every frame drawn: from the start too (a movie's first frame came after however many frames its loading took,
        // and its clouds' shade had drifted that far: movies differed between runs).
        self.cloud_shade = self.cloud_shade_start;
        self.wind.reset(WindSim::DEFAULT_SEED);
    }

    pub fn textures(&self) -> &Arc<TextureCache> {
        &self.textures
    }

    pub fn models(&mut self) -> &mut ModelCache {
        &mut self.models
    }

    pub fn gpu_timer(&mut self) -> &mut GpuTimer {
        &mut self.gpu_timer
    }

    pub fn cbuffers(&mut self) -> &mut ConstantBuffers {
        &mut self.cbs
    }

    /// The global snow normals (black until loaded: the shaders read them only while it snows; black in a game without them).
    pub(crate) fn snow_normals_srv(&mut self) -> Option<ID3D11ShaderResourceView> {
        if !self.game.has_snow_normals() {
            return self.res.black_srv.clone();
        }

        self.textures
            .get(SNOW_NORMALS, false)
            .and_then(|t| t.read().ok().and_then(|t| t.srv.clone()))
            .or_else(|| self.res.black_srv.clone())
    }

    pub fn particles(&mut self) -> &mut ParticleSystem {
        &mut self.particles
    }

    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    // ---- Shared helpers.

    pub(crate) fn error(&mut self, e: String) {
        if !self.errors.contains(&e) {
            wce_foundation::log::error(e.clone());
            self.errors.push(e);
        }
    }

    /// A game shader, or `None` (reported) when it can't be loaded.
    pub(crate) fn shader(&mut self, name: &str) -> Option<Rc<GameShader>> {
        if self.shaders_reported.contains(name) {
            return None;
        }

        let files = self.files.clone();
        let read: &FileReader = &|path: &str| files.read(path);
        self.lib.near_leaves = self.settings.near_leaves;
        match self.lib.get(read, &mut self.cbs, name) {
            Ok(shader) => Some(shader),
            Err(error) => {
                self.error(error.0.clone());
                let why = format!("{name}: {}", error.0);
                if !self.shader_failures.contains(&why) {
                    self.shader_failures.insert(0, why);
                }

                self.shaders_reported.insert(name.to_owned());
                None
            }
        }
    }

    /// Whether the mounted leaf shaders cut the leaves near the camera (`RenderSettings::near_leaves`).
    pub fn cuts_near_leaves(&mut self) -> bool {
        self.optional_shader(TREE_LEAF_PS).is_some() && self.lib.cuts_near_leaves(TREE_LEAF_PS)
    }

    /// The tree casters' shader pairs (`TREE_SHADOW_PASSES`), each `None` when it can't be loaded; the campaign tree clumps' only in a game
    /// that has them (`RenderGame::has_campaign_vegetation`).
    pub(crate) fn tree_shadow_shaders(&mut self) -> [(MeshKind, Option<(Rc<GameShader>, Rc<GameShader>)>); 4] {
        let game = self.game;
        TREE_SHADOW_PASSES.map(|(kind, tvs, tps)| {
            let wanted = kind != MeshKind::CampaignVegetation || game.has_campaign_vegetation();
            (kind, wanted.then(|| self.shader(tvs).zip(self.shader(tps))).flatten())
        })
    }

    /// A game shader some games don't have (Rome 2's packs have no rope shaders): `None`, not reported, when no pack has it; reported as
    /// [`Self::shader`] when it is there but doesn't load.
    pub(crate) fn optional_shader(&mut self, name: &str) -> Option<Rc<GameShader>> {
        if self.shaders_reported.contains(name) {
            return None;
        }

        let files = self.files.clone();
        let read: &FileReader = &|path: &str| files.read(path);
        self.lib.near_leaves = self.settings.near_leaves;
        match self.lib.get(read, &mut self.cbs, name) {
            Ok(shader) => Some(shader),
            Err(error) if error.0.starts_with("not found in any pack") => None,
            Err(_) => self.shader(name),
        }
    }

    /// A shader of the editor's own by its source; `None` (reported) when it can't be made.
    pub(crate) fn own_shader(&mut self, name: &str, source: &str, entry: &str, target: &str) -> Option<Rc<GameShader>> {
        match self.lib.own(&mut self.cbs, name, || compile(source, name, entry, target)) {
            Ok(shader) => Some(shader),
            Err(error) => {
                self.error(error.0);
                None
            }
        }
    }

    /// An input layout of a shader; `None` (reported) when the device refuses it.
    pub(crate) fn layout(&mut self, vs: &GameShader, id: &str, elements: &[InputElement]) -> Option<ID3D11InputLayout> {
        match self.lib.layout(vs, id, elements) {
            Ok(layout) => Some(layout),
            Err(error) => {
                self.error(error.0);
                None
            }
        }
    }

    pub(crate) fn upload(&mut self) {
        let _ = self.cbs.upload(&self.dev, &self.ctx);
    }

    pub(crate) fn bind(&self, s: &GameShader) {
        bind_shader(&self.ctx, s, &self.cbs);
        // Every reader of the campaign fog of war gets it (white: revealed); a pass that clears its textures after binds it again.
        if s.textures.contains_key("s_shroud") {
            let fog = self.shroud_srv();
            crate::shader_lib::bind_srv(&self.ctx, s, "s_shroud", fog.as_ref());
            crate::shader_lib::bind_sampler(&self.ctx, s, "s_shroud", self.states.s_clamp_linear.as_ref());
        }
    }

    /// With MSAA the multisampled G-buffer for an `_ms` shader: `gbuffer_channel_1..3_texture_ms` the MS channels, `..._4_...` the MS
    /// depth (the game's channel 4 is its depth buffer).
    pub(crate) fn bind_gbuffer_ms(&self, ps: &GameShader) {
        let Some(ms) = &self.gbuffer.ms else { return };
        for (k, t) in ms.channels.iter().enumerate() {
            crate::shader_lib::bind_srv(&self.ctx, ps, &format!("gbuffer_channel_{}_texture_ms", k + 1), t.srv.as_ref());
        }

        crate::shader_lib::bind_srv(&self.ctx, ps, "gbuffer_channel_4_texture_ms", ms.depth.depth_srv.as_ref());
    }

    /// A pass's shader with MSAA: the game's per-sample `_ms` variant of a one-sample pixel shader name, else the name itself.
    pub(crate) fn scene_shader(&mut self, name: &str) -> Option<Rc<GameShader>> {
        if self.gbuffer.ms.is_some() {
            return self.shader(&ms_name(name));
        }

        self.shader(name)
    }

    fn resize(&mut self, w: u32, h: u32) {
        let samples = self.msaa_samples();
        if w == self.gbuffer.w && h == self.gbuffer.h && samples == self.gbuffer_samples {
            return;
        }

        if w != self.gbuffer.w || h != self.gbuffer.h {
            self.post.resize(&self.dev, w, h);
        }

        self.gbuffer = GBuffer::with_samples(&self.dev, w, h, samples);
        self.gbuffer_samples = samples;
    }

    /// gfx_aa 2..4: MSAA 2x, 4x, 8x (docs/plans/msaa.md); not Rome 2's (its engine not checked).
    pub(crate) fn msaa_samples(&self) -> u32 {
        // Three Kingdoms' gfx_aa counts otherwise (0 off, 1 FXAA, 2 TAA, 3 TAA high, 4 / 5 MSAA 2x / 4x) and its MSAA passes are not
        // ported (docs/re/three_kingdoms_renderer.md): one sample.
        if matches!(self.game, game::RenderGame::Rome2 | game::RenderGame::ThreeKingdoms) {
            return 1;
        }

        match self.settings.aa {
            2 => 2,
            3 => 4,
            4 => 8,
            _ => 1,
        }
    }

    /// The near plane for a camera (see NEAR_FRACTION): from its clearance over the scene's terrains (their highest ground under the eye).
    fn near_plane(&self, scene: &RenderScene, cam: &Camera) -> f32 {
        let ground = KindIndex::entities(&self.kinds.terrain, scene)
            .into_iter()
            .filter(|e| scene.drawable(e))
            .filter_map(|e| match &e.payload {
                wce_scene::render_scene::Payload::Terrain(t) => t.ground_at(&e.world, cam.eye.x, cam.eye.z),
                _ => None,
            })
            .fold(None, |m: Option<f32>, h| Some(m.map_or(h, |m| m.max(h))));
        let Some(ground) = ground else { return cam.znear };
        ((cam.eye.y - ground - NEAR_MARGIN) * NEAR_FRACTION).clamp(cam.znear, NEAR_MAX.max(cam.znear))
    }

    /// `view_m` is the view of positions relative to the render origin (scene units), `eye` the absolute one: culling gets the absolute view,
    /// the shaders the relative one in game units ([`CameraState::units`]).
    pub(crate) fn set_camera(&mut self, view_m: &Float4x4, proj: &Float4x4, eye: Float3, w: u32, h: u32, time_s: f32) {
        let o = self.camera.origin;
        self.camera.view_proj = *proj * *view_m * translation(-o);
        self.camera.eye = eye;
        self.camera.distance = crate::draw_set::ortho_distance(proj);
        self.camera.px_ratio = 1.0 / (0.5 * h as f32 * proj.m[1][1]) / self.camera.distance.unwrap_or(1.0);
        let s = self.camera.units;
        let (view_m, proj, eye) = (&game_view(view_m, s), &game_proj(proj, s), (eye - o) * s);
        let vp = *proj * *view_m;
        (self.camera.cb_view, self.camera.cb_view_proj, self.camera.cb_eye) = (*view_m, vp, eye);
        let cbs = &mut self.cbs;
        cbs.set_f("camera_VS_PS", "camera_position", &[eye.x, eye.y, eye.z]);
        cbs.set_m("camera_VS_PS", "view", view_m.data());
        cbs.set_m("camera_VS_PS", "projection", proj.data());
        cbs.set_m("camera_VS_PS", "view_projection", vp.data());
        cbs.set_m("camera_VS_PS", "inv_view", inverse(view_m).data());
        cbs.set_m("camera_VS_PS", "inv_projection", inverse(proj).data());
        cbs.set_m("camera_VS_PS", "inv_view_projection", inverse(&vp).data());
        if self.game == game::RenderGame::ThreeKingdoms {
            set_tk_orthographic(cbs, &vp);
        }

        cbs.set_f("camera_VS_PS", "time_in_sec", &[time_s]);
        cbs.set_f("camera_VS_PS", "g_inverse_focal_length", &[1.0 / proj.m[0][0], 1.0 / proj.m[1][1]]);
        // The game's (RenderDoc, the campaign's capture A: (1, 500, 1 / 499, 1 / 499) and 1.4): near and far in game units from the
        // projection's z terms (z' = a z + b: near -b / a, far a near / (a - 1)), the vertical field of view from its y scale.
        let a = proj.m[2][2];
        let b = if proj.m[2][3].abs() > proj.m[3][2].abs() { proj.m[2][3] } else { proj.m[3][2] };
        let near = if a.abs() > 1e-12 { -b / a } else { 0.0 };
        let far = if (a - 1.0).abs() > 1e-12 { a * near / (a - 1.0) } else { near };
        let span = if far > near { 1.0 / (far - near) } else { 0.0 };
        cbs.set_f("camera_VS_PS", "camera_near_far", &[near, far, span, span]);
        cbs.set_f("camera_VS_PS", "g_vertical_fov", &[2.0 * (1.0 / proj.m[1][1]).atan()]);
        let (fw, fh) = (w as f32, h as f32);
        cbs.set_f("camera_VS_PS", "g_screen_size", &[fw, fh, 1.0 / fw, 1.0 / fh]);

        // SV_Position is already at pixel centres in D3D11.
        cbs.set_f("camera_VS_PS", "g_vpos_texel_offset", &[0.0]);
        cbs.set_f("camera_VS_PS", "g_viewport_dimensions", &[fw, fh, 1.0 / fw, 1.0 / fh]);
        cbs.set_f("camera_VS_PS", "g_render_target_dimensions", &[fw, fh, 1.0 / fw, 1.0 / fh]);
        let samples = self.gbuffer.samples();
        let cbs = &mut self.cbs;
        cbs.set_i("camera_VS_PS", "g_num_of_samples", samples as i32);

        // The forward shaders discard outside this rectangle (in normalized device coordinates); the game's is the whole view.
        cbs.set_f("camera_VS_PS", "g_clip_rect", &[-1.0, -1.0, 1.0, 1.0]);

        // Rome 2's leaves fade near the camera: their alpha is scaled by saturate(distance^2 * g_hide_foliage) (0 hides every leaf). The
        // engine's value is not known: 1, the leaves within a unit of the camera faded.
        cbs.set_f("camera_VS_PS", "g_hide_foliage", &[1.0]);
    }

    /// A texture repeat of the tile database (its `blend_pixel_scale`s, in its own units) in the scene's game units: the campaign's 620
    /// is drawn at 620 * 0.013043 = 8.087 (RenderDoc, camp_attila: `g_blend_pixel_scale_array`; 0.013043 = 0.0026087 / 0.2, the world's
    /// units a scene unit over the database's). 1 when the two are the same.
    pub(crate) fn tile_scale(&self) -> f32 {
        self.camera.units / self.camera.terrain_units.max(1e-9)
    }

    /// Runs a pass of the tile content with the camera's constants in the tile units (`CameraState::terrain_units`), then puts the
    /// main camera's back. Nothing to do when the two are the same (every scene but a campaign map).
    pub(crate) fn in_tile_units<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let (u, t) = (self.camera.units, self.camera.terrain_units);
        let Some((view, proj, eye, w, h, time)) = self.camera.last.filter(|_| u != t) else { return f(self) };
        let main_vp = self.camera.main_view_proj;
        self.camera.units = t;
        self.set_camera(&view, &proj, eye, w, h, time);
        self.camera.main_view_proj = main_vp;
        // The cascades take world positions in game units: the tile content's are t / u of the scene's.
        let splits = self.camera.shadow_splits;
        let mut scaled = splits;
        for c in scaled.as_chunks_mut::<16>().0 {
            for row in c.chunks_mut(4) {
                for v in row.iter_mut().take(3) {
                    *v *= u / t;
                }
            }
        }

        self.cbs.set_f("shadowmap_PS", "g_amHardSplit", &scaled);
        let dist = self.camera.split_distances;
        self.cbs.set_f("shadowmap_PS", "g_split_distances", &dist.map(|d| d * t / u));
        self.upload();
        let r = f(self);
        self.camera.units = u;
        self.set_camera(&view, &proj, eye, w, h, time);
        self.camera.main_view_proj = main_vp;
        self.cbs.set_f("shadowmap_PS", "g_amHardSplit", &splits);
        self.cbs.set_f("shadowmap_PS", "g_split_distances", &dist);
        self.upload();
        r
    }

    /// The camera's constants for positions relative to the render origin moved by `shift` (scene units); a zero shift puts the view's
    /// own back. For a pass whose shaders read positions in a frame of their own (the sea's, around the battle's centre).
    pub(crate) fn shift_camera_constants(&mut self, shift: Float3) {
        let s = self.camera.units;
        let t = translation(shift * s);
        let (view, vp, eye) = (self.camera.cb_view * t, self.camera.cb_view_proj * t, self.camera.cb_eye - shift * s);
        let cbs = &mut self.cbs;
        cbs.set_f("camera_VS_PS", "camera_position", &[eye.x, eye.y, eye.z]);
        cbs.set_m("camera_VS_PS", "view", view.data());
        cbs.set_m("camera_VS_PS", "view_projection", vp.data());
        cbs.set_m("camera_VS_PS", "inv_view", inverse(&view).data());
        cbs.set_m("camera_VS_PS", "inv_view_projection", inverse(&vp).data());
        if self.game == game::RenderGame::ThreeKingdoms {
            set_tk_orthographic(cbs, &vp);
        }

        // The cascades read world positions in the same frame.
        let mut splits = self.camera.shadow_splits;
        for c in splits.as_chunks_mut::<16>().0 {
            let mut m = Float4x4::IDENTITY;
            m.m.as_flattened_mut().copy_from_slice(c);
            c.copy_from_slice((m * t).data());
        }

        self.cbs.set_f("shadowmap_PS", "g_amHardSplit", &splits);
        self.set_baked_constants(shift);
    }

    /// From the render origin to the frame the ground's resolve and the grass are drawn in (scene units; for `shift_camera_constants`): the
    /// nearest whole number of repeats of the patterns their shaders lay by world position (`GROUND_REPEAT`), so that these stay on the
    /// ground when the render origin moves. A campaign map's origin never moves: none.
    pub(crate) fn ground_shift(&self) -> Float3 {
        if self.camera.campaign {
            return Float3::default();
        }

        let repeat = if self.game == game::RenderGame::Rome2 {
            GROUND_REPEAT_ROME2
        } else if self.snow_weather > 0.0 || self.snow_region.is_some() {
            GROUND_REPEAT_SNOW
        } else {
            GROUND_REPEAT
        } / self.camera.units;
        let shift = |o: f32| (o / repeat).round() * repeat - o;
        Float3::new(shift(self.camera.origin.x), 0.0, shift(self.camera.origin.z))
    }

    /// The full-screen triangle with a pixel shader.
    pub(crate) fn fullscreen(&self, ps: &GameShader) {
        self.ctx.set_input_layout(None);
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.ctx.vs_set_shader(self.res.fs_vs.as_ref());
        self.bind(ps);
        self.ctx.draw(3, 0);
    }

    pub(crate) fn fullscreen_to(&mut self, rtv: &Option<ID3D11RenderTargetView>, w: u32, h: u32, ps: &GameShader) {
        self.ctx.set_render_targets(std::slice::from_ref(rtv), None);
        self.ctx.set_viewports(&[viewport(0.0, 0.0, w as f32, h as f32)]);

        self.cbs.set_f("render_target_dims_buffer", "g_render_target_recip_size", &[1.0 / w as f32, 1.0 / h as f32]);
        self.upload();
        self.fullscreen(ps);
        null_ps_srvs(&self.ctx, 8);
    }

    pub fn wind_direction_degrees(&self, env: &EnvironmentParams) -> f32 {
        if !env.wind_dir_random {
            return env.wind_dir_degrees;
        }

        let mut seed = self.settings.wind_dir_seed;
        WindSim::random_direction(&mut seed)
    }

    /// The WEATHER node's per-frame update (fn 0x18ee0c0): the wind simulation, weather_shared, wind_VS, wind_PS.
    /// The shaders' snowing intensity (weather_shared), uploaded when it changes.
    pub(crate) fn set_snowing(&mut self, intensity: f32) {
        if intensity != self.snow_bound {
            self.snow_bound = intensity;
            self.cbs.set_f("weather_shared", "g_snowing_intensity", &[intensity]);
            self.upload();
        }
    }

    /// `campaign`: a campaign map, whose weather constants the game leaves at 0 (RenderDoc, five campaign captures, rain and winter
    /// among them: `g_wind`, `wind_VS`, `g_weather_type`, `g_season_type` all 0; the snow is the map's masks) and whose effects' wind is
    /// a fixed (2, 0, 0) units / s (`cb_vfx_game_simulation_data.wind_velocity` in all five, whatever the lighting's wind direction).
    fn update_weather(&mut self, env: &EnvironmentParams, time_s: f32, campaign: bool) {
        // Rome 2's weather particles are not drawn yet (TODO(rome2) in the particle pass); its wind still moves the effects.
        if self.game != game::RenderGame::Rome2 {
            self.particles.set_weather(&env.weather_definition, self.settings.vfx_revision);
        }

        let def = self.particles.effect().definition.clone();
        // The wind's angle runs from +x towards +z: the scene's turn takes it the other way round.
        let degrees = self.wind_direction_degrees(env) - self.world_yaw;
        // A campaign map has no weather node: its effects' wind is the engine's fallback, 0.1 x `VFX_WIND_SCALE_FACTOR` along x, and the
        // variance's size that wind's (`VFX_SCENE_NODE::get_wind`, `calculate_wind_direction`).
        self.wind.update(if campaign { None } else { Some(&def) }, degrees, time_s, self.clock.dt);
        if campaign {
            self.wind.smoothed = wce_foundation::math::Float2 { x: 0.0, y: 0.0 };
            self.wind.direction = wce_foundation::math::Float2 { x: 0.0, y: 0.0 };
        }

        let (w, cbs) = (&self.wind, &mut self.cbs);
        cbs.set_f("weather_shared", "g_wind", &[w.smoothed.x, w.smoothed.y]);
        cbs.set_f("weather_shared", "g_wind_offset", &[w.offset.x, w.offset.y]);
        cbs.set_i("weather_shared", "g_weather_type", if campaign { 0 } else { def.type_index() });
        cbs.set_i("weather_shared", "g_season_type", if campaign { 0 } else { self.settings.season });
        cbs.set_f("weather_shared", "g_snow_mask", &[if self.settings.snow_cover { 1.0 } else { 0.0 }]);
        cbs.set_f("wind_VS", "wind_direction", &[w.direction.x, w.direction.y]);
        cbs.set_f("wind_VS", "gust_start_time", &[w.gust_end]);
        cbs.set_f("wind_VS", "wind_vegetation_multiplier", &[def.wind_vegetation_multiplier]);
        cbs.set_f("wind_VS", "wind_vegetation_hstrength", &[WindSim::VEGETATION_H_STRENGTH]);
        cbs.set_f("wind_VS", "wind_vegetation_vstrength", &[WindSim::VEGETATION_V_STRENGTH]);

        // Only rivers (rigidriver.hlsl) declare it.
        if cbs.has("wind_PS", "wind_direction_PS") {
            cbs.set_f("wind_PS", "wind_direction_PS", &[w.direction.x, w.direction.y]);
        }
    }

    /// Draws a scene (lit by its environment slot) as a view sees it into a target, at the target's size.
    pub fn render(&mut self, scene: &RenderScene, view_params: &ViewParams, target: &mut RenderTarget) {
        for r in wce_d3d11::safe::take_rejected() {
            self.error(format!("d3d11: refused {r}"));
        }

        self.release_unused();
        if self.cut {
            // The last frame's depth range belongs to the other view; the cascades take the quality row's until this frame's is read.
            self.depth_range.valid = false;
            (self.depth_range.applied, self.depth_range.tracked) = (None, None);
            (self.depth_range.measured, self.depth_range.applied_cam) = (None, None);
        }

        self.grass.season.clone_from(&scene.vegetation_season);
        if !self.climate.eq_ignore_ascii_case(&scene.climate) {
            self.climate = scene.climate.to_lowercase();
        }

        // The battle's season as the game sends it (summer 1 in a capture, winter 3 in a dump; spring 0 and autumn 2 by their order). No
        // shader reads it (every vanilla and TDD shader declares it unused, 2026-10-31): kept for fidelity only.
        if let Some(k) = ["sp", "su", "au", "wi"].iter().position(|s| scene.vegetation_season.eq_ignore_ascii_case(s)) {
            self.settings.season = k as i32;
        }
        self.camera.units = if scene.game_units > 0.0 { scene.game_units } else { 1.0 };
        self.camera.terrain_units = if scene.terrain_units > 0.0 { scene.terrain_units } else { self.camera.units };
        self.camera.z_stretch = if scene.z_stretch > 0.0 { scene.z_stretch } else { 1.0 };
        self.camera.campaign = scene.campaign;
        wce_prof!("render.total");
        let mut cam = seen_camera(scene, view_params.camera);

        let time_s = view_params.time_s;
        let (out_w, out_h) = (target.width(), target.height());
        if out_w < 8 || out_h < 8 {
            return;
        }

        // The render scale (editor only): the scene at a fraction of the target's size, enlarged by NIS at the end.
        let scale = self.settings.render_scale;
        let (width, height) = if scale.is_finite() && scale < 0.999 && !self.nis_failed {
            let s = scale.max(0.5);
            (((out_w as f32 * s).round() as u32).max(8), ((out_h as f32 * s).round() as u32).max(8))
        } else {
            (out_w, out_h)
        };

        let mut env = scene.environment.resolved().turned(scene.world_yaw);
        // Three Kingdoms has none of Attila's tone mapping shaders, and its light is in other units: an environment without its 3K block
        // (a sample scene or a capture) uses the game's editor preset.
        if self.game == game::RenderGame::ThreeKingdoms && env.three_kingdoms.is_none() {
            let (output_gamma, output_brightness) = (env.output_gamma, env.output_brightness);
            env = EnvironmentParams { output_gamma, output_brightness, ..self.tk_default_environment().turned(scene.world_yaw) };
        }

        self.world_yaw = scene.world_yaw;
        self.kinds.refresh(scene);
        cam.znear = self.near_plane(scene, &cam);

        // The same in the three games (Rome 2's fn 0x1142b590, Attila's 0x1177f410): trilinear at 0, anisotropic 2^n.
        let filtering = self.settings.texture_filtering.clamp(0, 4);
        if self.states.filtering != filtering {
            self.states.set_filtering(&self.dev, filtering);
        }

        // gfx_effects_quality: the effects' quality variant; a change reads them again. Rome 2's six levels give the same variants at other
        // thresholds (fns 0x115b2130, 0x115be0d0, 0x115d9ca0: 2 at 0 .. 2, 1 at 3, 0 at 4 and 5; Attila's 2 at 0 and 1, 1 at 2, 0 at 3): the
        // Attila level of the same variant. ASSUMPTION: the particle pool follows the variant as Attila's does (not traced in Rome 2).
        let effects = match self.game {
            game::RenderGame::Rome2 => match self.settings.effects_quality {
                ..=2 => 0,
                3 => 2,
                _ => 3,
            },
            _ => self.settings.effects_quality,
        };
        if self.effects_applied != Some(effects) {
            wce_assets::vfx_def::set_quality(effects);
            self.particles.set_limit(effects);
            if self.effects_applied.is_some() {
                self.particles.reload_definitions();
                self.vfx_scene = (0, u64::MAX, 0, 0, 0, 0);
            }

            self.effects_applied = Some(effects);
        }

        // Fixed-step runs load every texture whole: frame N must be the same every run.
        self.textures.set_streaming(!self.settings.deterministic);
        self.textures.pump();
        self.build_draws(scene, cam.eye);
        self.draw_lists.draws.show_lod(&self.settings.lods);
        self.update_cloths(scene);
        self.place_effect_rigids();
        let waiting = self.draw_lists.waiting;
        self.begin_terrain_frame();
        self.draw_stats = DrawStats {
            items: self.draw_stats.items,
            batches: self.draw_stats.batches,
            models: self.draw_stats.models,
            waiting_models: waiting,
            ..Default::default()
        };
        self.resize(width, height);
        self.gpu_timer.begin_frame();
        self.gpu_timer.mark("setup");

        // Every cbuffer this frame needs is declared before values are written.
        let luma_stats = match self.game {
            game::RenderGame::Attila | game::RenderGame::ThreeKingdoms => [TM_DOWN_LUMA, TM_LUMA_STATS, TM_STATS_DOWN, TM_POINTS],
            game::RenderGame::Rome2 => [TM_R2_DOWN, TM_R2_LOG_Y, TM_R2_STATS, TM_R2_STATS_DOWN],
        };
        let post_shaders = self.game.has_post_shaders();
        for s in [
            SKY_VS,
            SKY_GEN_PS,
            SKY_PS,
            RIGID_VS,
            RIGID_GBUFFER_PS,
            RIGID_GBUFFER_ALPHA_PS,
            DIR_LIGHT_PS,
            TM_POINTS,
            TM_HIGH_PASS,
            TM_BLUR_X,
            TM_BLUR_Y,
            TM_TONE_MAP,
            TO_SCREEN_PS,
            FOG_PS,
            SHADOW_VS,
            SHADOW_PS,
            SUN_VS,
            SUN_PS,
            CLOUD_VS,
            CLOUD_PS,
            SSAO_PS,
            SSAO_BLUR_X_PS,
            SSAO_BLUR_Y_PS,
        ]
        .into_iter()
        .chain(luma_stats)
        .filter(|s| post_shaders || !POST_SHADERS.contains(s))
        {
            self.shader(s);
        }

        apply_environment(&env, &mut self.cbs);
        self.tk_fog = env.three_kingdoms.as_ref().filter(|_| self.game == game::RenderGame::ThreeKingdoms).and_then(|t| t.fog.clone());
        self.tk_fog_amount = 1.0;
        self.tk_cloud_shadow = env
            .three_kingdoms
            .as_ref()
            .filter(|t| t.cloud_shadow_scale != 0.0 && !t.cloud_shadow_texture.is_empty())
            .map(|t| t.cloud_shadow_texture.clone());
        // The editor view's fog amount: battlefog.hlsl's alpha is saturate((g_fog_height_strength * the height term + the distance term)
        // * the clear-distance ramp), its distance term g_fog_distance_scale * (1 - exp(-d)) (g_fog_distance_strength only sets how fast d
        // grows): scaling the two scales the fog (the GLSL listing of ps30_main).
        // A view past the game's far plane (the map context's far views) thins it by as much: as the game has it, a view from high up was
        // all white. (Slowing the distance term instead left it white: 1 - exp(-d) still reaches its top well inside such a view.)
        // Not on a campaign map: its far plane is the game's.
        let mut far = if scene.campaign { 1.0 } else { (GAME_VIEW_DISTANCE / view_params.camera.zfar).min(1.0) };
        // Three Kingdoms' fog is thicker: a view from higher than the game's camera goes thins it by as much as it is higher, so that it
        // shows what the game's highest one shows. A view the game can have keeps its fog.
        if self.tk_fog.is_some() && !scene.campaign {
            let (eye, target) = (view_params.camera.eye, view_params.camera.target);
            // Beside the tile the ground the view looks at counts: a step over the edge must not change the fog.
            let ground = [eye, target].iter().find_map(|p| sky::terrain_under(scene, p.x, p.z)).unwrap_or(scene.sea_level);
            let height = (eye.y - ground) * self.camera.units;
            far = far.min(TK_CAMERA_MAX_HEIGHT / height.max(TK_CAMERA_MAX_HEIGHT));
        }
        if !self.settings.game_view && (self.settings.fog_amount < 1.0 || far < 1.0) {
            let k = self.settings.fog_amount.clamp(0.0, 1.0) * far;
            self.cbs.set_f("fog_VS_PS", "g_fog_distance_scale", &[env.fog_distance_scale * k]);
            self.cbs.set_f("fog_VS_PS", "g_fog_height_strength", &[env.fog_height_strength * k]);
            if let Some(fog) = &self.tk_fog {
                set_fog_3k_amount(fog, k, &mut self.cbs);
                self.tk_fog_amount = k;
            }
        }

        // gfx_screen_space_reflections 0 (Attila, Thrones of Britannia; fn 0x11904130): no environment specular pass, the directional
        // light adds the environment's specular itself.
        if self.reflections_off() {
            self.cbs.set_i("lighting_VS_PS", "g_apply_environment_specular", 1);
        }

        // Fog off: the fog pass is skipped, and the shaders that fog themselves (the rivers, Three Kingdoms' sky) get none either.
        if !self.settings.fog {
            if let Some(fog) = &self.tk_fog {
                set_fog_3k_amount(fog, 0.0, &mut self.cbs);
                self.tk_fog_amount = 0.0;
            }
            self.cbs.set_f("fog_VS_PS", "g_fog_distance_start", &[1.0e9]);
            self.cbs.set_f("fog_VS_PS", "g_fog_distance_strength", &[0.0]);
            self.cbs.set_f("fog_VS_PS", "g_fog_height_strength", &[0.0]);
        }
        self.clock.dt = if self.clock.last_time < 0.0 { 0.016 } else { (time_s - self.clock.last_time).max(0.0) };

        // The cloud shade moves with the wind (fn 0x117c3680: the change of seconds * speed / 4096 along the wind's direction, fn 0x118089e0:
        // the battle weather's (cos, sin) of the wind's degrees, as wind_VS.wind_direction).
        if self.settings.cloud_shadows {
            let step = self.clock.dt * CLOUD_SHADE_BATTLE_SPEED / 4096.0;
            let d = self.wind.direction;
            self.cloud_shade = [(self.cloud_shade[0] + d.x * step).rem_euclid(1.0), (self.cloud_shade[1] + d.y * step).rem_euclid(1.0)];
        }

        // The clock restarted.
        if self.clock.last_time >= 0.0 && time_s < self.clock.last_time {
            self.wind.reset(WindSim::DEFAULT_SEED);
        }

        self.clock.last_time = time_s;
        self.cloud_layer.dt = self.clock.dt;
        self.update_weather(&env, time_s, scene.campaign);
        self.update_fog(scene);

        // Attila's water leaves its reflection to the environment specular pass (the rivers' shader skips its cube reflection with this 1,
        // as in the game's captures); Rome 2 has no such pass.
        if self.game != game::RenderGame::Rome2 {
            self.cbs.set_i("lighting_VS_PS", "g_ssr_enabled", 1);
        }

        // Snow regions: what lies in them (flagged instances, decals, snowy trees and ground) snows at their amount, the rest as the weather.
        self.snow_weather = if scene.campaign { 0.0 } else { env.snowing_intensity };
        self.snow_region = scene.snow().map(|s| s.amount.max(env.snowing_intensity));
        self.set_snowing(self.snow_region.unwrap_or(self.snow_weather));

        // A campaign map: no sky cube, no environment cube (EnvMapGen does not run there): the engine's white cube and the map's
        // cubemap.dds.
        // Rome 2's campaign (no cubemap.dds): its fixed sky and environment cubes (`rome2_campaign_cubes`).
        self.campaign_cubes = scene.campaign_sky.as_ref().map(|c| {
            let env = self.sky_texture(&c.environment, false);
            (self.sky_texture(WHITE_CUBE, false), env)
        });
        if self.campaign_cubes.is_none() && scene.campaign && self.game == game::RenderGame::Rome2 {
            self.campaign_cubes = Some(self.rome2_campaign_cubes());
        }
        self.gpu_timer.mark("sky cube");
        if self.campaign_cubes.is_none() {
            self.pass_sky_cube(&env, time_s);
        }
        self.gpu_timer.mark("env cube");

        // The render origin follows the camera, on a grid; its height is the sea's (the shaders' heights are relative to
        // the sea, as the game's: its terrain lifts land and lowers sea bed by their sign, so that the shore and the water do not fight).
        // A campaign map's: its south-west corner, as the game's world (the whole map is under 700 of its units: no precision lost),
        // so that the sea, its lakes and the overlay read the map's colour map at their world xz over the map's size.
        let o = self.camera.origin;
        if let Some(sea) = scene.campaign_sea.as_ref().filter(|_| scene.campaign) {
            self.camera.origin = Float3::new(sea.corner[0], 0.0, sea.corner[1]);
        } else if (cam.eye.x - o.x).abs() > ORIGIN_REACH || (cam.eye.z - o.z).abs() > ORIGIN_REACH {
            let snap = |v: f32| (v / ORIGIN_REACH).round() * ORIGIN_REACH;
            self.camera.origin = Float3::new(snap(cam.eye.x), 0.0, snap(cam.eye.z));
        }

        self.camera.origin.y = scene.sea_level;

        // The XML ambient while it renders.
        if self.campaign_cubes.is_none() {
            if self.clock.frame.is_multiple_of(4) || !self.env.valid {
                wce_prof!("render.env_cube");
                self.render_env_cube(&env, time_s, scene);
            }

            self.apply_engine_ambient(&env);
        }

        // Rome 2's water reflection (the mirrored sky), with the camera of this view; the main camera is set after.
        if !self.kinds.water.is_empty() {
            self.render_water_reflection(&env, &cam, width, height, time_s);
        } else {
            self.reflection.valid = false;
        }

        // The camera relative to the render origin (built from the relative eye: the absolute view's translation alone lost the precision).
        let aspect = width as f32 / height as f32;
        let o = self.camera.origin;
        let view_m = cam.view_from(o);
        let proj = cam.projection(aspect);

        self.prepare_skinned(scene, cam.eye);
        self.prepare_ropes(scene);

        // Before the shadows: the material terrain casts its own. The shadow pass sets only the cascades' view_projection; the rest of the
        // camera's constants (its position and view, which the trees' shaders take their LOD and billboards' facing from) must be the main
        // camera's: every fourth frame the environment cube left its last face's, and the trees' and buildings' shadows changed shape.
        self.terrain.active = self.prepare_terrain_materials(scene);
        self.terrain.lod_eye = cam.eye;
        self.set_camera(&view_m, &proj, cam.eye, width, height, time_s);
        self.gpu_timer.mark("shadows");
        {
            wce_prof!("render.shadows");
            self.pass_shadows(scene, &cam, aspect, -env.to_sun(), time_s);
        }

        self.set_camera(&view_m, &proj, cam.eye, width, height, time_s);
        self.camera.main_view_proj = self.camera.view_proj;
        self.camera.last = Some((view_m, proj, cam.eye, width, height, time_s));
        self.upload();
        let main_vp = viewport(0.0, 0.0, width as f32, height as f32);
        self.ctx.set_viewports(&[main_vp]);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());

        self.gpu_timer.mark("gbuffer");
        {
            wce_prof!("render.gbuffer");
            self.pass_gbuffer();
        }

        if self.terrain.active {
            self.gpu_timer.mark("terrain");
            self.pass_terrain_material(scene);
        }

        // The grass is G-buffer content like the rest; the decals are the first step of the game's "DEFERRED LIGHTING" stage (fn 0x118c2750:
        // DEFERRED DECAL, then POINTLIGHT, REFRACTION, FOG, the water views), so they paint over the grass inside their boxes too.
        // No grass on a campaign map: the game's campaign frame has no grass pass (RenderDoc, docs/re/renderer.md "The campaign frame").
        self.gpu_timer.mark("grass");
        if !scene.campaign {
            self.in_tile_units(|r| r.pass_grass(scene));
        }
        self.fill_depth_channel();
        self.gpu_timer.mark("decals");
        self.pass_decals(scene);
        self.resolve_scene_depth();

        self.gpu_timer.mark("depth + ssao");
        {
            wce_prof!("render.depth_range");
            self.analyse_depth();
        }
        {
            wce_prof!("render.ssao");
            self.pass_ssao(&cam);
        }
        self.gpu_timer.mark("sky/clouds/light/fog");
        self.ctx.set_viewports(&[main_vp]);
        if let Some(rtv) = &self.gbuffer.scene_hdr_rtv() {
            self.ctx.clear_render_target_view(rtv, [0.0; 4]);
        }

        // Three Kingdoms' environments draw their prefab's sky model (`sky_3k.rs`), Attila's the sky dome.
        if !self.pass_tk_sky(&env, main_vp) {
            self.pass_sky_forward();
        }
        self.pass_sun(&env, &view_m, &proj);
        self.pass_clouds(&env);
        // A campaign map's overlay (the rivers), read by the light and the sea.
        self.pass_campaign_overlay(scene, &cam, aspect, (width, height), time_s);
        self.pass_directional_light();
        self.pass_point_lights(scene);
        self.gpu_timer.mark("sea");
        self.pass_sea_overlay(scene, cam.eye, o, view_m, time_s, (width, height));
        self.pass_water(scene, false);
        self.pass_tk_water_models(scene);
        // With the waters' surfaces, for the fog, the particles and the depth of field.
        self.fill_depth_channel();

        // Attila, as the game: the rivers with the other water, before the environment specular pass that adds their reflection (they are
        // stencil 2: the fog pass leaves them, their shader fogs itself). Rome 2's battle ones are forward and come after the fog.
        let rome2 = self.game == game::RenderGame::Rome2;
        // A campaign map's rivers are in its overlay (pass_campaign_overlay), not drawn as meshes; Three Kingdoms' are with its water models.
        if !rome2 && self.game != game::RenderGame::ThreeKingdoms && self.overlay.view_proj.is_none() {
            self.gpu_timer.mark("rivers");
            self.pass_water(scene, true);
        }

        self.pass_environment_specular();
        self.pass_fog();
        self.pass_tk_pits();
        // A campaign map's shroud plane, after the fog (RenderDoc, camp_attila: fog 18667, the plane 18699).
        self.pass_shroud_plane(scene);
        // Not on a campaign map: its rivers are only in the overlay (RenderDoc, Rome 2's captures A and L1: every `rigidriver` draw goes to
        // the overlay's target, read by the light and the sea, none after the shroud plane; drawn here they stood over the fog's clouds).
        if rome2 && self.overlay.view_proj.is_none() {
            self.gpu_timer.mark("rivers");
            self.pass_water(scene, true);
        }

        // The faded instances, lit and fogged by their own shaders, over the finished light buffer.
        self.gpu_timer.mark("oit");
        self.pass_oit(scene);
        self.gpu_timer.mark("faded");
        self.pass_faded();

        if !self.settings.cut_out {
            self.pass_particles(scene, cam.eye, o, view_m, time_s, (width, height));
            // Three Kingdoms' environment probe: the scene into a cube, a face a frame (the next frames' light reads it).
            self.bake_tk_probe_face(scene, &env, time_s);
            // Its world spherical harmonics once the probe is whole: a 5 x 5 grid of small cubes, one a frame.
            self.bake_tk_sh_cell(scene, &env, time_s);
        }

        self.ctx.set_viewports(&[main_vp]);

        null_ps_srvs(&self.ctx, 16);
        wce_prof!("render.post");
        let dt = self.clock.dt;
        self.gpu_timer.mark("tonemap + post");
        let three_kingdoms = self.game == game::RenderGame::ThreeKingdoms && env.three_kingdoms.is_some();
        if !three_kingdoms {
            self.pass_tonemap(&env, dt);
        }

        if self.settings.grain {
            self.advance_grain(dt);
        }
        if self.settings.view == View::Final && three_kingdoms {
            self.pass_post_3k(&env, dt);
        } else if self.settings.view == View::Final {
            self.pass_to_screen(&env);
            // The 3D UI's standards' cloths, over the final image (Rome 2: after its tone map).
            self.pass_banner_cloths(scene);
            if self.settings.lens_flare {
                self.pass_lens_flare(&env, (cam.eye - o) * self.camera.units, time_s);
            }

            // Attila's 1 is MLAA; Three Kingdoms' is FXAA (not ported).
            if self.settings.aa == 1 && self.game != game::RenderGame::ThreeKingdoms {
                self.pass_mlaa();
            }
        }

        self.gpu_timer.mark("display");
        self.pass_to_target(target, scene, (width, height), (out_w, out_h));

        self.gpu_timer.end_frame();
        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_render_targets(&[], None);
        self.cut = false;
        // `pass_tonemap` counts the other games' frames.
        if three_kingdoms {
            self.clock.frame += 1;
        }
    }

    /// The next frame shows a view unrelated to the last one (a camera cut): its exposure settles at once, and its shadow cascades
    /// don't fit an earlier view's depth range.
    pub fn cut_view(&mut self) {
        self.cut = true;
    }

    /// The particles (`gpu_timer`'s "particles"): the weather's precipitation (vfx1 of the WEATHER definition) and the placed effects
    /// (tile VFX instances, gathered again when the scene changes), in game units; Rome 2's as CPU particles. `eye` and `o` (the
    /// render origin) in world units, `view_m` the camera's view from the origin, (`width`, `height`) the scene's size.
    /// The particles' frame: the camera, the clock, the wind and the targets. The particles live in game units (the effects' sizes, speeds
    /// and the weather's volumes are the game's).
    fn particle_frame(
        &self,
        scene: &RenderScene,
        eye: Float3,
        o: Float3,
        view_m: Float4x4,
        time_s: f32,
        (width, height): (u32, u32),
    ) -> Frame {
        Frame {
            eye: (eye - o) * self.camera.units,
            view: view_m,
            time: time_s,
            dt: self.clock.dt * self.settings.particle_time_scale.max(0.0),
            campaign_view_proj: scene.campaign.then_some(self.camera.cb_view_proj),
            wind_velocity: self.wind.vfx_velocity,
            wind_variance: self.wind.vfx_variance,
            target: self.gbuffer.scene_hdr_rtv(),
            depth: self.gbuffer.scene_dsv(),
            depth_one_sample: self.gbuffer.depth.dsv_read_depth.clone(),
            depth_zw: self.gbuffer.depth_srv(),
            sky: self.sky_srv(),
            width,
            height,
        }
    }

    /// The sea's colour overlay (the naval foam effects, `scene_view_type` 2), before the sea that reads it (Attila's ocean only).
    fn pass_sea_overlay(&mut self, scene: &RenderScene, eye: Float3, o: Float3, view_m: Float4x4, time_s: f32, size: (u32, u32)) {
        if self.game == game::RenderGame::Rome2 {
            return;
        }

        wce_prof!("render.sea_overlay");
        let frame = self.particle_frame(scene, eye, o, view_m, time_s, size);
        let files = self.files.clone();
        let read: &FileReader = &|path: &str| files.read(path);
        self.particles.campaign = scene.campaign;
        self.particles.draw_sea_overlay(&frame, &mut self.lib, read, &mut self.cbs);
    }

    fn pass_particles(&mut self, scene: &RenderScene, eye: Float3, o: Float3, view_m: Float4x4, time_s: f32, (width, height): (u32, u32)) {
        self.gpu_timer.mark("particles");

        // The weather precipitation (vfx1 of the WEATHER definition).
        let frame = self.particle_frame(scene, eye, o, view_m, time_s, (width, height));
        self.particles.campaign = scene.campaign;

        // The placed effects (tile VFX instances), gathered again when the scene changes.
        let units = self.camera.units;

        // An open vfx file edited: the placed effects read their definitions again (their particles carry on).
        if self.vfx_world_revision != self.settings.vfx_revision && self.game != game::RenderGame::Rome2 {
            self.vfx_world_revision = self.settings.vfx_revision;
            let changed = std::mem::take(&mut self.settings.vfx_changed);
            if std::mem::take(&mut self.settings.vfx_changed_all) {
                self.particles.reload_world_definitions();
            } else {
                self.particles.reload_world_files(&changed);
            }

            self.vfx_scene = (0, u64::MAX, 0, 0, 0, 0);
        }

        // Both only grow: their sum changes with either.
        let revision = scene.content_revision() + scene.emitter_revision();
        let scene_key = (scene.uid(), revision, units.to_bits(), o.x.to_bits(), o.y.to_bits(), o.z.to_bits());
        if self.vfx_scene != scene_key {
            // The effects an editor moved take their particles with them (another scene's log starts at its end).
            let carried = scene.carried_since(&mut self.vfx_carried);
            if self.vfx_scene.0 == scene_key.0 {
                for &(id, by) in carried {
                    self.particles.carry(u64::from(id), by * units);
                }
            }

            // A new origin moves the effects (the particles alive keep where they were).
            self.vfx_scene = scene_key;
            let effects = scene
                .entities()
                .iter()
                .filter(|e| scene.drawable(e))
                .filter_map(|e| match &e.payload {
                    wce_scene::render_scene::Payload::VfxEmitter(v) => {
                        let mut world = e.world;
                        for (row, o) in world.m.iter_mut().zip([o.x, o.y, o.z]) {
                            row[3] = (row[3] - o) * units;
                        }

                        Some(crate::particles::WorldEffect {
                            key: u64::from(e.id),
                            effect: v.effect.clone(),
                            world,
                            scale: v.scale * units,
                            mesh: v.mesh.clone(),
                            started: v.started,
                        })
                    }

                    _ => None,
                })
                .collect::<Vec<_>>();
            if self.game == game::RenderGame::Rome2 {
                self.vfx_rome2.set_world_effects(&effects);
            } else if self.files.game().is_none_or(|g| g.draws_particles()) {
                self.particles.set_world_effects(&effects);
            }
        }

        let files = self.files.clone();
        let read: &FileReader = &|path: &str| files.read(path);
        // Rome 2's effects: CPU particles drawn by the shaders the game generated per effect (vfx_rome2).
        // TODO(rome2): its weather particles (the WEATHER definition's vfx) are not drawn yet.
        if self.game == game::RenderGame::Rome2 {
            wce_prof!("render.particles");
            self.vfx_rome2.render(&frame, &mut self.lib, read, &mut self.cbs, self.wind.vfx_velocity);
        } else {
            wce_prof!("render.particles");
            self.particles.render(&frame, &mut self.lib, read, &mut self.cbs);
        }
    }

    /// The scene shown in `target`: copied with alpha 1 (into a scene-sized texture first when the render scale is under 1: the
    /// overlays test the scene's depth), the tint, ground overlay, selection outline and overlays over it in the final view, then
    /// enlarged into `target` by NIS.
    fn pass_to_target(&mut self, target: &mut RenderTarget, scene: &RenderScene, (width, height): (u32, u32), (out_w, out_h): (u32, u32)) {
        // Final: copies final_ with alpha = 1 for the viewport; scaled, into the scene's size first (the overlays test the scene's depth),
        // enlarged into the target after them.
        let mut scaled = ((width, height) != (out_w, out_h)).then(|| {
            let mut t = self.scaled.take().unwrap_or_default();
            if t.width() != width || t.height() != height {
                t.create(&self.dev, width, height);
            }

            t
        });
        let display = scaled.as_ref().filter(|t| t.valid()).unwrap_or(target);
        self.pass_display(display);
        if self.settings.view == View::Final && !self.settings.game_view {
            {
                wce_prof!("render.tint");
                self.gpu_timer.mark("editor tint");
                self.pass_tint(scene, display);
            }

            {
                wce_prof!("render.ground_overlay");
                self.gpu_timer.mark("editor ground overlay");
                self.pass_ground_overlay(scene, display);
            }

            {
                wce_prof!("render.painted");
                self.gpu_timer.mark("editor painted areas");
                self.pass_painted(scene, display);
            }

            {
                wce_prof!("render.selection_outline");
                self.gpu_timer.mark("editor selection outline");
                self.pass_outline(scene, display, Outlined::Linked);
                self.pass_outline(scene, display, Outlined::Selection);
            }

            wce_prof!("render.overlay");
            self.gpu_timer.mark("editor overlays");
            self.pass_overlay(scene, display);
        }

        if let Some(t) = scaled.take() {
            wce_prof!("render.nis");
            self.gpu_timer.mark("render scale upscale");
            self.ctx.set_render_targets(&[], None);
            let done = match t.srv() {
                Some(srv) => self.nis.upscale(&self.dev, &self.ctx, srv, (width, height), target, self.settings.sharpness),
                None => Ok(false),
            };

            match done {
                Ok(true) => {}
                Ok(false) => self.nis_failed = true,
                Err(e) => {
                    self.nis_failed = true;
                    self.error(format!("the render scale is off: {}", e.0));
                }
            }

            self.scaled = Some(t);
        }
    }
}

/// A texel of one of [`Renderer::read_target`]'s targets as numbers: the floats exactly (most depths' z / w is within 1e-3 of 1),
/// the 8-bit channels over 255.
fn texel_text(which: &str, texel: &[u8]) -> String {
    let values: Vec<String> = match which {
        "hdr" => texel.as_chunks::<2>().0.iter().map(|b| crate::model_cache::half_to_float(u16::from_le_bytes(*b)).to_string()).collect(),
        "zw" => texel.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b).to_string()).collect(),
        _ => texel.iter().map(|b| format!("{:.4}", f32::from(*b) / 255.0)).collect(),
    };
    values.join(" ")
}

/// Maps a staging texture's subresource for reading; `None` when it isn't ready (with `wait` false) or fails.
pub(crate) fn map_read<'a>(ctx: &'a ID3D11DeviceContext, tex: &ID3D11Texture2D, sub: u32, wait: bool) -> Option<Mapped<'a>> {
    ctx.map(tex, sub, D3D11_MAP_READ, if wait { 0 } else { D3D11_MAP_FLAG_DO_NOT_WAIT as u32 }).ok()
}

/// A tuple of options that is only taken when a condition holds.
pub(crate) trait IntoIterIf: Sized {
    fn into_iter_if(self, condition: bool) -> Self;
}

impl<A, B> IntoIterIf for (Option<A>, Option<B>) {
    fn into_iter_if(self, condition: bool) -> Self {
        if condition { self } else { (None, None) }
    }
}

impl<A, B, C> IntoIterIf for (Option<A>, Option<B>, Option<C>) {
    fn into_iter_if(self, condition: bool) -> Self {
        if condition { self } else { (None, None, None) }
    }
}

#[cfg(test)]
mod tests {
    use wce_foundation::math::{Float3, look_at_lh, ortho_lh};

    use super::*;

    #[test]
    fn a_pixels_depth_and_light_are_written_exactly() {
        // The depths of 2900 and 3000 units with near 1 and far 13000: both 0.9997 to four decimals.
        let (a, b) = (0.999_732_1f32, 0.999_743_6f32);
        assert_ne!(texel_text("zw", &a.to_le_bytes()), texel_text("zw", &b.to_le_bytes()));
        assert_eq!(texel_text("zw", &a.to_le_bytes()).parse::<f32>().unwrap(), a);

        // Half floats 1, 0.5, the least one above 0 and 0.
        let hdr: Vec<u8> = [0x3C00u16, 0x3800, 0x0001, 0].iter().flat_map(|h| h.to_le_bytes()).collect();
        assert_eq!(texel_text("hdr", &hdr), format!("1 0.5 {} 0", 2f32.powi(-24)));
        assert_eq!(texel_text("g1", &[0, 51, 255, 128]), "0.0000 0.2000 1.0000 0.5020");
    }

    /// A top-down orthographic view (+z up): the corners 3K's blend reads (0, 1, 3) span the view's ground, x right, z up.
    #[test]
    fn frustum_points_of_a_top_down_view() {
        let view = look_at_lh(Float3::new(10.0, 100.0, 20.0), Float3::new(10.0, 0.0, 20.0), Float3::new(0.0, 0.0, 1.0));
        let p = frustum_points(&(ortho_lh(200.0, 100.0, 1.0, 1000.0) * view));
        let at = |i: usize| [p[i * 4], p[i * 4 + 1], p[i * 4 + 2]];
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
        assert!(near(at(0), [-90.0, 99.0, -30.0]), "{:?}", at(0));
        assert!(near(at(1), [110.0, 99.0, -30.0]), "{:?}", at(1));
        assert!(near(at(3), [-90.0, 99.0, 70.0]), "{:?}", at(3));
        assert!(near(at(4), [-90.0, -900.0, -30.0]), "{:?}", at(4));
    }
}
