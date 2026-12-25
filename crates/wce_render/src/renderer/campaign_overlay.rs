//! A campaign map's overlay (docs/plans/campaign_environment.md, Phase 4; RenderDoc, camp_attila 2026-11-17): the rivers drawn flat
//! (world y 0) into an RGBA16F target with a camera of their own, which the lighting and the sea then read:
//! - the target: 1.5 x the screen, at most 2048 a side (captures A, E, G at 1920 x 1080: 2048 x 1620; F, T1 at 1280 x 720: 1920 x
//!   1080), cleared to (0, 0, 0, 1); colour
//!   SrcAlpha / InvSrcAlpha, alpha Zero / InvSrcAlpha: rgb the overlay's colour over black, a the transmittance (1: nothing drawn); no
//!   depth;
//! - the camera: the view's rotation, field of view and aspect (the screen's, not the target's), its eye moved back horizontally by d
//!   (near + d, far - d): fn 0x11729930. The ray from the eye through the bottom edge's middle on the near plane meets two heights
//!   ([this + 0x74], [this + 0x70]); the two points, projected on the view's axis (fn 0x116917a0, an unclamped line), are d / 0.7
//!   apart (`overlay_camera_push`, 0.7). The heights' gap is 8 world units: fitted in five captures (d 0.35 - 1.69 at pitches 31 - 72
//!   degrees: 7.97 - 8.05; the fields' writer not traced). A level bottom ray (|y| under 1e-6): d 0;
//! - the rivers: `rigidriver.hlsl` vs30 / ps30 `main_river` (the shadowed pixel shader with shadows on), the tiles' river meshes,
//!   their vertices (x, y, z, flow sign) (u, v, end fade, across 0 .. 1); the pixel shader lights and fogs the water, its alpha the
//!   soft edges times the end fade; `s_lf_colour` the map's sea colour (wrapped: read at v = -z / height), `s_normal`
//!   `battleterrain/river/river_normal.dds`;
//! - read by the directional light (`lit * a + rgb * k` where the G-buffer marks terrain, above the sea) and the campaign sea
//!   (`sea * a + rgb`), both through `g_overlay_view_projection`.
//!
//! Not drawn yet: the campaign borders (`campaignborder.hlsl`, the second part of the game's pass).

use std::collections::BTreeMap;

use wce_foundation::math::{Float3, Float4x4, translation};
use wce_foundation::wce_prof;
use wce_scene::camera::Camera;
use wce_scene::render_scene::{EntityId, Payload, RenderScene};

use super::editor::write_dynamic;
use super::*;
use crate::shader_lib::{bind_sampler, bind_srv};

const OVERLAY_VS: &str = "dx11_sm_3_0_rigidriver.hlsl_vs_vs30_main_river";
const OVERLAY_PS: &str = "dx11_sm_3_0_rigidriver.hlsl_ps_ps30_main_river";
const OVERLAY_PS_SHADOWS: &str = "dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_rigidriver.hlsl_ps_ps30_main_river";
const RIVER_NORMAL: &str = "battleterrain/river/river_normal.dds";

/// Rome 2's (RenderDoc, its capture A: the rivers' `s_normal_map`).
const RIVER_NORMAL_ROME2: &str = "terrain/textures/battle/default/river_normal.dds";
const OVERLAY_MAX: u32 = 2048;

/// The overlay camera's push (`overlay_camera_push`, 0.7) and the gap of the two heights its ray meets (world units; fitted, 8).
const OVERLAY_PUSH: f32 = 0.7;
const OVERLAY_HEIGHTS: f32 = 8.0;
const BORDER_VS: &str = "dx11_sm_3_0_campaignborder.hlsl_vs_vs30_border";
const BORDER_PS: &str = "dx11_sm_3_0_campaignborder.hlsl_ps_ps30_border";

