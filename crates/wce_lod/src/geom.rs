//! Vectors, and a model's drawn meshes joined into one.

use rpfm_lib::files::rigidmodel::materials::MaterialType;
use rpfm_lib::files::rigidmodel::vertices::VertexFormat;
use rpfm_lib::files::rigidmodel::{Lod, MeshBlock};

pub(crate) type V3 = [f32; 3];

pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(crate) fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(crate) fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}

pub(crate) fn norm(a: V3) -> V3 {
    let l = len(a);
    if l > 1e-20 { mul(a, 1.0 / l) } else { [0.0; 3] }
}

/// A vertex of the joined mesh: what the simplifier compares, and where it came from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Vert {
    pub p: V3,
    pub n: V3,
    pub uv: [f32; 2],
    pub bones: [u8; 4],
    pub w: [f32; 4],

    /// The mesh block, and the vertex in it.
    pub block: u32,
    pub src: u32,
}

/// The drawn blocks of a LOD as one mesh, so that the borders between materials stay closed and the triangles go where they are needed.
#[derive(Clone, Debug, Default)]
pub(crate) struct Mesh {
    pub v: Vec<Vert>,
    pub t: Vec<[u32; 3]>,
}

impl Mesh {
    pub fn corners(&self, t: usize) -> [V3; 3] {
        self.t[t].map(|i| self.v[i as usize].p)
    }

    pub fn bounds(&self) -> (V3, V3) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for i in self.t.iter().flatten() {
            let p = self.v[*i as usize].p;
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }

        if self.t.is_empty() { ([0.0; 3], [0.0; 3]) } else { (lo, hi) }
    }

    /// Which winding faces out: 1 or -1, from the stored normals.
    pub fn facing(&self) -> f32 {
        let s: f32 = (0..self.t.len())
            .map(|t| {
                let p = self.corners(t);
                dot(cross(sub(p[1], p[0]), sub(p[2], p[0])), self.v[self.t[t][0] as usize].n)
            })
            .sum();
        if s < 0.0 { -1.0 } else { 1.0 }
    }

    /// Each vertex's position class: the vertices at one point (seams, hard edges, material borders) share one.
    pub fn weld(&self) -> (Vec<u32>, Vec<V3>) {
        let (lo, hi) = self.bounds();
        let scale = len(sub(hi, lo)).max(1e-6);
        let mut classes = std::collections::HashMap::new();
        let (mut class, mut points) = (vec![], vec![]);
        for v in &self.v {
            let q = mul(sub(v.p, lo), 1.0 / scale);
            let id = *classes.entry(q.map(|c| (c * 1e5).round() as i64)).or_insert_with(|| {
                points.push(q);
                points.len() as u32 - 1
            });
            class.push(id);
        }

        (class, points)
    }
}

/// Whether the game draws a block as an ordinary textured mesh. The others (markers, collision, lights, projected decals) are copied.
pub(crate) fn drawn(b: &MeshBlock) -> bool {
    use MaterialType as M;
    !b.mesh().vertices().is_empty()
        && b.mesh().indices().len() >= 3
        && !matches!(
            *b.mesh().material_type(),
            M::NonRenderable
                | M::Collision
                | M::CollisionShape
                | M::ProjectedDecal
                | M::ProjectedDecalV2
                | M::ProjectedDecalV3
                | M::ProjectedDecalV4
                | M::RsTerrain
                | M::WeightedTextureBlend
                | M::RsRiver
                | M::RsRiverDeprecated
                | M::StaticPointLight
                | M::PointLight
                | M::BurningFrameV3
                | M::RainV3
                | M::DebugGeometry
                | M::TerrainBlend
                | M::AlphaBlend
        )
}

/// Whether the model has bones: a gate, a wheel, a falling wall.
pub(crate) fn moves(lod: &Lod) -> bool {
    lod.mesh_blocks()
        .iter()
        .filter(|b| drawn(b))
        .any(|b| matches!(b.material().vertex_format(), VertexFormat::Weighted | VertexFormat::Cinematic))
}

pub(crate) fn join(lod: &Lod) -> Mesh {
    let mut m = Mesh::default();
    for (block, b) in lod.mesh_blocks().iter().enumerate().filter(|(_, b)| drawn(b)) {
        let (base, count) = (m.v.len() as u32, b.mesh().vertices().len());
        let (format, pivot) = (*b.material().vertex_format(), b.material().v_pivot());
        for (src, x) in b.mesh().vertices().iter().enumerate() {
            // The stored second weight of two-bone vertices is not the one the game uses (1 - the first): `skinning_weights` knows.
            let (p, n, uv, w, bones) = (x.position(), x.normal(), x.texture_coordinate(), x.skinning_weights(format), x.bone_indices());
            m.v.push(Vert {
                p: [p.x + pivot.x, p.y + pivot.y, p.z + pivot.z],
                n: norm([n.x, n.y, n.z]),
                uv: [uv.x, uv.y],
                bones: [bones.x, bones.y, bones.z, bones.w],
                w: [w.x, w.y, w.z, w.w],
                block: block as u32,
                src: src as u32,
            });
        }

        for c in b.mesh().indices().chunks_exact(3) {
            if c.iter().all(|&i| usize::from(i) < count) {
                m.t.push([base + u32::from(c[0]), base + u32::from(c[1]), base + u32::from(c[2])]);
            }
        }
    }

    m
}
