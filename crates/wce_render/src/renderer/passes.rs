//! The geometry, shadow and lighting passes.

use wce_foundation::math::{Float3, Float4x4, cross, dot, inverse, length, normalize, translation};
use wce_foundation::wce_prof;
use wce_scene::camera::Camera;

use super::*;

/// How far the environment cube's scene reaches (scene units).
const ENV_CUBE_RANGE: f32 = 2000.0;
use super::draws::CameraCull;
use crate::draw_set::{Frustum, ShadowReach, View as DrawView, Visible};
use crate::model_cache::{GpuMesh, MeshKind, TEX_SLOTS};
use crate::shader_lib::{bind_sampler, bind_srv};

/// How far under the lowest ground in view something may still be seen (a moat's or a cellar's floor), metres.
const HOLES_DEPTH: f32 = 8.0;

/// Battle rows of the split table (dll+0x1c88aa0; `s_split_distances`), indexed by `SPLIT_DISTANCES_QUALITY` (`attila_cascades`' row;
/// the fourth, SDQ_EXTREME, no level picks).
const SHADOW_ROWS: [[f32; 4]; 4] =
    [[60.0, 180.0, 180.0, 180.0], [30.0, 90.0, 210.0, 210.0], [30.0, 90.0, 210.0, 450.0], [30.0, 90.0, 210.0, 450.0]];

/// The campaign's rows: the same table's rows 4 to 7 (indexed mode * 4 + row, the shadow view's +0x80 and +0x84; dumped at
/// dll+0x1c88aa0). ASSUMPTION: in the shaders' game units (the campaign database's 0.2 a scene unit), as the battle's are in theirs.
const SHADOW_ROWS_CAMPAIGN: [[f32; 4]; 4] =
    [[10.0, 30.0, 30.0, 30.0], [5.0, 15.0, 35.0, 35.0], [5.0, 10.0, 20.0, 40.0], [5.0, 10.0, 20.0, 40.0]];

/// The scene's depth as a colour ([`Renderer::fill_depth_channel`]).
const DEPTH_CHANNEL_PS: &str =
    "Texture2D<float> t_depth : register(t0); float4 main(float4 pos : SV_Position) : SV_Target0 { return t_depth.Load(int3(pos.xy, 0)); }";

/// The atlas quadrants of the four cascades.
pub(crate) const SHADOW_BOUNDS: [[f32; 4]; 4] = [[0.0, 0.0, 0.5, 0.5], [0.5, 0.0, 1.0, 0.5], [0.0, 0.5, 0.5, 1.0], [0.5, 0.5, 1.0, 1.0]];

/// Not the game's (the low frame rate fix): a depth range measured with another camera, as view depths of `now`. What was visible then
/// lies inside that camera's frustum between the range's ends; the depths along `now`'s view of that slice's eight corners bound it
/// (a depth is linear in the point). Exact for a zoom (the camera moved along its view); turning widens it, down to the near plane.
/// Geometry that only came into view since is not known; the next readback has it. Scene units.
pub(crate) fn shadow_depth_range(then: &Camera, aspect: f32, min: f32, max: f32, now: &Camera, near: f32) -> (f32, f32) {
    let f0 = normalize(then.target - then.eye);
    let r0 = normalize(cross(then.up, f0));
    let u0 = cross(f0, r0);
    let f1 = normalize(now.target - now.eye);
    let offset = then.eye - now.eye;
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for d in [min, max] {
        let (hx, hy) = then.half_extents(d, aspect);
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let z = dot(offset + f0 * d + r0 * (sx * hx) + u0 * (sy * hy), f1);
            (lo, hi) = (lo.min(z), hi.max(z));
        }
    }

    (lo.max(near), hi.max(near))
}

/// A cascade's viewport: its atlas rectangle (`shadow_bounds`) in texels.
pub(crate) fn shadow_viewport(b: [f32; 4], size: u32) -> D3D11_VIEWPORT {
    let s = size as f32;
    viewport(b[0] * s, b[1] * s, (b[2] - b[0]) * s, (b[3] - b[1]) * s)
}