/// The overlay's target, its blend state, the rivers' vertex buffers in the campaign layout, and this frame's camera.
#[derive(Default)]
pub(crate) struct OverlayGpu {
    tex: Option<ID3D11Texture2D>,
    rtv: Option<ID3D11RenderTargetView>,
    pub srv: Option<ID3D11ShaderResourceView>,
    size: (u32, u32),
    bs: Option<ID3D11BlendState>,
    meshes: BTreeMap<EntityId, (u64, Option<ID3D11Buffer>, Option<ID3D11Buffer>, u32)>,

    /// `g_overlay_view_projection` for world positions relative to the render origin (game units); None: no overlay this frame.
    pub view_proj: Option<Float4x4>,

    lines: Option<LineBuffers>,
}

/// The lines' buffers.
struct LineBuffers {
    /// `CampaignLines::id`, and how much the narrowing lines are narrowed (bits).
    id: u64,
    narrow: u32,
    vb: Option<ID3D11Buffer>,
    ib: Option<ID3D11Buffer>,

    /// Each line's first index and count.
    ranges: Vec<(u32, u32)>,

    /// The vertices, and the places in them of the narrowing lines' sides with their full half widths: only those are written again as the
    /// camera comes closer (all of it again was 10 ms a step on a campaign map).
    verts: Vec<f32>,
    sides: Vec<(u32, f32)>,
}

impl Renderer {
    /// The overlay of a campaign map with a sea colour map (its frame): its camera from the view's, the rivers into it.
    pub(crate) fn pass_campaign_overlay(&mut self, scene: &RenderScene, cam: &Camera, aspect: f32, screen: (u32, u32), time_s: f32) {
        self.overlay.view_proj = None;
        let Some(sea) = scene.campaign_sea.clone().filter(|_| scene.campaign) else { return };
        wce_prof!("render.overlay");
        let (u, o) = (self.camera.units, self.camera.origin);

        // The camera: back by d, horizontally along the view (fn 0x11729930): d = push x gap x |(ray_xz . forward_xz) / ray_y|, the ray
        // from the eye to the near plane's bottom middle (forward - tan(fov / 2) up), in world units, then the scene's.
        let fwd = cam.target - cam.eye;
        let flat = Float3::new(fwd.x, 0.0, fwd.z);
        let len = (flat.x * flat.x + flat.z * flat.z).sqrt();
        let pitch = (-fwd.y).atan2(len);
        let (sin, cos) = pitch.sin_cos();
        let k = (cam.fov_y * 0.5).tan();
        // In the view's vertical plane: forward (cos, -sin), up (sin, cos); the ray forward - k up.
        let (ray_h, ray_y) = (cos - k * sin, -sin - k * cos);
        let d = if ray_y.abs() > 1.0e-6 { OVERLAY_PUSH * OVERLAY_HEIGHTS * (ray_h * cos / ray_y).abs() / u } else { 0.0 };
        let back = if len > 1.0e-6 { Float3::new(-flat.x / len, 0.0, -flat.z / len) * d } else { Float3::default() };
        let ov = Camera {
            eye: cam.eye + back,
            target: cam.target + back,
            znear: cam.znear + d,
            zfar: (cam.zfar - d).max(cam.znear + d + 1.0),
            ..*cam
        };
        let view = ov.view_from(o);
        let proj = ov.projection(aspect);
        let ovp = game_proj(&proj, u) * game_view(&view, u);
        self.overlay.view_proj = Some(ovp);

        // The target, 1.5 x the screen at most 2048 a side.
        let size = (((screen.0 as f32 * 1.5) as u32).clamp(8, OVERLAY_MAX), ((screen.1 as f32 * 1.5) as u32).clamp(8, OVERLAY_MAX));
        if self.overlay.size != size || self.overlay.tex.is_none() {
            let target = super::targets::make_target(&self.dev, size.0, size.1, DXGI_FORMAT_R16G16B16A16_FLOAT);
            (self.overlay.tex, self.overlay.rtv, self.overlay.srv) = (target.tex, target.rtv, target.srv);
            self.overlay.size = size;
        }

        if self.overlay.bs.is_none() {
            let mut d = D3D11_BLEND_DESC::default();
            d.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ZERO,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL as u8,
            };
            self.overlay.bs = self.dev.create_blend_state(&d).ok();
        }

