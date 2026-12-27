//! Three Kingdoms' battle terrain pass (docs/re/three_kingdoms_renderer.md, "The battle tile terrain pass"), with the game's own
//! shaders: the battle's texture arrays (one slice per `TkArray` slice), the surface (`vs41_geom_new`; an own z / w pixel shader, then
//! `ps_depth` into `viewz`: the ray distance), the blend boxes (`vs40_blend` + `ps40_blend8_battle`, the game's instance row) into the
//! terrain buffers and the resolve (`vs40_terrain_to_gbuffer` + `ps40_terrain_to_gbuffer_battle_ss`) into the G-buffer. A terrain
//! without a 3K material is drawn as a plain ground (`PLAIN_PS`). A brush stroke is seen as it is made (`TerrainMaterial::blend_id`
//! moves on). Neutral yet: the far maps and the derivatives.

use std::sync::Arc;

use wce_scene::render_scene::{Entity, Payload, TerrainImage, TerrainMaterial, TkArray, TkGround};

use super::terrain::rotation_index;
use super::terrain_custom::CustomDraw;
use super::*;
use crate::shader_lib::bind_srv;
use crate::texture::{Texture, grow_dds_array, load_dds, load_dds_array, make_rgba_texture};

/// The game's battle terrain geometry (a RenderDoc capture).
const GEOM_VS: &str = "dx11_rigidterrain.hlsl_sm_5_0__vs_vs41_geom_new";
/// Its depth: o0.x the distance from the camera along the pixel's ray (what the blend's `t_depth_r32f_texture` is), o1 the far maps'
/// uv derivatives.
const DEPTH_PS: &str = "dx11_rigidterrain.hlsl_sm_5_0__ps_ps_depth";
/// The terrain into a shadow cascade: `geom_new`'s inputs and constants.
pub(crate) const SHADOW_VS: &str = "dx11_rigidterrain.hlsl_sm_5_0__vs_vs41_shadow_new";

/// The blend boxes: a unit cube per tile, its instance row the tile's slices, box and blend parameter rows.
const BLEND_VS: &str = "dx11_rigidterrain.hlsl_sm_5_0__vs_vs40_blend";
const BLEND_PS: &str = "dx11_rigidterrain.hlsl_sm_5_0__ps_ps40_blend8_battle";
/// The resolve: the terrain buffers into the G-buffer, a full-screen quad.
const RESOLVE_VS: &str = "dx11_rigidterrain.hlsl_sm_5_0__vs_vs40_terrain_to_gbuffer";
const RESOLVE_PS: &str = "dx11_rigidterrain.hlsl_sm_5_0__ps_ps40_terrain_to_gbuffer_battle_ss";

/// The blend's instance row as the game's (100 bytes): TEXCOORD0 / 1 the eight slices, 2 / 3 the box's min / max, 4 the tile's turn
/// (`rotation_index`), a number the shader doesn't read, and 1 for the textures' near repeat (0: the far one), 5 / 6 the eight blend
/// parameter rows.
const ROW_FLOATS: usize = 25;

/// The G-buffer's z / w channel for the 3K surface (WCE's lighting reads it; 3K's `ps_depth` does not write it): the editor's own.
pub(crate) const ZW_PS: &str = "float4 main(float4 pos : SV_Position) : SV_Target0 { return pos.z; }";

