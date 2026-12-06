//! Rome 2's armies' standards' cloths (`RenderScene::banner_cloths`), as the game's 3D UI draws them after its tone map (RenderDoc, its
//! campaign capture A, events 8623 and 8631, into the back buffer with the scene's depth, LessEqual, no blending):
//! `rigidtextureblendwind.hlsl` `vs30_main` (the cloth blown by the wind: `texture_scale.wind_offset`, the instance's `TEXCOORD1` (0.2,
//! 1, 0, 0)) and `ps30_3dui_dynamic_hdr` (its own light, fog and tone map: the frame's black and white points and S-curve, the sky cube).
//! Its `texture_blend_PS` layers over each other: 0 the cloth times the faction's banner primary, 1 the emblem at (0.15, 0.2, 0.6, 0.3)
//! of the cloth's uv, 2 the strength's band times the banner's secondary up to `texture2_blend_height.y`, 3 the outline, 4 and 5 the
//! status icons (unseen); its normals the cloth's own and the engine's two flag ripples (`commontextures/flag_normal_1` / `_2`).
//!
//! The model is `TextureComboVertexWind` (rpfm_lib decodes it: its byte vectors come back as -1 .. 1, the shader takes them as 0 .. 1),
//! drawn here from float vertices: position, uv, normal, tangent, bitangent, colour (the wind's weights, `uk_1`'s bytes).

use std::collections::HashMap;
use std::io::Cursor;

use rpfm_lib::files::rigidmodel::RigidModel;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use wce_foundation::wce_prof;
use wce_scene::render_scene::{BannerCloth, RenderScene};

use super::*;
use crate::shader_lib::{bind_sampler, bind_srv};

const CLOTH_VS: &str = "dx11_sm_3_0_rigidtextureblendwind.hlsl_vs_vs30_main";
const CLOTH_PS: &str = "dx11_sm_3_0_rigidtextureblendwind.hlsl_ps_ps30_3dui_dynamic_hdr";
const RIPPLES: [&str; 2] = ["commontextures/flag_normal_1.dds", "commontextures/flag_normal_2.dds"];

/// Floats a vertex: position 3, uv 2, normal 3, tangent 3, bitangent 3, colour 4.
const VERTEX_FLOATS: usize = 18;

/// The layers' places on the cloth (`g_texture<n>_output_offset_scale`, capture A): the emblem and the icons on its middle.
const OUTPUT: [[f32; 4]; 8] = [
    [0.0, 0.0, 1.0, 1.0],
    [0.15, 0.2, 0.6, 0.3],
    [0.0, 0.0, 1.0, 1.0],
    [0.0, 0.0, 1.0, 1.0],
    [0.15, 0.2, 0.6, 0.3],
    [0.15, 0.2, 0.6, 0.3],
    [0.0, 0.0, 1.0, 1.0],
    [0.0, 0.0, 1.0, 1.0],
];

/// `fake_ui_light_direction`: the camera's forward turned this far about y (capture A: (0.544, -0.5825, 0.604) for a forward of (0,
/// -0.5825, 0.8128)). ASSUMPTION: one capture's; the rule's source not traced.
const FAKE_LIGHT_TURN: f32 = 0.733;

/// A cloth model's buffers.
pub(crate) struct ClothMesh {
    vb: Option<ID3D11Buffer>,
    ib: Option<ID3D11Buffer>,
    count: u32,
}

/// The models read (none: not readable), by path.
#[derive(Default)]
pub(crate) struct ClothGpu {
    meshes: HashMap<String, Option<ClothMesh>>,
}

/// A `TextureComboVertexWind` model's first mesh as float vertices and its indices.
fn read_cloth(bytes: &[u8]) -> Option<(Vec<f32>, Vec<u32>)> {
    let model = RigidModel::decode(&mut Cursor::new(bytes), &Some(DecodeableExtraData::default())).ok()?;
    let block = model.lods().first()?.mesh_blocks().first()?;
    let mesh = block.mesh();
    let unit = |v: f32| v * 0.5 + 0.5;
    let mut vertices = Vec::with_capacity(mesh.vertices().len() * VERTEX_FLOATS);
    for v in mesh.vertices() {
        let (p, t, n, a, b, c) = (v.position(), v.texture_coordinate(), v.normal(), v.tangent(), v.bitangent(), v.uk_1());
        vertices.extend([p.x, p.y, p.z, t.x, t.y]);
        // rpfm gives the byte vectors in file order; the game binds them as B8G8R8A8 (capture A, events 8623 and 8631), so the shader
        // reads bytes 2, 1, 0, 3.
        vertices.extend([unit(n.z), unit(n.y), unit(n.x), unit(a.z), unit(a.y), unit(a.x), unit(b.z), unit(b.y), unit(b.x)]);
        vertices.extend([c.z, c.y, c.x, c.w].map(|k| f32::from(k) / 255.0));
    }
    let indices = mesh.indices().iter().map(|&i| u32::from(i)).collect();
    Some((vertices, indices))
}