impl Renderer {
    pub(crate) fn pass_gbuffer(&mut self) {
        // Channel 4 (z / w) starts at the far plane: the game's is its depth buffer, cleared to 1 (RenderDoc, coast.rdc). Cleared to 0, a
        // pixel with nothing behind the sea read as the near plane, and the fog (which reads it) left those pixels clear: dark slivers of
        // sea along the horizon where the far ground had gaps.
        for (k, rtv) in self.gbuffer.rtvs().iter().enumerate() {
            if let Some(rtv) = rtv {
                self.ctx.clear_render_target_view(rtv, if k == 3 { [1.0, 0.0, 0.0, 0.0] } else { [0.0; 4] });
            }
        }

        let rtvs = self.gbuffer.scene_rtvs();
        if let Some(ms) = &self.gbuffer.ms {
            for rtv in ms.channels.iter().filter_map(|t| t.rtv.as_ref()) {
                self.ctx.clear_render_target_view(rtv, [0.0; 4]);
            }
        }

        for dsv in [self.gbuffer.dsv.clone(), self.gbuffer.ms.as_ref().and_then(|m| m.depth.dsv.clone())].iter().flatten() {
            self.ctx.clear_depth_stencil_view(dsv, D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL, 1.0, 0);
        }

        self.ctx.set_render_targets(&rtvs, self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_gbuffer.as_ref(), 1);
        self.ctx.set_rasterizer_state(self.states.rs_back.as_ref());

        // The near leaves are this view's (none if it draws nothing): the OIT pass must never see another view's.
        self.draw_lists.vis_oit = Visible::default();
        if self.draw_lists.draws.items() == 0 && self.draw_lists.terrain_draws.items() == 0 && self.skinned_runs() == 0 {
            return;
        }

        // The rigid vertex shaders share one layout, the tree ones another.
        let Some(vs) = self.shader(RIGID_VS) else { return };
        let Some(layout) = self.layout(&vs, "rigid_std", &rigid_layout()) else { return };
        let tree_layout = self.shader(TREE_BRANCH_VS).and_then(|tvs| self.layout(&tvs, "tree", &tree_layout(self.game)));
        let billboard_layout = self.shader(TREE_BILLBOARD_VS).and_then(|bvs| self.layout(&bvs, "tree_billboard", &billboard_layout()));
        let rope_layout = self.optional_shader(ROPE_VS).and_then(|rvs| self.layout(&rvs, "rope", &rope_layout()));
        let vegetation_layout = self
            .game
            .has_campaign_vegetation()
            .then(|| self.shader(CAMPAIGN_VEGETATION_VS))
            .flatten()
            .and_then(|cvs| self.layout(&cvs, "campaign_vegetation", &campaign_vegetation_layout(self.game)));
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        // The ground first, as the entity order had it (equal depths: the first one drawn wins).
        let mut view = self.camera_view(if self.env.active { 0.5 } else { 1.0 });

        // The environment cube is taken from one point for reflections and the ambient: what is kilometres away adds nothing to it
        // (the editor's 2 km; the game's EnvMapGen camera has far 972800, `SKY_DOME::bake_env_map`).
        if self.env.active {
            view.max_distance = ENV_CUBE_RANGE;
        }

        let (terrain_draws, draws) = (std::mem::take(&mut self.draw_lists.terrain_draws), std::mem::take(&mut self.draw_lists.draws));
        let mut vis_terrain = std::mem::take(&mut self.draw_lists.vis_terrain);

        // The ground is drawn by the terrain pass (game shaders), not as flat rigid patches.
        if self.terrain.active && !self.env.active {
            vis_terrain = Visible::default();
        } else {
            terrain_draws.cull(&view, &mut vis_terrain);
        }

        // gfx_alpha_blend: the near leaves are the order-independent transparency's (`pass_oit`).
        let near = self.oit_range();
        let made = if self.env.active { None } else { self.draw_lists.camera_cull.take() };
        let made = made.filter(|c| c.view == view && c.near == near).unwrap_or_else(|| CameraCull::new(&draws, view, near));
        let vis = made.vis;
        self.draw_lists.vis_oit = made.vis_oit;

        // Written with the shadow cascades' when it was culled with them.
        let written = made.uploaded.filter(|u| u.0 == self.draw_lists.ring.generation && vis_terrain.instances() == 0);
        let firsts = match written {
            Some((_, first)) => [first; 2],
            None => self.upload_instances([&terrain_draws, &draws], [&vis_terrain, &vis]),
        };

        // The terrain-blend meshes belong to the terrain pass when it draws the ground (below); without it they are ordinary meshes.
        let blend_in_terrain = self.terrain.active && !self.env.active;
        for (k, v) in [&vis_terrain, &vis].into_iter().enumerate() {
            self.draw_stats.views += 1;
            self.draw_stats.instances += v.instances() as u64;
            if k == 0 && !self.env.active {
                self.draw_stats.terrain_patches = v.instances() as u64;
            }
        }

        self.ctx.set_vertex_buffers(1, std::slice::from_ref(&self.draw_lists.ring.buffer), &[(size_of::<RigidInstance>() as u32)], &[0]);

        wce_prof!("render.gbuffer.draw");

        // One sub-pass per shader pair (GBUFFER_PASSES). An alpha-tested mesh whose material has no alpha-test shader is drawn opaque; a mesh
        // whose material has no shaders at all is not drawn. With the game's terrain pass, TerrainBlend meshes leave the table: their geometry
        // pass below marks them as terrain pixels, and the terrain pass projects the terrain's material onto them (blend_mesh.rs).
        self.draw_lists.gbuffer_firsts = firsts;
        let game = self.game;
        // With MSAA the coverage techniques where the game has them (else the one-sample shader).
        let ms = self.gbuffer.ms.is_some();
        let campaign_rome2 = self.camera.campaign && game == super::game::RenderGame::Rome2;
        let shroud_srv = self.shroud_srv();
        let shroud_on = self.shroud_enabled();
        let shaders = GBUFFER_PASSES.map(|(kind, alpha, fire, vs, ps, _)| {
            if (kind == MeshKind::CampaignVegetation && !game.has_campaign_vegetation())
                || (kind == MeshKind::TerrainBlend && !game.has_terrain_blend())
            {
                return None;
            }

            let ms_ps = ms.then(|| gbuffer_ms_ps(kind, alpha, ps)).flatten().and_then(|name| self.shader(&name));
            // The ropes' shaders are not in every game's packs (Rome 2's): without them there are no ropes, quietly.
            if kind == MeshKind::Rope {
                return self.optional_shader(vs).zip(ms_ps.or_else(|| self.optional_shader(ps)));
            }

            // Rome 2's campaign models: the fog of war's variants (RenderDoc, Rome 2's campaign capture A: `ps30_gbuffer_shroud`,
            // `ps30_gbuffer_alpha_test_shroud_fizzle_oblique_tris`; the plain ones' inputs and `s_shroud`, `shroud_PS`): what the fog
            // hides, they hide. Without them the forests and buildings stood lit through the shroud's clouds.
            let shroud_ps = (campaign_rome2 && !fire)
                .then(|| self.optional_shader(&format!("{ps}{}", if alpha { "_shroud_fizzle_oblique_tris" } else { "_shroud" })))
                .flatten();
            (!fire || game.has_fire_shaders(kind)).then(|| self.shader(vs).zip(shroud_ps.or(ms_ps).or_else(|| self.shader(ps)))).flatten()
        });
        let pass_in = |m: &GpuMesh, fire: bool| {
            let opaque = GBUFFER_PASSES.iter().position(|p| p.0 == m.kind && !p.1 && p.2 == fire)?;
            let alpha = GBUFFER_PASSES
                .iter()
                .position(|p| p.0 == m.kind && p.1 && p.2 == fire)
                .filter(|&k| m.alpha_mode == 1 && shaders[k].is_some());
            alpha.or(Some(opaque).filter(|&k| shaders[k].is_some()))
        };

        // Three Kingdoms' meshes whose material has a shader of its own leave the table for `draw_own_materials`.
        let own_materials = self.material_shaders();

        // A burning batch takes its material's fire shader (the plain one when the material has none).
        let pass_of = |m: &GpuMesh, burning: bool| {
            if (m.kind == MeshKind::TerrainBlend && blend_in_terrain)
                || m.own.as_ref().is_some_and(|own| own_materials[own.shader].is_some())
            {
                return None;
            }

            burning.then(|| pass_in(m, true)).flatten().or_else(|| pass_in(m, false))
        };

        // gfx_tesselation (fn 0x1188fc40: technique 0x42 for an opaque mesh with a displacement map, in the G-buffer pass): those meshes are
        // drawn in a second round, through rigidcommon's displacement vertex shader, hull and domain shaders, with their material's pixel shader.
        let tess_stages = if self.settings.tessellation {
            let rome2 = game == super::game::RenderGame::Rome2;
            let (hs, ds) = if rome2 { (TESS_HS_ROME2, TESS_DS_ROME2) } else { (TESS_HS, TESS_DS) };
            match (self.shader(TESS_VS), self.shader(hs), self.shader(ds)) {
                (Some(v), Some(h), Some(d)) => Some((v, h, d)),
                _ => None,
            }
        } else {
            None
        };
        let tessellated = |m: &GpuMesh, pass: usize| {
            tess_stages.is_some() && m.displacement.is_some() && !GBUFFER_PASSES[pass].1 && !GBUFFER_PASSES[pass].2 && !m.kind.is_tree()
        };

        for tess in [false, true] {
            if tess && tess_stages.is_none() {
                continue;
            }

            for (pass, pair) in shaders.iter().enumerate() {
                let Some((plain_vs, ps)) = pair.clone() else { continue };
                let vs = match (&tess_stages, tess) {
                    (Some((v, _, _)), true) => v.clone(),
                    _ => plain_vs,
                };
                if !self.env.active && !tess {
                    self.gpu_timer.mark(GBUFFER_PASSES[pass].5);
                }

                let pass_layout = match GBUFFER_PASSES[pass].0 {
                    MeshKind::TreeBranch | MeshKind::TreeLeaf => tree_layout.as_ref(),
                    MeshKind::TreeBillboard => billboard_layout.as_ref(),
                    MeshKind::Rope => rope_layout.as_ref(),
                    MeshKind::CampaignVegetation => vegetation_layout.as_ref(),
                    _ => Some(&layout),
                };

                let Some(pass_layout) = pass_layout else { continue };
                self.ctx.set_input_layout(Some(pass_layout));

                // The game draws the trees' branches and leaves two-sided (RenderDoc captures of Rome: CULL_NONE); a rope's strip, turned to
                // the camera, faces it either way round. Three Kingdoms' leaves are two-sided in the mesh (each card twice, its normals
                // opposite): its tree draws cull the back faces (a RenderDoc capture: CULL_BACK, all 28), or the far copy's normal,
                // facing away, wins half the pixels and the crown is lit from behind (black).
                let tk_tree = self.game == super::game::RenderGame::ThreeKingdoms
                    && matches!(GBUFFER_PASSES[pass].0, MeshKind::TreeBranch | MeshKind::TreeLeaf);
                let two_sided = !tk_tree
                    && matches!(
                        GBUFFER_PASSES[pass].0,
                        MeshKind::TreeBranch | MeshKind::TreeLeaf | MeshKind::Rope | MeshKind::CampaignVegetation
                    );
                self.ctx.set_rasterizer_state(if two_sided { self.states.rs_none.as_ref() } else { self.states.rs_back.as_ref() });

                // Buildings and props take projected decals, as the ground does: with decals drawn, the game's G-buffer writes 0x81 for
                // them too (RenderDoc 2026-11-15, Attila, wce_decal_test: a bridge and a house `REPLACE` 129, and at the decals' `EQUAL`
                // 129 every pixel but the grass's 0x41 passes; docs/re/renderer.md). What keeps their upper parts clean is the decals'
                // boxes, refitted to the ground (`wce_tile::decal_refit`). Trees and ropes were not in those frames: 1, as before.
                // Rome 2's campaign frame draws its decals before any model, into the terrain's own targets that the resolve reads
                // (RenderDoc, Rome 2's campaign capture A: `rigidprojecteddecal` at events 4064 - 4687, the resolve at 4708, the models
                // from 6042): only the ground takes them. The sprawl pieces' footprint boxes (2.2 x 1.9 x 2.2 units, not refitted)
                // painted their houses dark.
                let decals = !matches!(
                    GBUFFER_PASSES[pass].0,
                    MeshKind::TreeBranch | MeshKind::TreeLeaf | MeshKind::TreeBillboard | MeshKind::Rope | MeshKind::CampaignVegetation
                ) && !(self.camera.campaign && self.game == super::game::RenderGame::Rome2);
                self.ctx.set_depth_stencil_state(
                    self.states.ds_gbuffer.as_ref(),
                    if decals { 1 | u32::from(super::DECAL_RECEIVER) } else { 1 },
                );

                let slots = self.slots_of(&ps);
                let mut bound = false;
                let fire = GBUFFER_PASSES[pass].2;
                // Faded instances are the blended forward pass's (`pass_faded`).
                let (instances, triangles) =
                    self.draw_batches_flags([&terrain_draws, &draws], [&vis_terrain, &vis], firsts, |r, m, burning, faded| {
                        if faded || pass_of(m, burning) != Some(pass) || tessellated(m, pass) != tess {
                            return false;
                        }

                        // With snow regions a tree batch snows by its model's mark (MODEL_SNOW_SUFFIX), the rest at the regions' intensity.
                        if let Some(region) = r.snow_region {
                            r.set_snowing(if m.kind.is_tree() && !m.snow { r.snow_weather } else { region });
                        }

                        if !bound {
                            r.bind(&vs);
                            for &slot in vs.textures.values() {
                                r.ctx.vs_set_shader_resources(slot, std::slice::from_ref(&r.res.instance_ids_srv));
                            }

                            r.bind(&ps);
                            if campaign_rome2 {
                                r.cbs.set_f("shroud_PS", "g_shroud_enabled", &[shroud_on]);
                                r.upload();
                                bind_srv(&r.ctx, &ps, "s_shroud", shroud_srv.as_ref());
                                bind_sampler(&r.ctx, &ps, "s_shroud", r.states.s_clamp_linear.as_ref());
                            }

                            // Linear, as the game's s_fire_map samplers (docs/re/samplers.tsv): its channels are masks, not a colour.
                            let fire_map = if fire {
                                r.textures.get(FIRE_MAP, false).and_then(|t| t.read().ok().and_then(|t| t.srv.clone()))
                            } else {
                                None
                            };
                            bind_srv(&r.ctx, &ps, "s_fire_map", fire_map.or_else(|| r.res.black_srv.clone()).as_ref());
                            let snow = r.snow_normals_srv();
                            bind_srv(&r.ctx, &ps, "s_snow_normals", snow.as_ref());

                            // Trees: no burn, nothing dissolved (the dissolve amount is in the instance).
                            bind_srv(&r.ctx, &ps, "s_diffuse_burn_map", r.res.black_srv.as_ref());
                            bind_srv(&r.ctx, &ps, "s_dissolve_map", r.res.white_srv.as_ref());
                            if let (true, Some((_, hs, ds))) = (tess, &tess_stages) {
                                r.cbs.set_f("rigid_config_PS", "g_tesselation_factor", &[TESS_FACTOR]);
                                r.cbs.set_f("rigid_config_PS", "g_tesselation_displacement_scale", &[TESS_DISPLACEMENT_SCALE]);
                                r.bind(hs);
                                r.bind(ds);
                                bind_sampler(&r.ctx, ds, "s_displacement_map", r.states.s_wrap_linear.as_ref());
                                r.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_3_CONTROL_POINT_PATCHLIST);
                            }

                            r.upload();
                            ps_samplers(&r.ctx, &ps, &r.states.s_wrap_aniso);
                            bound = true;
                        }

                        if let (true, Some((_, _, ds)), Some(map)) = (tess, &tess_stages, &m.displacement) {
                            let srv = map.read().ok().and_then(|t| t.srv.clone());
                            bind_srv(&r.ctx, ds, "t_tesselation_displacement_map", srv.as_ref());
                        }

                        r.bind_mesh_material(&ps, &slots, m);
                        // A campaign tree clump: its season's diffuse (`<base>_sp_diffuse.dds` in spring, as capture A's) and the
                        // game's dissolve map.
                        if m.kind == MeshKind::CampaignVegetation {
                            let diffuse = r.vegetation_diffuse(m);
                            bind_srv(&r.ctx, &ps, "s_diffuse_map", diffuse.as_ref());
                            let dissolve =
                                r.textures.get(CAMPAIGN_DISSOLVE_MAP, false).and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
                            bind_srv(&r.ctx, &ps, "s_dissolve_map", dissolve.or_else(|| r.res.white_srv.clone()).as_ref());
                        }
                        true
                    });

                self.draw_stats.triangles += triangles;
                if !self.env.active {
                    self.draw_stats.camera_triangles += triangles;
                    self.draw_stats.camera_instances += instances;
                }
            }
        }

        let (instances, triangles) =
            self.draw_own_materials(&own_materials, [&terrain_draws, &draws], [&vis_terrain, &vis], firsts, &layout);
        self.draw_stats.triangles += triangles;
        if !self.env.active {
            self.draw_stats.camera_triangles += triangles;
            self.draw_stats.camera_instances += instances;
        }

