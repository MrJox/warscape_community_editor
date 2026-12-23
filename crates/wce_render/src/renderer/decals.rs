//! The projected decal pass: the scene's decal entities drawn with the game's rigidprojecteddecal shaders (vs30_main, ps30_diffuse_bugged), after the
//! G-buffer and terrain passes and before the lights.
//!
//! What the shaders do (from their code): the vertex shader draws a box, the instance's 3x4 world matrix (POSITION1..3) times the unit box
//! (POSITION0, -0.5 .. 0.5). The pixel shader rebuilds each pixel's world position from the depth channel (gbuffer_channel_4, z / w, through
//! inv_view_projection), maps it into the box (the `_bugged` shaders: the rows transposed times the offset, over POSITION4^2, the instance's
//! size: the box's inverse), discards it outside, and projects the decal's textures down the box's y axis: uv = (x + 0.5, z + 0.5) (TEd's
//! negative z scale turns v the right way). The plain ps30_diffuse normalises the rows instead and maps uv = (x + 0.5, 0.5 - z): exact only
//! for square or unturned boxes (2026-10-31, gen_dun_medium_final_2's roads). POSITION5 = (tiled, opacity, snow): tiled
//! decals repeat at local * size * g_texture_ratio * 0.1587 with the wrap samplers. It writes the G-buffer normal (channel 1, the decal's normal
//! map in the box's frame), sqrt(albedo) (channel 2) and the snow parameters (channel 3), each with alpha = diffuse alpha * opacity * how much
//! the surface faces the box's y axis (from the G-buffer normal, which it reads: a copy, since channel 1 is written). The blend is the source
//! alpha over the G-buffer's colour channels; the alpha channels (gloss, mask, material id) are kept.
//!
//! The boxes are drawn where they are behind the scene (depth test greater or equal, no write), both sides (the camera may be inside one).
//! Only the pixels with stencil bit `DECAL_RECEIVER` take them: the ground, the TerrainBlend meshes and the buildings and props, as the
//! game marks them with decals on (not the grass; trees and ropes not captured, left out). The boxes come refitted to the ground
//! (`wce_tile::decal_refit`, in the tile document), as the game's.
//!
//! Parallax (ps30_parallax_bugged): the same shader plus three steps of parallax mapping. The `_parallax.dds` maps hold the normal in .w / .y like the
//! `_normal.dds` ones and a height in .z; the uv moves by (height - 0.5) / 2 along the view direction in the box's frame, times POSITION4.w,
//! the instance's `parallax_scale`. POSITION6 (an offset and a turn about y inside the box, which only the parallax shader reads) is 0.
//! The engine picks the parallax shader from the decal mesh's header, not from the files (`RIGID_PROJECTED_DECAL_MESH`'s `m_type`, the
//! u32 at the ProjectedDecal header's +0x100, the V2 / V3 header's +0x118: 1 parallax, loading `_parallax.dds`; 0 diffuse,
//! `_normal.dds`), and first tries the season's files (`<base>_<season>_diffuse.dds` and so on). The editor tells parallax by a
//! `_parallax.dds` existing, looked for first: over Attila's 209 decal models the header's type is 1 exactly where one exists (2 have a
//! `_normal.dds` as well, type 1). No vanilla decal has seasonal files; the editor doesn't look for them.

use std::collections::BTreeMap;

use rayon::prelude::*;
use wce_foundation::math::{Float3, Float4x4};
use wce_foundation::wce_prof;
use wce_scene::render_scene::{EntityId, Payload, RenderScene, StructureChange};

use crate::model_cache::State;

use super::*;
use crate::draw_set::Frustum;
use crate::shader_lib::{bind_sampler, bind_srv};