/// A terrain without a 3K material (a synthetic or Attila-made terrain in a 3K scene: the editor's sample hill, a terrain whose tile has no
/// 3K ground): a plain ground in 3K's G-buffer packing, from `vs41_geom_new`'s world position (TEXCOORD0). o0 the spherical normal as 3K's
/// G-buffer shaders encode it (`rigidbranch_v3 ps40_gbuffer`: r = (n.z, n.x, n.y); x = (pi - acos r.z) / pi, y = (atan2(r.y, r.x) + pi)
/// / 2 pi), o1 a neutral albedo, o2 the material as the game's ground writes it (a RenderDoc capture: (0, 0.74, 0.93, 0)), o3 z / w.
const PLAIN_PS: &str = r"
struct Out { float4 n : SV_Target0; float4 albedo : SV_Target1; float4 material : SV_Target2; float zw : SV_Target3; };
Out main(float4 pos : SV_Position, float4 world : TEXCOORD0)
{
    float3 n = normalize(cross(ddy(world.xyz), ddx(world.xyz)));
    if (n.y < 0.0) n = -n;
    float3 r = float3(n.z, n.x, n.y);
    Out o;
    o.n = float4(saturate((3.14159265 - acos(clamp(r.z, -1.0, 1.0))) / 3.14159265), saturate((atan2(r.y, r.x) + 3.14159265) / 6.2831853), 0.0, 0.0);
    o.albedo = float4(0.18, 0.15, 0.11, 1.0);
    o.material = float4(0.0, 0.74, 0.93, 0.0);
    o.zw = pos.z;
    return o;
}
";

/// The 3K pass's GPU state: the arrays of the array snapshot they were made from.
#[derive(Default)]
pub(crate) struct TkState {
    pub(crate) array_id: u64,
    pub(crate) colour: Texture,
    pub(crate) normal: Texture,

    /// The files their slices were made from.
    slices: Vec<(String, String)>,

    /// The newest array's rows: `g_blend_pixel_scale_array`'s (metres), then `g_near_and_mid_distance_params`'.
    rows: Vec<[f32; 8]>,

    /// Per material id its own maps.
    maps: std::collections::HashMap<u64, TkMaps>,
    inst_vb: Option<ID3D11Buffer>,
    inst_rows: usize,
    quad_vb: Option<ID3D11Buffer>,

    /// The mid-distance detail maps by pack path.
    details: std::collections::HashMap<String, Texture>,

    /// Neutral maps: white, mid grey, a flat normal (.a = x, .g = z at 0.5).
    neutral: Option<[Texture; 3]>,
}

/// A material's own maps (one it doesn't have: empty, the neutral map is bound).
#[derive(Default)]
struct TkMaps {
    /// blend0 / blend1, and the `TerrainMaterial::blend_id` they were made for: a paint stroke moves it on.
    blend: [Texture; 2],
    blend_id: u64,

    /// The normal map, and what it was made for: 0 for the tile's file, else the `TerrainMaterial::normal_id` of the material's own
    /// normals (heights that were edited, a tile without the file).
    normal: Texture,
    normal_id: u64,

    /// The overlay colour, and how much of the tile's ground shows where (red): the game's fade over the tile's border.
    overlay: Texture,
    alpha: Texture,
}

impl TkMaps {
    fn new(dev: &ID3D11Device, m: &TerrainMaterial, g: &TkGround) -> Self {
        Self {
            blend: [&g.blend0, &g.blend1].map(|img| image_texture(dev, img)),
            blend_id: m.blend_id,
            normal: normal_texture(dev, m, g),
            normal_id: normal_id(m, g),
            overlay: dds_texture(dev, g.overlay_dds.as_ref(), true),
            alpha: image_texture(dev, &m.alpha),
        }
    }

    /// The maps a stroke changed since, made again.
    fn follow(&mut self, dev: &ID3D11Device, m: &TerrainMaterial, g: &TkGround) {
        if self.blend_id != m.blend_id {
            self.blend = [&g.blend0, &g.blend1].map(|img| image_texture(dev, img));
            self.blend_id = m.blend_id;
        }

        if self.normal_id != normal_id(m, g) {
            self.normal = normal_texture(dev, m, g);
            self.normal_id = normal_id(m, g);
        }
    }
}

fn normal_id(m: &TerrainMaterial, g: &TkGround) -> u64 {
    if g.normal_dds.is_some() { 0 } else { m.normal_id }
}

fn normal_texture(dev: &ID3D11Device, m: &TerrainMaterial, g: &TkGround) -> Texture {
    if g.normal_dds.is_some() { dds_texture(dev, g.normal_dds.as_ref(), false) } else { image_texture(dev, &m.normal) }
}

fn image_texture(dev: &ID3D11Device, img: &TerrainImage) -> Texture {
    img.rgba.as_ref().map(|px| make_rgba_texture(dev, img.w, img.h, px, false)).unwrap_or_default()
}

