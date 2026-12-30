//! Three Kingdoms' water that is a model: a city's canals, the lake round a Nanman city, the river at the Red Cliffs, a battle map's
//! waterfalls; and the scene's `Water`: the battle tiles' rivers and the flat surfaces with a material of their own (`Water::material`),
//! the water of farms, marshes, rice fields and salt pans (docs/re/three_kingdoms_renderer.md, "Water"). The shader of its material
//! (`xml_material::MATERIAL_SHADERS`) has the technique "Deferred Opaque Gbuffer" alone: the pixel shader lights the water itself and is
//! drawn after the directional light, over the lit scene, into the G-buffer's normal, colour and material and the light buffer, opaque,
//! with depth and stencil written.
//!
//! The dark in a strip mine's pits is such a surface too, whose shader has the technique "Deferred Alpha": blended over the scene and its
//! fog, the more opaque the farther down what stands under it is.
//!
//! Not as in the game: no shadows on the water (the plain pixel shader).

use std::collections::HashMap;

use wce_foundation::wce_prof;
use wce_scene::render_scene::{Payload, RenderScene};

use super::targets::make_target;
use super::water::{WATER_VERTEX, WaterMesh};
use super::xml_material::{MaterialPairs, MeshMaterial, Technique, technique};
use super::*;
use crate::draw_set::{DrawSet, Visible};
use crate::model_cache::RigidInstance;
use crate::shader_lib::{bind_sampler, bind_srv};

/// The material of the battle tiles' rivers, whose `Water` has none.
const BATTLE_RIVER: &str = "materials/battle_river.xml.material";

/// The normals under the water, which it is drawn over, and the environment it reflects.
#[derive(Default)]
pub(crate) struct TkWaterGpu {
    pub(crate) environment: Option<ID3D11ShaderResourceView>,
    normals: Target,
    size: (u32, u32),

    /// The materials of the rivers and flat surfaces by their file, `None` for one that isn't drawn; those of this frame, a material's
    /// together.
    materials: HashMap<String, Option<Arc<MeshMaterial>>>,
    surfaces: Vec<(WaterMesh, Arc<MeshMaterial>)>,

    /// What their vertex shader reads beside a mesh: the instance rows, with the world rows they hold, and one frame for every vertex.
    instance: Option<ID3D11Buffer>,
    world: [f32; 12],
    frame: Option<ID3D11Buffer>,
}