        if let Some(rtv) = &self.overlay.rtv {
            self.ctx.clear_render_target_view(rtv, [0.0, 0.0, 0.0, 1.0]);
        }

        let rivers: Vec<_> = KindIndex::entities(&self.kinds.water, scene)
            .into_iter()
            .filter(|e| scene.drawable(e) && matches!(&e.payload, Payload::Water(w) if w.river && !w.verts.is_empty()))
            .collect();
        let shadows = self.sun_shadows_on();
        let vs = self.shader(OVERLAY_VS);
        let ps = if shadows { self.shader(OVERLAY_PS_SHADOWS).or_else(|| self.shader(OVERLAY_PS)) } else { self.shader(OVERLAY_PS) };
        let (Some(vs), Some(ps)) = (vs, ps) else { return };
        let f4 = DXGI_FORMAT_R32G32B32A32_FLOAT;
        let mut el = vec![element(c"POSITION", 0, f4, 0, 0, false), element(c"POSITION", 1, f4, 0, 16, false)];
        for i in 0..4 {
            el.push(element(c"POSITION", 2 + i, f4, 1, i * 16, true));
        }

        let Some(layout) = self.layout(&vs, "campaign_river", &el) else { return };

        // The rivers' meshes in the campaign layout (made again when an entity's version moves on).
        let mut keep = BTreeMap::new();
        for e in &rivers {
            let Payload::Water(w) = &e.payload else { continue };
            let mesh = match self.overlay.meshes.get(&e.id).filter(|m| m.0 == w.version) {
                Some(m) => m.clone(),
                None => {
                    let half = w.verts.iter().map(|v| v.across.abs()).fold(0.0f32, f32::max).max(1.0e-3);
                    let verts: Vec<f32> = w
                        .verts
                        .iter()
                        .flat_map(|v| {
                            let sign = if v.flow < 0.0 { -1.0 } else { 1.0 };
                            [v.x, v.y, v.z, sign, v.u, v.v, v.fade, 0.5 + 0.5 * v.across / half]
                        })
                        .collect();
                    let indices: Vec<u8> = w.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
                    (
                        w.version,
                        immutable_buffer(&self.dev, bytemuck::cast_slice(&verts), D3D11_BIND_VERTEX_BUFFER),
                        immutable_buffer(&self.dev, &indices, D3D11_BIND_INDEX_BUFFER),
                        w.indices.len() as u32,
                    )
                }
            };

            keep.insert(e.id, mesh);
        }

        self.overlay.meshes = keep;

        // The rivers in the map corner's frame (the pixel shader reads the colour map at world xz / the map's size).
        let corner = Float3::new(sea.corner[0], o.y, sea.corner[1]);
        let shift = corner - o;
        let inst: [f32; 16] = [u, 0.0, 0.0, -corner.x * u, 0.0, u, 0.0, 0.0, 0.0, 0.0, u, -corner.z * u, 0.0, 0.0, 0.0, 0.0];
        let inst_vb = immutable_buffer(&self.dev, bytemuck::cast_slice(&inst), D3D11_BIND_VERTEX_BUFFER);
        self.set_camera(&view, &proj, ov.eye, size.0, size.1, time_s);
        self.shift_camera_constants(shift);
        // Rome 2's shader takes the normal map as `s_normal_map` (Attila's `s_normal`), and the fog of war; its offset is 1 (capture A).
        let rome2 = self.game == super::game::RenderGame::Rome2;
        let on = self.shroud_enabled();
        let cbs = &mut self.cbs;
        cbs.set_f("river_CB", "g_world_size", &[sea.size[0] * u, sea.size[1] * u]);
        cbs.set_f("river_CB", "g_flow_rate", &[0.02]);
        cbs.set_f("river_CB", "g_vertical_offset", &[if rome2 { 1.0 } else { 0.0 }]);
        cbs.set_f("shroud_PS", "g_shroud_enabled", &[on]);
        self.upload();

