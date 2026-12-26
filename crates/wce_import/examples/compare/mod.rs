//! Comparing models with BOB's, for the checks of buildings and of units' parts.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::rigidmodel::vertices::{Vertex, VertexFormat};
use rpfm_lib::files::rigidmodel::{MeshBlock, RigidModel};

#[derive(Default)]
pub struct Tally {
    pub same: BTreeMap<&'static str, (usize, usize)>,
    pub show: Vec<String>,
}

impl Tally {
    pub fn note(&mut self, what: &'static str, same: bool, place: &str, detail: impl FnOnce() -> String) {
        let n = self.same.entry(what).or_default();
        n.1 += 1;
        n.0 += usize::from(same);
        if !same && self.show.iter().any(|s| what.contains(s.as_str())) {
            println!("  {what}: {place}: {}", detail());
        }
    }

    pub fn equal<T: PartialEq + std::fmt::Debug>(&mut self, what: &'static str, place: &str, ours: &T, bob: &T) {
        self.note(what, ours == bob, place, || format!("{ours:?} for {bob:?}").chars().take(4000).collect());
    }
}

pub fn near(a: &[f32], b: &[f32], most: f32) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= most)
}

#[derive(Default)]
pub struct Totals {
    pub vertices: (usize, usize),
    pub triangles: (usize, usize),
    pub cost: (f32, f32),

    /// Corners compared, and those whose tangents point the same way within 10 degrees.
    pub tangents: (usize, usize),
}

/// Vertices the card computes for each triangle, with a cache of 24.
pub fn cost(indices: &[u16]) -> f32 {
    let (mut cache, mut misses) = (std::collections::VecDeque::new(), 0);
    for v in indices {
        if !cache.contains(v) {
            misses += 1;
            cache.push_front(*v);
            cache.truncate(24);
        }
    }

    misses as f32 / (indices.len() / 3).max(1) as f32
}