const DECAL_VS: &str = "dx11_sm_3_0_rigidprojecteddecal.hlsl_vs_vs30_main";
/// The `_bugged` pixel shaders (the engine's `main_bugged` technique; fn 0x116d3fe0 registers both): they map a pixel into the box by
/// the instance rows transposed over the size squared, the exact inverse of the box the vertex shader draws for any turn and proportions,
/// with v = z + 0.5, which TEd's negative z scale turns into the texture's right way up. The plain ones normalise the rows first, exact
/// only for square or unturned boxes: a turned 20 x 5 road decal came out sheared and cut, and the signed z turned every decal over.
const DECAL_PS: &str = "dx11_sm_3_0_rigidprojecteddecal.hlsl_ps_ps30_diffuse_bugged";
const DECAL_PARALLAX_PS: &str = "dx11_sm_3_0_rigidprojecteddecal.hlsl_ps_ps30_parallax_bugged";

/// The plain shaders, where a game has no `_bugged` ones.
const DECAL_PS_PLAIN: &str = "dx11_sm_3_0_rigidprojecteddecal.hlsl_ps_ps30_diffuse";
const DECAL_PARALLAX_PS_PLAIN: &str = "dx11_sm_3_0_rigidprojecteddecal.hlsl_ps_ps30_parallax";

/// Floats of one instance: POSITION1..3 (world rows), POSITION4 (size, parallax scale), POSITION5 (tiled, opacity, snow), POSITION6 (offset
/// and turn inside the box, parallax shader only: 0).
/// A decal is drawn while its radius covers at least this many pixels.
const DECAL_MIN_PIXELS: f32 = 3.0;

/// Attila's six instance rows (POSITION1..6), Three Kingdoms' eight (POSITION1..8: [`tk_instance`]); the buffer's stride is the larger.
const INSTANCE_FLOATS: usize = 32;

/// The decals culled together on a thread.
const CULL_CHUNK: usize = 2048;

static CULLING: std::sync::OnceLock<&'static wce_foundation::profile::Slot> = std::sync::OnceLock::new();

/// The decal pass's state.
#[derive(Default)]
pub(crate) struct DecalGpu {
    box_vb: Option<ID3D11Buffer>,
    box_ib: Option<ID3D11Buffer>,
    inst_vb: Option<ID3D11Buffer>,
    inst_capacity: usize,
    rs: Option<ID3D11RasterizerState>,
    ds: Option<ID3D11DepthStencilState>,
    bs: Option<ID3D11BlendState>,

    /// The G-buffer normal as it was before the decals (the shader reads it while channel 1 is written).
    normal_copy: Target,
    copy_w: u32,
    copy_h: u32,
    copy_samples: u32,

    /// Per decal model: its textures.
    textures: BTreeMap<String, DecalTextures>,

    /// The drawable decals of the scene, sorted by model, rebuilt when the scene changes (its address and revision): a frame only culls them.
    /// Entities that moved without carrying decals (a building's collapsing fragments) don't rebuild them: the move log is followed from
    /// `moved_cursor`, between two structure revisions.
    scene_id: usize,
    revision: u64,
    structure: u64,
    moved_cursor: u64,

    /// The model cache's revision when they were collected (a building's decal boxes come with its model).
    models_revision: u64,

    /// The game units per scene unit and the render origin the instances were made with.
    units: f32,
    origin: Float3,
    models: Vec<String>,
    items: Vec<DecalItem>,

    /// Collected at all (a scene may have none); the structure log as far as they follow it and the first entity id not seen (a map
    /// context's chunks come and go without collecting 100 000 entities again); the mesh entities whose models had not loaded (their
    /// decal boxes come with the model).
    pub(crate) built: bool,
    structure_cursor: u64,
    next_entity: EntityId,
    pending: Vec<EntityId>,
}

/// The textures of a decal model.
#[derive(Clone)]
struct DecalTextures {
    diffuse: String,

    /// `_parallax.dds`, or else `_normal.dds` (may be missing).
    normal: Option<String>,

    /// The normal map is a `_parallax.dds` one: drawn with ps30_parallax.
    parallax: bool,

    /// Three Kingdoms: `_material_map.dds` beside the base colour (the pixel shader writes it to the G-buffer's material target).
    material: Option<String>,
}

