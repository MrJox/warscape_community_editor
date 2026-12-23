//! Writes an environment's values into the game shaders' constant buffers: skydome_PS, lighting_VS_PS, fog_VS_PS, luma_stats_buffer,
//! auto_exposure_buffer, colorimetry_VS_PS and hdr_to_screen_PS. Transforms not yet verified against the game are marked ASSUMPTION.

use wce_foundation::math::Float3;
use wce_scene::environment::{
    EnvironmentParams, SKY_HDR_SCALE, SUN_HDR_SCALE, ThreeKingdomsFog, ThreeKingdomsPost, colour_matrix, colour_to_linear,
};

use crate::cbuffers::ConstantBuffers;

fn set3(cbs: &mut ConstantBuffers, cb: &str, var: &str, v: Float3) {
    cbs.set_f(cb, var, &[v.x, v.y, v.z]);
}

/// The length of the sun's direction in `skydome_PS`, a hair under 1. The sky shaders take `acos(dot(view, sun))` through `sqrt(1 - dot)`: a pixel
/// straight at the sun can round the dot over 1, and that pixel is a NaN. In the sky cube it takes one texel, which the reflections pick up and their
/// blurs spread over a square of the picture.
const SKY_SUN_LENGTH: f32 = 1.0 - 1e-6;

/// The sky light scale of a Three Kingdoms file taken as Attila's 1 (an ASSUMPTION, see `apply_environment`).
const TK_SCALE_UNIT: f32 = 80_000.0;

/// A float3[2]: 16-byte stride.
fn set_pair(cbs: &mut ConstantBuffers, var: &str, v: [Float3; 2]) {
    cbs.set_f("lighting_VS_PS", var, &[v[0].x, v[0].y, v[0].z, 0.0, v[1].x, v[1].y, v[1].z]);
}

/// Three Kingdoms' two fog densities at `amount` (1: the file's), the view's fog amount: they stand in the exponent, so the fog thins to
/// none at 0. Verified (a RenderDoc capture under evening_04): density 0.11 -> `g_fog_density_constant` 0.0121 (squared), height_density
/// 0.29 -> `g_fog_density_height` 0.1682 (2 x squared).
pub fn set_fog_3k_amount(fog: &ThreeKingdomsFog, amount: f32, cbs: &mut ConstantBuffers) {
    cbs.set_f("fog", "g_fog_density_constant", &[fog.density * fog.density * amount]);
    cbs.set_f("fog", "g_fog_density_height", &[2.0 * fog.height_density * fog.height_density * amount]);
}

/// The constants of Three Kingdoms' tone mapping. For after its shaders are loaded (they declare them): the exposure of a first frame made
/// without them would take seconds to come right.
pub fn set_tone_mapping_3k(tk: &ThreeKingdomsPost, cbs: &mut ConstantBuffers) {
    cbs.set_f("tone_mapping", "g_tone_mapping_brightness", &[tk.brightness]);
    // ASSUMPTION (one sample, a RenderDoc capture of a campaign): a burn of 0 stands for 0.05. Others go through as written.
    cbs.set_f("tone_mapping", "g_tone_mapping_burn", &[if tk.burn > 0.0 { tk.burn } else { 0.05 }]);
    // As the file says (captures of a battle, 1, and of a campaign, 0). At 0 `hdr_to_screen` takes the brightness above, at 1 the
    // exposure that post_3k.rs measures between brightness - correction and + correction.
    cbs.set_i("tone_mapping", "g_use_auto_exposure", i32::from(tk.auto_exposure));
    cbs.set_f("Auto_exposure_cb", "g_target_exposure", &[tk.target_exposure]);
    cbs.set_f("Auto_exposure_cb", "g_max_relative_correction", &[tk.max_relative_correction]);
    cbs.set_f("Auto_exposure_cb", "g_sensitivity", &[tk.sensitivity]);
}

