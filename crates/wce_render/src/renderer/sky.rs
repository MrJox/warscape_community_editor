//! The sky and what lights the scene from it: the sky cube, the environment cube (with the engine ambient read back from it), the sun
//! disc with its occlusion queries, and the cloud planes.

use std::collections::BTreeMap;

use wce_scene::clouds::CloudField;

use std::f32::consts::PI;

use wce_foundation::math::{Float3, Float4x4, perspective_lh, translation};
use wce_scene::clouds::cloud_texture;
use wce_scene::environment::{EnvironmentParams, attila_sun_texture, colour_to_linear};

use super::targets::GBuffer;
use super::*;
use crate::model_cache::half_to_float;
use crate::shader_lib::{bind_sampler, bind_srv};
use crate::texture::load_dds;

/// A square HDR cube map with a render target per face and mips (the shaders sample it at any roughness).
#[derive(Clone, Debug, Default)]
pub(crate) struct Cube {
    /// Its faces' size.
    pub size: u32,
    pub tex: Option<ID3D11Texture2D>,
    pub face_rtv: [Option<ID3D11RenderTargetView>; 6],
    pub srv: Option<ID3D11ShaderResourceView>,

    /// The same cube as a cube array of one (Three Kingdoms' shaders read `t_environment_array`, a `TextureCubeArray`).
    pub array_srv: Option<ID3D11ShaderResourceView>,
}

impl Cube {
    pub(crate) fn new(dev: &ID3D11Device, size: u32) -> Self {
        let cd = D3D11_TEXTURE2D_DESC {
            Width: size,
            Height: size,
            MipLevels: 0,
            ArraySize: 6,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_TEXTURECUBE | D3D11_RESOURCE_MISC_GENERATE_MIPS) as u32,
        };

        let Ok(tex) = dev.create_texture_2d(&cd, None) else { return Self::default() };
        let face_rtv = std::array::from_fn(|f| {
            let mut rd = D3D11_RENDER_TARGET_VIEW_DESC {
                Format: cd.Format,
                ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2DARRAY,
                ..Default::default()
            };
            rd.Anonymous.Texture2DArray.FirstArraySlice = f as u32;
            rd.Anonymous.Texture2DArray.ArraySize = 1;
            dev.create_render_target_view(&tex, Some(&rd)).ok()
        });

        let mut ad = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: cd.Format,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
            ..Default::default()
        };
        ad.Anonymous.TextureCubeArray.MipLevels = u32::MAX;
        ad.Anonymous.TextureCubeArray.NumCubes = 1;
        let array_srv = dev.create_shader_resource_view(&tex, Some(&ad)).ok();
        Self { size, srv: dev.create_shader_resource_view(&tex, None).ok(), array_srv, face_rtv, tex: Some(tex) }
    }
}

/// The sky cube's size at sky qualities 1 to 3 ("Sky Large CubeMap", fn 0x11905050); at 0 the game draws the sky through the 256 cube
/// of its environment map ("Sky Cube EnvMap RT"): `SKY_CUBE`.
pub(crate) const SKY_CUBE_LARGE: u32 = 1024;

/// Rome 2's sky cube below sky quality 3 ("Sky Small CubeMap", fn 0x115bf020, the same function with six levels: 512 at 0 .. 2, 1024 at
/// 3 .. 5; no level draws the sky through the environment map).
pub(crate) const SKY_CUBE_SMALL_ROME2: u32 = 512;

/// The sky cube map (the output of ps30_skygen), and the sky textures (cloud maps, lens flare sprites) by path and colour space.
#[derive(Clone, Debug, Default)]
pub(crate) struct SkyCube {
    pub cube: Cube,
    pub textures: BTreeMap<String, Option<ID3D11ShaderResourceView>>,
}

impl SkyCube {
    pub fn new(dev: &ID3D11Device) -> Self {
        Self { cube: Cube::new(dev, SKY_CUBE_LARGE), textures: BTreeMap::new() }
    }
}

/// The environment cube ("EnvMapGen", fn 0x118e00e0): the whole scene rendered from 50 m above the origin into a cube; s_environment for
/// reflections and, through its face averages, the ambient cube of non-custom lighting.
#[derive(Clone, Debug, Default)]
pub(crate) struct EnvCube {
    pub cube: Cube,

    /// The G-buffer the cube's faces are drawn with (swapped with the main view's while they render).
    pub gbuffer: GBuffer,

    /// The cube's faces are being drawn.
    pub active: bool,

    /// The cube holds a rendered scene.
    pub valid: bool,

    /// The engine ambient (use_custom_ambient_cube_colours = false): the per-face averages of the cube (1x1 mip, read back through two
    /// alternating staging textures).
    pub ambient_staging: [Option<ID3D11Texture2D>; 2],
    pub ambient_faces: [[f32; 3]; 6],
    pub ambient_valid: bool,
    pub ambient_frame: u64,

    /// The ground under the battle's centre the cube is drawn above, as of a scene (address, revision) and the centre: found by going
    /// over the scene's terrains (a map view's 300 000 entities: 3 ms every fourth frame).
    pub ground: Option<((usize, u64, u32, u32), f32)>,
}

impl EnvCube {
    pub fn new(dev: &ID3D11Device) -> Self {
        let staging = D3D11_TEXTURE2D_DESC {
            Width: 1,
            Height: 1,
            MipLevels: 1,
            ArraySize: 6,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ as u32,
            MiscFlags: 0,
        };

        Self {
            cube: Cube::new(dev, SKY_CUBE),
            gbuffer: GBuffer::new(dev, SKY_CUBE, SKY_CUBE),
            ambient_staging: std::array::from_fn(|_| dev.create_texture_2d(&staging, None).ok()),
            ..Default::default()
        }
    }
}

