//! Vertex cloths (`MeshInstance::cloth`: a ship's cloth flags, docs/re/cloth.md, "Cloth flags"). The game writes a cloth's particles into
//! its mesh's vertex buffer every frame (`RIGID_VERTEX_CLOTH_INSTANCE::update_verts`: vertex i and its back face's copy i + n at particle i,
//! w 0, the normals and tangents at rest) and draws it as a rigid mesh (`rigidstandard`). Here each such entity draws its own copy of its
//! model: the cloth mesh's vertex buffer its own (dynamic, written every frame from the scene) and its replaced textures, through the
//! rigid draw list like any mesh instance.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use wce_d3d11::*;
use wce_foundation::math::Float3;
use wce_scene::render_scene::{ClothFrame, EntityId, Payload, RenderScene};

use super::{Renderer, dynamic_buffer};
use crate::model_cache::{GpuModel, SharedTexture, TEX_COLOUR_MASK, TEX_DIFFUSE};
use crate::texture::make_rgba_texture;

/// One entity's copy of its model.
pub(crate) struct ClothDraw {
    model: Arc<GpuModel>,

    /// The cached model it was copied from (its address): a reload makes a new copy.
    source: usize,
    vb: ID3D11Buffer,
    base: Arc<Vec<u8>>,

    /// The particles last written.
    written: Option<Arc<Vec<[f32; 3]>>>,
}

#[derive(Default)]
pub(crate) struct ClothDraws {
    by_entity: HashMap<EntityId, ClothDraw>,

    /// The composed pictures on the GPU, by key.
    images: HashMap<String, SharedTexture>,
}

/// Bytes per vertex of the static layout, and where its position is (f16 x 4).
const STRIDE: usize = 32;

/// `vertices` with `positions`' particles in vertex i and i + n, w 0 (the game's `update_verts`), half floats.
fn write_particles(base: &[u8], positions: &[[f32; 3]]) -> Vec<u8> {
    let mut out = base.to_vec();
    let n = positions.len();
    if n == 0 {
        return out;
    }

    for (i, v) in out.chunks_exact_mut(STRIDE).enumerate().take(2 * n) {
        let p = positions[i % n];
        for (k, x) in [p[0], p[1], p[2], 0.0].into_iter().enumerate() {
            v[k * 2..k * 2 + 2].copy_from_slice(&wce_scene::half::f32_to_f16(x).to_le_bytes());
        }
    }

    out
}

impl Renderer {
    /// The model a vertex cloth entity draws: its own copy of `m` (made once, again when `m` is reloaded). `None` when `m` has no cloth
    /// mesh: the entity is drawn as any instance.
    pub(crate) fn cloth_model(&mut self, id: EntityId, m: &Arc<GpuModel>, cloth: &ClothFrame) -> Option<Arc<GpuModel>> {
        let source = Arc::as_ptr(m) as usize;
        if let Some(d) = self.vertex_cloths.by_entity.get(&id).filter(|d| d.source == source) {
            return Some(d.model.clone());
        }

        let k = m.meshes.iter().position(|mesh| mesh.cloth_vertices.is_some())?;
        let base = m.meshes[k].cloth_vertices.clone()?;
        let vb = dynamic_buffer(&self.dev, base.len(), D3D11_BIND_VERTEX_BUFFER)?;
        let mut model = (**m).clone();

        // The cloth moves about its hoist: its bounds grow by its size every way. Always its first LOD.
        let (lo, hi) = (model.bmin, model.bmax);
        let reach = (hi.x - lo.x).max(hi.y - lo.y).max(hi.z - lo.z);
        let grow = Float3::new(reach, reach, reach);
        (model.bmin, model.bmax, model.distance) = (lo - grow, hi + grow, 0.0);
        model.lods.clear();
        let diffuse = cloth.diffuse.as_ref().map(|image| {
            self.vertex_cloths
                .images
                .entry(image.key.clone())
                .or_insert_with(|| Arc::new(RwLock::new(make_rgba_texture(&self.dev, image.width, image.height, &image.rgba, true))))
                .clone()
        });
        let mask = cloth.mask.as_ref().and_then(|path| self.textures.get(path, false));
        let mesh = &mut model.meshes[k];
        mesh.vb = Some(vb.clone());
        (mesh.bmin, mesh.bmax) = (mesh.bmin - grow, mesh.bmax + grow);
        if let Some(diffuse) = diffuse {
            mesh.tex[TEX_DIFFUSE] = diffuse;
        }

        if let Some(mask) = mask {
            mesh.tex[TEX_COLOUR_MASK] = mask;
            mesh.colour_mask = true;
        }

        let model = Arc::new(model);
        self.vertex_cloths.by_entity.insert(id, ClothDraw { model: model.clone(), source, vb, base, written: None });
        Some(model)
    }

    /// Every frame: each vertex cloth's particles into its vertex buffer, when they moved; the entities gone forgotten.
    pub(crate) fn update_cloths(&mut self, scene: &RenderScene) {
        if self.vertex_cloths.by_entity.is_empty() {
            return;
        }

        let ctx = &self.ctx;
        self.vertex_cloths.by_entity.retain(|&id, d| {
            let Some(e) = scene.find(id) else { return false };
            let Payload::MeshInstance(mi) = &e.payload else { return false };
            let Some(cloth) = &mi.cloth else { return false };
            if d.written.as_ref().is_some_and(|w| Arc::ptr_eq(w, &cloth.positions)) {
                return true;
            }

            let bytes = write_particles(&d.base, &cloth.positions);
            if ctx.map(&d.vb, 0, D3D11_MAP_WRITE_DISCARD, 0).is_ok_and(|mut m| m.write(0, &bytes)) {
                d.written = Some(cloth.positions.clone());
            }

            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{STRIDE, write_particles};

    #[test]
    fn particles_go_into_both_sides() {
        let base = vec![0xAAu8; STRIDE * 5];
        let out = write_particles(&base, &[[1.0, 2.0, 3.0], [0.5, 0.0, -1.0]]);
        let half = |v: &[u8], k: usize| u16::from_le_bytes([v[k * 2], v[k * 2 + 1]]);
        let v = |i: usize| &out[i * STRIDE..(i + 1) * STRIDE];
        // 1.0, 2.0, 3.0, 0 as halves; vertex 2 (the back of 0) the same; the rest of each vertex as it was.
        assert_eq!([half(v(0), 0), half(v(0), 1), half(v(0), 2), half(v(0), 3)], [0x3C00, 0x4000, 0x4200, 0]);
        assert_eq!(v(2)[..8], v(0)[..8]);
        assert_eq!(half(v(3), 2), 0xBC00);
        assert!(v(0)[8..].iter().all(|&b| b == 0xAA));
        assert!(v(4).iter().all(|&b| b == 0xAA), "past 2n: untouched");
    }
}
