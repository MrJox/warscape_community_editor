//! Three Kingdoms' tone mapping (docs/re/three_kingdoms_renderer.md, "Tone mapping"): the auto exposure (a compute shader that writes one
//! number, kept from frame to frame), the bloom (a high pass, then a pyramid of compute downsamples and blurs, combined back up by their
//! maximum) and `hdr_to_screen`, which tone maps, grades through the colour matrix and the colour look-up tables, and writes the final
//! image. Attila's chain (post.rs: the luma pyramid, black / white points, the S-curve) has no part in it.

use wce_d3d11::*;
use wce_formats::xml_doc::XmlDoc;
use wce_scene::environment::{EnvironmentParams, ThreeKingdomsPost as Environment, read_environment};

use super::Renderer;
use super::dof::{UavTarget, uav_target};
use crate::environment_apply::set_tone_mapping_3k;
use crate::shader_lib::{GameShader, bind_sampler, bind_srv};

// Asked for by their 3K names: the shader library's names map leaves names of 3K's form as they are.
const EXPOSURE_CS: &str = "dx11_autoexposurecs.hlsl_sm_5_0__cs_cs_compute_tone_mapper_brightness";
const HIGH_PASS_PS: &str = "dx11_hdr_tone_mapper.hlsl_sm_5_0__ps_ps_high_pass_luminance_cutoff";
const BLUR_X_PS: &str = "dx11_hdr_tone_mapper.hlsl_sm_5_0__ps_ps_blur_x";
const BLUR_Y_PS: &str = "dx11_hdr_tone_mapper.hlsl_sm_5_0__ps_ps_blur_y";
const DOWNSAMPLE_CS: &str = "dx11_depthoffield.hlsl_sm_5_0__cs_cs_downsample";
const UPSAMPLE_CS: &str = "dx11_hdr_tone_mapper.hlsl_sm_5_0__cs_cs_upsamplecombine";

/// Where the auto exposure measures the picture: around its centre and [`FOCAL_RING`] points of a circle ([`focal_points`]), at each
/// along a cross of this many texels to every side (a RenderDoc capture of a battle).
const FOCAL_RING: usize = 16;
const FOCAL_RADIUS: f32 = 0.15;
const FOCAL_CROSS_RADIUS: i32 = 5;

/// An exposure so low that the auto exposure's shader takes the one it aims at in one step, and still over 1e-6, its sign of a first
/// frame (which gets 1 whatever the picture).
const EXPOSURE_UNSETTLED: f32 = 1e-3;

/// The bloom pyramid's levels below the full-size high pass (a RenderDoc capture at 1920 x 1080: 960 x 540 down to 60 x 33, each
/// size halved and rounded down).
const BLOOM_LEVELS: usize = 5;
/// Both compute shaders' `dcl_thread_group 32, 32, 1`.
const BLOOM_GROUP: u32 = 32;
const TO_SCREEN_PS: &str = "dx11_hdr_to_screen.hlsl_sm_5_0__ps_ps40_main_sm40";

/// The renderer's resources for Three Kingdoms' tone mapping.
#[derive(Clone, Debug, Default)]
pub(crate) struct ThreeKingdomsPost {
    /// The exposure (one float), the auto exposure's output and its input in the next frame.
    exposure: Option<Exposure>,

    /// The brightness, target and correction of the environment the exposure was measured for.
    exposure_of: Option<[f32; 3]>,

    /// The bloom: the high pass at the view's size, then per level two targets (`.0` the downsample and the blurred level, `.1` the
    /// blur's middle step and the level combined with those below). Made for `bloom_size`.
    bloom_high: UavTarget,
    bloom_levels: Vec<(UavTarget, UavTarget)>,
    bloom_size: (u32, u32),
}

#[derive(Clone, Debug)]
struct Exposure {
    buffer: ID3D11Resource,
    uav: ID3D11UnorderedAccessView,
    srv: ID3D11ShaderResourceView,
}

impl Exposure {
    fn new(dev: &ID3D11Device) -> Option<Self> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 4,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_UNORDERED_ACCESS | D3D11_BIND_SHADER_RESOURCE) as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED as u32,
            StructureByteStride: 4,
            ..Default::default()
        };
        let buffer: ID3D11Resource = dev.create_buffer(&desc, Some(&EXPOSURE_UNSETTLED.to_le_bytes())).ok()?.into();
        Some(Self {
            uav: dev.create_unordered_access_view(&buffer, None).ok()?,
            srv: dev.create_shader_resource_view(&buffer, None).ok()?,
            buffer,
        })
    }
}