/// The sun disc's texture, and its visibility for the lens flare (lense_flare_VS.sun_occlusion): occlusion queries of the disc, read back
/// a few frames later.
#[derive(Clone, Debug, Default)]
pub(crate) struct SunGpu {
    pub queries: [Option<ID3D11Query>; 4],
    pub query_frame: u64,
    pub visibility: f32,
    pub srv: Option<ID3D11ShaderResourceView>,
    pub texture_path: String,
}

impl SunGpu {
    pub fn new(dev: &ID3D11Device) -> Self {
        Self { queries: std::array::from_fn(|_| dev.create_query(D3D11_QUERY_OCCLUSION).ok()), ..Default::default() }
    }
}

/// The cloud sprites of a plane on the GPU.
#[derive(Default)]
pub(crate) struct CloudGpu {
    pub signature: String,
    pub field: CloudField,
    pub instances: Option<ID3D11Buffer>,
    pub capacity: u32,
    pub count: u32,
}

/// The cloud planes of the environment, simulated and drawn as sprites.
#[derive(Default)]
pub(crate) struct CloudLayer {
    pub planes: Vec<CloudGpu>,

    /// The simulation step of this frame (0 while the environment cube renders).
    pub dt: f32,
}

impl Renderer {
    pub(crate) fn pass_sky_cube(&mut self, _env: &EnvironmentParams, time_s: f32) {
        let vs = self.shader(SKY_VS);
        let ps = self.shader(SKY_GEN_PS);
        let (Some(vs), Some(ps)) = (vs, ps) else { return };
        let proj = perspective_lh(PI / 2.0, 1.0, 0.1, 100.0);
        let Some(layout) = self.layout(&vs, "pos3", &sky_layout()) else { return };

        // gfx_sky_quality: Attila's and Thrones of Britannia's large cube above 0; Rome 2's from 3, its small one below.
        let size = match self.game {
            super::game::RenderGame::Rome2 if self.settings.sky_quality < 3 => SKY_CUBE_SMALL_ROME2,
            super::game::RenderGame::Rome2 => SKY_CUBE_LARGE,
            _ if self.settings.sky_quality == 0 => SKY_CUBE,
            _ => SKY_CUBE_LARGE,
        };
        if self.sky.cube.size != size {
            self.sky.cube = Cube::new(&self.dev, size);
        }

        self.ctx.set_viewports(&[viewport(0.0, 0.0, size as f32, size as f32)]);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_off.as_ref(), 0);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_vertex_buffers(0, std::slice::from_ref(&self.res.cube_vb), &[12], &[0]);
        self.ctx.set_index_buffer(self.res.cube_ib.as_ref(), DXGI_FORMAT_R16_UINT, 0);
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        for f in 0..6 {
            // Directions only: the camera at the render origin.
            self.set_camera(&face_view(f), &proj, self.camera.origin, size, size, time_s);
            self.upload();
            self.ctx.set_render_targets(&[self.sky.cube.face_rtv[f].clone()], None);
            self.bind(&vs);
            self.bind(&ps);
            self.ctx.draw_indexed(36, 0, 0);
        }