impl Renderer {
    /// The cloths over the final image (after `pass_to_screen`), with the scene's depth.
    pub(crate) fn pass_banner_cloths(&mut self, scene: &RenderScene) {
        if scene.banner_cloths.is_empty() {
            return;
        }
        let (Some(vs), Some(ps)) = (self.shader(CLOTH_VS), self.shader(CLOTH_PS)) else { return };
        let f4 = DXGI_FORMAT_R32G32B32A32_FLOAT;
        let f3 = DXGI_FORMAT_R32G32B32_FLOAT;
        let el = [
            element(c"POSITION", 0, f3, 0, 0, false),
            element(c"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 12, false),
            element(c"NORMAL", 0, f3, 0, 20, false),
            element(c"NORMAL", 1, f3, 0, 32, false),
            element(c"NORMAL", 2, f3, 0, 44, false),
            element(c"COLOR", 0, f4, 0, 56, false),
            element(c"POSITION", 1, f4, 1, 0, true),
            element(c"POSITION", 2, f4, 1, 16, true),
            element(c"POSITION", 3, f4, 1, 32, true),
            element(c"TEXCOORD", 1, f4, 1, 48, true),
        ];
        let Some(layout) = self.layout(&vs, "banner_cloth", &el) else { return };
        wce_prof!("render.banner_cloths");

        for c in &scene.banner_cloths {
            if !self.cloth.meshes.contains_key(&c.model) {
                let mesh = self.files.read(&c.model).ok().and_then(|b| read_cloth(&b)).and_then(|(v, i)| {
                    let vb = immutable_buffer(&self.dev, bytemuck::cast_slice(&v), D3D11_BIND_VERTEX_BUFFER)?;
                    let ib = immutable_buffer(&self.dev, bytemuck::cast_slice(&i), D3D11_BIND_INDEX_BUFFER)?;
                    Some(ClothMesh { vb: Some(vb), ib: Some(ib), count: i.len() as u32 })
                });
                self.cloth.meshes.insert(c.model.clone(), mesh);
            }
        }

        let srv = |t: Option<crate::model_cache::SharedTexture>| t.and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
        let ripples = RIPPLES.map(|p| srv(self.textures.get(p, false)));
        let points = self.tonemap.points[self.tonemap.cur].t.srv.clone();
        let scurve = self.tonemap.scurve_srv.clone();
        let sky = self.sky_srv();
        let dsv = self.gbuffer.depth.dsv_read_depth.clone().or_else(|| self.gbuffer.scene_dsv_read_depth());
        let (u, o, v) = (self.camera.units, self.camera.origin, self.camera.cb_view);
        let (forward, (s, k)) = (Float3::new(v.m[2][0], v.m[2][1], v.m[2][2]), FAKE_LIGHT_TURN.sin_cos());
        let light = [forward.x * k + forward.z * s, forward.y, -forward.x * s + forward.z * k];

        self.ctx.set_render_targets(std::slice::from_ref(&self.post.final_.rtv), dsv.as_ref());
        self.ctx.set_viewports(&[viewport(0.0, 0.0, self.gbuffer.w as f32, self.gbuffer.h as f32)]);
        self.ctx.set_depth_stencil_state(self.states.ds_sky.as_ref(), 0);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        for c in &scene.banner_cloths {
            let Some(Some(mesh)) = self.cloth.meshes.get(&c.model) else { continue };
            let (vb, ib, count) = (mesh.vb.clone(), mesh.ib.clone(), mesh.count);
            self.set_cloth_constants(c, light);
            self.bind(&vs);
            self.bind(&ps);
            let layers: Vec<Option<ID3D11ShaderResourceView>> =
                c.layers.iter().map(|p| if p.is_empty() { None } else { srv(self.textures.get(p, true)) }).collect();
            let normal = srv(self.textures.get(&c.normal, false));
            let ctx = &self.ctx;
            for (n, l) in layers.iter().enumerate() {
                let name = format!("sampler{n}");
                bind_srv(ctx, &ps, &name, l.as_ref().or(self.res.white_srv.as_ref()));
                bind_sampler(ctx, &ps, &name, self.states.s_wrap_linear.as_ref());
            }
            for n in 6..8 {
                bind_srv(ctx, &ps, &format!("sampler{n}"), self.res.white_srv.as_ref());
            }
            bind_srv(ctx, &ps, "s_normal_map", normal.as_ref().or(self.res.white_srv.as_ref()));
            bind_srv(ctx, &ps, "normal0_sampler", ripples[0].as_ref().or(self.res.white_srv.as_ref()));
            bind_srv(ctx, &ps, "normal1_sampler", ripples[1].as_ref().or(self.res.white_srv.as_ref()));
            for n in ["s_normal_map", "normal0_sampler", "normal1_sampler"] {
                bind_sampler(ctx, &ps, n, self.states.s_wrap_linear.as_ref());
            }
            bind_srv(ctx, &ps, "s_sky", sky.as_ref());
            bind_sampler(ctx, &ps, "s_sky", self.states.s_clamp_linear.as_ref());
            bind_srv(ctx, &ps, "g_black_and_white_points_sampler", points.as_ref());
            bind_sampler(ctx, &ps, "g_black_and_white_points_sampler", self.states.s_clamp_point.as_ref());
            bind_srv(ctx, &ps, "g_scurve_texture_sampler", scurve.as_ref());
            bind_sampler(ctx, &ps, "g_scurve_texture_sampler", self.states.s_clamp_linear.as_ref());

            // The instance: the scene's frame in game units from the render origin; TEXCOORD1 the capture's.
            let w = c.world.m;
            let mut inst = [0.0f32; 16];
            for r in 0..3 {
                let at = [o.x, o.y, o.z][r];
                inst[r * 4..r * 4 + 4].copy_from_slice(&[w[r][0] * u, w[r][1] * u, w[r][2] * u, (w[r][3] - at) * u]);
            }
            inst[12..16].copy_from_slice(&[0.2, 1.0, 0.0, 0.0]);
            let Some(ivb) = immutable_buffer(&self.dev, bytemuck::cast_slice(&inst), D3D11_BIND_VERTEX_BUFFER) else { continue };
            let ctx = &self.ctx;
            ctx.set_vertex_buffers(0, &[vb, Some(ivb)], &[(VERTEX_FLOATS * 4) as u32, 64], &[0, 0]);
            ctx.set_index_buffer(ib.as_ref(), DXGI_FORMAT_R32_UINT, 0);
            ctx.draw_indexed_instanced(count, 1, 0, 0, 0);
            self.draw_stats.draw_calls += 1;
        }

        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_render_targets(&[], None);
    }

    /// One cloth's `texture_scale` and `texture_blend_PS` (capture A's but its colours, its band's height and its wind).
    fn set_cloth_constants(&mut self, c: &BannerCloth, light: [f32; 3]) {
        let cbs = &mut self.cbs;
        for n in 0..8 {
            cbs.set_f("texture_scale", &format!("g_texture{n}_offset_scale"), &[0.0, 0.0, 1.0, 1.0]);
            cbs.set_f("texture_blend_PS", &format!("g_texture{n}_output_offset_scale"), &OUTPUT[n]);
            let colour = c.colours.get(n).copied().unwrap_or([1.0; 3]);
            cbs.set_f("texture_blend_PS", &format!("colour{n}"), &colour);
            cbs.set_f("texture_blend_PS", &format!("global_alpha{n}"), &[0.0]);
            let height = match n {
                0 | 1 => [1.0, 1.0],
                2 => [1.0, c.strength],
                _ => [0.0, 0.0],
            };
            cbs.set_f("texture_blend_PS", &format!("texture{n}_blend_height"), &height);
            if n > 0 {
                cbs.set_f("texture_blend_PS", &format!("height{n}_vertical"), &[1.0]);
            }
        }
        cbs.set_f("texture_scale", "wind_offset", &[c.wind_offset]);
        cbs.set_f("texture_blend_PS", "normal_and_gloss", &[0.0]);
        cbs.set_f("texture_blend_PS", "fake_ui_light_direction", &light);
        self.upload();
    }
}