pub fn apply_environment(e: &EnvironmentParams, cbs: &mut ConstantBuffers) {
    let to_sun = e.to_sun();

    // skydome_PS: copied from precomputed sky-node fields. Verified (3 memory dumps + fn 0x18e3700): colours = pow(c, 2.2) * scale *
    // the sky light factor (see SKY_HDR_SCALE); horizon decay * -0.5, circumsolar decay * -10, backscatter decay copied unchanged.
    let sky_light = if e.cubemap_sun_colour_scale != 0.0 { e.cubemap_sun_colour_scale } else { e.sun_colour_scale };
    let sky = sky_light.min(5.0) * SKY_HDR_SCALE;
    // ASSUMPTION (not traced, docs/re/three_kingdoms_renderer.md "Light scales"): Three Kingdoms' sky scale is in other units (the
    // lighting block's, 51 000 to 300 000 where Attila's is 1 to 5). For the sky dome 80 000 is taken as Attila's 1, not clamped.
    let tk = e.three_kingdoms.as_ref();
    let sky = tk.map_or(sky, |tk| tk.sky_light_scale / TK_SCALE_UNIT * SKY_HDR_SCALE);
    // Three Kingdoms' sun is the linear colour times the file's scale (10 000 to 105 000), no further factor (a RenderDoc capture:
    // `sun_colour` 50 000 / 29 299 / 16 723 for a scale of 50 000).
    let sun_hdr = if tk.is_some() { 1.0 } else { SUN_HDR_SCALE };
    set3(cbs, "skydome_PS", "g_linear_sky_colour_scaled", colour_to_linear(e.sky_colour) * (e.sky_colour_scale * sky));
    set3(
        cbs,
        "skydome_PS",
        "g_linear_circumsolar_color_scaled",
        colour_to_linear(e.circumsolar_colour) * (e.circumsolar_colour_scale * sky),
    );
    set3(cbs, "skydome_PS", "g_linear_horizon_colour_scaled", colour_to_linear(e.horizon_colour) * (e.horizon_colour_scale * sky));
    set3(
        cbs,
        "skydome_PS",
        "g_linear_horizon_opposite_colour_scaled",
        colour_to_linear(e.horizon_opposite_colour) * (e.horizon_opposite_colour_scale * sky),
    );
    set3(
        cbs,
        "skydome_PS",
        "g_linear_backscatter_colour_scaled",
        colour_to_linear(e.backscatter_colour) * (e.backscatter_colour_scale * sky),
    );
    cbs.set_f("skydome_PS", "g_horizon_decay", &[e.horizon_decay * -0.5]);
    cbs.set_f("skydome_PS", "g_circumsolar_decay", &[e.circumsolar_decay * -10.0]);
    cbs.set_f("skydome_PS", "g_backscatter_decay", &[e.backscatter_decay]);
    set3(cbs, "skydome_PS", "g_sun_direction", to_sun * SKY_SUN_LENGTH);

    // lighting_VS_PS. sun_direction is the direction light travels (the shader uses -sun_direction as L).
    // Verified (memory dump): sun colour = pow(c, 2.2) * sun_colour_scale * 5000 (the shaders multiply by 0.004 in HDR).
    // Verified (rain + snow dumps, use_custom_ambient_cube_colours = true): ambient = pow(c, 2.2) * ambient_cube_hdr_scaler (ambient_scale
    // isn't applied), stored as lr = (left, right), tb = (top, bottom), fb = (front, back). With use_custom_ambient_cube_colours = false
    // the engine takes the cube from the environment cube map (its per-face averages, renderer/sky.rs).
    set3(cbs, "lighting_VS_PS", "sun_direction", -to_sun);
    let sun = colour_to_linear(e.sun_colour) * (e.sun_colour_scale * sun_hdr);
    set3(cbs, "lighting_VS_PS", "sun_colour", sun);
    // Rome 2's shroud plane is lit by its own colour: the sun colour's largest channel times (1.360, 1.4935, 1.781) (RenderDoc, Rome 2's
    // ten campaign captures, summer and winter, to 4 digits; where the engine keeps the factor was not traced). Attila's has none.
    if cbs.has("shroud_PS", "g_shroud_sun_colour") {
        let m = sun.x.max(sun.y).max(sun.z);
        cbs.set_f("shroud_PS", "g_shroud_sun_colour", &[m * 1.360, m * 1.4935, m * 1.781]);
    }
    let amb = e.ambient_hdr_scaler;
    set_pair(cbs, "ambient_cube_lr", [colour_to_linear(e.ambient_left) * amb, colour_to_linear(e.ambient_right) * amb]);
    set_pair(cbs, "ambient_cube_tb", [colour_to_linear(e.ambient_top) * amb, colour_to_linear(e.ambient_bottom) * amb]);
    set_pair(cbs, "ambient_cube_fb", [colour_to_linear(e.ambient_front) * amb, colour_to_linear(e.ambient_back) * amb]);
    set3(cbs, "lighting_VS_PS", "g_deep_water_colour", colour_to_linear(e.deep_water));
    set3(cbs, "lighting_VS_PS", "g_shallow_water_colour", colour_to_linear(e.shallow_water));
    set3(cbs, "lighting_VS_PS", "g_sea_bed_light_scatter", e.sea_bed_scatter);
    cbs.set_f("lighting_VS_PS", "g_refraction_light_scatter", &[e.refraction_scatter]);
    // 0, as in the game (two RenderDoc captures of Rome, vanilla and TDD weather): the game adds the environment's specular in a pass of
    // its own after the lights (environment_specular_light.hlsl at a lower resolution, blurred), much weaker (`pass_environment_specular`). With 1 the white specular of the buildings' materials reflected the sky at full strength: grey-blue roofs (docs/re/renderer.md).
    cbs.set_i("lighting_VS_PS", "g_apply_environment_specular", 0);
    cbs.set_f("lighting_VS_PS", "g_hdr_on", &[1.0]);

    // fog_VS_PS. Verified (memory dump): colour = pow(2.2) of the first three components of "argb(...)" (which are r, g, b; the fourth
    // is alpha); start = start - fog_precipitation_distance_modifier; top >= 0.001. The height bottom is 0 on the flat test map.
    let fog = e.volume_fog_colour;
    set3(cbs, "fog_VS_PS", "g_volume_fog_colour", colour_to_linear(Float3::new(fog[0], fog[1], fog[2])));
    cbs.set_f("fog_VS_PS", "g_fog_distance_start", &[e.fog_distance_start - e.fog_precipitation_distance_modifier]);
    cbs.set_f("fog_VS_PS", "g_fog_distance_strength", &[e.fog_distance_strength]);
    cbs.set_f("fog_VS_PS", "g_fog_distance_scale", &[e.fog_distance_scale]);
    cbs.set_f("fog_VS_PS", "g_fog_height_bottom", &[0.0]);
    cbs.set_f("fog_VS_PS", "g_fog_height_top", &[e.fog_height_top.max(0.001)]);
    cbs.set_f("fog_VS_PS", "g_fog_height_strength", &[e.fog_height_strength]);
    cbs.set_f("fog_VS_PS", "g_fog_colour_blend", &[e.fog_colour_blend]);
    cbs.set_f("fog_VS_PS", "g_fog_clear_distance", &[e.fog_clear_distance]);

    // HDR: the four limits go 1:1 into luma_stats_buffer (the names match; used by the GPU luma statistics).
    cbs.set_f("luma_stats_buffer", "g_absolute_luma_black_point", &[e.absolute_black_point]);
    cbs.set_f("luma_stats_buffer", "g_max_luma_black_point", &[e.max_black_point]);
    cbs.set_f("luma_stats_buffer", "g_min_luma_white_point", &[e.min_white_point]);
    cbs.set_f("luma_stats_buffer", "g_absolute_luma_white_point", &[e.absolute_white_point]);
    cbs.set_f("auto_exposure_buffer", "g_auto_exposure_speed", &[e.auto_exposure_speed]);

    // Rome 2's statistics are in log Y: the same limits as log10 (its shaders raise 10 to them).
    let log = |v: f32| v.max(1e-6).log10();
    cbs.set_f("log_Y_stats_buffer", "g_absolute_log_Y_black_point", &[log(e.absolute_black_point)]);
    cbs.set_f("log_Y_stats_buffer", "g_max_log_Y_black_point", &[log(e.max_black_point)]);
    cbs.set_f("log_Y_stats_buffer", "g_min_log_Y_white_point", &[log(e.min_white_point)]);
    cbs.set_f("log_Y_stats_buffer", "g_absolute_log_Y_white_point", &[log(e.absolute_white_point)]);

    // The output colorimetry is the game's graphics options (verified: gfx_gamma_setting / gfx_brightness_setting from
    // preferences.script.txt appear unchanged in colorimetry_VS_PS).
    cbs.set_f("colorimetry_VS_PS", "g_brightness", &[e.output_brightness]);
    cbs.set_f("colorimetry_VS_PS", "g_gamma_output", &[e.output_gamma]);
    cbs.set_f("colorimetry_VS_PS", "g_inv_gamma_output", &[1.0 / e.output_gamma]);
    cbs.set_m("hdr_to_screen_PS", "colour_matrix", colour_matrix(e, 1.0).data());

    // Three Kingdoms' bloom (docs/re/three_kingdoms_renderer.md, "Tone mapping"; the rest of it: `set_tone_mapping_3k`).
    if let Some(tk) = tk {
        cbs.set_f("bloom_buffer", "g_bloom_threshold", &[tk.bloom_threshold]);
        cbs.set_f("bloom_buffer", "g_bloom_strength", &[tk.bloom_strength]);
        cbs.set_f("lighting_VS_PS", "g_ambient_fudge_factor", &[tk.ambient_fudge_factor]);
        // The cloud shadow (`directionallight ps40_slm_highdef`: sampled only when the scale is not 0). Verified against a
        // RenderDoc capture (evening_04): the direction is the weather's wind, (cos, sin) of wind_dir_degrees (262.8 -> -0.1253, -0.9921),
        // the speed and lerp the file's cloud_shadow_scroll_speed / cloud_shadow_lerp; the scale its cloud_shadow_uv_scale (0 there).
        let wind = e.wind_dir_degrees.to_radians();
        cbs.set_f("lighting_VS_PS", "g_cloud_shadow_direction", &[wind.cos(), wind.sin()]);
        cbs.set_f("lighting_VS_PS", "g_cloud_shadow_speed", &[tk.cloud_shadow_speed]);
        cbs.set_f("lighting_VS_PS", "g_cloud_shadow_scale", &[tk.cloud_shadow_scale]);
        cbs.set_f("lighting_VS_PS", "g_cloud_shadow_lerp", &[tk.cloud_shadow_lerp]);

        // The battle fog (`battlefog.hlsl`): `fog` from the file's `fog` component, `fog_legacy` from its `legacy_fog` (its distances and
        // strengths are 0 in every file of the release). Verified against a RenderDoc capture (evening_04): the colour as written; height
        // top 240 -> 246.65 and bottom 0 -> 6.65 (the file's terrain_relative_height_fog: plus a terrain height of the battle, ASSUMPTION:
        // 0 here, not traced); haziness 1 -> mie 2001 (ASSUMPTION: 1 + 2000 x haziness, one data point); the clear distances, noise and
        // shadow strength as written; mode 0, lerp 1, y multiplier 1. Legacy: the volume fog colour pow 2.2, its distances (0 in the
        // capture), force_fog FLT_MAX.
        if let Some(f) = &tk.fog {
            set_fog_3k_amount(f, 1.0, cbs);
            cbs.set_f("fog", "g_fog_height_bottom", &[f.height_bottom]);
            cbs.set_f("fog", "g_fog_height_top", &[f.height_top]);
            cbs.set_f("fog", "g_fog_density_mie", &[1.0 + 2000.0 * f.haziness]);
            cbs.set_f("fog", "g_fog_noise", &[f.noise]);
            set3(cbs, "fog", "g_fog_colour", f.colour);
            cbs.set_f("fog", "g_fog_mode", &[0.0]);
            cbs.set_f("fog", "g_fog_lerp", &[1.0]);
            cbs.set_f("fog", "g_fog_clear_distance", &[f.clear_distance]);
            cbs.set_f("fog", "g_fog_y_multiplier", &[1.0]);
            cbs.set_f("fog", "g_campaign_density_scaling", &[1.0]);
            cbs.set_f("fog", "g_height_fog_clear_distance", &[f.height_fog_clear_distance]);
            cbs.set_f("fog", "g_clear_distance_fade_out", &[f.clear_distance_fade_out]);
            cbs.set_f("fog", "g_fog_shadow_strength", &[f.shadow_strength]);
            cbs.set_f("fog", "g_fog_blur_offset", &[f.blur_offset]);
            cbs.set_f("fog", "g_fog_blur_strength", &[f.blur_strength]);
            let legacy = e.volume_fog_colour;
            set3(cbs, "fog_legacy", "g_legacy_volume_fog_colour", colour_to_linear(Float3::new(legacy[0], legacy[1], legacy[2])));
            cbs.set_f("fog_legacy", "g_legacy_fog_distance_start", &[e.fog_distance_start]);
            cbs.set_f("fog_legacy", "g_legacy_fog_distance_strength", &[e.fog_distance_strength]);
            cbs.set_f("fog_legacy", "g_legacy_fog_distance_scale", &[e.fog_distance_scale]);
            cbs.set_f("fog_legacy", "g_legacy_fog_height_top", &[e.fog_height_top.max(0.001)]);
            cbs.set_f("fog_legacy", "g_legacy_fog_height_strength", &[e.fog_height_strength]);
            cbs.set_f("fog_legacy", "g_legacy_fog_colour_blend", &[e.fog_colour_blend]);
            cbs.set_f("fog_legacy", "g_legacy_fog_clear_distance", &[e.fog_clear_distance]);
            cbs.set_f("fog_legacy", "g_legacy_force_fog", &[f32::MAX, f32::MAX]);
            cbs.set_f("fog_legacy", "g_legacy_fog_lerp", &[1.0]);
        } else {
            // The sky reads the densities whether there is a fog or not.
            set_fog_3k_amount(&ThreeKingdomsFog::default(), 1.0, cbs);
        }
    }
}