fn dds_texture(dev: &ID3D11Device, dds: Option<&Arc<Vec<u8>>>, srgb: bool) -> Texture {
    dds.and_then(|b| load_dds(dev, b, srgb).ok()).unwrap_or_default()
}

impl TkState {
    /// Lets the maps go of the materials none of `ents` has (a tile's other look, climate or season is another material).
    pub(crate) fn keep_maps(&mut self, ents: &[&Entity]) {
        let used: std::collections::HashSet<u64> = ents
            .iter()
            .filter_map(|e| match &e.payload {
                Payload::Terrain(t) => t.material.as_ref().map(|m| m.id),
                _ => None,
            })
            .collect();
        self.maps.retain(|id, _| used.contains(id));
    }
}

impl Renderer {
    /// The terrains of a 3K scene: those with a 3K material as the battle terrain (see the module), the others as a plain ground.
    pub(crate) fn draw_terrain_3k(&mut self, all: &[&Entity]) {
        let tk = |e: &&Entity| matches!(&e.payload, Payload::Terrain(t) if t.material.as_ref().is_some_and(|m| m.three_kingdoms.is_some()));
        let (battle, plain): (Vec<&Entity>, Vec<&Entity>) = all.iter().copied().partition(tk);
        // The terrain buffers and the ray distance start empty each frame (the blend adds into them).
        if let Some(rtv) = &self.terrain.viewz.rtv {
            self.ctx.clear_render_target_view(rtv, [0.0; 4]);
        }
        for a in self.terrain.acc.iter().filter_map(|a| a.rtv.as_ref()) {
            self.ctx.clear_render_target_view(a, [0.0; 4]);
        }

        if !plain.is_empty() {
            self.draw_tk_plain(&plain);
        }

        let ents = battle.as_slice();
        let newest = ents
            .iter()
            .filter_map(|e| match &e.payload {
                Payload::Terrain(t) => t.material.as_ref().and_then(|m| m.three_kingdoms.as_ref()).map(|g| g.array.clone()),
                _ => None,
            })
            .max_by_key(|a| a.id);
        let Some(array) = newest else { return };
        if array.id != self.terrain.tk.array_id {
            self.make_tk_arrays(&array);
        }

        self.draw_tk_surface(ents);
        self.draw_tk_blend(ents);
        self.draw_tk_resolve();
    }