/// The auto exposure's focal points in the picture (0 .. 1), each as its slot of the constant array (four floats).
fn focal_points() -> [[f32; 4]; FOCAL_RING + 1] {
    std::array::from_fn(|i| {
        let Some(k) = i.checked_sub(1) else { return [0.5, 0.5, 0.0, 0.0] };
        let (sin, cos) = (k as f32 * std::f32::consts::TAU / FOCAL_RING as f32).sin_cos();
        [0.5 + FOCAL_RADIUS * cos, 0.5 + FOCAL_RADIUS * sin, 0.0, 0.0]
    })
}

/// The file of an environment's colour table: `lut/<name>.dds`, or `lut/<name>_rec.dds` for the 12 names that have no other (`over1` to
/// `over5` among them). ASSUMPTION: the game asks its variation database for the name (`battle_lut_textures`), which gives a
/// table of its own for the romance mode and the `_rec` one for the records mode; the database is not read here.
fn lut_file(name: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    if name.is_empty() {
        return None;
    }

    let (plain, records) = (format!("lut/{name}.dds"), format!("lut/{name}_rec.dds"));
    Some(if !exists(&plain) && exists(&records) { records } else { plain })
}

impl Renderer {
    /// Use the editor preset for a scene without Three Kingdoms weather. The general default has a black sky and no prefab.
    pub(crate) fn tk_default_environment(&mut self) -> EnvironmentParams {
        let files = &self.files;
        let read = || {
            for path in ["weather/editor_default.environment", "weather/default.environment"] {
                if let Ok(bytes) = files.read(path)
                    && let Ok(doc) = XmlDoc::parse(bytes)
                {
                    let env = read_environment(&doc);
                    if env.three_kingdoms.is_some() {
                        return env;
                    }
                }
            }

            EnvironmentParams { sun_colour_scale: 80_000.0, three_kingdoms: Some(Default::default()), ..Default::default() }
        };
        self.tk_default_env.get_or_insert_with(read).clone()
    }