        if !self.env.active {
            self.draw_skinned_gbuffer();
            self.draw_ropes_gbuffer();
        }

        // The tessellated round leaves its stages bound.
        if tess_stages.is_some() {
            self.ctx.hs_set_shader(None);
            self.ctx.ds_set_shader(None);
            self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }

        // The terrain-blend meshes' geometry pass (`custom_geometry`): depth, the G-buffer depth channel and stencil 2, the mark of the terrain pixels (the blend boxes and
        // the resolve only touch those), so that the terrain textures are projected onto the meshes.
        if blend_in_terrain {
            let d = blend_mesh::BlendDraw {
                vs: blend_mesh::BLEND_VS,
                ps: blend_mesh::BLEND_GBUFFER_PS,
                targets: self.gbuffer.scene_rtvs(),
                dsv: self.gbuffer.scene_dsv(),
                depth_stencil: self.states.ds_gbuffer.clone(),
                stencil_ref: TERRAIN_STENCIL,
                blend: self.states.bs_opaque.clone(),
            };

            self.draw_blend_meshes([&terrain_draws, &draws], [&vis_terrain, &vis], firsts, &d);

            // With MSAA the terrain's own passes run on the one-sample depth: the meshes are placed there too (their depth and mark).
            if self.gbuffer.ms.is_some() {
                let d = blend_mesh::BlendDraw { targets: self.gbuffer.rtvs(), dsv: self.gbuffer.dsv.clone(), ..d };
                self.draw_blend_meshes([&terrain_draws, &draws], [&vis_terrain, &vis], firsts, &d);
            }
        }

