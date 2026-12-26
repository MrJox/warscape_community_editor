//! Inner faces: linings, caps and the insides of rooms, which the game's own LODs mostly leave out from LOD 2 (units) or 3 on.
//!
//! How open a face is: the share of rays from its front that leave the model. CA's LOD 3 of clothes, armour, helmets and cloaks keeps 90 to
//! 98 % of the faces that are over 0.9 open and drops half to four fifths of those between 0.2 and 0.5 (docs/plans/lod_generation.md). Faces go by smooth patches,
//! cut at sharp folds, never one by one: a crease in a sleeve is part of the sleeve and stays, the lining behind the fold goes whole.

use rayon::prelude::*;

use crate::geom::{Mesh, V3, add, cross, dot, len, mul, norm, sub};

const RAYS: usize = 48;

/// The cosine of the angle at which a fold ends a patch (65 degrees).
const FOLD: f32 = 0.42;

/// Cells along the grid's longest side.
const CELLS: usize = 24;

fn hits(o: V3, d: V3, t: &[V3; 3]) -> bool {
    let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let h = cross(d, e2);
    let a = dot(e1, h);
    if a.abs() < 1e-14 {
        return false;
    }

    let s = sub(o, t[0]);
    let u = dot(s, h) / a;
    let q = cross(s, e1);
    let v = dot(d, q) / a;
    u >= 0.0 && v >= 0.0 && u + v <= 1.0 && dot(e2, q) / a > 0.0
}

/// A uniform grid of triangles, for rays.
struct Grid {
    lo: V3,
    cell: f32,
    n: [usize; 3],
    cells: Vec<Vec<u32>>,
    t: Vec<[V3; 3]>,
}

impl Grid {
    fn new(m: &Mesh) -> Self {
        let (lo, hi) = m.bounds();
        let cell = (0..3).map(|k| hi[k] - lo[k]).fold(1e-6, f32::max) / CELLS as f32 * 1.001;
        let n: [usize; 3] = std::array::from_fn(|k| ((hi[k] - lo[k]) / cell) as usize + 1);
        let t: Vec<[V3; 3]> = (0..m.t.len()).map(|t| m.corners(t)).collect();
        let mut cells = vec![vec![]; n[0] * n[1] * n[2]];
        for (i, q) in t.iter().enumerate() {
            let at = |v: f32, k: usize| (((v - lo[k]) / cell) as usize).min(n[k] - 1);
            let a: [usize; 3] = std::array::from_fn(|k| at(q[0][k].min(q[1][k]).min(q[2][k]), k));
            let b: [usize; 3] = std::array::from_fn(|k| at(q[0][k].max(q[1][k]).max(q[2][k]), k));
            for z in a[2]..=b[2] {
                for y in a[1]..=b[1] {
                    for x in a[0]..=b[0] {
                        cells[(z * n[1] + y) * n[0] + x].push(i as u32);
                    }
                }
            }
        }

        Self { lo, cell, n, cells, t }
    }

    fn blocked(&self, o: V3, d: V3) -> bool {
        let p = mul(sub(o, self.lo), 1.0 / self.cell);
        let mut c = p.map(|x| x.floor() as i32);
        let along: [f32; 3] = std::array::from_fn(|k| if d[k].abs() < 1e-9 { f32::MAX } else { 1.0 / d[k].abs() });
        let mut next: [f32; 3] = std::array::from_fn(|k| match d[k] {
            x if x.abs() < 1e-9 => f32::MAX,
            x if x > 0.0 => (c[k] as f32 + 1.0 - p[k]) * along[k],
            _ => (p[k] - c[k] as f32) * along[k],
        });
        loop {
            if (0..3).all(|k| c[k] >= 0 && c[k] < self.n[k] as i32) {
                let at = (c[2] as usize * self.n[1] + c[1] as usize) * self.n[0] + c[0] as usize;
                if self.cells[at].iter().any(|t| hits(o, d, &self.t[*t as usize])) {
                    return true;
                }
            } else if (0..3).any(|k| (c[k] < 0 && d[k] <= 0.0) || (c[k] >= self.n[k] as i32 && d[k] >= 0.0)) {
                return false;
            }

            let k = if next[0] <= next[1] && next[0] <= next[2] {
                0
            } else if next[1] <= next[2] {
                1
            } else {
                2
            };
            c[k] += if d[k] > 0.0 { 1 } else { -1 };
            next[k] += along[k];
        }
    }
}