pub fn mesh(t: &mut Tally, place: &str, a: &MeshBlock, b: &MeshBlock, totals: &mut Totals) {
    let (ma, mb) = (a.mesh(), b.mesh());
    let (xa, xb) = (a.material(), b.material());
    t.equal("model: mesh material", place, &u16::from(*ma.material_type()), &u16::from(*mb.material_type()));
    t.equal("model: mesh name", place, xa.name(), xb.name());
    let v3 = |v: &nalgebra::Vector3<f32>| [v.x, v.y, v.z];
    let boxes = |m: &rpfm_lib::files::rigidmodel::Mesh| [v3(m.min_bb()), v3(m.max_bb())];
    t.note("model: mesh bounds", points(&boxes(ma), &boxes(mb)), place, || format!("{:?} for {:?}", boxes(ma), boxes(mb)));
    t.note("model: mesh pivot", points(&[v3(xa.v_pivot())], &[v3(xb.v_pivot())]), place, || {
        format!("{:?} for {:?}", xa.v_pivot(), xb.v_pivot())
    });
    let textures = |m: &rpfm_lib::files::rigidmodel::materials::Material| {
        m.textures().iter().map(|t| format!("{:?} {}", t.tex_type(), t.path())).collect::<Vec<_>>()
    };
    t.equal("model: textures", place, &textures(xa), &textures(xb));
    t.equal("model: texture folder", place, xa.texture_directory(), xb.texture_directory());
    let rest = |m: &rpfm_lib::files::rigidmodel::materials::Material| {
        let mut m = m.clone();
        m.set_name(String::new());
        m.set_texture_directory(String::new());
        m.set_textures(vec![]);
        m.set_v_pivot(nalgebra::Vector3::default());
        m.set_decal_center(nalgebra::Vector3::default());
        m.set_decal_size(nalgebra::Vector3::default());
        m.set_attachment_points(vec![]);
        m.set_padding_byte0(0);
        m.set_padding_byte1(0);
        m
    };
    let (ra, rb) = (rest(xa), rest(xb));
    t.note("model: material's rest", ra == rb, place, || {
        let (a, b) = (format!("{ra:#?}"), format!("{rb:#?}"));
        a.lines().zip(b.lines()).filter(|(a, b)| a != b).take(4).map(|(a, b)| format!("{a} for {b};")).collect()
    });
    let places = |m: &rpfm_lib::files::rigidmodel::materials::Material| {
        m.attachment_points().iter().map(|p| (p.name().clone(), *p.bone_id())).collect::<Vec<_>>()
    };
    t.equal("model: attachment points", place, &places(xa), &places(xb));
    for (p, q) in xa.attachment_points().iter().zip(xb.attachment_points()) {
        t.note("model: attachment point's place", near(p.matrix().as_slice(), q.matrix().as_slice(), 2e-3), place, || {
            format!("{} {:?} for {:?}", p.name(), p.matrix(), q.matrix())
        });
    }

    t.equal("model: lighting", place, &ma.shader_params().data()[..12].to_vec(), &mb.shader_params().data()[..12].to_vec());
    t.equal("model: triangles", place, &(ma.indices().len() / 3), &(mb.indices().len() / 3));
    t.note("model: vertices", ma.vertices().len() == mb.vertices().len(), place, || {
        format!("{} for {}", ma.vertices().len(), mb.vertices().len())
    });
    totals.vertices.0 += ma.vertices().len();
    totals.vertices.1 += mb.vertices().len();
    totals.triangles.0 += ma.indices().len() / 3;
    totals.triangles.1 += mb.indices().len() / 3;
    totals.cost.0 += cost(ma.indices()) * ma.indices().len() as f32 / 3.0;
    totals.cost.1 += cost(mb.indices()) * mb.indices().len() as f32 / 3.0;

    // The same corners in the same triangles. A corner: place, texture coordinates, normal, coarsely.
    type Corner = [i32; 10];
    let corner = |m: &MeshBlock, i: u16| -> Corner {
        let v = &m.mesh().vertices()[usize::from(i)];
        let (p, u, w, n) = (v.position(), v.texture_coordinate(), v.texture_coordinate2(), v.normal());
        let r = |v: f32, by: f32| (v * by).round() as i32;
        [
            r(p.x, 64.0),
            r(p.y, 64.0),
            r(p.z, 64.0),
            r(u.x, 64.0),
            r(u.y, 64.0),
            r(w.x, 8.0),
            r(w.y, 8.0),
            r(n.x, 4.0),
            r(n.y, 4.0),
            r(n.z, 4.0),
        ]
    };
    let bag = |m: &MeshBlock| {
        let mut bag: BTreeMap<[Corner; 3], Vec<[u16; 3]>> = BTreeMap::new();
        for t in m.mesh().indices().as_chunks::<3>().0 {
            let mut c = t.map(|i| (corner(m, i), i));

            // From the least corner on, the way round kept.
            let least = (0..3).min_by_key(|&i| c[i].0).unwrap_or(0);
            c.rotate_left(least);
            bag.entry(c.map(|c| c.0)).or_default().push(c.map(|c| c.1));
        }

        bag
    };
    let (ba, bb) = (bag(a), bag(b));
    let matched: usize = ba.iter().map(|(k, v)| v.len().min(bb.get(k).map_or(0, Vec::len))).sum();
    let share = matched as f32 / (mb.indices().len() / 3).max(1) as f32;
    t.note("model: 95 % of the triangles the same", share >= 0.95, place, || {
        let lost = |a: &BTreeMap<_, Vec<_>>, b: &BTreeMap<_, Vec<_>>| a.keys().find(|k| !b.contains_key(*k)).copied();
        format!("{share}\n    {:?}\n    {:?}", lost(&ba, &bb), lost(&bb, &ba))
    });
    for (k, v) in &ba {
        let (Some(other), 1) = (bb.get(k), v.len()) else { continue };
        for (x, y) in v[0].iter().zip(&other[0]) {
            let (x, y) = (&ma.vertices()[usize::from(*x)], &mb.vertices()[usize::from(*y)]);
            let d = |a: &nalgebra::Vector4<f32>, b: &nalgebra::Vector4<f32>| {
                let (a, b) = (a.xyz(), b.xyz());
                a.dot(&b) / (a.norm() * b.norm()).max(1e-6)
            };
            totals.tangents.0 += 1;
            totals.tangents.1 += usize::from(d(x.tangent(), y.tangent()) > 0.985 && d(x.bitangent(), y.bitangent()) > 0.985);
            let bytes = |v: &rpfm_lib::files::rigidmodel::vertices::Vertex| {
                [v.normal().x, v.normal().y, v.normal().z, v.normal().w].map(|v| ((v + 1.0) * 127.5).round() as u8)
            };
            t.note("corner: normal's bytes", bytes(x) == bytes(y), place, || format!("{:?} for {:?}", bytes(x), bytes(y)));
            if *xa.vertex_format() != VertexFormat::Static {
                let bones =
                    |v: &Vertex| (v.bone_indices().as_slice().to_vec(), v.weights().map(|w| (w * 255.0).round() as u8).as_slice().to_vec());
                let near = bones(x).0 == bones(y).0 && bones(x).1.iter().zip(&bones(y).1).all(|(a, b)| a.abs_diff(*b) <= 1);
                t.note("corner: bones and weights", near, place, || format!("{:?} for {:?}", bones(x), bones(y)));
            }

            t.note("corner: colour", x.uk_1() == y.uk_1(), place, || format!("{:?} for {:?}", x.uk_1(), y.uk_1()));
        }
    }
}