        self.tk_tint_white();
        self.draw_lists.terrain_draws = terrain_draws;
        self.draw_lists.draws = draws;
        self.draw_lists.vis_terrain = vis_terrain;
        self.draw_lists.vis = vis;
    }

    /// Binds a mesh's material for a rigid or tree pixel shader: its textures in the shader's slots, the dirt maps' names, the tiled dirt's
    /// repeats, a tree's tint and season.
    pub(crate) fn bind_mesh_material(&mut self, ps: &Rc<GameShader>, slots: &[Option<u32>; TEX_SLOTS], m: &GpuMesh) {
        // The campaign skybox is unlit (`g_unlit` 1); every other mesh 0.
        if m.unlit != self.unlit_bound {
            self.unlit_bound = m.unlit;
            self.cbs.set_f("rigid_config_PS", "g_unlit", &[if m.unlit { 1.0 } else { 0.0 }]);
            self.upload();
        }

        // Three Kingdoms' rigid and tree shaders share `tint_colours`: a tree's tint (bind_tk_tree), white for the others.
        if self.game == super::game::RenderGame::ThreeKingdoms {
            let tint = if m.kind.is_tree() { m.tint } else { [1.0; 12] };
            if tint != self.tk_tint_bound {
                self.tk_tint_bound = tint;
                self.cbs.set_f("tint_colours", "g_tint_colours", &tint);
                self.upload();
            }
        }

        if m.dirt || matches!(m.kind, MeshKind::TiledDirtmap | MeshKind::Dirtmap) {
            self.cbs.set_f("rigid_config_PS", "g_uv2_tile_interval", &m.uv2_tile);
            self.upload();
        }

        // A tree mesh's material tints it.
        if m.kind.is_tree() {
            let cb = if m.kind == MeshKind::TreeBillboard { "tree_billboard_constants" } else { "vegetation_tint_colours" };
            self.cbs.set_f(cb, "g_tint_colours", &m.tint);
            self.upload();
        }

        // rigidwithdirtmesh names its dirt map and mask differently.
        if m.dirt || m.kind == MeshKind::Dirtmap {
            let srv = |t: usize| m.tex[t].read().ok().and_then(|tex| tex.srv.clone());
            bind_srv(&self.ctx, ps, "s_decal_dirt_map", srv(crate::model_cache::TEX_DETAIL).as_ref());
            bind_srv(&self.ctx, ps, "s_decal_dirt_mask", srv(crate::model_cache::TEX_ALPHA_MASK).as_ref());
        }

        // Trees draw their season's diffuse (as grass does).
        let seasonal = if m.kind.is_tree() { self.vegetation_diffuse(m) } else { None };

        // The billboard's textures have names of their own.
        if m.kind == MeshKind::TreeBillboard {
            let srv = |t: usize| m.tex[t].read().ok().and_then(|tex| tex.srv.clone());
            bind_srv(&self.ctx, ps, "s_diffuse_map_tree", seasonal.clone().or_else(|| srv(crate::model_cache::TEX_DIFFUSE)).as_ref());
            bind_srv(&self.ctx, ps, "s_combined_normal_and_displacement", srv(crate::model_cache::TEX_NORMAL).as_ref());
        }

        if m.kind.is_tree() && self.game == super::game::RenderGame::ThreeKingdoms {
            self.bind_tk_tree(ps, m, seasonal.clone());
        }

        for (t, slot) in slots.iter().enumerate().take(TEX_SLOTS) {
            let Some(slot) = slot else { continue };
            let climate = match t {
                crate::model_cache::TEX_DIFFUSE if !m.kind.is_tree() => self.climate_variant(&m.diffuse_path, "_diffuse"),
                crate::model_cache::TEX_NORMAL if !m.kind.is_tree() => self.climate_variant(&m.normal_path, "_normal"),
                _ => None,
            };
            let srv = if t == crate::model_cache::TEX_DIFFUSE && seasonal.is_some() {
                seasonal.clone()
            } else if climate.is_some() {
                climate
            } else {
                m.tex[t].read().ok().and_then(|tex| tex.srv.clone())
            };
            self.ctx.ps_set_shader_resources(*slot, &[srv]);
        }
    }

    /// The faded instances (opacity below 1), which the G-buffer pass leaves out: drawn after the lighting with their material's blended
    /// forward shader over the light buffer, depth-tested without writing depth, from the G-buffer pass's instances. A material without
    /// one (trees, terrain blend) is not drawn faded.
    pub(crate) fn pass_faded(&mut self) {
        if self.env.active || !self.draw_lists.vis.active.iter().any(|&b| self.draw_lists.draws.batch_faded(b)) {
            return;
        }

        let Some(vs) = self.shader(RIGID_VS) else { return };
        let Some(layout) = self.layout(&vs, "rigid_std", &rigid_layout()) else { return };
        wce_prof!("render.faded");
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_sky.as_ref(), 0);
        self.ctx.set_rasterizer_state(self.states.rs_back.as_ref());
        self.ctx.set_blend_state(self.states.bs_alpha.as_ref());
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.ctx.set_vertex_buffers(1, std::slice::from_ref(&self.draw_lists.ring.buffer), &[(size_of::<RigidInstance>() as u32)], &[0]);

        let (terrain_draws, draws) = (std::mem::take(&mut self.draw_lists.terrain_draws), std::mem::take(&mut self.draw_lists.draws));
        let (vis_terrain, vis) = (std::mem::take(&mut self.draw_lists.vis_terrain), std::mem::take(&mut self.draw_lists.vis));
        let firsts = self.draw_lists.gbuffer_firsts;
        for (kind, name) in FADED_PASSES {
            let Some(ps) = self.shader(name) else { continue };
            let slots = self.slots_of(&ps);
            let mut bound = false;
            let (_, triangles) = self.draw_batches_flags([&terrain_draws, &draws], [&vis_terrain, &vis], firsts, |r, m, _, faded| {
                if !faded || m.kind != kind {
                    return false;
                }

                if !bound {
                    r.bind(&vs);
                    for &slot in vs.textures.values() {
                        r.ctx.vs_set_shader_resources(slot, std::slice::from_ref(&r.res.instance_ids_srv));
                    }

                    r.bind(&ps);
                    bind_srv(&r.ctx, &ps, "s_fire_map", r.res.black_srv.as_ref());
                    let snow = r.snow_normals_srv();
                    bind_srv(&r.ctx, &ps, "s_snow_normals", snow.as_ref());
                    bind_srv(&r.ctx, &ps, "s_dissolve_map", r.res.white_srv.as_ref());
                    let (env, sky) = (r.env_srv(), r.sky_srv());
                    bind_srv(&r.ctx, &ps, "s_environment", env.as_ref());
                    bind_srv(&r.ctx, &ps, "s_sky", sky.as_ref());
                    r.upload();
                    ps_samplers(&r.ctx, &ps, &r.states.s_wrap_aniso);
                    bind_sampler(&r.ctx, &ps, "s_environment", r.states.s_wrap_linear.as_ref());
                    bind_sampler(&r.ctx, &ps, "s_sky", r.states.s_clamp_linear.as_ref());
                    bound = true;
                }

                r.bind_mesh_material(&ps, &slots, m);
                true
            });

            self.draw_stats.triangles += triangles;
        }

        self.draw_lists.terrain_draws = terrain_draws;
        self.draw_lists.draws = draws;
        self.draw_lists.vis_terrain = vis_terrain;
        self.draw_lists.vis = vis;
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        null_ps_srvs(&self.ctx, 16);
    }

    pub(crate) fn pass_directional_light(&mut self) {
        // Three Kingdoms' shadow mask (shadow_3k.rs), written before the light's targets are set.
        let tk = self.game == super::game::RenderGame::ThreeKingdoms;
        let tk_shadow = if tk { self.tk_shadow_mask() } else { None };
        self.directional_light(DIR_LIGHT_PS, 1, tk_shadow.as_ref());
        if self.skin_drawn() {
            self.directional_light(DIR_LIGHT_SKIN_PS, SKIN_STENCIL, tk_shadow.as_ref());
        }
    }

    /// The sun over one lighting model's pixels.
    fn directional_light(&mut self, shader: &str, stencil: u32, tk_shadow: Option<&ID3D11ShaderResourceView>) {
        let Some(ps) = self.scene_shader(shader) else { return };
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv_read_depth().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_light.as_ref(), stencil);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());

        let on = self.shroud_enabled();
        self.cbs.set_f("shroud_PS", "g_shroud_enabled", &[on]);
        // A campaign map's overlay (the rivers): over the terrain's pixels, through its camera.
        let overlay = self.overlay_for(Float3::default());
        let ovp = overlay.as_ref().map_or(Float4x4::IDENTITY, |o| o.0);
        self.cbs.set_m("directional_light_PS", "g_overlay_view_projection", ovp.data());

        // The engine's default (see the water pass); the shader writes the refraction weight into the light buffer's alpha.
        // The battle's 0.75; the campaign map's 36 (RenderDoc, capture A: the light's and the water refraction's).
        let refraction_depth = if self.camera.campaign { CAMPAIGN_REFRACTION_DEPTH } else { 0.75 };
        self.cbs.set_f("directional_light_PS", "g_refraction_depth", &[refraction_depth]);
        self.upload();
        for i in 0..4 {
            bind_srv(&self.ctx, &ps, &format!("gbuffer_channel_{}_sampler", i + 1), self.gbuffer.channels[i].srv.as_ref());
        }

        self.bind_gbuffer_ms(&ps);
        bind_srv(&self.ctx, &ps, "s_ssao", self.post.ao_result.as_ref().or(self.res.white_srv.as_ref()));
        let env = if self.env.active { self.sky.cube.srv.clone() } else { self.env_srv() };
        bind_srv(&self.ctx, &ps, "s_environment", env.as_ref());
        let ov = overlay.and_then(|o| o.1).or_else(|| self.res.overlay_none_srv.clone());
        bind_srv(&self.ctx, &ps, "s_overlay", ov.as_ref());
        bind_srv(&self.ctx, &ps, "s_shroud", self.shroud_srv().as_ref());
        bind_srv(&self.ctx, &ps, "g_tShadowBuffer_SM50", self.shadow_map.srv.as_ref());
        ps_samplers(&self.ctx, &ps, &self.states.s_clamp_point);
        bind_sampler(&self.ctx, &ps, "s_environment", self.states.s_clamp_linear.as_ref());
        bind_sampler(&self.ctx, &ps, "s_ssao", self.states.s_clamp_linear.as_ref());
        bind_sampler(&self.ctx, &ps, "sShadowBuffer_SM50", self.states.s_shadow_cmp.as_ref());
        self.bind_baked_shadow(&ps);

        // gfx_cloud_shadows (Thrones of Britannia; fn 0x117c3680; Rome 2 the same, a capture of a battle: cloud_shade.dds, scale 0.0005, w 1):
        // the clouds' shade over the sun; off: zero, the shade never applies.
        let shade = self.settings.cloud_shadows && !self.env.active && ps.textures.contains_key("cloud_shade_sampler");
        // A campaign map's (Rome 2's capture A, the light: scale 0.01 a world unit, w 0.998, as its sea's).
        let [ox, oy] = self.cloud_shade;
        let (scale, w) = if self.camera.campaign { (0.01, 0.998) } else { (CLOUD_SHADE_BATTLE_SCALE, 1.0) };
        self.cbs.set_f("directional_light_PS", "g_cloud_shade_params", &if shade { [ox, oy, scale, w] } else { [0.0; 4] });
        if shade {
            let srv = self.sky_texture(CLOUD_SHADE_TEXTURE, false);
            bind_srv(&self.ctx, &ps, "cloud_shade_sampler", srv.as_ref());
            bind_sampler(&self.ctx, &ps, "cloud_shade_sampler", self.states.s_wrap_linear.as_ref());
        }

        // Three Kingdoms' directional light (docs/re/three_kingdoms_renderer.md, "Lighting") reads a screen-space shadow mask
        // (`t_shadow`, shadow_3k.rs; white without it), its own SSAO, the cloud shadow and the fog of war as textures, environment
        // probes, and spherical harmonics for the ambient light. Not drawn yet: no occlusion, no fog of war (white).
        // The cloud shadow is the environment's texture (its constants: environment_apply), white without one.
        if self.game == super::game::RenderGame::ThreeKingdoms {
            let white = self.res.white_srv.clone();
            for name in ["t_ssao", "t_fog_of_war_mask"] {
                bind_srv(&self.ctx, &ps, name, white.as_ref());
            }
            bind_srv(&self.ctx, &ps, "t_shadow", tk_shadow.or(white.as_ref()));
            // The texture scrolls (time x speed along the wind) and tiles: it needs a wrapping sampler, where the clamping default
            // read one edge texel everywhere.
            let clouds = self.tk_cloud_shadow.clone().and_then(|p| self.sky_texture(&p, false));
            bind_srv(&self.ctx, &ps, "t_cloud_shadow", clouds.as_ref().or(white.as_ref()));
            bind_sampler(&self.ctx, &ps, "s_cloud_shadow", self.states.s_wrap_linear.as_ref());

            // The environment probe (probe_3k.rs): the light adds its specular itself (g_apply_environment_specular is
            // unused in 3K's shader), at the mip of the pixel's roughness (8 x (1 - (1 - (1 - r)^2)^1.8)).
            let environment = self.set_environment_3k();
            bind_srv(&self.ctx, &ps, "t_environment_array", environment.as_ref());
            bind_sampler(&self.ctx, &ps, "s_environment_array", self.states.s_clamp_linear.as_ref());
            self.bind_tk_sh(&ps);
            self.cbs.set_f("lighting_VS_PS", "g_time_of_day_unary", &[0.5]);
            self.cbs.set_f("shared_fog_of_war_PS", "g_fog_of_war_blend", &[0.0, 0.0]);
        }

        self.upload();
        self.fullscreen(&ps);
    }

    /// The environment's specular, as the game adds it after the lights (two RenderDoc captures of Rome, docs/re/renderer.md): the
    /// directional light leaves it out (`g_apply_environment_specular` 0). environment_specular_light writes each pixel's reflection (a
    /// screen-space march through the depth, hits taken from the light buffer; else the environment cube, below the horizon the map's ground
    /// colour lit by the sun) and its blur radius and weight; reflections_blur blurs it in x, then in y, multiplied by the specular colour and
    /// the weight, added to the light buffer. The parameters are the capture's.
    /// The light buffer is the march's source (`DEFERRED_ENVIRONMENT_SPECULAR_VIEW::draw`: the light view's target 0); the game's
    /// `t_jitter` is `CommonTextures/jitter3.dds`, the editor's the SSAO's. ASSUMPTIONS: the ground colour is a
    /// constant (`ground_colour_srv`); every pixel passes the stencil test (the game's geometry has low bits 1, the sky 0, whose specular
    /// colour is 0 anyway).
    pub(crate) fn pass_environment_specular(&mut self) {
        // Three Kingdoms has no such pass: its directional light adds the environment probe's specular (directional_light).
        let tk = self.game == super::game::RenderGame::ThreeKingdoms;
        if self.env.active || self.game == super::game::RenderGame::Rome2 || tk || self.reflections_off() {
            return;
        }

        // gfx_screen_space_reflections 1: half resolution (fn 0x11903ec0's table: 0.5), the half resolution entries.
        let half = self.settings.reflections == 1 && self.game != super::game::RenderGame::Rome2;
        let div = if half { 2 } else { 1 };
        let (w, h) = (self.gbuffer.w, self.gbuffer.h);
        if self.post.reflection_div != div {
            self.post.resize_reflection(&self.dev, w, h, div);
        }

        let (rw, rh) = (w.div_ceil(div), h.div_ceil(div));
        let (Some(es), Some(bx), Some(by)) = (
            self.scene_shader(if half { ENV_SPECULAR_HALF_PS } else { ENV_SPECULAR_PS }),
            self.scene_shader(REFLECTION_BLUR_X_PS),
            self.scene_shader(if half { REFLECTION_BLUR_Y_HALF_PS } else { REFLECTION_BLUR_Y_PS }),
        ) else {
            return;
        };
        wce_prof!("render.environment_specular");

        // The camera's screen constants stay the full screen's: the reflection and the x blur divide their pixel's position by
        // g_buffers_scale (fn 0x118e0b90 writes the table's 0.5 / 1 to both), the y blur draws the full screen.
        let scale = if half { 0.5 } else { 1.0 };
        if half {
            self.ctx.set_viewports(&[viewport(0.0, 0.0, rw as f32, rh as f32)]);
        }
        let f = |v: f32| v.to_le_bytes();
        let i = |v: i32| v.to_le_bytes();
        self.ctx.set_depth_stencil_state(self.states.ds_off.as_ref(), 0);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        if let Some(rtv) = &self.post.stencil.rtv {
            self.ctx.clear_render_target_view(rtv, [1.0, 1.0, 0.0, 0.0]);
        }

        // 1. The reflection and its blur parameters.
        let p: [(usize, Vec<u8>); 11] = [
            (0, i(0).to_vec()),
            (4, f(1.0).to_vec()),
            (8, f(20.0).to_vec()),
            (16, [f(0.4), f(1.0)].concat()),
            (24, [f(0.9), f(1.0)].concat()),
            (32, f(0.1).to_vec()),
            (36, [f(0.996), f(0.99)].concat()),
            (48, [f(2.0), f(5.0)].concat()),
            (56, f(0.06).to_vec()),
            (64, [f(0.5), f(0.5), f(28672.0), f(-28672.0)].concat()),
            (80, f(scale).to_vec()),
        ];
        for (at, bytes) in &p {
            self.cbs.set_at("parameters", *at, bytes);
        }

        self.upload();
        self.ctx.set_render_targets(&[self.post.reflection.rtv.clone(), self.post.reflection_params.rtv.clone()], None);
        for k in 0..4 {
            bind_srv(&self.ctx, &es, &format!("gbuffer_channel_{}_sampler", k + 1), self.gbuffer.channels[k].srv.as_ref());
        }

        let env = self.env_srv();
        bind_srv(&self.ctx, &es, "s_environment", env.as_ref());
        bind_srv(&self.ctx, &es, "s_terrain", self.res.ground_colour_srv.as_ref());
        bind_srv(&self.ctx, &es, "s_light_accumulation_buffer", self.gbuffer.hdr.srv.as_ref());
        bind_srv(&self.ctx, &es, "s_ssao", self.post.ao_result.as_ref().or(self.res.white_srv.as_ref()));
        bind_srv(&self.ctx, &es, "t_depth_stencil_int", self.post.stencil.srv.as_ref());

        // With MSAA the MS G-buffer and light buffer, and the MS stencil stand-in (1 everywhere, as the one above: the shader marches
        // where the low four bits are 1, and the real stencil has the rivers and the terrain at 2).
        self.bind_gbuffer_ms(&es);
        if let Some(ms) = &self.gbuffer.ms {
            if let Some(rtv) = &ms.stencil.rtv {
                self.ctx.clear_render_target_view(rtv, [1.0, 1.0, 0.0, 0.0]);
            }

            bind_srv(&self.ctx, &es, "t_light_accumulation_buffer_ms", ms.hdr.srv.as_ref());
            bind_srv(&self.ctx, &es, "t_depth_stencil_int_ms", ms.stencil.srv.as_ref().or(ms.depth.stencil_srv.as_ref()));
        }
        bind_srv(&self.ctx, &es, "t_jitter", self.res.jitter_srv.as_ref());
        ps_samplers(&self.ctx, &es, &self.states.s_clamp_point);
        for name in ["s_environment", "s_terrain", "s_ssao", "s_light_accumulation_buffer"] {
            bind_sampler(&self.ctx, &es, name, self.states.s_clamp_linear.as_ref());
        }

        self.fullscreen(&es);
        null_ps_srvs(&self.ctx, 16);

        // 2. The x blur.
        let blur = |cbs: &mut crate::cbuffers::ConstantBuffers| {
            for (at, bytes) in [(0, i(0).to_vec()), (4, f(0.98).to_vec()), (8, f(0.5).to_vec()), (12, f(scale).to_vec())] {
                cbs.set_at("parameters", at, &bytes);
            }
        };

        blur(&mut self.cbs);
        self.upload();
        self.ctx.set_render_targets(std::slice::from_ref(&self.post.reflection_blur.rtv), None);
        bind_srv(&self.ctx, &bx, "gbuffer_channel_1_sampler", self.gbuffer.channels[0].srv.as_ref());
        self.bind_gbuffer_ms(&bx);
        bind_srv(&self.ctx, &bx, "s_reflection_buffer", self.post.reflection.srv.as_ref());
        bind_srv(&self.ctx, &bx, "s_blur_parameters_buffer", self.post.reflection_params.srv.as_ref());
        ps_samplers(&self.ctx, &bx, &self.states.s_clamp_point);
        bind_sampler(&self.ctx, &bx, "s_reflection_buffer", self.states.s_clamp_linear.as_ref());
        self.fullscreen(&bx);
        null_ps_srvs(&self.ctx, 16);

        // 3. The y blur, added to the light buffer (ONE / ONE, as the game).
        if half {
            self.ctx.set_viewports(&[viewport(0.0, 0.0, w as f32, h as f32)]);
        }

        blur(&mut self.cbs);
        self.upload();
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], None);
        self.ctx.set_blend_state(self.states.bs_add_one.as_ref());
        // The half resolution one also reads channels 2 (its .w weighs a Fresnel term) and 4 (the depth, for the view's direction).
        for k in 0..4 {
            bind_srv(&self.ctx, &by, &format!("gbuffer_channel_{}_sampler", k + 1), self.gbuffer.channels[k].srv.as_ref());
        }

        self.bind_gbuffer_ms(&by);
        bind_srv(&self.ctx, &by, "s_reflection_buffer", self.post.reflection_blur.srv.as_ref());
        bind_srv(&self.ctx, &by, "s_blur_parameters_buffer", self.post.reflection_params.srv.as_ref());
        ps_samplers(&self.ctx, &by, &self.states.s_clamp_point);
        bind_sampler(&self.ctx, &by, "s_reflection_buffer", self.states.s_clamp_linear.as_ref());
        self.fullscreen(&by);
        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv().as_ref());
    }

    /// gfx_screen_space_reflections at 0: the environment specular pass is off (fn 0x118c2530: on above 0); 1 draws it at half
    /// resolution (the table at 0x11cca8fc: 0, 0.5, 1).
    /// gfx_alpha_blend above 0 (Attila, ToB; the camera's view, with the OIT shaders and buffers): the squared distances (scene units) of
    /// the leaves and grass the order-independent transparency draws (`OIT_RANGE`).
    pub(crate) fn oit_range(&mut self) -> Option<(f32, f32)> {
        if self.settings.alpha_blend < 1 || self.game == super::game::RenderGame::Rome2 || self.env.active {
            return None;
        }

        let (w, h) = (self.gbuffer.w, self.gbuffer.h);
        if self.post.oit.w != w || self.post.oit.h != h {
            self.post.oit = super::targets::OitBuffers::new(&self.dev, w, h, OIT_FRAGMENTS_PER_PIXEL);
        }

        let ready = self.post.oit.ready() && [OIT_LEAF_PS, OIT_GRASS_PS, OIT_RESOLVE_PS].iter().all(|n| self.shader(n).is_some());
        let (lo, hi) = (OIT_RANGE.0 / self.camera.units, OIT_RANGE.1 / self.camera.units);
        ready.then_some((lo * lo, hi * hi))
    }

    /// Three Kingdoms: the depth-stencil's depth into WCE's z / w channel, once the models, the terrain and the grass are drawn, and again
    /// with the waters. The game reads its depth from the depth-stencil: its models leave this channel as it was, and its leaves write
    /// their motion there (`SV_Target3`; 0 / 0 without the last frame's matrices, a black spot in the water over them). The passes after
    /// this read the channel, as in the other games.
    pub(crate) fn fill_depth_channel(&mut self) {
        if self.game != super::game::RenderGame::ThreeKingdoms {
            return;
        }

        let Some(ps) = self.own_shader("wce_tk_depth_channel", DEPTH_CHANNEL_PS, "main", "ps_5_0") else { return };
        self.ctx.set_render_targets(std::slice::from_ref(&self.gbuffer.channels[3].rtv), None);
        self.ctx.set_depth_stencil_state(self.states.ds_off.as_ref(), 0);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.bind(&ps);
        bind_srv(&self.ctx, &ps, "t_depth", self.gbuffer.depth.depth_srv.as_ref());
        self.upload();
        self.fullscreen(&ps);
        null_ps_srvs(&self.ctx, 1);
        self.ctx.set_render_targets(&[], None);
    }

    /// With MSAA, after the G-buffer's last writer (the decals): the game's `ps_resolve_Nx` (resolve_depth_buffer.hlsl, the farthest
    /// sample) writes the MS depth into the one-sample depth, the scene's channel 4 for the one-sample readers (SSAO, the depth
    /// analysis, the water's refraction, the particles' soft edges, fog, `hdr_to_screen`, the overlays).
    pub(crate) fn resolve_scene_depth(&mut self) {
        let Some(ms) = &self.gbuffer.ms else { return };
        let index = match ms.samples {
            2 => 0,
            4 => 1,
            _ => 2,
        };
        let ms_depth = ms.depth.depth_srv.clone();
        let Some(ps) = self.shader(RESOLVE_DEPTH_PS[index]) else { return };
        self.ctx.set_render_targets(&[], self.gbuffer.dsv.as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_depth_write.as_ref(), 0);
        self.ctx.set_rasterizer_state(self.states.rs_none.as_ref());
        self.ctx.set_viewports(&[viewport(0.0, 0.0, self.gbuffer.w as f32, self.gbuffer.h as f32)]);
        self.bind(&ps);
        bind_srv(&self.ctx, &ps, "t_multisampled_depthbuffer", ms_depth.as_ref());
        self.upload();
        self.fullscreen(&ps);
        null_ps_srvs(&self.ctx, 4);
        self.ctx.set_render_targets(&[], None);
    }

    pub(crate) fn reflections_off(&self) -> bool {
        self.game != super::game::RenderGame::Rome2 && self.settings.reflections == 0
    }

    /// The battle cascade splits (ShadowMapView, fns 0x11794320 / 0x11794430 / 0x11784c00, verified on all three dumps; in game units, the coast dump 2026-10-31):
    /// - far = camera near + sum(row) with the quality row (30, 90, 210, 450) -> 781 (fn 0x11751fc0, table dll+0x1c88aa0);
    /// - range = the depth-buffer analysis (min, max visible view depth, max clamped to far), max *= shadow_split_enlargement_safe_zone (1.05);
    ///   start = min, scale = (max - min) / (far - near);
    /// - s0 = start, s_i = start + scale * (cumulative row)_i; cascade i covers [s_i - 0.1 (s_i - s_(i-1)), s_(i+1)] (shadow_split_blend_fraction
    ///   0.1); g_fFadeRange = (0.1, (s4 - (far - 0.2 (s4 - s3))) / (0.2 (s4 - s3)) * 0.2) (final_shadow_split_blend_fraction 0.2).
    pub(crate) fn pass_shadows(&mut self, scene: &RenderScene, cam: &Camera, aspect: f32, light_dir: Float3, _time_s: f32) {
        self.draw_lists.camera_cull = None;

        // The main camera's (the material pass's surface culls with the same: `terrain_view_jobs`).
        let main_cull = self.camera.view_proj;
        let setup = wce_foundation::profile::Scope::new(SHADOW_SETUP.get_or_init(|| wce_foundation::profile::slot("shadow.setup")));
        // In game units, as the rows (the depth analysis is in scene units); the slices go back to scene units below. Mixed, every
        // cascade came out twice the game's length (coast dump: 9.9, 41, 134, 352, 819 against the editor's 9.8, 73, 261, 700, 1640).
        // Rome 2's cascades by its shadow level (`rome2_cascades`): none at 0, two to four of them; the atlas twice the tile's side.
        // Attila's by its level likewise (`attila_cascades`): none at 0, two (halves of a 1024 map), three or four.
        let rome2 = self.game == super::game::RenderGame::Rome2;
        let level = self.settings.shadow_quality;
        let r2 = if rome2 { super::rome2_cascades(level) } else { None };
        let attila = if rome2 { None } else { super::attila_cascades(level) };
        let shadows_on = self.sun_shadows_on();
        let count = r2.map(|c| c.1).or(attila.map(|c| c.1)).unwrap_or(4);
        let size = match (r2, attila) {
            (Some((tile, _, _)), _) => tile * 2,
            (None, Some((side, _, _))) => side,
            (None, None) if rome2 => self.shadow_map.size,
            (None, None) => SHADOW_SIZE,
        };

        if self.shadow_map.size != size {
            self.shadow_map = ShadowMap::new(&self.dev, size);
        }

        let bounds = super::shadow_bounds(count, rome2);
        self.shadow_map.count = count;
        self.shadow_map.bounds = bounds;

        let u = self.camera.units;
        let rows = if scene.campaign { &SHADOW_ROWS_CAMPAIGN } else { &SHADOW_ROWS };
        let row = rows[attila.map_or(3, |c| c.2)];
        // The camera's near in game units, as the rows (on a campaign map a scene unit is not one: its near, 383 scene units, was taken
        // for 383 game units, and every split sat 383 units off the eye).
        let n = (cam.znear * u).max(1.0);
        // The far end sums the rows of the cascades drawn (`get_current_static_far_split_distance`).
        let far_q = n + row[..count].iter().sum::<f32>();
        let (mut start, mut scale) = (n, 1.0f32);
        self.depth_range.far = far_q;
        // The analysed range is taken only when the camera moved more than `shadow_split_campaign_min_distance_delta` (0.01 game units;
        // the battle's the same) or turned past `shadow_split_min_cosine_angle_delta` (0.999998), and on the first frame; a still camera
        // keeps the splits it had (`SHADOW_MAP_VIEW::update_shadow_near_far_distances`).
        let forward = normalize(cam.target - cam.eye);
        let differs = |eye: Float3, dir: Float3| length(cam.eye - eye) * u > 0.01 || dot(forward, dir) < 0.999_998;
        let moved = self.depth_range.tracked.is_none_or(|(eye, dir)| differs(eye, dir));
        // Not the game's (the low frame rate fix): the range read back was measured frames ago with the camera of then. The game takes
        // one only while the camera moves, so the range it keeps once the camera stops is one measured before the stop: after a quick
        // zoom at a low frame rate the cascades stayed scaled to a view far from the current one (the shadows near the camera lost or
        // coarse) until the camera moved again. The readbacks keep being taken until one measured at the current camera is in.
        let stale = self.depth_range.applied_cam.is_some_and(|(c, _)| differs(c.eye, normalize(c.target - c.eye)));
        if (moved || stale) && self.depth_range.valid {
            self.depth_range.applied = Some((self.depth_range.min, self.depth_range.max));
            self.depth_range.applied_cam = self.depth_range.measured;
            self.depth_range.tracked = Some((cam.eye, forward));
        }
        self.depth_range.current = Some((*cam, aspect));
        if let Some((min, max)) = self.depth_range.applied {
            let (min, max) = match self.depth_range.applied_cam {
                Some((c, a)) if differs(c.eye, normalize(c.target - c.eye)) => shadow_depth_range(&c, a, min, max, cam, cam.znear),
                _ => (min, max),
            };
            let (lo, hi) = (min * u, (max * u).min(far_q) * 1.05);
            if lo < hi {
                start = lo;
                scale = (hi - lo).max(1.0) / (far_q - n);
            }
        }

        // The ends past the cascades drawn stay at FLT_MAX (`update_shadow_splits`); they are computed here on the same rows so the
        // unused slices below still fit (nothing draws into them), and the shader is given FLT_MAX.
        let mut splits = [0.0f32; 5];
        splits[0] = start;
        for i in 1..=4 {
            splits[i] = splits[i - 1] + row[i - 1] * scale;
        }

        let mut slice_near = [0.0f32; 4];
        slice_near[0] = splits[0];
        for i in 1..4 {
            slice_near[i] = splits[i] - 0.1 * (splits[i] - splits[i - 1]);
        }

        // The fade over the last cascade drawn (`set_shared_shadowmap_read_parameters`: its end less the one before it, 0 with one).
        let prev = if count > 1 { splits[count - 1] } else { 0.0 };
        let fade_w = (splits[count] - prev) * 0.2;
        let fade_y = (splits[count] - (far_q - fade_w)).max(1e-4) / fade_w * 0.2;
        for s in splits.iter_mut().chain(slice_near.iter_mut()) {
            *s /= u;
        }

        // Rome 2 (fn 0x114765e0): no depth analysis nor overlap; from the camera's near, its battle row of lengths (game units) for the
        // level. Its light pass reads x, y unprojected: an ortho fit (shadow_fit::fit_rome2).
        if rome2 {
            let r2_row = r2.map_or([15.0, 35.0, 90.0, 200.0], |c| c.2);
            splits[0] = n;
            for i in 1..=4 {
                splits[i] = splits[i - 1] + r2_row[i - 1] / u;
            }

            slice_near.copy_from_slice(&splits[..4]);
        }

        // The slices are fitted around the camera relative to the render origin: fitted absolute, 10^5 units from the scene's origin, the
        // light's matrices lost their precision once moved back to the origin and the shadows (the trees' most) flickered as the camera moved.
        let o = self.camera.origin;
        let cam_view = cam.view_from(o);
        let inv_view = inverse(&cam_view);
        let view_dir = normalize(cam.target - cam.eye);
        let side = normalize(cross(cam.up, view_dir));

        let mut matrices = [0.0f32; 64];
        // The cascades for the shaders (relative positions) and for culling (absolute).
        let mut light_rel = [Float4x4::IDENTITY; 4];
        let mut light_vp = [Float4x4::IDENTITY; 4];
        let mut texel_c = [0.0f32; 4];
        // What casts on the slice each cascade shows, and how far around a point its filter reads (far more than it does). Rome 2's shader
        // may choose its cascades another way: none.
        let mut reaches: [Option<(ShadowReach, f32)>; 4] = Default::default();
        let mut slices = [(0.0f32, 0.0f32); 4];
        for c in 0..4 {
            // The frustum slice's corners (fn 0x11698df0), fitted as the game does (shadow_fit.rs).
            let pts: [Float3; 8] = std::array::from_fn(|k| {
                let d = if k & 4 != 0 { splits[c + 1] } else { slice_near[c] };
                let (hx, hy) = cam.half_extents(d, aspect);
                let v = Float3::new(if k & 1 != 0 { 1.0 } else { -1.0 } * hx, if k & 2 != 0 { 1.0 } else { -1.0 } * hy, d);
                inv_view.transform_point(v)
            });

            let tile = (self.shadow_map.size / 2) as f32;
            if rome2 {
                // Fitted in game units (the texel snap is the game's); `light_rel` takes scene units.
                let fit = shadow_fit::fit_rome2(&pts.map(|p| p * u), light_dir, tile);
                let g = fit.view_proj;
                let mut rel = g;
                for r in &mut rel.m {
                    for v in r.iter_mut().take(3) {
                        *v *= u;
                    }
                }

                light_rel[c] = rel;
                light_vp[c] = rel * translation(-o);
                texel_c[c] = fit.width / u / tile;

                // The atlas (fn 0x1141f840): x scale + offset to the tile's centre (and half a texel), y flipped.
                let size = self.shadow_map.size as f32;
                let (ox, oy) = ((SHADOW_BOUNDS[c][0] * size + 0.5) / size + 0.25, (SHADOW_BOUNDS[c][1] * size + 0.5) / size + 0.25);
                let mut m = g;
                m.m[0] = std::array::from_fn(|k| 0.25 * g.m[0][k] + ox * g.m[3][k]);
                m.m[1] = std::array::from_fn(|k| -0.25 * g.m[1][k] + oy * g.m[3][k]);
                matrices[c * 16..c * 16 + 16].copy_from_slice(m.data());
                continue;
            }

            // Fitted in game units (the pull-back and the warp's near distance are the game's numbers), then taking scene units.
            let pull_back = if scene.campaign { shadow_fit::DEPTH_OFFSET_CAMPAIGN } else { shadow_fit::DEPTH_OFFSET };
            let warped = !(self.game == super::game::RenderGame::ThreeKingdoms && cam.is_ortho());
            let mut fit = shadow_fit::fit(&pts.map(|p| p * u), light_dir, view_dir, side, slice_near[c] * u, pull_back, warped);
            for r in &mut fit.view_proj.m {
                for v in r.iter_mut().take(3) {
                    *v *= u;
                }
            }

            fit.width /= u;
            light_rel[c] = fit.view_proj;
            light_vp[c] = fit.view_proj * translation(-o);
            texel_c[c] = fit.width / tile;

            // The first from the camera itself (a pixel before the range measured takes it), the last a little past its end.
            let (from, to) = (if c == 0 { cam.znear } else { slice_near[c] }, splits[c + 1] * if c + 1 == count { 1.05 } else { 1.0 });
            slices[c] = (from, to);
            let eye = cam.eye - o;
            let slice = std::array::from_fn(|k| {
                let d = if k & 4 != 0 { to } else { from };
                let (hx, hy) = cam.half_extents(d, aspect);
                inv_view.transform_point(Float3::new(if k & 1 != 0 { hx } else { -hx }, if k & 2 != 0 { hy } else { -hy }, d)) - eye
            });
            reaches[c] = Some((ShadowReach::new(&slice, light_dir, cam.eye), texel_c[c] * 16.0));

            // World -> atlas uv (y down) + depth: the lighting shader's lookup.
            // The cascade's square light view squeezed into its rectangle (`calculate_split_matrix`: the viewport over the map).
            let [x0, y0, x1, y1] = bounds[c];
            let mut to_uv = Float4x4::IDENTITY;
            to_uv.m[0][0] = 0.5 * (x1 - x0);
            to_uv.m[0][3] = 0.5 * (x0 + x1);
            to_uv.m[1][1] = -0.5 * (y1 - y0);
            to_uv.m[1][3] = 0.5 * (y0 + y1);
            matrices[c * 16..c * 16 + 16].copy_from_slice(game_clip(&(to_uv * light_rel[c]), self.camera.units).data());
        }

        drop(setup);
        // Render the casters into the four quadrants.
        let vs = self.shader(SHADOW_VS);
        let ps = self.shader(SHADOW_PS);
        let alpha_ps = self.shader(SHADOW_ALPHA_PS);
        self.ctx.set_render_targets(&[], None);
        if let Some(dsv) = &self.shadow_map.dsv {
            self.ctx.clear_depth_stencil_view(dsv, D3D11_CLEAR_DEPTH, 1.0, 0);
        }

        if let (Some(vs), Some(ps)) = (vs, ps)
            && (self.draw_lists.draws.items() > 0 || self.draw_lists.terrain_draws.items() > 0)
            && shadows_on
            && let Some(layout) = self.layout(&vs, "rigid_std", &rigid_layout())
        {
            self.ctx.set_input_layout(Some(&layout));
            self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.set_render_targets(&[], self.shadow_map.dsv.as_ref());
            self.ctx.set_depth_stencil_state(self.states.ds_sky.as_ref(), 0);
            self.ctx.set_depth_stencil_state(self.states.ds_gbuffer.as_ref(), 0);
            let (rs_shadow, rs_shadow_terrain) = if rome2 {
                (self.states.rs_shadow_rome2.clone(), self.states.rs_shadow_terrain_rome2.clone())
            } else {
                (self.states.rs_shadow.clone(), self.states.rs_shadow_terrain.clone())
            };

            self.ctx.set_rasterizer_state(rs_shadow.as_ref());

            // Rome 2 culls the rigid casters' light-facing faces (a capture of a battle: CullMode BACK in its light space, depth bias 1, slope 2;
            // only the swaying vegetation draws two-sided). The editor's light space is mirrored against the game's (front faces are the
            // light-facing ones here): FRONT. Two-sided, or culling the other side, a roof's own top was in the map and shaded it in bands.
            let rs_shadow_rigid = if rome2 { self.states.rs_shadow_rome2_front.clone() } else { rs_shadow.clone() };

            let tree_shaders = self.tree_shadow_shaders();
            let tree_layout = self.shader(TREE_BRANCH_VS).and_then(|tvs| self.layout(&tvs, "tree", &tree_layout(self.game)));
            let billboard_layout = self.shader(TREE_BILLBOARD_VS).and_then(|bvs| self.layout(&bvs, "tree_billboard", &billboard_layout()));
            let vegetation_layout = self
                .game
                .has_campaign_vegetation()
                .then(|| self.shader(CAMPAIGN_VEGETATION_VS))
                .flatten()
                .and_then(|cvs| self.layout(&cvs, "campaign_vegetation", &campaign_vegetation_layout(self.game)));
            let (terrain_draws, draws) = (std::mem::take(&mut self.draw_lists.terrain_draws), std::mem::take(&mut self.draw_lists.draws));
            let (mut vis_terrain, mut vis) = (std::mem::take(&mut self.draw_lists.vis_terrain), std::mem::take(&mut self.draw_lists.vis));
            let terrain_material = self.terrain.active && !self.env.active;
            // The terrain's views planned at once, on threads (`terrain_view_jobs`): the cascades' (as `draw_terrain_shadow` takes
            // them below) and the material pass's surface (the main camera's, set before this pass), each a walk of the frame's terrains.
            let view_jobs = if terrain_material {
                let mut views: Vec<(super::terrain::TerrainView, Float4x4, f32)> = vec![];
                if !rome2 {
                    views.push((super::terrain::TerrainView::Surface, main_cull, 0.0));
                }
                if !scene.campaign || self.settings.shadow_quality >= 3 {
                    for c in 0..count {
                        let texel = if scene.campaign { texel_c[c] } else { 0.0 };
                        views.push((super::terrain::TerrainView::Shadow, light_vp[c], texel));
                    }
                }
                self.terrain_view_jobs(scene, &views)
            } else {
                None
            };
            // The units' shadows end at the lowest ground a slice shows, and what stands in holes under it.
            if terrain_material && !scene.campaign && terrain_draws.items() == 0 {
                let floors = self.lowest_ground(&main_cull, cam, slices);
                for ((reach, _), floor) in reaches.iter_mut().zip(floors).filter_map(|(r, f)| Some((r.as_mut()?, f))) {
                    *reach = std::mem::take(reach).above(floor.map(|y| y - HOLES_DEPTH / u));
                }
            }

            // Every cascade's view, and the models in each culled at once on the pool (one after another, four small culls left most of
            // it idle); the terrain's own draw set only without the material terrain, which casts with its own shaders
            // (`draw_terrain_shadow`), its cull thrown away.
            let cascade_views: Vec<DrawView> = (0..count)
                .map(|c| DrawView {
                    // Attila's casters past the light box's sunward face still cast, their depth clamped (`States::rs_shadow`).
                    frustum: if rome2 {
                        Frustum::from_view_projection(&light_vp[c])
                    } else {
                        Frustum::from_view_projection(&light_vp[c]).without_near()
                    },
                    eye: cam.eye,
                    distance: crate::draw_set::ortho_distance(&cam.projection(1.0)),
                    shadow: true,

                    // The levels of detail by the distance from the camera, as the surfaces they shade (a level coarser by the cascade's
                    // index put the trees under a camera looking down, all in the last cascade with a narrow depth range, at their last,
                    // camera-facing level: their shadows turned with the camera or went). A caster smaller than a couple of shadow
                    // texels leaves no shadow.
                    lod_scale: self.settings.lod_scale,
                    min_radius: texel_c[c] * self.settings.shadow_min_texels,
                    quality: self.lod_quality(),
                    campaign_trees: self.campaign_trees(),
                    ..Default::default()
                })
                .collect();
            // Beside the terrain's plans (`TerrainPlanner::run`): both on the pool, each leaving it partly idle alone.
            // The camera's own cull too, for the G-buffer pass after this one (on a campaign map its vegetation goes by the camera that
            // is set after this pass, so not there).
            // The sea's textures of this frame as well: nothing of theirs waits for a pass.
            let mut sea = self.sea_texels();
            let camera_view = (!self.camera.campaign).then(|| (self.camera_view(1.0), self.oit_range()));
            let ((planned, camera_cull), mut culled): ((Vec<super::terrain::PreparedView>, Option<CameraCull>), Vec<Visible>) = {
                use rayon::prelude::*;
                wce_prof!("shadow.join");
                let draws = &draws;
                let planner = self.terrain_planner();
                rayon::join(
                    || {
                        let (_, made) = rayon::join(
                            || sea.iter_mut().for_each(super::ocean::SeaTexels::fill),
                            || {
                                rayon::join(
                                    || view_jobs.as_ref().map(|j| planner.run(j)).unwrap_or_default(),
                                    || camera_view.map(|(view, near)| CameraCull::new(draws, view, near)),
                                )
                            },
                        );
                        made
                    },
                    || {
                        cascade_views
                            .par_iter()
                            .map(|view| {
                                let mut v = Visible::default();
                                draws.cull(view, &mut v);
                                v
                            })
                            .collect()
                    },
                )
            };
            self.keep_terrain_views(planned);
            self.keep_sea_texels(sea);

            // Every cascade's instances and the camera's written at once. The material terrain casts with the game's terrain shadow shaders
            // below, not as legacy patches.
            let mut culled_terrain = vec![Visible::default(); count];
            if !terrain_material {
                cascade_views.iter().zip(&mut culled_terrain).for_each(|(view, v)| terrain_draws.cull(view, v));
            }

            let mut camera_cull = camera_cull;
            let mut views = culled_terrain.iter().zip(&culled).flat_map(|(t, v)| [(&terrain_draws, t), (&draws, v)]).collect::<Vec<_>>();
            views.extend(camera_cull.as_ref().map(|c| (&draws, &c.vis)));
            let firsts = self.upload_views(&views);
            if let (Some(c), Some(&first)) = (&mut camera_cull, firsts.last()) {
                c.uploaded = Some((self.draw_lists.ring.generation, first));
            }

            self.draw_lists.camera_cull = camera_cull;

            for c in 0..count {
                self.ctx.set_input_layout(Some(&layout));
                self.ctx.set_viewports(&[shadow_viewport(bounds[c], self.shadow_map.size)]);
                self.cbs.set_m("camera_VS_PS", "view_projection", game_clip(&light_rel[c], self.camera.units).data());
                self.upload();
                self.bind(&vs);
                self.bind(&ps);
                for &slot in vs.textures.values() {
                    self.ctx.vs_set_shader_resources(slot, std::slice::from_ref(&self.res.instance_ids_srv));
                }

                vis_terrain = std::mem::take(&mut culled_terrain[c]);
                vis = std::mem::take(&mut culled[c]);
                let firsts = [firsts[c * 2], firsts[c * 2 + 1]];
                for v in [&vis_terrain, &vis] {
                    self.draw_stats.views += 1;
                    self.draw_stats.instances += v.instances() as u64;
                }

                self.ctx.set_vertex_buffers(
                    1,
                    std::slice::from_ref(&self.draw_lists.ring.buffer),
                    &[(size_of::<RigidInstance>() as u32)],
                    &[0],
                );
                self.ctx.set_rasterizer_state(rs_shadow_rigid.as_ref());
                // A model's static ropes (`#ropes`) cast none here: their vertices aren't the rigid layout. The moving ropes cast theirs below.
                let rigid = |m: &GpuMesh| {
                    !m.kind.is_tree()
                        && !m.own_water()
                        && !matches!(m.kind, MeshKind::Water | MeshKind::Rope | MeshKind::CampaignVegetation)
                };
                let alpha_tested = |m: &GpuMesh| alpha_ps.is_some() && m.alpha_mode == 1;
                let rigid_scope =
                    wce_foundation::profile::Scope::new(SHADOW_RIGID.get_or_init(|| wce_foundation::profile::slot("shadow.rigid")));
                let (instances, triangles) =
                    self.draw_batches([&terrain_draws, &draws], [&vis_terrain, &vis], firsts, |_, m| rigid(m) && !alpha_tested(m));
                self.draw_stats.shadow_instances += instances;
                self.draw_stats.shadow_triangles += triangles;
                // The alpha-tested ones on their diffuse's alpha, as the game casts them.
                if let Some(aps) = &alpha_ps {
                    self.bind(aps);
                    ps_samplers(&self.ctx, aps, &self.states.s_wrap_linear);
                    let (instances, triangles) = self.draw_batches([&terrain_draws, &draws], [&vis_terrain, &vis], firsts, |r, m| {
                        if !(rigid(m) && alpha_tested(m)) {
                            return false;
                        }

                        let srv = m.tex[crate::model_cache::TEX_DIFFUSE].read().ok().and_then(|t| t.srv.clone());
                        bind_srv(&r.ctx, aps, "s_diffuse_map", srv.as_ref().or(r.res.white_srv.as_ref()));
                        true
                    });
                    self.draw_stats.shadow_instances += instances;
                    self.draw_stats.shadow_triangles += triangles;
                    self.bind(&ps);
                }
                drop(rigid_scope);
                {
                    wce_prof!("shadow.skinned_ropes");
                    self.draw_skinned_shadow(&cascade_views[c].frustum, reaches[c].as_ref());
                    self.draw_ropes_shadow();
                }
                self.ctx.set_rasterizer_state(rs_shadow.as_ref());
                // The campaign's terrain casts only at the top shadow quality (fn 0x118debf0 skips the shadow pass unless
                // `terrain_enable_shadows`, set for the campaign at the shadow view's quality index 2: gfx_shadow_quality 3).
                if terrain_material && (!scene.campaign || self.settings.shadow_quality >= 3) {
                    self.ctx.set_rasterizer_state(rs_shadow_terrain.as_ref());
                    // On a campaign map, the patches' stride by the cascade's texel (`draw_terrain_shadow`).
                    let texel = if scene.campaign { texel_c[c] } else { 0.0 };
                    self.draw_stats.shadow_triangles += self.draw_terrain_shadow(scene, &light_vp[c], &light_rel[c], texel);
                    self.ctx.set_rasterizer_state(rs_shadow.as_ref());
                    self.ctx.set_vertex_buffers(
                        1,
                        std::slice::from_ref(&self.draw_lists.ring.buffer),
                        &[(size_of::<RigidInstance>() as u32)],
                        &[0],
                    );
                }

                // The trees, with their own vertex format and shaders, alpha-tested on their diffuse map.
                let _trees =
                    wce_foundation::profile::Scope::new(SHADOW_TREES.get_or_init(|| wce_foundation::profile::slot("shadow.trees")));
                for (kind, pair) in &tree_shaders {
                    let Some((tvs, tps)) = pair else { continue };
                    let kind_layout = match kind {
                        MeshKind::TreeBillboard => &billboard_layout,
                        MeshKind::CampaignVegetation => &vegetation_layout,
                        _ => &tree_layout,
                    };
                    let Some(kind_layout) = kind_layout else { continue };
                    self.ctx.set_input_layout(Some(kind_layout));
                    self.bind(tvs);
                    self.bind(tps);
                    bind_srv(&self.ctx, tps, "s_dissolve_map", self.res.white_srv.as_ref());
                    ps_samplers(&self.ctx, tps, &self.states.s_wrap_linear);
                    let (instances, triangles) = self.draw_batches([&terrain_draws, &draws], [&vis_terrain, &vis], firsts, |r, m| {
                        if m.kind != *kind {
                            return false;
                        }

                        let srv = r.vegetation_diffuse(m);
                        bind_srv(&r.ctx, tps, "s_diffuse_map", srv.as_ref());
                        bind_srv(&r.ctx, tps, "s_diffuse_map_tree", srv.as_ref());
                        if r.game == super::game::RenderGame::ThreeKingdoms {
                            r.bind_tk_tree(tps, m, srv);
                        }

                        true
                    });

                    self.draw_stats.shadow_instances += instances;
                    self.draw_stats.shadow_triangles += triangles;
                }
            }

            self.tk_tint_white();
            self.draw_lists.terrain_draws = terrain_draws;
            self.draw_lists.draws = draws;
            self.draw_lists.vis_terrain = vis_terrain;
            self.draw_lists.vis = vis;
        }

        // No grass on a campaign map (the game's campaign frame has none).
        if shadows_on && !scene.campaign {
            self.ctx.set_render_targets(&[], self.shadow_map.dsv.as_ref());
            self.ctx.set_depth_stencil_state(self.states.ds_gbuffer.as_ref(), 0);
            self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.draw_grass_shadows(scene, &light_rel[..count], cam.eye);
        }

        self.ctx.set_render_targets(&[], None);

        // shadowmap_PS as the game fills it (the layout and constants from the memory dump).
        let size = self.shadow_map.size as f32;
        self.cbs.set_f("shadowmap_PS", "g_vHardShadowBufferSize", &[size, size, 1.0 / size, 1.0 / size]);
        self.cbs.set_f("shadowmap_PS", "g_amHardSplit", &matrices);
        self.camera.shadow_splits = matrices;

        // float[5], a 16-byte stride.
        let mut dist = [0.0f32; 17];
        for (i, split) in splits.iter().enumerate() {
            dist[i * 4] = if i <= count || rome2 { *split * self.camera.units } else { f32::MAX };
        }

        self.cbs.set_f("shadowmap_PS", "g_split_distances", &dist);
        self.camera.split_distances = dist;
        self.cbs.set_f("shadowmap_PS", "g_split_uv_texture_bounds", bounds.as_flattened());
        self.cbs.set_f("shadowmap_PS", "g_fFadeRange", &[0.1, fade_y]);
        self.cbs.set_f("shadowmap_PS", "g_sample_bias", &[0.0]);
        // The game's (RenderDoc, the campaign's capture A; no shader the editor runs reads it).
        self.cbs.set_f("shadowmap_PS", "g_vSoftShadowBufferSize", &[1.0; 4]);
        self.cbs.set_f("shadowmap_PS", "g_iSplitCount", &[if shadows_on { count as f32 } else { 0.0 }]);
        self.cbs.set_f("shadowmap_PS", "g_shadow_light_direction", &[light_dir.x, light_dir.y, light_dir.z]);

        // Rome 2's light pass picks the cascade by the number of split ends the pixel's view depth (game units) is past, shades nothing
        // beyond the shadow range, blends a cascade into the next over g_fFadeRange.x and fades out over .y before the last split; past them
        // its baked shadows (shadow_baked.rs). The game's values (fn 0x1147aa90): range `shadow_farz` 360 at every level, fade (3, half the
        // next to last split end), sample bias 0.1 (battle). With fewer than four cascades the shader takes no cascade past the count
        // (`g_iSplitCount`): the unused ends out of reach. docs/re/rome2_renderer.md.
        if rome2 {
            let end = |i: usize| if i <= count { splits[i] * u } else { 1.0e9 };
            self.cbs.set_f("shadowmap_PS", "g_vSplitDepth", &[end(1), end(2), end(3), end(4)]);
            self.cbs.set_f("shadowmap_PS", "g_vShadowRange", &[360.0, 0.0, 0.0, 0.0]);
            self.cbs.set_f("shadowmap_PS", "g_fFadeRange", &[3.0, end(count - 1) * 0.5]);
            self.cbs.set_f("shadowmap_PS", "g_sample_bias", &[0.1]);
        }

        self.pass_baked_shadows(scene, cam, light_dir);
    }

    pub(crate) fn pass_fog(&mut self) {
        if self.game == super::game::RenderGame::ThreeKingdoms {
            return self.pass_fog_3k();
        }

        let Some(ps) = self.scene_shader(FOG_PS) else { return };
        if !self.settings.fog {
            return;
        }

        self.ctx.set_render_targets(&[], None);
        self.bind(&ps);
        bind_srv(&self.ctx, &ps, "gbuffer_channel_4_sampler", self.gbuffer.depth_srv().as_ref());
        self.bind_gbuffer_ms(&ps);
        let sky = self.sky_srv();
        bind_srv(&self.ctx, &ps, "s_sky", sky.as_ref());
        ps_samplers(&self.ctx, &ps, &self.states.s_clamp_point);
        bind_sampler(&self.ctx, &ps, "s_sky", self.states.s_clamp_linear.as_ref());

        // Fog over geometry only (stencil 1): sky pixels keep the sky.
        self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv_read_depth().as_ref());
        self.ctx.set_depth_stencil_state(self.states.ds_geometry.as_ref(), 1);
        self.ctx.set_blend_state(self.states.bs_alpha.as_ref());

        self.upload();
        self.fullscreen(&ps);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        null_ps_srvs(&self.ctx, 8);
    }
}