/// Of each triangle, the share of rays from its front that leave the model.
fn openness(m: &Mesh) -> Vec<f32> {
    let (lo, hi) = m.bounds();
    let (size, facing, grid) = (len(sub(hi, lo)), m.facing(), Grid::new(m));
    (0..m.t.len())
        .into_par_iter()
        .map(|t| {
            let q = m.corners(t);
            let n = mul(norm(cross(sub(q[1], q[0]), sub(q[2], q[0]))), facing);
            if len(n) < 0.5 {
                return 1.0;
            }

            let a = norm(cross(n, if n[0].abs() > 0.8 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] }));
            let b = cross(n, a);
            let o = add(mul(add(add(q[0], q[1]), q[2]), 1.0 / 3.0), mul(n, size * 2e-4));
            let free = (0..RAYS)
                .filter(|&i| {
                    let (u, turn) = ((i as f32 + 0.5) / RAYS as f32, i as f32 * 2.399_963);
                    let side = add(mul(a, u.sqrt() * turn.cos()), mul(b, u.sqrt() * turn.sin()));
                    !grid.blocked(o, add(side, mul(n, (1.0 - u).sqrt())))
                })
                .count();
            free as f32 / RAYS as f32
        })
        .collect()
}

/// A smooth patch of faces, on average.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Patch {
    pub open: f32,

    /// How much it faces up or down: 1 for a level floor, 0 for a wall or what goes all round.
    pub level: f32,
}

/// Of each triangle, its patch.
pub(crate) fn patches(m: &Mesh) -> Vec<Patch> {
    let (class, _) = m.weld();
    let open = openness(m);
    let cross_of = |t: usize| {
        let q = m.corners(t);
        cross(sub(q[1], q[0]), sub(q[2], q[0]))
    };

    // Patches: triangles joined over their edges, unless the edge is a fold or belongs to a sheet's two sides.
    let mut edges: Vec<(u32, u32, u32)> = vec![];
    for (t, tri) in m.t.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (class[tri[k] as usize], class[tri[(k + 1) % 3] as usize]);
            edges.push((a.min(b), a.max(b), t as u32));
        }
    }

    edges.sort_unstable();
    let mut root: Vec<u32> = (0..m.t.len() as u32).collect();
    fn find(root: &mut [u32], mut x: u32) -> u32 {
        while root[x as usize] != x {
            root[x as usize] = root[root[x as usize] as usize];
            x = root[x as usize];
        }

        x
    }

    for run in edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        for (i, a) in run.iter().enumerate() {
            for b in &run[i + 1..] {
                if dot(norm(cross_of(a.2 as usize)), norm(cross_of(b.2 as usize))) > FOLD {
                    let (x, y) = (find(&mut root, a.2), find(&mut root, b.2));
                    root[x.max(y) as usize] = x.min(y);
                }
            }
        }
    }

    let mut sums = vec![(0.0f64, 0.0f64, 0.0f64); m.t.len()];
    let roots: Vec<usize> = (0..m.t.len() as u32).map(|t| find(&mut root, t) as usize).collect();
    for (t, r) in roots.iter().enumerate() {
        let n = cross_of(t);
        let area = f64::from(len(n));
        sums[*r].0 += area * f64::from(open[t]);
        sums[*r].1 += area;
        sums[*r].2 += f64::from(n[1]);
    }

    roots
        .into_iter()
        .map(|r| match sums[r] {
            (open, area, up) if area > 0.0 => Patch { open: (open / area) as f32, level: (up / area).abs() as f32 },
            _ => Patch { open: 1.0, level: 0.0 },
        })
        .collect()
}