        self.ctx.set_render_targets(&[], None);
        if let Some(srv) = &self.sky.cube.srv {
            self.ctx.generate_mips(srv);
        }
    }

    /// EnvMapGen (fn 0x118e00e0): six 90-degree views from 50 m above the ground at the world origin (the battle's centre: `fStack_31c = 50`
    /// plus the terrain height there; (0, 108.15, 0) at Rome's campaign placement), far plane 972800; then every face's lowest mip is read
    /// back (readback_ambient). Each face is the sky dome and both cloud planes, nothing else: no scene, no lights, no fog, and black below
    /// the horizon (the dome is a half sphere). Settled 2026-10-30 (docs/re/renderer.md): a RenderDoc capture of the game's build at minimum
    /// settings shows those draws alone, and a memory dump at max settings gives the face averages of that cube (sides within 5-15%, top
    /// within 10%), not of a cube with the scene in it.
    pub(crate) fn render_env_cube(&mut self, env: &EnvironmentParams, time_s: f32, scene: &wce_scene::render_scene::RenderScene) {
        let n = SKY_CUBE;
        std::mem::swap(&mut self.gbuffer, &mut self.env.gbuffer);
        let save_ao = std::mem::replace(&mut self.post.ao_result, self.res.white_srv.clone());
        let save_dt = std::mem::take(&mut self.cloud_layer.dt);
        self.env.active = true;
        self.cbs.set_f("shadowmap_PS", "g_iSplitCount", &[0.0]);
        let proj = perspective_lh(PI / 2.0, 1.0, 1.0, 972_800.0);

        // 50 game metres above the ground at the battle's centre (the sea when no terrain covers it).
        let [cx, cz] = scene.battle_centre;
        let key = (scene.uid(), scene.content_revision(), cx.to_bits(), cz.to_bits());
        let ground = match self.env.ground {
            Some((k, g)) if k == key => g,
            _ => {
                let g = scene
                    .entities()
                    .iter()
                    .filter(|e| scene.drawable(e))
                    .find_map(|e| match &e.payload {
                        wce_scene::render_scene::Payload::Terrain(t) => t.ground_at(&e.world, cx, cz),
                        _ => None,
                    })
                    .unwrap_or(scene.sea_level);
                self.env.ground = Some((key, g));
                g
            }
        };
        let eye = Float3::new(cx, ground + 50.0 / self.camera.units, cz);
        for f in 0..6 {
            let view = face_view(f) * translation(-(eye - self.camera.origin));
            self.set_camera(&view, &proj, eye, n, n, time_s);
            self.upload();
            self.ctx.set_viewports(&[viewport(0.0, 0.0, n as f32, n as f32)]);
            self.ctx.set_blend_state(self.states.bs_opaque.as_ref());

            // No sun disc (the game draws none into the cube).
            for rtv in self.gbuffer.rtvs().iter().flatten() {
                self.ctx.clear_render_target_view(rtv, [0.0; 4]);
            }

            if let Some(dsv) = &self.gbuffer.dsv {
                self.ctx.clear_depth_stencil_view(dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 1.0, 0);
            }

            if let Some(rtv) = &self.gbuffer.hdr.rtv {
                self.ctx.clear_render_target_view(rtv, [0.0; 4]);
            }

            self.pass_sky_forward();
            self.pass_clouds(env);
            self.ctx.set_render_targets(&[], None);

            // Below the horizon black: the bottom face, and the lower half of the side faces (their up is +y, the horizon the middle row).
            let (Some(cube), Some(hdr)) = (self.env.cube.tex.clone(), self.gbuffer.hdr.tex.clone()) else { continue };
            let half = D3D11_BOX { left: 0, top: 0, front: 0, right: n, bottom: n / 2, back: 1 };
            match f {
                2 => self.ctx.copy_subresource_region(&cube, f as u32 * 9, [0; 3], &hdr, 0, None),
                3 => {
                    if let Some(rtv) = &self.gbuffer.hdr.rtv {
                        self.ctx.clear_render_target_view(rtv, [0.0; 4]);
                    }

                    self.ctx.copy_subresource_region(&cube, f as u32 * 9, [0; 3], &hdr, 0, None);
                }

                _ => {
                    self.ctx.copy_subresource_region(&cube, f as u32 * 9, [0; 3], &hdr, 0, Some(&half));
                    if let Some(rtv) = &self.gbuffer.hdr.rtv {
                        self.ctx.clear_render_target_view(rtv, [0.0; 4]);
                    }

                    self.ctx.copy_subresource_region(&cube, f as u32 * 9, [0, n / 2, 0], &hdr, 0, Some(&half));
                }
            }
        }

        if let Some(srv) = &self.env.cube.srv {
            self.ctx.generate_mips(srv);
        }

        self.env.valid = true;
        self.cbs.set_f("shadowmap_PS", "g_iSplitCount", &[if self.sun_shadows_on() { self.shadow_map.count as f32 } else { 0.0 }]);
        self.env.active = false;
        self.cloud_layer.dt = save_dt;
        self.post.ao_result = save_ao;
        std::mem::swap(&mut self.gbuffer, &mut self.env.gbuffer);
        null_ps_srvs(&self.ctx, 16);
        self.readback_ambient();
    }

    /// The face averages of the environment cube: copies each face's 1x1 mip into this frame's staging texture and reads the previous one.
    fn readback_ambient(&mut self) {
        // 256 -> 1.
        let mips = 9;
        let (Some(dst), Some(src), Some(cube)) = (
            self.env.ambient_staging[(self.env.ambient_frame & 1) as usize].clone(),
            self.env.ambient_staging[((self.env.ambient_frame + 1) & 1) as usize].clone(),
            self.env.cube.tex.clone(),
        ) else {
            return;
        };
        for f in 0..6 {
            self.ctx.copy_subresource_region(&dst, f, [0; 3], &cube, (mips - 1) + f * mips, None);
        }

        let first = self.env.ambient_frame == 0;
        self.env.ambient_frame += 1;
        if first {
            return;
        }

        for f in 0..6u32 {
            let Some(h) = map_read(&self.ctx, &src, f, self.settings.deterministic).and_then(|ms| ms.read::<[u16; 3]>()) else { return };
            for (face, half) in self.env.ambient_faces[f as usize].iter_mut().zip(h) {
                *face = half_to_float(half);
            }
        }

        self.env.ambient_valid = true;
    }

    /// Verified (EnvMapGen fn 0x118e00e0, ambient apply fn 0x1178a300, dry dump): with use_custom_ambient_cube_colours = false the cube is the
    /// per-face average (lowest mip) of the environment cube rendered from 50 m above the origin, the bottom face replaced by 0.35 * luma(top) *
    /// (0.71, 0.69, 0.66) (fn 0x118f0980, 0.35 = engine variable), times ambient_scale; lr = (+x, -x), tb = (+y, bottom), fb = (+z, -z).
    pub(crate) fn apply_engine_ambient(&mut self, env: &EnvironmentParams) {
        // Three Kingdoms lights with the file's own cube whatever use_custom_ambient_cube_colours says: the files store the generated
        // cube (a RenderDoc capture under evening_04, use_custom 'false': lighting_VS_PS's six faces are exactly pow(file colour, 2.2)
        // x ambient_cube_hdr_scaler, as environment_apply writes them).
        if env.use_custom_ambient || !self.env.ambient_valid || env.three_kingdoms.is_some() {
            return;
        }

        let mut faces = self.env.ambient_faces;
        let top = faces[2];
        let luma = 0.2126 * top[0] + 0.7152 * top[1] + 0.0722 * top[2];
        let tint = [0.71f32, 0.69, 0.66];
        for c in 0..3 {
            faces[3][c] = 0.35 * tint[c] * luma;
        }

        let s = env.ambient_scale;
        for (var, a, b) in [("ambient_cube_lr", 0, 1), ("ambient_cube_tb", 2, 3), ("ambient_cube_fb", 4, 5)] {
            self.cbs.set_f(
                "lighting_VS_PS",
                var,
                &[faces[a][0] * s, faces[a][1] * s, faces[a][2] * s, 0.0, faces[b][0] * s, faces[b][1] * s, faces[b][2] * s],
            );
        }
    }

    pub(crate) fn pass_sky_forward(&mut self) {
        let vs = self.shader(SKY_VS);
        let ps = self.shader(SKY_PS);
        let (Some(vs), Some(ps)) = (vs, ps) else { return };
        let Some(layout) = self.layout(&vs, "pos3", &sky_layout()) else { return };
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_sky.as_ref(), 0);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_vertex_buffers(0, std::slice::from_ref(&self.res.cube_vb), &[12], &[0]);
        self.ctx.set_index_buffer(self.res.cube_ib.as_ref(), DXGI_FORMAT_R16_UINT, 0);
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        self.bind(&vs);
        self.bind(&ps);
        let sky = self.sky_srv();
        bind_srv(&self.ctx, &ps, "s_sky", sky.as_ref());
        bind_sampler(&self.ctx, &ps, "s_sky", self.states.s_clamp_linear.as_ref());
        self.ctx.draw_indexed(36, 0, 0);
    }

    /// The sun disc, and its occlusion (fn 0x1927460, getter fn 0x118f50c0): visible = the occlusion-query sample count of the sun draw, total =
    /// int(kx / w * W / 2) * int(ky / w * H / 2) for the view-space corner (k, k, z) of the sun quad, k = sun_scale * 2000 (1 when w <= 0);
    /// sun_occlusion = clamp(min(visible, total) / total, 0, 1).
    pub(crate) fn pass_sun(&mut self, env: &EnvironmentParams, view_m: &Float4x4, proj: &Float4x4) {
        let vs = self.shader(SUN_VS);
        let ps = self.shader(SUN_PS);
        if !self.env.active {
            let old = self.sun.queries[((self.sun.query_frame + 1) % 4) as usize].clone();
            let mut visible = 0u64;
            let query_ready = |r: &Self, q: &ID3D11Query, visible: &mut u64| {
                let flags = if r.settings.deterministic { 0 } else { D3D11_ASYNC_GETDATA_DONOTFLUSH as u32 };
                loop {
                    match r.ctx.get_data::<u64>(q, flags) {
                        Ok(Some(v)) => {
                            *visible = v;
                            return true;
                        }

                        Ok(None) if r.settings.deterministic => {}
                        _ => return false,
                    }
                }
            };

            if self.sun.query_frame >= 3
                && let Some(old) = old
                && query_ready(self, &old, &mut visible)
            {
                let c = env.to_sun() * SUN_DISTANCE;
                let z = view_m.m[2][0] * c.x + view_m.m[2][1] * c.y + view_m.m[2][2] * c.z;
                let k = env.sun_scale * SUN_MESH_SIZE;
                let w = proj.m[3][0] * k + proj.m[3][1] * k + proj.m[3][2] * z + proj.m[3][3];
                let mut total = 1u64;
                if w > 0.0 {
                    let cx = proj.m[0][0] * k + proj.m[0][1] * k + proj.m[0][2] * z + proj.m[0][3];
                    let cy = proj.m[1][0] * k + proj.m[1][1] * k + proj.m[1][2] * z + proj.m[1][3];
                    let px = (cx / w * self.gbuffer.w as f32 * 0.5) as i64;
                    let py = (cy / w * self.gbuffer.h as f32 * 0.5) as i64;
                    total = (px * py).max(1) as u64;
                } else {
                    visible = 0;
                }

                self.sun.visibility = ((visible.min(total) as f64 / total as f64) as f32).clamp(0.0, 1.0);
            }

            self.sun.query_frame += 1;
        }

        let (Some(vs), Some(ps)) = (vs, ps).into_iter_if(env.has_sky && env.sun_scale > 0.0) else {
            if !self.env.active {
                self.sun.visibility = 0.0;
            }

            return;
        };

        // Attila's engine has two sun textures and takes one only when the name matches it exactly (`attila_sun_texture`): a name that
        // matches neither (the 27 old files' `sundisk1`) gives the sun no texture. ASSUMPTION: then no disc is drawn (what the game draws is
        // not traced). Rome 2's and Three Kingdoms' lookups are not traced: the file the name gives is read.
        let tex = match self.game {
            game::RenderGame::Attila => attila_sun_texture(&env.sun_texture).map(str::to_owned),
            game::RenderGame::Rome2 | game::RenderGame::ThreeKingdoms => Some(format!("rigidmodels/skybox/{}", env.sun_texture)),
        };
        let key = tex.clone().unwrap_or_else(|| format!("(none) {}", env.sun_texture));
        if key != self.sun.texture_path {
            self.sun.texture_path = key;
            self.sun.srv = None;
            if let Some(tex) = tex {
                match self.files.read(&tex).and_then(|bytes| load_dds(&self.dev, &bytes, true).map_err(|error| error.to_string())) {
                    Ok(texture) => self.sun.srv = texture.srv,
                    Err(error) => self.error(format!("sun texture: {error}")),
                }
            }
        }

        if self.sun.srv.is_none() {
            return;
        }

        // g_world_view: the camera rotation, translation = rotation * (to_sun * distance) (camera-relative).
        let mut wv = *view_m;
        let s = env.to_sun() * SUN_DISTANCE;
        for r in 0..3 {
            wv.m[r][3] = view_m.m[r][0] * s.x + view_m.m[r][1] * s.y + view_m.m[r][2] * s.z;
        }

        self.cbs.set_m("sun_VS", "g_world_view", wv.data());
        self.cbs.set_m("sun_VS", "g_projection", proj.data());
        self.cbs.set_f("sun_VS", "g_sun_scale", &[env.sun_scale]);
        self.upload();
        let el = [
            element(c"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, false),
            element(c"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 8, false),
        ];
        let Some(layout) = self.layout(&vs, "sun", &el) else { return };
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_vertex_buffers(0, std::slice::from_ref(&self.res.sun_vb), &[16], &[0]);
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_sky.as_ref(), 0);

        // The SUN_SHADER blend (fn 0x116fcf80 area, blend object +0x23b): SRC_ALPHA / INV_SRC_ALPHA on colour and alpha.
        self.ctx.set_blend_state(self.states.bs_sun.as_ref());
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());

        self.bind(&vs);
        self.bind(&ps);
        bind_srv(&self.ctx, &ps, "s_diffuse", self.sun.srv.as_ref());

        // SUN_SHADER s_diffuse.
        ps_samplers(&self.ctx, &ps, &self.states.s_wrap_linear);
        // The sun object's occlusion query wraps its own draw.
        if self.env.active {
            self.ctx.draw(6, 0);
        } else if let Some(q) = self.sun.queries[(self.sun.query_frame % 4) as usize].clone() {
            self.ctx.begin(&q);
            self.ctx.draw(6, 0);
            self.ctx.end(&q);
        } else {
            self.ctx.draw(6, 0);
        }

        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
    }

    /// Rome 2's campaign sky cube (`s_sky`; "Sky Small CubeMap Only", fn 0x115bf020: 128 a side on a campaign map, R11G11B10) and
    /// environment cube (`s_environment`, 256, R11G11B10), each made once. The game's are the same in every capture (Rome, Egypt,
    /// winter: to the last digit), whatever the lighting: the sky a cloudy blue-grey over a pale horizon, the environment the sky dome's
    /// shape (black below the horizon, a bright band at it, dimmer and warmer above). Where the engine takes them from (the sky system's
    /// defaults, fn 0x11583560) is not traced (DEVIATION): the editor fills them by elevation from RenderDoc's capture A (the faces'
    /// mean at each step of the direction's y; the clouds' variation around it, 10 - 30 %, and the sun's side left out). The fog reads
    /// the sky at the view ray clamped to the horizon (`battlefog`: the fog's colour is mostly it), so the black cube the battle's sky
    /// generation made of the campaign's lighting files (they have no sky) fogged the far land black.
    pub(crate) fn rome2_campaign_cubes(&mut self) -> (Option<ID3D11ShaderResourceView>, Option<ID3D11ShaderResourceView>) {
        // (the direction's y, colour), from straight down to straight up.
        const SKY: [(f32, [f32; 3]); 16] = [
            (-0.938, [27.0, 33.0, 28.0]),
            (-0.812, [27.0, 33.0, 28.0]),
            (-0.688, [25.88, 31.74, 26.97]),
            (-0.562, [19.56, 24.17, 21.22]),
            (-0.438, [12.51, 15.53, 14.88]),
            (-0.312, [8.02, 10.02, 10.83]),
            (-0.188, [5.37, 6.77, 8.45]),
            (-0.062, [4.17, 5.3, 7.37]),
            (0.062, [3.94, 5.0, 7.09]),
            (0.188, [3.59, 4.57, 6.39]),
            (0.312, [3.36, 4.25, 5.83]),
            (0.438, [3.29, 4.12, 5.53]),
            (0.562, [3.28, 4.07, 5.37]),
            (0.688, [3.27, 4.02, 5.24]),
            (0.812, [3.2, 3.93, 5.09]),
            (0.938, [3.09, 3.81, 4.93]),
        ];
        const ENVIRONMENT: [(f32, [f32; 3]); 16] = [
            (-1.0, [0.0, 0.0, 0.0]),
            (-0.025, [0.0, 0.0, 0.0]),
            (-0.01, [3.86, 4.87, 6.82]),
            (0.01, [3.86, 4.89, 6.84]),
            (0.035, [3.40, 4.20, 5.74]),
            (0.075, [2.49, 2.91, 3.75]),
            (0.125, [2.07, 2.34, 2.87]),
            (0.175, [1.90, 2.15, 2.58]),
            (0.25, [1.96, 2.23, 2.68]),
            (0.35, [2.13, 2.39, 2.80]),
            (0.45, [2.00, 2.10, 2.25]),
            (0.55, [1.52, 1.52, 1.51]),
            (0.65, [1.62, 1.60, 1.56]),
            (0.75, [1.62, 1.53, 1.41]),
            (0.85, [1.48, 1.32, 1.08]),
            (0.95, [1.89, 1.60, 1.21]),
        ];
        (self.profile_cube("rome2 campaign sky cube", &SKY, 128), self.profile_cube("rome2 campaign environment cube", &ENVIRONMENT, 128))
    }

    /// A cube whose texels are a colour by their direction's y alone (interpolated in `profile`, sorted by y), made once by its key.
    fn profile_cube(&mut self, key: &str, profile: &[(f32, [f32; 3])], n: usize) -> Option<ID3D11ShaderResourceView> {
        if let Some(srv) = self.sky.textures.get(key) {
            return srv.clone();
        }

        let colour = |y: f32| {
            let k = profile.iter().position(|p| p.0 >= y).unwrap_or(profile.len() - 1);
            if k == 0 {
                return profile[0].1;
            }

            let ((y0, a), (y1, b)) = (profile[k - 1], profile[k]);
            let t = ((y - y0) / (y1 - y0)).clamp(0.0, 1.0);
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
        };

        let faces: Vec<Vec<u8>> = (0..6)
            .map(|f| {
                let mut out = Vec::with_capacity(n * n * 16);
                for row in 0..n {
                    for col in 0..n {
                        let (u, v) = ((col as f32 + 0.5) / n as f32 * 2.0 - 1.0, (row as f32 + 0.5) / n as f32 * 2.0 - 1.0);
                        // The faces' directions in D3D's order (+x, -x, +y, -y, +z, -z; u right, v down).
                        let d = match f {
                            0 => [1.0, -v, -u],
                            1 => [-1.0, -v, u],
                            2 => [u, 1.0, v],
                            3 => [u, -1.0, -v],
                            4 => [u, -v, 1.0],
                            _ => [-u, -v, -1.0],
                        };
                        let y = d[1] / (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                        let c = colour(y);
                        for x in [c[0], c[1], c[2], 1.0f32] {
                            out.extend_from_slice(&x.to_le_bytes());
                        }
                    }
                }
                out
            })
            .collect();

        let td = D3D11_TEXTURE2D_DESC {
            Width: n as u32,
            Height: n as u32,
            MipLevels: 1,
            ArraySize: 6,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE as u32,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_TEXTURECUBE as u32,
        };
        let subs: Vec<InitData> = faces.iter().map(|f| InitData::new(f, (n * 16) as u32)).collect();
        let mut sd =
            D3D11_SHADER_RESOURCE_VIEW_DESC { Format: td.Format, ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBE, ..Default::default() };
        sd.Anonymous.TextureCube.MipLevels = 1;
        let srv = self.dev.create_texture_2d(&td, Some(&subs)).and_then(|tex| self.dev.create_shader_resource_view(&tex, Some(&sd))).ok();
        self.sky.textures.insert(key.to_owned(), srv.clone());
        srv
    }

    /// A sky texture (cloud maps, the lens flare sprites), cached; `None` (reported once) when it can't be loaded.
    /// What the shaders' `s_sky` samples: the sky cube; on a campaign map the engine's default white cube (RenderDoc, camp_attila
    /// 2026-11-16: a 1 x 1 white cube in the fog, the shroud plane and the rivers; the campaign has no sky dome).
    pub(crate) fn sky_srv(&self) -> Option<ID3D11ShaderResourceView> {
        match &self.campaign_cubes {
            Some((sky, _)) => sky.clone(),
            None => self.sky.cube.srv.clone(),
        }
    }

    /// The environment as Three Kingdoms' lit shaders read it (the light, the sea, the rivers): sets the constants that say so (the caller
    /// uploads them) and gives `t_environment_array`. The probe of the scene (probe_3k.rs) alone at weight 1, as in the game's battle; no
    /// environment (count 0) until it is drawn. No spherical harmonics yet (the game has them on): the ambient cube lights instead.
    pub(crate) fn set_environment_3k(&mut self) -> Option<ID3D11ShaderResourceView> {
        let probe = self.tk_probe.array();
        self.cbs.set_f("environment_PS", "g_environment_count", &[if probe.is_some() { 1.0 } else { 0.0 }]);
        let mut weights = [0.0f32; 29];
        weights[0] = 1.0;
        self.cbs.set_f("environment_PS", "g_environment_weights", &weights);
        self.cbs.set_f("environment_PS", "g_environment_indices", &[0.0; 29]);
        self.cbs.set_i("lighting_VS_PS", "g_use_spherical_harmonics", 0);
        self.cbs.set_i("lighting_VS_PS", "g_use_spherical_harmonics_array", 0);
        // At a count of 0 the slot still wants a cube array: the environment cube's, else the sky cube's.
        let cube = if self.env.valid { &self.env.cube } else { &self.sky.cube };
        probe.or_else(|| cube.array_srv.clone())
    }

    /// What the shaders' `s_environment` samples: the environment cube (the sky cube until it is made); on a campaign map its
    /// `display/skybox/cubemap.dds` (fns 0x10afd250, 0x1178b6d0: slot 0 of the scene's sky holder; RenderDoc: a 512 RGBA16F cube in the
    /// lighting, the water, SSR and the effects).
    pub(crate) fn env_srv(&self) -> Option<ID3D11ShaderResourceView> {
        match &self.campaign_cubes {
            Some((_, env)) => env.clone(),
            None if self.env.valid => self.env.cube.srv.clone(),
            None => self.sky.cube.srv.clone(),
        }
    }

    pub(crate) fn sky_texture(&mut self, path: &str, srgb: bool) -> Option<ID3D11ShaderResourceView> {
        let key = format!("{path}{}", if srgb { "|srgb" } else { "|unorm" });
        if let Some(srv) = self.sky.textures.get(&key) {
            return srv.clone();
        }

        // s_diffuse_cloud_maps_0/1: the sRGB-read flag is set (sampler +0x3c).
        let srv = match self.files.read(path).and_then(|bytes| load_dds(&self.dev, &bytes, srgb).map_err(|error| error.to_string())) {
            Ok(texture) => texture.srv,
            Err(error) => {
                self.error(format!("{path}: {error}"));
                None
            }
        };

        self.sky.textures.insert(key, srv.clone());
        srv
    }

    pub(crate) fn pass_clouds(&mut self, env: &EnvironmentParams) {
        let vs = self.shader(CLOUD_VS);
        let ps = self.shader(CLOUD_PS);
        let (Some(vs), Some(ps)) = (vs, ps) else { return };
        if !self.settings.clouds {
            return;
        }

        self.cloud_layer.planes.resize_with(env.cloud_planes.len(), Default::default);

        // The far plane first.
        let mut order = vec![];
        for (i, plane) in env.cloud_planes.iter().enumerate() {
            if plane.far_plane {
                order.insert(0, i);
            } else {
                order.push(i);
            }
        }

        let el = [
            element(c"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, false),
            element(c"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 8, false),
            element(c"TEXCOORD", 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0, true),
            element(c"TEXCOORD", 2, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 16, true),
            element(c"TEXCOORD", 3, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 32, true),
            element(c"TEXCOORD", 4, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 48, true),
            element(c"TEXCOORD", 5, DXGI_FORMAT_R32G32_FLOAT, 1, 64, true),
        ];

        let Some(layout) = self.layout(&vs, "clouds", &el) else { return };
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_sky.as_ref(), 0);
        self.ctx.set_blend_state(self.states.bs_alpha.as_ref());
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());

        let to_sun = env.to_sun();
        for i in order {
            let p = &env.cloud_planes[i];

            // Regenerated when anything that affects spawning changes (the numbers as C's %f writes them, as the C++ editor compared them).
            let mut sig = format!(
                "{}|{}|{:.6}|{:.6}|{:.6}|{}",
                self.settings.cloud_seed,
                p.grid_size,
                p.density,
                p.height_variation,
                p.rotation,
                i32::from(p.far_plane)
            );
            for c in &p.clouds {
                sig += &format!("|{}{:.6}", i32::from(c.this_cloud_only), c.probability);
                for e in &c.elements {
                    sig += &format!(
                        ";{}{:.6}{:.6}{:.6}{:.6}{}{}{}",
                        i32::from(e.enabled),
                        e.scale,
                        e.offset[0],
                        e.offset[1],
                        e.offset[2],
                        e.texture_index,
                        e.texture_row,
                        e.texture_column
                    );
                }
            }

            let mut dirty = false;
            let g = &mut self.cloud_layer.planes[i];
            if sig != g.signature {
                g.signature = sig;
                g.field.reset(p, self.settings.cloud_seed.wrapping_mul(7919).wrapping_add(i as u32));
                dirty = true;
            }

            if p.velocity * 0.1 > 0.001 && self.cloud_layer.dt > 0.0 {
                g.field.update(p, self.cloud_layer.dt);
                dirty = true;
            }

            if dirty {
                let inst = g.field.instances();
                g.count = inst.len() as u32;
                if g.count > g.capacity || g.instances.is_none() {
                    g.capacity = (g.count + 256).max(1024);
                    g.instances = dynamic_buffer(&self.dev, g.capacity as usize * 72, D3D11_BIND_VERTEX_BUFFER);
                }

                let bytes = inst
                    .iter()
                    .flat_map(|c| c.t1.iter().chain(&c.t2).chain(&c.t3).chain(&c.t4).chain(&c.t5).flat_map(|f| f.to_le_bytes()))
                    .collect::<Vec<_>>();
                if g.count > 0
                    && let Some(buffer) = &g.instances
                    && let Ok(mut ms) = self.ctx.map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0)
                {
                    ms.write(0, &bytes);
                }
            }

            let (count, instances) = (self.cloud_layer.planes[i].count, self.cloud_layer.planes[i].instances.clone());
            if count == 0 || instances.is_none() {
                continue;
            }

            // cloud_plane_VS / cloud_plane_PS as the game fills them (memory dump): the colours raw except the shadow colour (pow 2.2).
            // Verified (fn 0x191e430): g_horizon_alpha_start / end = the file's value * 0.1 + 0.9.
            let alignment = self.wind.alignment();
            let cbs = &mut self.cbs;

            // fn 0x191e430 (unused by the shader).
            cbs.set_f("cloud_plane_VS", "g_wind_alignment", &[alignment]);
            cbs.set_f("cloud_plane_VS", "g_cloud_shadow_gradient", &[p.shadow_gradient]);
            cbs.set_f("cloud_plane_VS", "g_height_scale", &[p.height_scale]);
            cbs.set_f("cloud_plane_PS", "g_sun_direction", &[to_sun.x, to_sun.y, to_sun.z]);
            cbs.set_f("cloud_plane_PS", "g_sun_transmitted_colour", &p.transmitted);
            cbs.set_f("cloud_plane_PS", "g_sun_reflected_colour", &p.reflected);
            cbs.set_f("cloud_plane_PS", "g_transmit_falloff", &[p.transmit_falloff]);
            cbs.set_f("cloud_plane_PS", "g_flatten_factor", &[p.flatten]);
            let sh = colour_to_linear(Float3::new(p.shadow[0], p.shadow[1], p.shadow[2]));
            cbs.set_f("cloud_plane_PS", "g_cloud_shadow_colour", &[sh.x, sh.y, sh.z]);
            cbs.set_f("cloud_plane_PS", "g_cloud_shadow_falloff", &[p.shadow_falloff]);
            cbs.set_f("cloud_plane_PS", "g_horizon_alpha_start", &[p.horizon_alpha_start * 0.1 + 0.9]);
            cbs.set_f("cloud_plane_PS", "g_horizon_alpha_end", &[p.horizon_alpha_end * 0.1 + 0.9]);
            self.upload();
            self.bind(&vs);
            self.bind(&ps);
            let (map0, map1) = (self.sky_texture(&cloud_texture(p, 0), true), self.sky_texture(&cloud_texture(p, 1), true));
            bind_srv(&self.ctx, &ps, "s_diffuse_cloud_maps_0", map0.as_ref());
            bind_srv(&self.ctx, &ps, "s_diffuse_cloud_maps_1", map1.as_ref());

            // The cloud maps: linear wrap.
            ps_samplers(&self.ctx, &ps, &self.states.s_wrap_linear);
            self.ctx.set_vertex_buffers(0, &[self.res.cloud_quad_vb.clone(), instances], &[16, 72], &[0, 0]);
            self.ctx.set_index_buffer(self.res.cloud_quad_ib.as_ref(), DXGI_FORMAT_R16_UINT, 0);
            let n = super::shared::CLOUD_GRID as u32;
            self.ctx.draw_indexed_instanced(n * n * 6, count, 0, 0, 0);
        }

        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
    }
}