        let srv = |t: Option<crate::model_cache::SharedTexture>| t.and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
        let normal =
            srv(self.textures.get(if rome2 { RIVER_NORMAL_ROME2 } else { RIVER_NORMAL }, false)).or_else(|| self.res.black_srv.clone());
        let shroud = self.shroud_srv();
        let colour = srv(self.textures.get(&sea.colour, false)).or_else(|| self.res.white_srv.clone());
        let (env, sky) = (self.env_srv(), self.sky_srv());
        let ctx = &self.ctx;
        ctx.set_render_targets(std::slice::from_ref(&self.overlay.rtv), None);
        ctx.set_viewports(&[viewport(0.0, 0.0, size.0 as f32, size.1 as f32)]);
        ctx.set_depth_stencil_state(self.states.ds_off.as_ref(), 0);
        ctx.set_blend_state(self.overlay.bs.as_ref());
        ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        ctx.set_input_layout(Some(&layout));
        ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.bind(&vs);
        self.bind(&ps);
        let ctx = &self.ctx;
        // The game's samplers (capture T2): the colour map wraps, as the shader reads it at v = -z / the map's height (clamped, every
        // river took its top row: TDD's rivers drew 3.5 x too bright); the normals wrap, both 16 x anisotropic; the environment wraps.
        ps_samplers(ctx, &ps, &self.states.s_clamp_linear);
        bind_sampler(ctx, &ps, "s_normal", self.states.s_wrap_aniso.as_ref());
        bind_sampler(ctx, &ps, "s_normal_map", self.states.s_wrap_aniso.as_ref());
        bind_sampler(ctx, &ps, "s_lf_colour", self.states.s_wrap_aniso.as_ref());
        bind_sampler(ctx, &ps, "s_environment", self.states.s_wrap_linear.as_ref());
        bind_srv(ctx, &ps, "s_normal", normal.as_ref());
        bind_srv(ctx, &ps, "s_normal_map", normal.as_ref());
        bind_srv(ctx, &ps, "s_shroud", shroud.as_ref());
        bind_srv(ctx, &ps, "s_lf_colour", colour.as_ref());
        bind_srv(ctx, &ps, "s_environment", env.as_ref());
        bind_srv(ctx, &ps, "s_sky", sky.as_ref());
        bind_srv(ctx, &ps, "g_tShadowBuffer_SM50", self.shadow_map.srv.as_ref());
        bind_sampler(ctx, &ps, "sShadowBuffer_SM50", self.states.s_shadow_cmp.as_ref());
        for e in &rivers {
            let Some((_, vb, ib, count)) = self.overlay.meshes.get(&e.id) else { continue };
            ctx.set_vertex_buffers(0, &[vb.clone(), inst_vb.clone()], &[32, 64], &[0, 0]);
            ctx.set_index_buffer(ib.as_ref(), DXGI_FORMAT_R32_UINT, 0);
            ctx.draw_indexed_instanced(*count, 1, 0, 0, 0);
            self.draw_stats.draw_calls += 1;
        }