    /// The blend boxes into the terrain buffers (`terrain.acc`): additive, where the surface marked the stencil (the game's: blend One /
    /// One on every target, depth off, stencil not-equal 0; a RenderDoc capture).
    fn draw_tk_blend(&mut self, ents: &[&Entity]) {
        let (Some(vs), Some(ps)) = (self.shader(BLEND_VS), self.shader(BLEND_PS)) else { return };
        let el = [
            element(c"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0, false),
            element(c"TEXCOORD", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0, true),
            element(c"TEXCOORD", 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 16, true),
            element(c"TEXCOORD", 2, DXGI_FORMAT_R32G32B32_FLOAT, 1, 32, true),
            element(c"TEXCOORD", 3, DXGI_FORMAT_R32G32B32_FLOAT, 1, 44, true),
            element(c"TEXCOORD", 4, DXGI_FORMAT_R32G32B32_FLOAT, 1, 56, true),
            element(c"TEXCOORD", 5, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 68, true),
            element(c"TEXCOORD", 6, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 84, true),
        ];
        let Some(il) = self.layout(&vs, "tk_terrain_box", &el) else { return };
        if self.terrain.tk.neutral.is_none() {
            self.terrain.tk.neutral = Some([
                make_rgba_texture(&self.dev, 1, 1, &[255; 4], false),
                make_rgba_texture(&self.dev, 1, 1, &[128, 128, 128, 255], false),
                make_rgba_texture(&self.dev, 1, 1, &[128, 128, 255, 128], false),
            ]);
        }

        // The rows, and each one's blend maps.
        let mut rows: Vec<f32> = vec![];
        let mut draws: Vec<u64> = vec![];
        let mut detail: Option<(String, String)> = None;
        for e in ents {
            let Payload::Terrain(t) = &e.payload else { continue };
            let Some(m) = &t.material else { continue };
            let Some(g) = &m.three_kingdoms else { continue };
            let dev = &self.dev;
            self.terrain.tk.maps.entry(m.id).or_insert_with(|| TkMaps::new(dev, m, g)).follow(dev, m, g);

            // The box in the world: the material's rectangle through the entity's matrix (a turn about y, a translation), any height.
            let w = &e.world.m;
            let corner = |x: f64, z: f64| {
                let (x, z) = (x as f32, z as f32);
                (w[0][0] * x + w[0][2] * z + w[0][3], w[2][0] * x + w[2][2] * z + w[2][3])
            };
            let pts = [corner(m.x0, m.z0), corner(m.x1, m.z0), corner(m.x0, m.z1), corner(m.x1, m.z1)];
            let (lo, hi) = pts.iter().fold(((f32::MAX, f32::MAX), (f32::MIN, f32::MIN)), |(lo, hi), p| {
                ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1)))
            });
            rows.extend_from_slice(&g.slices.map(|v| v as f32));
            // Its height: the material's (around the ground's own heights) through the matrix's y, lifted by the LF under it as the vertex
            // shader lifts the ground, with a margin: outside its box the ground gets no blend (black). Not without bounds: a box that
            // reaches past the far plane is clipped away.
            let (lf_lo, lf_hi) = t.lf.as_ref().map_or((0.0, 0.0), |lf| lf.range(lo.0, lo.1, hi.0, hi.1));
            let (y0, y1) = (w[1][1] * m.y0 as f32 + w[1][3], w[1][1] * m.y1 as f32 + w[1][3]);
            let (y0, y1) = (y0.min(y1) + lf_lo - 50.0, y0.max(y1) + lf_hi + 50.0);
            // In the frame the shaders draw in (as WCE's own boxes, `gather_boxes`): the world less the camera's origin, in its units.
            let (o, u) = (self.camera.origin, self.camera.units);
            rows.extend_from_slice(&[
                (lo.0 - o.x) * u,
                (y0 - o.y) * u,
                (lo.1 - o.z) * u,
                (hi.0 - o.x) * u,
                (y1 - o.y) * u,
                (hi.1 - o.z) * u,
                rotation_index(&e.world),
                3.0,
                1.0,
            ]);
            rows.extend_from_slice(&g.params.map(|v| v as f32));
            draws.push(m.id);
            if detail.is_none() && !g.detail_colour.is_empty() {
                detail = Some((g.detail_colour.clone(), g.detail_normal.clone()));
            }
        }

        // The climate's mid-distance detail maps (the first tile's: one climate a battle), once each.
        let detail = detail.unwrap_or_default();
        for (path, srgb) in [(&detail.0, true), (&detail.1, false)] {
            if !path.is_empty() && !self.terrain.tk.details.contains_key(path) {
                let tex = self.files.read(path).ok().and_then(|b| load_dds(&self.dev, &b, srgb).ok()).unwrap_or_default();
                self.terrain.tk.details.insert(path.clone(), tex);
            }
        }

        if draws.is_empty() {
            return;
        }

        if draws.len() > self.terrain.tk.inst_rows {
            let n = draws.len().next_power_of_two().max(64);
            self.terrain.tk.inst_vb = dynamic_buffer(&self.dev, n * ROW_FLOATS * 4, D3D11_BIND_VERTEX_BUFFER);
            self.terrain.tk.inst_rows = if self.terrain.tk.inst_vb.is_some() { n } else { 0 };
        }
        let Some(inst_vb) = self.terrain.tk.inst_vb.clone() else { return };
        if !self.ctx.map(&inst_vb, 0, D3D11_MAP_WRITE_DISCARD, 0).is_ok_and(|mut ms| ms.write(0, &rows)) {
            return;
        }

        // The constants: the game's values for a battle (a RenderDoc capture), the far maps off; the rows' repeats in metres (the
        // frame's units). `g_near_and_mid_distance_params` mixes in the mid-distance detail map: at zero the ground is about twice as
        // bright as the game's.
        let array: Vec<f32> = self.terrain.tk.rows.iter().flat_map(|r| [r[0], r[1], r[2], r[3]]).collect();
        let near_mid: Vec<f32> = self.terrain.tk.rows.iter().flat_map(|r| [r[4], r[5], r[6], r[7]]).collect();
        let cbs = &mut self.cbs;
        cbs.set_f("ps_height_map_cb", "g_mid_distance_details", &[51.2, 194.56, 3.0, 2.0]);
        cbs.set_f("ps_height_map_cb", "g_near_distance_details", &[0.0; 4]);
        cbs.set_f("ps_height_map_cb", "g_mid_distance_normal_strength", &[1.0]);
        cbs.set_f("ps_height_map_cb", "g_near_distance_normal_strength", &[0.0]);
        cbs.set_f("ps_height_map_cb", "g_mid_distance_slope", &[0.8, 0.0]);
        cbs.set_f("ps_height_map_cb", "g_normal_scales", &[0.5, 1.0, 1.0]);
        cbs.set_f("ps_height_map_cb", "g_far_tile_distance", &[1.0e9]);
        cbs.set_f("ps_height_map_cb", "g_far_blend_range", &[1.0e9, 2.0e9]);
        cbs.set_f("ps_texture_array_cb", "g_sea_texture_index", &[0.0, 0.0]);
        if !array.is_empty() {
            cbs.set_f("ps_texture_array_cb", "g_blend_pixel_scale_array", &array);
            cbs.set_f("ps_texture_array_cb", "g_near_and_mid_distance_params", &near_mid);
        }

        // The LF's normals under the tile (its map context's LF; none: flat). ps40_blend8_battle (disassembly 60 - 74) reads them at
        // uv = (xz - g_xz_offset) / g_world_dimensions + g_lf_uv_offset, v flipped, .w = x and .y = -z (* 2 - 1): WCE's LF normal image
        // at uv = (x, -z) / its normal_world, wrapping, in the shaders' frame ((world - origin) * units).
        let lf = ents
            .iter()
            .find_map(|e| match &e.payload {
                Payload::Terrain(t) => t.lf.clone(),
                _ => None,
            })
            .filter(|lf| lf.normal.w > 0);
        let lf_normal = lf.as_ref().and_then(|lf| self.terrain.lf.get(&lf.id)).and_then(|l| l.normal.srv.clone());
        if let (Some(lf), Some(_)) = (&lf, &lf_normal) {
            let (o, u) = (self.camera.origin, self.camera.units);
            let cbs = &mut self.cbs;
            cbs.set_f("vs_height_map_cb", "g_world_dimensions", &[lf.normal_world[0] * u, lf.normal_world[1] * u]);
            cbs.set_f("vs_height_map_cb", "g_lf_uv_offset", &[0.0]);
            cbs.set_f("ps_height_map_cb", "g_xz_offset", &[-o.x * u, -o.z * u]);
        }

        self.upload();
        self.bind(&vs);
        self.bind(&ps);

        let acc = self.terrain.acc.iter().map(|a| a.rtv.clone()).collect::<Vec<_>>();
        self.ctx.set_render_targets(&acc, self.gbuffer.dsv.as_ref());
        self.ctx.set_depth_stencil_state(self.terrain.ds_stencil.as_ref(), 2);
        self.ctx.set_blend_state(self.terrain.bs_add.as_ref());
        self.ctx.set_rasterizer_state(self.terrain.rs_front_cull.as_ref());
        self.ctx.set_input_layout(Some(&il));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.ctx.set_vertex_buffers(0, &[self.terrain.box_vb.clone(), Some(inst_vb)], &[12, (ROW_FLOATS * 4) as u32], &[0, 0]);
        self.ctx.set_index_buffer(self.terrain.box_ib.as_ref(), DXGI_FORMAT_R16_UINT, 0);

        let ctx = &self.ctx;
        let tk = &self.terrain.tk;
        let Some([white, grey, flat]) = &tk.neutral else { return };
        ps_samplers(ctx, &ps, &self.states.s_wrap_aniso);
        bind_srv(ctx, &ps, "t_base_colour_array", tk.colour.srv.as_ref());
        bind_srv(ctx, &ps, "t_normal_roughness_occlusion_array", tk.normal.srv.as_ref());
        bind_srv(ctx, &ps, "t_depth_r32f_texture", self.terrain.viewz.srv.as_ref());
        bind_srv(ctx, &ps, "t_lf_normal_map", lf_normal.as_ref().or(flat.srv.as_ref()));
        let detail_map = |p: &String, neutral: &Texture| tk.details.get(p).and_then(|t| t.srv.clone()).or_else(|| neutral.srv.clone());
        bind_srv(ctx, &ps, "t_mid_distance_detail_map_colour", detail_map(&detail.0, grey).as_ref());
        bind_srv(ctx, &ps, "t_mid_distance_normal_roughness_occlusion", detail_map(&detail.1, flat).as_ref());
        bind_srv(ctx, &ps, "t_derivatives_map", grey.srv.as_ref());
        for (k, id) in draws.iter().enumerate() {
            let Some(maps) = tk.maps.get(id) else { continue };
            bind_srv(ctx, &ps, "t_blend0_map", maps.blend[0].srv.as_ref());
            bind_srv(ctx, &ps, "t_blend1_map", maps.blend[1].srv.as_ref());
            bind_srv(ctx, &ps, "t_normal_map", maps.normal.srv.as_ref().or(flat.srv.as_ref()));
            bind_srv(ctx, &ps, "t_overlay_color_map", maps.overlay.srv.as_ref().or(grey.srv.as_ref()));
            // The game's weight of the tile where its border overlaps a neighbour's; the resolve divides by the weights' sum.
            bind_srv(ctx, &ps, "t_alpha_map", maps.alpha.srv.as_ref().or(white.srv.as_ref()));
            ctx.draw_indexed_instanced(36, 1, 0, 0, k as u32);
        }

        null_ps_srvs(ctx, 16);
        // The resolve reads no LF normal: its offset back.
        self.cbs.set_f("ps_height_map_cb", "g_xz_offset", &[0.0, 0.0]);
    }

    /// The resolve: the terrain buffers into the G-buffer where the surface marked the stencil (as WCE's step 3).
    fn draw_tk_resolve(&mut self) {
        let (Some(vs), Some(ps)) = (self.shader(RESOLVE_VS), self.shader(RESOLVE_PS)) else { return };
        let el = [
            element(c"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0, false),
            element(c"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 12, false),
            element(c"COLOR", 0, DXGI_FORMAT_B8G8R8A8_UNORM, 0, 20, false),
        ];
        let Some(il) = self.layout(&vs, "tk_terrain_resolve", &el) else { return };
        if self.terrain.tk.quad_vb.is_none() {
            // A strip over the screen: x y z, u v, a white colour.
            let mut bytes = vec![];
            for (x, y, u, v) in [(-1.0f32, -1.0f32, 0.0f32, 1.0f32), (-1.0, 1.0, 0.0, 0.0), (1.0, -1.0, 1.0, 1.0), (1.0, 1.0, 1.0, 0.0)] {
                for f in [x, y, 0.0, u, v] {
                    bytes.extend_from_slice(&f.to_le_bytes());
                }
                bytes.extend_from_slice(&[255; 4]);
            }
            self.terrain.tk.quad_vb = immutable_buffer(&self.dev, &bytes, D3D11_BIND_VERTEX_BUFFER);
        }

        self.cbs.set_f("ps_height_map_cb", "g_tile_aabb", &[0.0, 0.0, 1.0, 1.0]);
        self.upload();
        self.bind(&vs);
        self.bind(&ps);
        let rtvs = self.gbuffer.scene_rtvs();
        self.ctx.set_render_targets(&rtvs, self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.terrain.ds_resolve.as_ref(), 2);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_input_layout(Some(&il));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        self.ctx.set_vertex_buffers(0, std::slice::from_ref(&self.terrain.tk.quad_vb), &[24], &[0]);
        let ctx = &self.ctx;
        let Some([_, grey, flat]) = &self.terrain.tk.neutral else { return };
        ps_samplers(ctx, &ps, &self.states.s_clamp_linear);
        bind_srv(ctx, &ps, "t_terrain_base_colour_map", self.terrain.acc[0].srv.as_ref());
        bind_srv(ctx, &ps, "t_terrain_normal_map", self.terrain.acc[1].srv.as_ref());
        bind_srv(ctx, &ps, "t_terrain_material_map", self.terrain.acc[2].srv.as_ref());
        bind_srv(ctx, &ps, "t_depth_r32f_texture", self.terrain.viewz.srv.as_ref());
        bind_srv(ctx, &ps, "t_far_albedo", grey.srv.as_ref());
        bind_srv(ctx, &ps, "t_far_normal", flat.srv.as_ref());
        ctx.draw(4, 0);
        null_ps_srvs(ctx, 16);
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    }

    /// The surface: its z / w and the terrain stencil mark (as WCE's step 1), then 3K's `ps_depth` into `viewz` where it stands (depth
    /// equal): the ray distance the blend reads.
    fn draw_tk_surface(&mut self, ents: &[&Entity]) {
        let (Some(vs), Some(depth_ps)) = (self.shader(GEOM_VS), self.shader(DEPTH_PS)) else { return };
        self.cbs.set_f("ps_height_map_cb", "g_lf_height_range", &[0.0, 1.0]);
        self.cbs.set_f("vs_height_map_cb", "g_lf_terrain_z_scale_factor", &[1.0]);
        let Some(zw_ps) = self.own_shader("wce_tk_terrain_zw", ZW_PS, "main", "ps_5_0") else { return };
        let Some(il) = self.layout(&vs, "tk_terrain_geom", &super::terrain::geom_layout()) else { return };
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_input_layout(Some(&il));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        let (zw_rtv, viewz_rtv) = (self.gbuffer.channels[3].rtv.clone(), self.terrain.viewz.rtv.clone());
        let (ds_depth, ds_equal) = (self.terrain.ds_depth.clone(), self.terrain.ds_equal.clone());
        self.draw_surface_view(ents, &vs, &zw_ps, &zw_rtv, &ds_depth, super::TERRAIN_STENCIL, CustomDraw::None);
        self.draw_surface_view(ents, &vs, &depth_ps, &viewz_rtv, &ds_equal, 0, CustomDraw::None);
    }

    /// Terrains without a 3K material, as a plain ground straight into the G-buffer (`PLAIN_PS`).
    fn draw_tk_plain(&mut self, ents: &[&Entity]) {
        let Some(vs) = self.shader(GEOM_VS) else { return };
        let Some(ps) = self.own_shader("wce_tk_terrain_plain", PLAIN_PS, "main", "ps_5_0") else { return };
        let Some(il) = self.layout(&vs, "tk_terrain_geom", &super::terrain::geom_layout()) else { return };
        self.cbs.set_f("ps_height_map_cb", "g_lf_height_range", &[0.0, 1.0]);
        self.cbs.set_f("vs_height_map_cb", "g_lf_terrain_z_scale_factor", &[1.0]);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_input_layout(Some(&il));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        let rtvs: Vec<_> = self.gbuffer.rtvs().into_iter().take(4).collect();
        self.ctx.set_render_targets(&rtvs, self.gbuffer.dsv.as_ref());
        self.ctx.set_depth_stencil_state(self.terrain.ds_depth.as_ref(), 0);
        let (cull, clip) = (self.camera.main_view_proj, self.camera.cb_view_proj);
        let triangles = self.draw_view_patches(ents, super::terrain::TerrainView::Surface, &vs, &ps, &cull, &clip, 0.0, CustomDraw::None);
        self.draw_stats.triangles += triangles;
    }

    /// The two arrays of a snapshot, slice by slice (a file that is missing or of another size / format is a neutral slice). A snapshot
    /// that goes on from the last one reads only the files of its new slices.
    fn make_tk_arrays(&mut self, array: &Arc<TkArray>) {
        let tk = &self.terrain.tk;
        let kept = if array.slices.starts_with(&tk.slices) { tk.slices.len() } else { 0 };
        let read = |path: &str| if path.is_empty() { None } else { self.files.read(path).ok() };
        let make = |old: &Texture, paths: Vec<&str>, srgb: bool, flat_normal: bool| {
            if kept == paths.len() && kept > 0 {
                return (old.clone(), 0);
            }

            let files: Vec<Option<Vec<u8>>> = paths[kept..].iter().map(|p| read(p)).collect();
            let files: Vec<Option<&[u8]>> = files.iter().map(Option::as_deref).collect();
            let grown = if kept > 0 { grow_dds_array(&self.dev, &self.ctx, old, &files, srgb, flat_normal) } else { None };
            grown.unwrap_or_else(|| {
                let files: Vec<Option<Vec<u8>>> = paths.iter().map(|p| read(p)).collect();
                load_dds_array(&self.dev, &files.iter().map(Option::as_deref).collect::<Vec<_>>(), srgb, flat_normal)
            })
        };
        let (colour, bad_c) = make(&tk.colour, array.slices.iter().map(|(c, _)| c.as_str()).collect(), true, false);
        let (normal, bad_n) = make(&tk.normal, array.slices.iter().map(|(_, n)| n.as_str()).collect(), false, true);
        wce_foundation::log::info(format!(
            "3K terrain arrays: {} slices ({} new), {} x {} ({} mips); replaced by a neutral slice: {bad_c} base colour, {bad_n} normal; {} blend rows",
            array.slices.len(),
            array.slices.len() - kept,
            colour.width,
            colour.height,
            colour.mips,
            array.params.len()
        ));
        self.terrain.tk.array_id = array.id;
        self.terrain.tk.colour = colour;
        self.terrain.tk.normal = normal;
        self.terrain.tk.slices = array.slices.clone();
        self.terrain.tk.rows = array.params.clone();
    }
}

#[cfg(test)]
mod tests {
    use wce_scene::render_scene::{RenderScene, SourceRef, Terrain};

    use super::*;

    #[test]
    fn the_maps_of_a_material_the_scene_has_no_more_go() {
        let mut scene = RenderScene::default();
        let layer = scene.add_layer(1, "ground");
        let ground = |id| Terrain { material: Some(Arc::new(TerrainMaterial { id, ..Default::default() })), ..Default::default() };
        for t in [ground(7), Terrain::default()] {
            scene.add(layer, wce_foundation::math::Float4x4::IDENTITY, Payload::Terrain(t), SourceRef { doc: 1, item: 0 });
        }

        let mut tk = TkState::default();
        for id in [6, 7] {
            tk.maps.insert(id, TkMaps::default());
        }
        tk.keep_maps(&scene.entities().iter().collect::<Vec<_>>());
        assert_eq!(tk.maps.keys().collect::<Vec<_>>(), [&7]);
    }

    #[test]
    fn a_turned_tiles_maps_turn_with_it() {
        // `ps40_blend8_battle`'s table: a point of the box (x, z, from its middle) back to the maps' (u, v), v along z on an unturned tile.
        let table = [[1.0, 0.0, 0.0], [0.0, 1.0, -1.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 1.0f32]];
        for quarters in 0..4 {
            // Clockwise seen from above, x to the east and z to the north.
            let (sin, cos) = (quarters as f32 * std::f32::consts::FRAC_PI_2).sin_cos();
            let mut w = wce_foundation::math::Float4x4::IDENTITY;
            (w.m[0][0], w.m[0][2], w.m[2][0], w.m[2][2]) = (cos, sin, -sin, cos);
            let row = table[rotation_index(&w) as usize];
            for (u, v) in [(0.5, 0.1), (-0.2, 0.4)] {
                let (x, z) = (w.m[0][0] * u + w.m[0][2] * v, w.m[2][0] * u + w.m[2][2] * v);
                let (back_u, back_v) = (x * row[0] + z * row[2], x * row[1] + z * row[0]);
                assert!((back_u - u).abs() < 1e-6 && (back_v - v).abs() < 1e-6, "{quarters} quarters: ({back_u}, {back_v})");
            }
        }
    }
}