impl Renderer {
    /// The visible models' water, the rivers and the flat surfaces', over the lit scene.
    pub(crate) fn pass_tk_water_models(&mut self, scene: &RenderScene) {
        // The other games' rivers have no `.xml.material` to look for (`pass_water` draws them); no surfaces found, no pits either.
        if self.game != game::RenderGame::ThreeKingdoms {
            return;
        }

        self.find_tk_surfaces(scene);
        let lists = &self.draw_lists;
        let water = |(set, vis): (&DrawSet, &Visible)| vis.active.iter().any(|&b| set.batch_mesh(b).own_water());
        let models = water((&lists.terrain_draws, &lists.vis_terrain)) || water((&lists.draws, &lists.vis));
        if !models && !self.has_tk_surfaces(Technique::Water) {
            return;
        }

        let pairs = self.material_shaders();
        let is_water = |row: usize| technique(row) == Technique::Water;
        let vs = pairs.iter().enumerate().filter(|(row, _)| is_water(*row)).find_map(|(_, pair)| pair.as_ref().map(|(vs, _)| vs.clone()));
        let Some(layout) = vs.and_then(|vs| self.layout(&vs, "rigid_std", &rigid_layout())) else { return };
        wce_prof!("render.tk_water");
        self.water_refraction();
        self.copy_normals();
        self.water.tk_models.environment = self.set_environment_3k();
        // The waterfalls' vertex shader puts a model on the ground of the map; its instances are there already.
        self.cbs.set_f("vs_height_map_cb", "g_height_map_lf_scale", &[0.0]);
        self.cbs.set_f("vs_height_map_cb", "g_height_map_vertical_offset", &[0.0]);
        self.cbs.set_f("vs_height_map_cb", "g_world_dimensions", &[1024.0, 1024.0]);
        self.cbs.set_f("vs_height_map_cb", "g_lf_uv_offset", &[0.0]);
        self.cbs.set_f("vs_height_map_cb", "g_lf_terrain_z_scale_factor", &[1.0]);

        null_ps_srvs(&self.ctx, 16);
        let rtvs: Vec<_> = self.gbuffer.scene_rtvs()[..3].iter().cloned().chain([self.gbuffer.scene_hdr_rtv()]).collect();
        self.ctx.set_render_targets(&rtvs, self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_gbuffer.as_ref(), 1);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_rasterizer_state(self.states.rs_back.as_ref());
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_vertex_buffers(1, std::slice::from_ref(&self.draw_lists.ring.buffer), &[(size_of::<RigidInstance>() as u32)], &[0]);

        let lists = &mut self.draw_lists;
        let (terrain_draws, draws) = (std::mem::take(&mut lists.terrain_draws), std::mem::take(&mut lists.draws));
        let (vis_terrain, vis) = (std::mem::take(&mut lists.vis_terrain), std::mem::take(&mut lists.vis));
        let firsts = lists.gbuffer_firsts;
        let (instances, triangles) =
            self.draw_material_rows(&pairs, Technique::Water, [&terrain_draws, &draws], [&vis_terrain, &vis], firsts);
        self.draw_stats.triangles += triangles;
        self.draw_stats.camera_triangles += triangles;
        self.draw_stats.camera_instances += instances;
        let lists = &mut self.draw_lists;
        (lists.terrain_draws, lists.draws, lists.vis_terrain, lists.vis) = (terrain_draws, draws, vis_terrain, vis);
        self.draw_tk_surfaces(&pairs, Technique::Water);

        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv().as_ref());
    }

    /// The dark in the pits, over the lit scene and its fog.
    pub(crate) fn pass_tk_pits(&mut self) {
        if !self.has_tk_surfaces(Technique::Blended) {
            return;
        }

        let pairs = self.material_shaders();
        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv_read_depth().as_ref());
        // Its technique's: the depth tested and not written, One / InvSrcAlpha.
        self.ctx.set_depth_stencil_state(self.states.ds_sky.as_ref(), 0);
        self.ctx.set_blend_state(self.states.bs_premultiplied.as_ref());
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.draw_tk_surfaces(&pairs, Technique::Blended);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv().as_ref());
    }

    /// The drawn rivers and flat surfaces with their materials, their meshes as the sea's pass has made them.
    fn find_tk_surfaces(&mut self, scene: &RenderScene) {
        let mut found = std::mem::take(&mut self.water.tk_models.surfaces);
        found.clear();
        for e in KindIndex::entities(&self.kinds.water, scene) {
            let Payload::Water(w) = &e.payload else { continue };
            // A campaign map's rivers are in its overlay.
            let river = w.river && self.overlay.view_proj.is_none();
            let path = w.material.as_deref().or(river.then_some(BATTLE_RIVER));
            let (Some(path), Some(mesh)) = (path, self.water.meshes.get(&e.id).filter(|_| scene.drawable(e))) else { continue };
            let materials = &mut self.water.tk_models.materials;
            if !materials.contains_key(path) {
                materials.insert(path.to_owned(), self.models.surface_material(path));
            }

            found.extend(materials[path].clone().map(|material| (mesh.clone(), material)));
        }

        found.sort_by_key(|(_, material)| (material.shader, Arc::as_ptr(material)));
        self.water.tk_models.surfaces = found;
    }

    fn has_tk_surfaces(&self, drawn_as: Technique) -> bool {
        self.water.tk_models.surfaces.iter().any(|(_, material)| technique(material.shader) == drawn_as)
    }

    /// The rivers and flat surfaces of a technique into the targets and with the states bound. ASSUMPTION: a flat surface's vertex has,
    /// beside its place, what a river's has. The water's pattern goes by the place in the world.
    fn draw_tk_surfaces(&mut self, pairs: &MaterialPairs, drawn_as: Technique) {
        let surfaces = std::mem::take(&mut self.water.tk_models.surfaces);
        let mut bound: Option<&Arc<MeshMaterial>> = None;
        for (mesh, material) in surfaces.iter().filter(|(_, material)| technique(material.shader) == drawn_as) {
            let Some((vs, ps)) = &pairs[material.shader] else { continue };
            let first = bound.is_none_or(|b| b.shader != material.shader);
            if first {
                let Some(layout) = self.tk_water_layout(vs) else { continue };
                self.ctx.set_input_layout(Some(&layout));
                self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
            }

            if first || bound.is_none_or(|b| !Arc::ptr_eq(b, material)) {
                self.bind_own_material(vs, ps, material, first);
                bound = Some(material);
            }

            self.draw_tk_water(mesh);
        }

        self.water.tk_models.surfaces = surfaces;
    }

    /// The input layout of a `Water`'s mesh, and the buffers it reads beside the mesh. The vertex shaders take a rigid model's vertex, as a
    /// river's model has it: POSITION0 the position, w 1; TEXCOORD0 four floats, a river's across x 0.1 and along (the pixel shader's uv)
    /// and the tile's u, v; NORMAL0 .. 2, COLOR0; and nine instance rows.
    fn tk_water_layout(&mut self, vs: &GameShader) -> Option<ID3D11InputLayout> {
        // POSITION1 .. 3 the world rows; POSITION4 .. 9 zero (POSITION6.x 0: the flow as the model has it).
        let (u, o) = (self.camera.units, self.camera.origin);
        let world = [u, 0.0, 0.0, -o.x * u, 0.0, u, 0.0, -o.y * u, 0.0, 0.0, u, -o.z * u];
        let tk = &mut self.water.tk_models;
        if tk.instance.is_none() || tk.world != world {
            let mut rows = [0.0f32; 36];
            rows[..12].copy_from_slice(&world);
            tk.instance = immutable_buffer(&self.dev, &f32_bytes(&rows), D3D11_BIND_VERTEX_BUFFER);
            tk.world = world;
        }

        // NORMAL0 up (BOB's river surfaces are flat), NORMAL1 x, NORMAL2 z, COLOR0 white: one for every vertex (stride 0).
        if tk.frame.is_none() {
            let bytes = [128u8, 255, 128, 255, 255, 128, 128, 255, 128, 128, 255, 255, 255, 255, 255, 255];
            tk.frame = immutable_buffer(&self.dev, &bytes, D3D11_BIND_VERTEX_BUFFER);
        }

        let (f4, b4) = (DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM);
        let mut el = vec![
            element(c"POSITION", 0, f4, 0, 0, false),
            element(c"TEXCOORD", 0, f4, 0, 16, false),
            element(c"NORMAL", 0, b4, 2, 0, false),
            element(c"NORMAL", 1, b4, 2, 4, false),
            element(c"NORMAL", 2, b4, 2, 8, false),
            element(c"COLOR", 0, b4, 2, 12, false),
        ];
        for i in 0..9 {
            el.push(element(c"POSITION", 1 + i, f4, 1, i * 16, true));
        }

        self.layout(vs, "tk_water", &el)
    }

    /// Draws a `Water`'s mesh with the layout of [`Self::tk_water_layout`] and what else is bound.
    fn draw_tk_water(&mut self, mesh: &WaterMesh) {
        let buffers = [mesh.vb.clone(), self.water.tk_models.instance.clone(), self.water.tk_models.frame.clone()];
        self.ctx.set_vertex_buffers(0, &buffers, &[WATER_VERTEX, 144, 0], &[0, 0, 0]);
        self.ctx.set_index_buffer(mesh.ib.as_ref(), DXGI_FORMAT_R32_UINT, 0);
        self.ctx.draw_indexed_instanced(mesh.index_count, 1, 0, 0, 0);
        self.draw_stats.draw_calls += 1;
    }

    /// The G-buffer's normals into a texture the water can read while it writes them.
    fn copy_normals(&mut self) {
        let size = (self.gbuffer.w, self.gbuffer.h);
        if self.water.tk_models.normals.tex.is_none() || self.water.tk_models.size != size {
            let normals = make_target(&self.dev, size.0, size.1, DXGI_FORMAT_R8G8B8A8_UNORM);
            (self.water.tk_models.normals, self.water.tk_models.size) = (normals, size);
        }

        if let (Some(copy), Some(normals)) = (&self.water.tk_models.normals.tex, &self.gbuffer.channels[0].tex) {
            self.ctx.copy_resource(copy, normals);
        }
    }

    /// Binds what a "Deferred Alpha" pixel shader reads beside its material: the scene's depth, and what the fog is made of.
    pub(crate) fn bind_deferred_alpha(&mut self, ps: &GameShader) {
        let ((volume, flat), sky) = (self.tk_fog_noise(), self.sky_srv());
        self.bind_tk_sh(ps);
        let ctx = &self.ctx;
        ps_samplers(ctx, ps, &self.states.s_wrap_linear);
        bind_sampler(ctx, ps, "s_sky", self.states.s_clamp_linear.as_ref());
        bind_srv(ctx, ps, "gbuffer_channel_4_texture", self.gbuffer.depth_srv().as_ref());
        bind_srv(ctx, ps, "t_volume_noise", volume.as_ref());
        bind_srv(ctx, ps, "t_2d_noise", flat.as_ref());
        bind_srv(ctx, ps, "t_sky", sky.as_ref());
    }

    /// Binds what a "Deferred Opaque Gbuffer" pixel shader reads beside its material: the scene under the water, the environment with
    /// the harmonics, the clouds' shadow.
    pub(crate) fn bind_deferred_opaque(&mut self, ps: &GameShader, environment: Option<&ID3D11ShaderResourceView>) {
        let clouds = self.tk_cloud_shadow.clone().and_then(|p| self.sky_texture(&p, false));
        self.bind_tk_sh(ps);
        let (ctx, linear) = (&self.ctx, self.states.s_wrap_linear.as_ref());
        bind_sampler(ctx, ps, "refraction_texture_sampler", linear);
        bind_srv(ctx, ps, "g_refraction_texture", self.water.refr.srv.as_ref());
        bind_srv(ctx, ps, "gbuffer_channel_1_texture", self.water.tk_models.normals.srv.as_ref());
        bind_srv(ctx, ps, "gbuffer_channel_4_texture", self.gbuffer.depth_srv().as_ref());
        bind_srv(ctx, ps, "t_environment_array", environment);
        bind_sampler(ctx, ps, "s_environment_array", linear);
        bind_srv(ctx, ps, "t_cloud_shadow", clouds.as_ref().or(self.res.white_srv.as_ref()));
        bind_sampler(ctx, ps, "s_cloud_shadow", linear);
    }
}