    /// Three Kingdoms' tone mapping and the final image (`post.final_`), in place of [`Self::pass_tonemap`] and
    /// [`Self::pass_to_screen`].
    pub(crate) fn pass_post_3k(&mut self, env: &EnvironmentParams, dt: f32) {
        let Some(tk) = &env.three_kingdoms else { return };
        self.ctx.set_depth_stencil_state(self.states.ds_off.as_ref(), 0);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.resolve_scene_hdr();
        let (w, h) = (self.gbuffer.w, self.gbuffer.h);

        // 1. The auto exposure. Where it cannot run the picture has the file's brightness.
        let Some(ps) = self.shader(TO_SCREEN_PS) else { return };
        let auto_exposure = tk.auto_exposure.then(|| self.shader(EXPOSURE_CS)).flatten();
        set_tone_mapping_3k(tk, &mut self.cbs);
        if auto_exposure.and_then(|cs| self.auto_exposure_3k(&cs, tk, dt)).is_none() {
            self.tk_post.exposure_of = None;
            self.cbs.set_i("tone_mapping", "g_use_auto_exposure", 0);
        }

        // 2. The bloom.
        let bloom = self.bloom_3k(w, h).or_else(|| self.res.black_srv.clone());

        // 3. hdr_to_screen: the tone map and the grading. ASSUMPTION (not traced): the first table is lut_texture_file at weight 1, the
        // second lut_texture_file_2 at 0, the third none; the secondary set (stencil bit 128) is never used.
        let mut lut = |name: &str| lut_file(name, |p| self.files.exists(p)).and_then(|p| self.sky_texture(&p, false));
        // A table that is not there (a mod's file) must not cost the picture: the game's neutral one.
        let lut_1 = lut(&tk.lut).or_else(|| lut("default"));
        let lut_2 = lut(&tk.lut_2).or_else(|| lut_1.clone());
        self.cbs.set_f("hdr_to_screen_PS", "lut_weights", &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        self.cbs.set_f("hdr_to_screen_PS", "overscan", &[1.0]);
        self.cbs.set_f("hdr_to_screen_PS", "require_distortion_composition", &[0.0]);
        // Without a table the colour passes through (identity is not drawable without one: the shader always samples).
        if lut_1.is_none() {
            self.error("Three Kingdoms: no colour look-up table in this environment (post_processing@lut_texture_file)".to_owned());
            return;
        }

        self.ctx.set_render_targets(&[], None);
        self.bind(&ps);
        bind_srv(&self.ctx, &ps, "g_hdr_rgb_texture", self.gbuffer.hdr.srv.as_ref());
        bind_srv(&self.ctx, &ps, "g_hdr_rgb_bloom_texture", bloom.as_ref());
        bind_srv(&self.ctx, &ps, "g_auto_exposure_input_buffer", self.tk_post.exposure.as_ref().map(|e| &e.srv));
        bind_srv(&self.ctx, &ps, "distortion_texture", self.res.black_srv.as_ref());
        // `screen_stencil_texture` stays unbound: it reads 0, no pixel takes the secondary tables (bit 128).
        bind_srv(&self.ctx, &ps, "screen_stencil_texture", None);
        for (name, srv) in [
            ("lut_texture_1", &lut_1),
            ("lut_texture_2", &lut_2),
            ("lut_texture_3", &lut_1),
            ("lut_secondary_texture_1", &lut_1),
            ("lut_secondary_texture_2", &lut_2),
            ("lut_secondary_texture_3", &lut_1),
        ] {
            bind_srv(&self.ctx, &ps, name, srv.as_ref());
        }

        bind_sampler(&self.ctx, &ps, "g_hdr_rgb_texture_sampler", self.states.s_clamp_point.as_ref());
        bind_sampler(&self.ctx, &ps, "g_hdr_rgb_bloom_texture_sampler", self.states.s_clamp_linear.as_ref());
        bind_sampler(&self.ctx, &ps, "distortion_sampler", self.states.s_clamp_linear.as_ref());
        bind_sampler(&self.ctx, &ps, "lut_sampler", self.states.s_clamp_linear.as_ref());
        let rtv = self.post.final_.rtv.clone();
        self.fullscreen_to(&rtv, w, h, &ps);
    }

    /// Three Kingdoms' auto exposure: one step from the last frame's towards the one the picture asks for. `None` where it can't run.
    fn auto_exposure_3k(&mut self, cs: &GameShader, tk: &Environment, dt: f32) -> Option<()> {
        let output = *cs.uavs.get("g_auto_exposure_output_buffer")?;
        if self.tk_post.exposure.is_none() {
            self.tk_post.exposure = Exposure::new(&self.dev);
        }
        let exposure = self.tk_post.exposure.clone()?;

        // Settled at once where Attila's is (`pass_tonemap`), and for another weather: at the game's 0.08 a second it would be on its
        // way from one to the next for seconds.
        let of = [tk.brightness, tk.target_exposure, tk.max_relative_correction];
        let settle = self.clock.frame == 0 || self.settings.settled_exposure || self.cut || self.tk_post.exposure_of != Some(of);
        self.tk_post.exposure_of = Some(of);
        let (speed, dt) = if settle {
            self.ctx.update_subresource(&exposure.buffer, 0, None, &EXPOSURE_UNSETTLED.to_le_bytes(), 0, 0).ok()?;
            ([1.0; 2], 1000.0)
        } else {
            ([tk.adaptation_speed_down, tk.adaptation_speed_up], dt)
        };

        let points = focal_points();
        self.cbs.set_i("Auto_exposure_cb", "g_used_focal_points", points.len() as i32);
        self.cbs.set_f("Auto_exposure_cb", "g_focal_points", points.as_flattened());
        self.cbs.set_i("Auto_exposure_cb", "g_focal_cross_radius", FOCAL_CROSS_RADIUS);
        self.cbs.set_f("Auto_exposure_cb", "g_adaptation_speed", &speed);
        self.cbs.set_f("Auto_exposure_cb", "g_delta_time", &[dt]);
        self.ctx.set_render_targets(&[], None);
        self.upload();
        self.bind(cs);
        bind_srv(&self.ctx, cs, "t_light_accumulation", self.gbuffer.hdr.srv.as_ref());
        self.ctx.cs_set_unordered_access_views(output, &[Some(exposure.uav)]);
        self.ctx.dispatch(1, 1, 1);
        self.ctx.cs_set_unordered_access_views(output, &[None]);
        self.ctx.cs_set_shader_resources(0, &[None]);
        self.ctx.cs_set_shader(None);
        Some(())
    }

    /// The exposure Three Kingdoms' auto exposure came to in the last frame, for the checks (it waits for the GPU); `None` where the
    /// environment has none.
    pub fn auto_exposure(&self) -> Option<f32> {
        let exposure = self.tk_post.exposure.as_ref().filter(|_| self.tk_post.exposure_of.is_some())?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 4,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ as u32,
            ..Default::default()
        };
        let staging: ID3D11Resource = self.dev.create_buffer(&desc, None).ok()?.into();
        self.ctx.copy_resource(&staging, &exposure.buffer);
        self.ctx.map(&staging, 0, D3D11_MAP_READ, 0).ok()?.read()
    }