/// The noise textures 3K's fog and sky read (`t_volume_noise`: 128^3 R8; `t_2d_noise`: 512^2 BC1): the game binds these files' bytes
/// exactly (a RenderDoc capture).
const TK_VOLUME_NOISE: &str = "commontextures/noise3d.dds";
const TK_2D_NOISE: &str = "commontextures/noise_perlin_octave.dds";

impl Renderer {
    /// The fog's and the sky's noise textures (None while loading).
    pub(crate) fn tk_fog_noise(&self) -> (Option<ID3D11ShaderResourceView>, Option<ID3D11ShaderResourceView>) {
        let srv = |p: &str| self.textures.get(p, false).and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
        (srv(TK_VOLUME_NOISE), srv(TK_2D_NOISE))
    }

    /// Three Kingdoms' battle fog, as the game draws it (a RenderDoc capture): `battlefog ps40_main_extinction_lq` multiplies the
    /// light buffer (Zero / SrcColor), then `ps40_main_inscattering` (the `enable_shadows` one while there are cascades) adds the fog's
    /// light (One / One), over the geometry. Both read the scene depth and the `fog` / `fog_legacy` constants (`apply_environment`). The
    /// in-scattering scales its density by the 3D noise's mean along the ray (`tk_fog_noise`): without it the fog near by has no light. It
    /// reads the cascades by `ld` (`t_dynamic_shadows`: `tk_shadow_slices`).
    fn pass_fog_3k(&mut self) {
        if !self.settings.fog || self.tk_fog.is_none() {
            return;
        }

        // The cascades (`shadowmap_PS`, as the mask pass sets it; no static shadows).
        let cascades = self.tk_shadow_slices();
        let inscattering = if cascades.is_some() {
            "dx11_battlefog.hlsl_enable_shadows_sm_5_0__ps_ps40_main_inscattering"
        } else {
            "dx11_battlefog.hlsl_sm_5_0__ps_ps40_main_inscattering"
        };
        let ext = self.shader("dx11_battlefog.hlsl_sm_5_0__ps_ps40_main_extinction_lq");
        let (Some(ext), Some(ins)) = (ext, self.shader(inscattering)) else { return };

        let (volume, flat) = self.tk_fog_noise();
        for (ps, blend) in [(&ext, self.states.bs_multiply.clone()), (&ins, self.states.bs_add_one.clone())] {
            self.ctx.set_render_targets(&[], None);
            self.bind(ps);
            bind_srv(&self.ctx, ps, "gbuffer_channel_4_texture", self.gbuffer.depth_srv().as_ref());
            bind_srv(&self.ctx, ps, "t_volume_noise", volume.as_ref());
            bind_srv(&self.ctx, ps, "t_2d_noise", flat.as_ref());
            bind_srv(&self.ctx, ps, "t_dynamic_shadows", cascades.as_ref());
            bind_srv(&self.ctx, ps, "t_static_shadows", cascades.as_ref());
            // The in-scattering's ambient light (the directional light has set its constants).
            self.bind_tk_sh(ps);
            ps_samplers(&self.ctx, ps, &self.states.s_wrap_linear);
            // Over geometry only (stencil 1): the sky keeps the sky.
            self.ctx.set_render_targets(&[self.gbuffer.scene_hdr_rtv()], self.gbuffer.scene_dsv_read_depth().as_ref());
            self.ctx.set_depth_stencil_state(self.states.ds_geometry.as_ref(), 1);
            self.ctx.set_blend_state(blend.as_ref());
            self.upload();
            self.fullscreen(ps);
        }

        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        null_ps_srvs(&self.ctx, 16);
    }
}