/// WCE's own stand-in for 3K's `rigid_skydome_01` `ps_skybox`: the environment prefab's panorama on the sky box, by the view direction
/// as the dome's UVs lay it (`skyboxes/skydome_base.rigid_model_v2`: u = 0.5 + azimuth / 2 pi, v = 1 - |elevation| / (pi / 2), the
/// lower half the upper's mirror), times a scale. Not the game's shader: no clouds, fog gradient or sky cube blend yet.
const TK_SKY_HLSL: &str = r#"
cbuffer wce_tk_sky : register(b0) { float4 view0; float4 view1; float4 view2; float4 proj0; float4 proj1; float4 proj2; float4 proj3; float4 params; };
struct VsOut { float4 pos : SV_Position; float3 dir : TEXCOORD0; };
VsOut vs_main(float3 p : POSITION) {
    VsOut o;
    float3 v = float3(dot(view0.xyz, p), dot(view1.xyz, p), dot(view2.xyz, p));
    float4 c = float4(dot(proj0, float4(v, 1)), dot(proj1, float4(v, 1)), dot(proj2, float4(v, 1)), dot(proj3, float4(v, 1)));
    o.pos = c.xyww;
    o.dir = p;
    return o;
}
Texture2D panorama : register(t0);
SamplerState wrap : register(s0);
static const float PI = 3.14159265;
float4 ps_main(VsOut i) : SV_Target {
    float3 d = normalize(i.dir);
    float u = 0.5 + atan2(d.z, d.x) / (2 * PI);
    float v = 1 - abs(asin(clamp(d.y, -1, 1))) / (PI / 2);
    return float4(panorama.SampleLevel(wrap, float2(u, v), 0).rgb * params.x, 1);
}
"#;