        // Then the borders and trade routes, as the game's pass draws them after its rivers.
        null_ps_srvs(&self.ctx, 16);
        self.draw_overlay_lines(scene);
        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_render_targets(&[], None);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());

        // The main camera back.
        if let Some((view, proj, eye, w, h, time)) = self.camera.last {
            let main_vp = self.camera.main_view_proj;
            self.set_camera(&view, &proj, eye, w, h, time);
            self.camera.main_view_proj = main_vp;
        }

        self.ctx.set_viewports(&[viewport(0.0, 0.0, screen.0 as f32, screen.1 as f32)]);
        self.upload();
    }

    /// A campaign map's lines (`RenderScene::campaign_lines`) into the bound overlay: `campaignborder.hlsl` vs30 / ps30 `border`, a
    /// draw a line (its texture and constants); the vertex: the curve's control points (x, z pairs: POSITION 0 and 1, TEXCOORD0 2 and 3),
    /// TEXCOORD1 (t, uv offset, uv scale, +-half width: + the v = 1 side). RenderDoc, camp_attila: Back culling (here none: either
    /// winding), the overlay's blend, no depth.
    fn draw_overlay_lines(&mut self, scene: &RenderScene) {
        self.draw_overlay_lines_at(scene);
    }

    /// The width (game units) of the ground plane at height `y` (scene) between the screen's left and right edges at its middle row, from
    /// the main camera; very large when a ray misses it.
    fn ground_width(&self, y: f32) -> f32 {
        let Some((view, proj, ..)) = self.camera.last else { return f32::MAX };
        let inv = wce_foundation::math::inverse(&(proj * view));
        let at = |x: f32| -> Option<Float3> {
            let p = |z: f32| inv.transform_point(Float3::new(x, 0.0, z));
            let (a, b) = (p(0.0), p(1.0));
            let t = (y - a.y) / (b.y - a.y);
            (b.y != a.y && t > 0.0).then(|| a + (b - a) * t)
        };
        match (at(-1.0), at(1.0)) {
            (Some(l), Some(r)) => wce_foundation::math::length(r - l) * self.camera.units,
            _ => f32::MAX,
        }
    }

    fn draw_overlay_lines_at(&mut self, scene: &RenderScene) {
        let Some(lines) = scene.campaign_lines.clone() else { return };
        let (Some(vs), Some(ps)) = (self.shader(BORDER_VS), self.shader(BORDER_PS)) else { return };
        let f4 = DXGI_FORMAT_R32G32B32A32_FLOAT;
        let el = [
            element(c"POSITION", 0, f4, 0, 0, false),
            element(c"TEXCOORD", 0, f4, 0, 16, false),
            element(c"TEXCOORD", 1, f4, 0, 32, false),
        ];
        let Some(layout) = self.layout(&vs, "campaign_border", &el) else { return };
        // The external borders narrow as the camera comes close: their width times clamp((W - 22) / 22, 0.75, 1), W the width of the
        // ground (y = 0, the sea's level) between the screen's left and right edges at its middle row (`BORDERS_RENDER_DATA::draw`,
        // `EMPIRECAMPAIGN::frustum_width`), in steps of a hundredth.
        let narrow = (((self.ground_width(scene.sea_level) - 22.0) / 22.0).clamp(0.75, 1.0) * 100.0).round() / 100.0;
        let buffer = |verts: &[f32]| {
            (!verts.is_empty()).then(|| dynamic_buffer(&self.dev, std::mem::size_of_val(verts), D3D11_BIND_VERTEX_BUFFER)).flatten()
        };
        let write = |vb: &Option<ID3D11Buffer>, verts: &[f32]| {
            if let Some(vb) = vb {
                write_dynamic(&self.ctx, vb, verts);
            }
        };
        if let Some(l) = self.overlay.lines.as_mut().filter(|l| l.id == lines.id) {
            if l.narrow != narrow.to_bits() {
                l.narrow = narrow.to_bits();
                for &(at, half) in &l.sides {
                    l.verts[at as usize] = half * narrow;
                }

                write(&l.vb, &l.verts);
            }
        } else {
            let mut sides: Vec<(u32, f32)> = vec![];
            let mut verts: Vec<f32> = vec![];
            let mut idx: Vec<u32> = vec![];
            let mut ranges = vec![];
            for line in &lines.lines {
                let first = idx.len() as u32;
                let mut columns = 0u32;
                let base = (verts.len() / 12) as u32;
                let n = line.curves.len();
                for (k, c) in line.curves.iter().enumerate() {
                    let last = k + 1 == n && line.close_end;
                    let ts = c.ts.iter().copied().chain(last.then_some(1.0));
                    for t in ts {
                        for half in [-line.half_width, line.half_width] {
                            let side = if line.narrows { half * narrow } else { half };
                            verts.extend([c.cp[0][0], c.cp[0][1], c.cp[1][0], c.cp[1][1], c.cp[2][0], c.cp[2][1], c.cp[3][0], c.cp[3][1]]);
                            verts.extend([t, c.uv[0], c.uv[1], side]);
                            if line.narrows {
                                sides.push((verts.len() as u32 - 1, half));
                            }
                        }

                        columns += 1;
                    }
                }

                for c in 0..columns.saturating_sub(1) {
                    let a = base + 2 * c;
                    idx.extend([a, a + 1, a + 2, a + 1, a + 3, a + 2]);
                }

                ranges.push((first, idx.len() as u32 - first));
            }

            let vb = buffer(&verts);
            write(&vb, &verts);
            let ib = (!idx.is_empty()).then(|| immutable_buffer(&self.dev, bytemuck::cast_slice(&idx), D3D11_BIND_INDEX_BUFFER)).flatten();
            self.overlay.lines = Some(LineBuffers { id: lines.id, narrow: narrow.to_bits(), vb, ib, ranges, verts, sides });
        }

        let Some(LineBuffers { vb: Some(vb), ib: Some(ib), ranges, .. }) = &self.overlay.lines else { return };
        let (vb, ib, ranges) = (vb.clone(), ib.clone(), ranges.clone());
        // The cubic Bézier basis as the game uploads it: row i the weights of control point i in (t^3, t^2, t, 1).
        self.cbs.set_f(
            "campaign_border_PS",
            "g_bezier_basis",
            &[-1.0, 3.0, -3.0, 1.0, 3.0, -6.0, 3.0, 0.0, -3.0, 3.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        );
        let on = self.shroud_enabled();
        self.cbs.set_f("shroud_PS", "g_shroud_enabled", &[on]);
        let ctx = &self.ctx;
        ctx.set_input_layout(Some(&layout));
        ctx.set_vertex_buffers(0, &[Some(vb)], &[48], &[0]);
        ctx.set_index_buffer(Some(&ib), DXGI_FORMAT_R32_UINT, 0);
        self.bind(&vs);
        self.bind(&ps);
        // Anisotropic, as the game's (capture F: 16 x at its settings): the overlay's camera sees the lines at a grazing angle, where
        // a trilinear read blurs the trade routes' dashes into their gaps (a pale line between them).
        bind_sampler(&self.ctx, &ps, "s_border_diffuse", self.states.s_wrap_aniso.as_ref());
        bind_sampler(&self.ctx, &ps, "s_shroud", self.states.s_clamp_linear.as_ref());
        bind_srv(&self.ctx, &ps, "s_shroud", self.shroud_srv().as_ref());
        for (line, (first, count)) in lines.lines.iter().zip(ranges) {
            if count == 0 {
                continue;
            }

            let tex = self.textures.get(&line.texture, false).and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
            let cbs = &mut self.cbs;
            cbs.set_f("campaign_border_PS", "g_border_colour_a", &line.colour);
            cbs.set_f("campaign_border_PS", "g_length", &[line.length]);
            cbs.set_f("campaign_border_PS", "g_start_length", &[line.fades[0]]);
            cbs.set_f("campaign_border_PS", "g_end_length", &[line.fades[1]]);
            self.upload();
            bind_srv(&self.ctx, &ps, "s_border_diffuse", tex.as_ref().or(self.res.white_srv.as_ref()));
            self.ctx.draw_indexed(count, first, 0);
            self.draw_stats.draw_calls += 1;
        }
    }

    /// `g_overlay_view_projection` for world positions in a frame moved by `shift` from the render origin (scene units), and the
    /// overlay's texture; None: no overlay.
    pub(crate) fn overlay_for(&self, shift: Float3) -> Option<(Float4x4, Option<ID3D11ShaderResourceView>)> {
        let vp = self.overlay.view_proj?;
        Some((vp * translation(shift * self.camera.units), self.overlay.srv.clone()))
    }
}