static SHADOW_SETUP: std::sync::OnceLock<&'static wce_foundation::profile::Slot> = std::sync::OnceLock::new();
static SHADOW_RIGID: std::sync::OnceLock<&'static wce_foundation::profile::Slot> = std::sync::OnceLock::new();
static SHADOW_TREES: std::sync::OnceLock<&'static wce_foundation::profile::Slot> = std::sync::OnceLock::new();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_range_follows_the_camera() {
        let then = Camera::default();
        let f = normalize(then.target - then.eye);
        // Zoomed in by 20 along the view: the same geometry 20 nearer, the near end clamped to the near plane.
        let now = Camera { eye: then.eye + f * 20.0, target: then.target + f * 20.0, ..then };
        let (lo, hi) = shadow_depth_range(&then, 16.0 / 9.0, 30.0, 200.0, &now, 1.0);
        assert!((lo - 10.0).abs() < 1e-3 && (hi - 180.0).abs() < 1e-3, "{lo} {hi}");
        let (lo, _) = shadow_depth_range(&then, 16.0 / 9.0, 15.0, 200.0, &now, 1.0);
        assert_eq!(lo, 1.0);

        // Turned: the bound widens and still holds the measured slice.
        let now = Camera { target: then.eye + normalize(f + Float3::new(0.2, 0.0, 0.0)) * 50.0, ..then };
        let (lo, hi) = shadow_depth_range(&then, 16.0 / 9.0, 30.0, 200.0, &now, 1.0);
        assert!(lo < 30.0 && hi >= 199.0, "{lo} {hi}");
    }
}