pub fn model(t: &mut Tally, place: &str, ours: &[u8], bob: &[u8], totals: &mut Totals) {
    let read = |b: &[u8]| RigidModel::decode(&mut Cursor::new(b), &None).expect("a model");
    let (a, b) = (read(ours), read(bob));
    let head = |m: &RigidModel| {
        let lods = m.lods().iter().map(|l| (*l.visibility_distance(), l.mesh_blocks().len())).collect::<Vec<_>>();
        (*m.version(), m.skeleton_id().clone(), lods)
    };
    t.equal("model: levels of detail", place, &head(&a), &head(&b));
    for (i, (a, b)) in a.lods().iter().zip(b.lods()).enumerate() {
        for (k, (a, b)) in a.mesh_blocks().iter().zip(b.mesh_blocks()).enumerate() {
            mesh(t, &format!("{place} lod {i} mesh {k}"), a, b, totals);
        }
    }
}

pub fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
    }
}

pub fn points(a: &[[f32; 3]], b: &[[f32; 3]]) -> bool {
    near(a.as_flattened(), b.as_flattened(), 2e-3)
}

/// Prints how much is the same. `most`: how many may differ, for the properties of which not all are the same. True: more do.
pub fn report(t: &Tally, totals: &Totals, most: &[(&str, usize)]) -> bool {
    let mut failed = false;
    for (what, (same, all)) in &t.same {
        let share = *same as f32 * 100.0 / *all as f32;
        let most = most.iter().find(|m| m.0 == *what).map_or(0, |m| m.1);
        let bad = all - same > most;
        failed |= bad;
        println!("{} {what:42} {same:6} of {all:6} the same ({share:.1} %)", if bad { "!!" } else { "  " });
    }

    println!("vertices {} for {}, triangles {} for {}", totals.vertices.0, totals.vertices.1, totals.triangles.0, totals.triangles.1);
    let n = |t: usize| t.max(1) as f32;
    println!("vertices computed a triangle: {:.3} for {:.3}", totals.cost.0 / n(totals.triangles.0), totals.cost.1 / n(totals.triangles.1));
    println!("tangents the same way: {} of {}", totals.tangents.1, totals.tangents.0);
    failed
}