impl Renderer {
    /// Three Kingdoms' sky: an environment with a prefab and no sky dome (its release files) gets the prefab's panorama
    /// (`TK_SKY_HLSL`). False when this is not such an environment or something is missing (the dome pass draws then).
    pub(crate) fn pass_tk_sky(&mut self, env: &EnvironmentParams, view_m: &Float4x4, proj: &Float4x4) -> bool {
        let Some(tk) = env.three_kingdoms.as_ref().filter(|tk| !tk.render_skydome && !tk.prefab.is_empty()) else { return false };
        if self.tk_sky.as_ref().map(|(p, _)| p) != Some(&tk.prefab) {
            let files = self.files.clone();
            let read = move |p: &str| files.read(p).ok();
            let texture = crate::sky_prefab::panorama(&read, &tk.prefab);
            if texture.is_none() {
                self.error(format!("sky {}: no panorama found", tk.prefab));
            }
            self.tk_sky = Some((tk.prefab.clone(), texture));
        }
        let Some(path) = self.tk_sky.as_ref().and_then(|(_, t)| t.clone()) else { return false };
        let Some(srv) = self.sky_texture(&path, true) else { return false };
        let vs = self.own_shader("wce_tk_sky_vs", TK_SKY_HLSL, "vs_main", "vs_5_0");
        let ps = self.own_shader("wce_tk_sky_ps", TK_SKY_HLSL, "ps_main", "ps_5_0");
        let (Some(vs), Some(ps)) = (vs, ps) else { return false };
        let Some(layout) = self.layout(&vs, "pos3", &sky_layout()) else { return false };
        let row = |m: &Float4x4, r: usize| [m.m[r][0], m.m[r][1], m.m[r][2], m.m[r][3]];
        for (name, r) in [("view0", 0), ("view1", 1), ("view2", 2)] {
            let mut v = row(view_m, r);
            v[3] = 0.0;
            self.cbs.set_f("wce_tk_sky", name, &v);
        }
        for (name, r) in [("proj0", 0), ("proj1", 1), ("proj2", 2), ("proj3", 3)] {
            self.cbs.set_f("wce_tk_sky", name, &row(proj, r));
        }
        self.cbs.set_f("wce_tk_sky", "params", &[TK_SKY_SCALE, 0.0, 0.0, 0.0]);
        self.upload();
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_sky.as_ref(), 0);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_vertex_buffers(0, std::slice::from_ref(&self.res.cube_vb), &[12], &[0]);
        self.ctx.set_index_buffer(self.res.cube_ib.as_ref(), DXGI_FORMAT_R16_UINT, 0);
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.bind(&vs);
        self.bind(&ps);
        bind_srv(&self.ctx, &ps, "panorama", Some(&srv));
        bind_sampler(&self.ctx, &ps, "wrap", self.states.s_wrap_linear.as_ref());
        self.ctx.draw_indexed(36, 0, 0);
        true
    }
}

/// The panorama's scale into the HDR scene (`pass_tk_sky`; ASSUMPTION, fitted by eye to the game's capture's sky).
const TK_SKY_SCALE: f32 = 1.0;