/// A Three Kingdoms decal's instance (docs/re/three_kingdoms_renderer.md, "Projected decals"): the box's world rows, their inverse, the
/// texture's tiling and the opacity, the colour multiplier and the flags. ASSUMPTION (the scene has none of these properties): tiling
/// 1 x 1 (the box samples the texture once), white, and the decal's own normal over the surface's (bit 0), as most of the game's props.
fn tk_instance(g: &Float4x4, opacity: f32) -> [f32; INSTANCE_FLOATS] {
    let inv = wce_foundation::math::inverse(g);
    let mut inst = [0.0f32; INSTANCE_FLOATS];
    for row in 0..3 {
        inst[row * 4..row * 4 + 4].copy_from_slice(&g.m[row]);
        inst[12 + row * 4..16 + row * 4].copy_from_slice(&inv.m[row]);
    }

    inst[24..28].copy_from_slice(&[1.0, 1.0, opacity, 0.0]);
    inst[28..32].copy_from_slice(&[1.0, 1.0, 1.0, 1.0 / 255.0]);
    inst
}

/// A decal as the pass draws it.
struct DecalItem {
    entity: EntityId,
    model: u32,
    inst: [f32; INSTANCE_FLOATS],

    /// Bounding sphere: centre and radius.
    sphere: [f32; 4],
}

/// The size of each of a world matrix's axes (the length of its columns).
fn axis_sizes(m: &Float4x4) -> [f32; 3] {
    std::array::from_fn(|c| (m.m[0][c] * m.m[0][c] + m.m[1][c] * m.m[1][c] + m.m[2][c] * m.m[2][c]).sqrt())
}