    /// Three Kingdoms' bloom, as the game draws it (a RenderDoc capture): `ps_high_pass_luminance_cutoff` at
    /// full size (`bloom_buffer`: the environment's threshold and strength); then per level a bilinear half-size downsample
    /// (`depthoffield cs_downsample`) and `ps_blur_x` / `ps_blur_y`; then from the smallest level up `cs_upsamplecombine`, the maximum of
    /// the level below (bilinear) and the level. The result is the first level's (half size), what `hdr_to_screen` reads. The blurs and
    /// the high pass sample with point filtering, the compute shaders with linear, all clamped (the capture's samplers).
    fn bloom_3k(&mut self, w: u32, h: u32) -> Option<ID3D11ShaderResourceView> {
        let (high, bx, by) = (self.shader(HIGH_PASS_PS)?, self.shader(BLUR_X_PS)?, self.shader(BLUR_Y_PS)?);
        let (down, up) = (self.shader(DOWNSAMPLE_CS)?, self.shader(UPSAMPLE_CS)?);
        if self.tk_post.bloom_size != (w, h) {
            self.tk_post.bloom_size = (w, h);
            self.tk_post.bloom_high = uav_target(&self.dev, w, h);
            self.tk_post.bloom_levels = (1..=BLOOM_LEVELS)
                .map(|l| {
                    let (lw, lh) = ((w >> l).max(1), (h >> l).max(1));
                    (uav_target(&self.dev, lw, lh), uav_target(&self.dev, lw, lh))
                })
                .collect();
        }

        let high_t = self.tk_post.bloom_high.clone();
        let levels = self.tk_post.bloom_levels.clone();
        self.bloom_pixel(&high, self.gbuffer.hdr.srv.clone(), &high_t);
        let mut src = high_t.t.srv.clone();
        for (a, b) in &levels {
            self.bloom_compute(&down, &[("t_downsample_input", src.clone())], "t_downsample_output", a);
            self.bloom_pixel(&bx, a.t.srv.clone(), b);
            self.bloom_pixel(&by, b.t.srv.clone(), a);
            src = a.t.srv.clone();
        }

        // Up: the smallest level's blurred target, then each combined one.
        let mut below = levels.last()?.0.t.srv.clone();
        for (a, b) in levels.iter().rev().skip(1) {
            self.bloom_compute(
                &up,
                &[("t_upsample_inputA", below.clone()), ("t_upsample_inputB", a.t.srv.clone())],
                "t_upsample_output",
                b,
            );
            below = b.t.srv.clone();
        }

        below
    }

    fn bloom_pixel(&mut self, ps: &GameShader, src: Option<ID3D11ShaderResourceView>, dst: &UavTarget) {
        self.ctx.set_render_targets(&[], None);
        self.bind(ps);
        bind_srv(&self.ctx, ps, "g_hdr_rgb_texture", src.as_ref());
        bind_sampler(&self.ctx, ps, "g_hdr_rgb_texture_sampler", self.states.s_clamp_point.as_ref());
        self.fullscreen_to(&dst.t.rtv, dst.w, dst.h, ps);
    }

    fn bloom_compute(&mut self, cs: &GameShader, inputs: &[(&str, Option<ID3D11ShaderResourceView>)], output: &str, dst: &UavTarget) {
        self.ctx.set_render_targets(&[], None);
        self.upload();
        self.bind(cs);
        for (name, srv) in inputs {
            bind_srv(&self.ctx, cs, name, srv.as_ref());
        }
        for name in ["s_downsample_input_sampler", "s_upsample_input_sampler"] {
            bind_sampler(&self.ctx, cs, name, self.states.s_clamp_linear.as_ref());
        }
        if let Some(&slot) = cs.uavs.get(output) {
            self.ctx.cs_set_unordered_access_views(slot, std::slice::from_ref(&dst.uav));
        }

        self.ctx.dispatch(dst.w.div_ceil(BLOOM_GROUP), dst.h.div_ceil(BLOOM_GROUP), 1);
        self.ctx.cs_set_unordered_access_views(0, &[None]);
        self.ctx.cs_set_shader_resources(0, &[None, None]);
        self.ctx.cs_set_shader(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game's `g_focal_points` and `g_used_focal_points` (a RenderDoc capture of a battle).
    #[test]
    fn the_exposure_is_measured_where_the_game_measures_it() {
        let points = focal_points();
        assert_eq!(points.len(), 17);
        let captured = [(0, [0.5, 0.5]), (1, [0.65, 0.5]), (2, [0.638_582, 0.557_402]), (5, [0.5, 0.65]), (11, [0.393_934, 0.393_934])];
        for (i, at) in captured.into_iter().chain([(16, [0.638_582, 0.442_597])]) {
            assert!((points[i][0] - at[0]).abs() < 1e-5 && (points[i][1] - at[1]).abs() < 1e-5, "{i}: {:?} is not {at:?}", points[i]);
        }
    }
}