impl Renderer {
    fn make_decal_resources(&mut self) {
        if self.decals.box_vb.is_some() {
            return;
        }

        let dev = self.dev.clone();
        let d = &mut self.decals;
        let mut verts = vec![];
        for k in 0..8 {
            verts.extend([
                if k & 1 != 0 { 0.5f32 } else { -0.5 },
                if k & 2 != 0 { 0.5 } else { -0.5 },
                if k & 4 != 0 { 0.5 } else { -0.5 },
            ]);
        }

        // Two triangles per face, both sides drawn: a far face passes the depth test where the scene is inside or in front of the box, a near
        // face only where the scene is in front of the box, which the shader discards (outside the box).
        let idx: [u16; 36] = [0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5];
        d.box_vb = immutable_buffer(&dev, &f32_bytes(&verts), D3D11_BIND_VERTEX_BUFFER);
        d.box_ib = immutable_buffer(&dev, &idx.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>(), D3D11_BIND_INDEX_BUFFER);
        let rd = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: false.into(),
            ..Default::default()
        };
        d.rs = dev.create_rasterizer_state(&rd).ok();
        // Only the pixels that take decals (the ground, the TerrainBlend meshes, the buildings and props: stencil bit `DECAL_RECEIVER`), as the game.
        let receiver = D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D11_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
            StencilPassOp: D3D11_STENCIL_OP_KEEP,
            StencilFunc: D3D11_COMPARISON_EQUAL,
        };
        d.ds = dev
            .create_depth_stencil_state(&D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
                StencilEnable: true.into(),
                StencilReadMask: DECAL_RECEIVER,
                StencilWriteMask: 0,
                FrontFace: receiver,
                BackFace: receiver,
            })
            .ok();

        let rgb = (D3D11_COLOR_WRITE_ENABLE_RED | D3D11_COLOR_WRITE_ENABLE_GREEN | D3D11_COLOR_WRITE_ENABLE_BLUE) as u8;
        let over = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ZERO,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: rgb,
        };
        d.bs = if self.game == super::game::RenderGame::ThreeKingdoms {
            // Its shader has mixed the normal with the surface's (two angles, which do not blend), so the target takes it as it is
            // (shaders/techniques/rigid_projected_decal_*.technique).
            let mut desc = D3D11_BLEND_DESC { IndependentBlendEnable: true.into(), ..Default::default() };
            desc.RenderTarget[..3].fill(over);
            desc.RenderTarget[0].BlendEnable = false.into();
            dev.create_blend_state(&desc).ok()
        } else {
            crate::particles::blend_state(&dev, over)
        };
    }

    /// The diffuse and normal map of a decal model (`<model>_diffuse.dds`, `_parallax.dds` or else `_normal.dds`).
    fn decal_textures(&mut self, model: &str) -> DecalTextures {
        if let Some(t) = self.decals.textures.get(model) {
            return t.clone();
        }

        let base = model.strip_suffix(".rigid_model_v2").unwrap_or(model);
        let normal = [format!("{base}_parallax.dds"), format!("{base}_normal.dds")].into_iter().find(|p| self.files.exists(p));
        let parallax = normal.as_deref().is_some_and(|n| n.ends_with("_parallax.dds"));
        // Three Kingdoms' decals: `<model>_base_colour.dds` (physically based, beside `_material_map` and `_height`).
        let diffuse = [format!("{base}_diffuse.dds"), format!("{base}_base_colour.dds")]
            .into_iter()
            .find(|p| self.files.exists(p))
            .unwrap_or_else(|| format!("{base}_diffuse.dds"));
        let material = Some(format!("{base}_material_map.dds")).filter(|p| self.files.exists(p));
        let t = DecalTextures { diffuse, normal, parallax, material };
        self.decals.textures.insert(model.to_owned(), t.clone());
        t
    }

    /// The decal items of entities (decals, and the decal boxes of loaded models; the meshes whose models have not loaded go to
    /// `pending`).
    fn decal_items<'a>(&mut self, scene: &RenderScene, entities: impl Iterator<Item = &'a wce_scene::render_scene::Entity>) {
        let (units, origin) = (self.camera.units, self.camera.origin);
        let tk = self.game == super::game::RenderGame::ThreeKingdoms;
        let d = &mut self.decals;
        let mut index: BTreeMap<String, u32> = d.models.iter().enumerate().map(|(i, m)| (m.clone(), i as u32)).collect();
        let mut push = |d: &mut DecalGpu, entity: EntityId, name: &str, w: &Float4x4, tiled: bool, opacity: f32, parallax: f32| {
            let model = *index.entry(name.to_owned()).or_insert_with(|| {
                d.models.push(name.to_owned());
                (d.models.len() - 1) as u32
            });

            // The shaders get the box in game units; culling keeps the scene's.
            let g = rel_world(w, origin, units);
            let size = axis_sizes(&g);
            let r = 0.5 * (size[0] * size[0] + size[1] * size[1] + size[2] * size[2]).sqrt() / units;
            if tk {
                let inst = tk_instance(&g, opacity);
                d.items.push(DecalItem { entity, model, inst, sphere: [w.m[0][3], w.m[1][3], w.m[2][3], r] });
                return;
            }

            let mut inst = [0.0f32; INSTANCE_FLOATS];
            for row in 0..3 {
                inst[row * 4..row * 4 + 4].copy_from_slice(&g.m[row]);
            }

            inst[12..16].copy_from_slice(&[size[0], size[1], size[2], parallax]);
            // POSITION5 = (tiled, opacity, snow): the decal takes snow while it snows (ASSUMPTION, as the buildings); with snow regions only
            // inside them.
            let snow = if scene.snowy_at(w.m[0][3], w.m[2][3]) { 1.0 } else { 0.0 };
            inst[16..19].copy_from_slice(&[if tiled { 1.0 } else { 0.0 }, opacity, snow]);
            d.items.push(DecalItem { entity, model, inst, sphere: [w.m[0][3], w.m[1][3], w.m[2][3], r] });
        };

        for e in entities {
            if !scene.drawable(e) {
                continue;
            }

            match &e.payload {
                Payload::Decal(decal) => push(d, e.id, &decal.model, &e.world, decal.tiled, decal.opacity, decal.parallax),

                // The decal meshes of a model (rubble around a ruin), once the model has loaded: its world matrix times the decal's box,
                // stretched once over it, opaque.
                Payload::MeshInstance(mi) => match self.models.peek(&mi.model) {
                    (Some(gm), _) => {
                        // Their boxes' z turned over: the `_bugged` shaders' v runs along +z (TEd's decals carry a negative z scale). Three
                        // Kingdoms' shader has v along -z and takes the box as it is.
                        let mut flip = Float4x4::IDENTITY;
                        flip.m[2][2] = if tk { 1.0 } else { -1.0 };
                        for decal in &gm.decals {
                            push(d, e.id, &decal.texture, &(e.world * decal.matrix * flip), false, 1.0, 0.0);
                        }
                    }

                    (None, State::Failed) => {}
                    (None, _) => d.pending.push(e.id),
                },

                _ => {}
            }
        }
    }

    /// Follows the scene since the last collection: removed entities' decals go, added ones' come, meshes whose models loaded since bring
    /// theirs. False when it has to start over (anything structural but removals and payloads of other kinds, a decal carrier moved).
    fn update_decals(&mut self, scene: &RenderScene) -> bool {
        let d = &mut self.decals;
        let models = &self.models;
        let carries = |id: EntityId| {
            scene.find(id).is_some_and(|e| match &e.payload {
                Payload::Decal(_) => true,
                Payload::MeshInstance(mi) => models.peek(&mi.model).0.is_some_and(|m| !m.decals.is_empty()),
                _ => false,
            })
        };

        let mut cursor = d.structure_cursor;
        let Some(log) = scene.structure_since(&mut cursor) else { return false };
        let mut gone: Vec<std::ops::Range<EntityId>> = vec![];
        for c in &log {
            match c {
                StructureChange::Removed(r) => gone.push(r.clone()),
                StructureChange::Payload(id) if !d.items.iter().any(|i| i.entity == *id) && !carries(*id) && !d.pending.contains(id) => {}
                _ => return false,
            }
        }

        if scene.moved_since(&mut d.moved_cursor).is_none_or(|moved| moved.into_iter().any(carries)) {
            return false;
        }

        d.structure_cursor = cursor;
        if !gone.is_empty() {
            gone.sort_by_key(|r| r.start);
            let inside = |id: EntityId| {
                let at = gone.partition_point(|r| r.start <= id);
                at > 0 && gone[at - 1].contains(&id)
            };

            d.items.retain(|i| !inside(i.entity));
            d.pending.retain(|&id| !inside(id));
        }

        // The pending meshes whose models have come, then the entities added since.
        let ready: Vec<EntityId> = d
            .pending
            .iter()
            .copied()
            .filter(|&id| {
                scene.find(id).is_some_and(|e| match &e.payload {
                    Payload::MeshInstance(mi) => matches!(models.peek(&mi.model).1, State::Ready | State::Failed),
                    _ => true,
                })
            })
            .collect();

        d.pending.retain(|id| !ready.contains(id));
        let all = scene.entities();
        let first = all.partition_point(|e| e.id < d.next_entity);
        d.next_entity = scene.next_id();
        let before = self.decals.items.len();
        self.decal_items(scene, ready.iter().filter_map(|&id| scene.find(id)).chain(all[first..].iter()));
        if self.decals.items.len() != before {
            self.decals.items.sort_by_key(|i| i.model);
        }

        true
    }

    /// The scene's drawable decals, sorted by model (see [`DecalGpu::items`]).
    fn collect_decals(&mut self, scene: &RenderScene) {
        let id = scene.uid();
        let models_revision = self.models.revision();
        let units = self.camera.units;
        // A new render origin moves the instances only (their translations from the absolute positions, as rel_world makes them).
        let o = self.camera.origin;
        let d = &mut self.decals;
        if d.scene_id == id && d.units == units && d.built && d.origin != o {
            wce_prof!("render.decals_origin");
            for item in &mut d.items {
                (item.inst[3], item.inst[7], item.inst[11]) =
                    ((item.sphere[0] - o.x) * units, (item.sphere[1] - o.y) * units, (item.sphere[2] - o.z) * units);
            }

            d.origin = o;
        }

        let d = &self.decals;
        let same = d.scene_id == id && d.units == units && d.origin == o && d.built;
        if same && d.revision == scene.content_revision() && d.models_revision == models_revision {
            return;
        }

        if same && self.update_decals(scene) {
            let d = &mut self.decals;
            (d.revision, d.structure, d.models_revision) = (scene.content_revision(), scene.structure_revision(), models_revision);
            return;
        }

        wce_prof!("render.collect_decals");
        let d = &mut self.decals;
        d.units = units;
        d.origin = self.camera.origin;
        d.scene_id = id;
        d.revision = scene.content_revision();
        d.structure = scene.structure_revision();
        let _ = scene.moved_since(&mut d.moved_cursor);
        let _ = scene.structure_since(&mut d.structure_cursor);
        d.next_entity = scene.next_id();
        d.models_revision = models_revision;
        d.items.clear();
        d.models.clear();
        d.pending.clear();
        d.built = true;
        self.decal_items(scene, scene.entities().iter());
        self.decals.items.sort_by_key(|i| i.model);
    }

    pub(crate) fn pass_decals(&mut self, scene: &RenderScene) {
        wce_prof!("render.decals");
        self.collect_decals(scene);
        self.set_snowing(self.snow_region.unwrap_or(self.snow_weather));

        let culling = wce_foundation::profile::Scope::new(CULLING.get_or_init(|| wce_foundation::profile::slot("decals.cull")));
        // The visible decals, in runs of one model.
        let frustum = Frustum::from_view_projection(&self.camera.view_proj);

        // Decals smaller than a few pixels on screen are skipped (ASSUMPTION: the game's own decal distance was not traced; a map context
        // around a city has some 180,000 of them).
        let (eye, distance, min_ratio) = (self.camera.eye, self.camera.distance, DECAL_MIN_PIXELS * self.camera.px_ratio);
        // In chunks on the pool, their instances and runs one after the other: the list's order.
        let seen = |item: &DecalItem| {
            let (dx, dy, dz) = (item.sphere[0] - eye.x, item.sphere[1] - eye.y, item.sphere[2] - eye.z);
            let r = item.sphere[3] / min_ratio;
            !frustum.outside(&item.sphere[..3], item.sphere[3]) && distance.map_or(dx * dx + dy * dy + dz * dz, |d| d * d) <= r * r
        };
        let parts = self
            .decals
            .items
            .par_chunks(CULL_CHUNK)
            .map(|items| {
                let mut instances: Vec<f32> = vec![];
                let mut runs: Vec<(u32, u32)> = vec![];
                for item in items.iter().filter(|i| seen(i)) {
                    instances.extend_from_slice(&item.inst);
                    match runs.last_mut() {
                        Some(run) if run.0 == item.model => run.1 += 1,
                        _ => runs.push((item.model, 1)),
                    }
                }

                (instances, runs)
            })
            .collect::<Vec<_>>();
        let mut runs: Vec<(u32, u32)> = vec![];
        for &(model, count) in parts.iter().flat_map(|p| &p.1) {
            match runs.last_mut() {
                Some(run) if run.0 == model => run.1 += count,
                _ => runs.push((model, count)),
            }
        }

        drop(culling);
        let total = parts.iter().map(|p| p.0.len()).sum::<usize>() / INSTANCE_FLOATS;
        if total == 0 {
            return;
        }

        let (Some(vs), Some(plain_ps)) = (self.shader(DECAL_VS), self.scene_shader(DECAL_PS).or_else(|| self.scene_shader(DECAL_PS_PLAIN)))
        else {
            return;
        };
        let parallax_ps = self.scene_shader(DECAL_PARALLAX_PS).or_else(|| self.scene_shader(DECAL_PARALLAX_PS_PLAIN));
        self.make_decal_resources();
        let tk = self.game == super::game::RenderGame::ThreeKingdoms;
        let rows = if tk { 8 } else { 6 };
        let el: Vec<InputElement> = std::iter::once(element(c"POSITION", 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0, false))
            .chain((1..=rows).map(|i| element(c"POSITION", i, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, (i - 1) * 16, true)))
            .collect();
        let Some(layout) = self.layout(&vs, "projected_decal", &el) else { return };

        // One buffer for every visible decal, the models' runs one after the other.
        if total > self.decals.inst_capacity {
            self.decals.inst_capacity = (total * 2).max(4096);
            self.decals.inst_vb = dynamic_buffer(&self.dev, self.decals.inst_capacity * INSTANCE_FLOATS * 4, D3D11_BIND_VERTEX_BUFFER);
        }

        let Some(inst_vb) = self.decals.inst_vb.clone() else { return };
        let Ok(mut mapped) = self.ctx.map(&inst_vb, 0, D3D11_MAP_WRITE_DISCARD, 0) else { return };
        let mut at = 0;
        for (instances, _) in &parts {
            if !mapped.write(at, instances) {
                return;
            }

            at += size_of_val(instances.as_slice());
        }

        drop(mapped);

        // The G-buffer normal before the decals.
        let (w, h, samples) = (self.gbuffer.w, self.gbuffer.h, self.gbuffer.samples());
        if self.decals.normal_copy.tex.is_none()
            || self.decals.copy_w != w
            || self.decals.copy_h != h
            || self.decals.copy_samples != samples
        {
            self.decals.normal_copy = super::targets::make_target_ms(&self.dev, w, h, DXGI_FORMAT_R8G8B8A8_UNORM, samples);
            (self.decals.copy_w, self.decals.copy_h, self.decals.copy_samples) = (w, h, samples);
        }

        let normals = self.gbuffer.ms.as_ref().map_or_else(|| self.gbuffer.channels[0].tex.clone(), |m| m.channels[0].tex.clone());
        if let (Some(dst), Some(src)) = (&self.decals.normal_copy.tex, &normals) {
            self.ctx.copy_resource(dst, src);
        }

        let cbs = &mut self.cbs;
        cbs.set_f("projected_decal_PS", "g_viewport_offset_scale", &[0.0, 0.0, 1.0, 1.0]);
        cbs.set_f("projected_decal_PS", "g_texture_ratio", &[1.0, 1.0]);
        cbs.set_i("projected_decal_PS", "g_is_campaign", i32::from(scene.campaign));
        cbs.set_f("shroud_PS", "g_shroud_enabled", &[if self.shroud.fog_on { 1.0 } else { 0.0 }]);
        self.upload();

        let rtvs = self.gbuffer.scene_rtvs()[..3].to_vec();
        self.ctx.set_render_targets(&rtvs, self.gbuffer.scene_dsv_read_depth().as_ref());
        self.ctx.set_depth_stencil_state(self.decals.ds.as_ref(), u32::from(DECAL_RECEIVER));
        self.ctx.set_rasterizer_state(self.decals.rs.as_ref());
        self.ctx.set_blend_state(self.decals.bs.as_ref());
        self.ctx.set_input_layout(Some(&layout));
        self.ctx.set_topology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.ctx.set_vertex_buffers(0, &[self.decals.box_vb.clone(), Some(inst_vb)], &[12, (INSTANCE_FLOATS * 4) as u32], &[0, 0]);
        self.ctx.set_index_buffer(self.decals.box_ib.as_ref(), DXGI_FORMAT_R16_UINT, 0);
        self.bind(&vs);
        let snow = self.snow_normals_srv();

        // The two pixel shaders declare the same inputs in other slots: the fixed ones are bound again when the shader changes.
        let mut bound: Option<bool> = None;
        let mut first = 0u32;
        for (model, count) in runs {
            let model = self.decals.models[model as usize].clone();
            let tex = self.decal_textures(&model);
            let parallax = tex.parallax && parallax_ps.is_some();
            let ps = if parallax { parallax_ps.clone().unwrap_or_else(|| plain_ps.clone()) } else { plain_ps.clone() };
            if bound != Some(parallax) {
                bound = Some(parallax);
                self.bind(&ps);
                null_ps_srvs(&self.ctx, 16);
                let ctx = &self.ctx;
                bind_srv(ctx, &ps, "gbuffer_channel_4_sampler", self.gbuffer.channels[3].srv.as_ref());
                bind_srv(ctx, &ps, "s_gbuffer_normal", self.decals.normal_copy.srv.as_ref());
                // Rome 2's names for the same two (two targets written: the normal and the albedo).
                bind_srv(ctx, &ps, "s_depth_buffer", self.gbuffer.channels[3].srv.as_ref());
                bind_srv(ctx, &ps, "s_gbuffer_normal_wrap", self.decals.normal_copy.srv.as_ref());
                bind_srv(ctx, &ps, "t_gbuffer_normal_ms", self.decals.normal_copy.srv.as_ref());
                // Three Kingdoms' name for the normals.
                bind_srv(ctx, &ps, "t_gbuffer_normals_copy", self.decals.normal_copy.srv.as_ref());
                self.bind_gbuffer_ms(&ps);
                let fog = self.shroud_srv();
                let ctx = &self.ctx;
                bind_srv(ctx, &ps, "s_shroud", fog.as_ref());
                bind_srv(ctx, &ps, "s_snow_normals", snow.as_ref());
                ps_samplers(ctx, &ps, &self.states.s_wrap_aniso);
                for n in ["gbuffer_channel_4_sampler", "s_gbuffer_normal", "s_depth_buffer", "s_gbuffer_normal_wrap"] {
                    bind_sampler(ctx, &ps, n, self.states.s_clamp_point.as_ref());
                }

                // The decal material's diffuse and normal samplers are the texture-quality class (fn 0x116e7430: vtable 0x11c8bab8, the
                // texture filtering setting: anisotropic), clamped or wrapped; the plain trilinear clamp blurred the decals at low angles
                // (the beach, the camp's planks).
                for n in ["s_diffuse_map_clamp", "s_normal", "s_base_colour", "s_material_map", "s_parallax_normal"] {
                    bind_sampler(ctx, &ps, n, self.states.s_clamp_aniso.as_ref());
                }

                bind_sampler(ctx, &ps, "s_shroud", self.states.s_clamp_linear.as_ref());
            }

            let srv = |t: Option<crate::model_cache::SharedTexture>| t.and_then(|t| t.read().ok().and_then(|t| t.srv.clone()));
            let diffuse = srv(self.textures.get(&tex.diffuse, true));
            let normal = srv(tex.normal.and_then(|n| self.textures.get(&n, false))).or_else(|| srv(Some(self.textures.flat_normal())));
            // Three Kingdoms writes the material map into the G-buffer: a decal without one (3 of the packs' 147) is left out.
            let material = if tk { srv(tex.material.as_ref().and_then(|m| self.textures.get(m, false))) } else { None };
            if diffuse.is_some() && (!tk || material.is_some()) {
                let ctx = &self.ctx;
                bind_srv(ctx, &ps, "t_base_colour", diffuse.as_ref());
                bind_srv(ctx, &ps, "t_material_map", material.as_ref());
                bind_srv(ctx, &ps, "t_parallax_normal", normal.as_ref());
                bind_srv(ctx, &ps, "s_diffuse_map_clamp", diffuse.as_ref());
                bind_srv(ctx, &ps, "s_diffuse_map_wrap", diffuse.as_ref());
                bind_srv(ctx, &ps, "s_normal", normal.as_ref());
                bind_srv(ctx, &ps, "s_normal_wrap", normal.as_ref());
                ctx.draw_indexed_instanced(36, count, 0, 0, first);
                self.draw_stats.draw_calls += 1;
            }

            first += count;
        }

        null_ps_srvs(&self.ctx, 16);
        self.ctx.set_blend_state(self.states.bs_opaque.as_ref());
        self.ctx.set_rasterizer_state(self.states.rs_back.as_ref());
    }
}
