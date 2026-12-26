//! What a LOD looks like against LOD 0 from all round, as the game draws it (back faces culled): how much its outline changed and how much
//! of the surface went missing.

use crate::geom::{Mesh, V3, add, cross, dot, len, mul, norm, sub};

/// The pictures' side, pixels.
const N: usize = 128;

/// Deeper than this under LOD 0's surface (a share of the radius) a pixel shows something else: a hole.
const DEEP: f32 = 0.12;

/// The axes both ways, a little off so that flat walls are not seen exactly edge on, and the eight corners.
fn directions() -> [V3; 14] {
    std::array::from_fn(|i| {
        if i < 6 {
            let mut v = [0.03, 0.05, 0.02];
            v[i / 2] = if i % 2 == 0 { -1.0 } else { 1.0 };
            norm(v)
        } else {
            let side = |bit: usize, s: f32| if (i - 6) & bit != 0 { s } else { -s };
            norm([side(1, 1.0), side(2, 0.9), side(4, 1.1)])
        }
    })
}

#[derive(Clone, Copy)]
struct Eye {
    centre: V3,
    radius: f32,
    forward: V3,
}

impl Eye {
    /// Calls `f(pixel, depth)` for every pixel each triangle covers; `cull`: the winding that faces out, 0 for both sides.
    fn raster(&self, m: &Mesh, cull: f32, mut f: impl FnMut(usize, usize, f32)) {
        let right = norm(cross(if self.forward[1].abs() > 0.95 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }, self.forward));
        let up = cross(self.forward, right);
        let (half, s) = (N as f32 * 0.5, N as f32 * 0.5 / self.radius);
        let p: Vec<V3> =
            m.v.iter()
                .map(|v| {
                    let d = sub(v.p, self.centre);
                    [half + dot(d, right) * s, half - dot(d, up) * s, dot(d, self.forward)]
                })
                .collect();
        for (t, tri) in m.t.iter().enumerate() {
            let [a, b, c] = tri.map(|i| p[i as usize]);
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            if area.abs() < 1e-9 {
                continue;
            }

            if cull != 0.0 {
                let w = m.corners(t);
                if dot(cross(sub(w[1], w[0]), sub(w[2], w[0])), self.forward) * cull >= 0.0 {
                    continue;
                }
            }

            let span = |k: usize| {
                let (lo, hi) = (a[k].min(b[k]).min(c[k]), a[k].max(b[k]).max(c[k]));
                (lo.floor().max(0.0) as usize, (hi.ceil().max(0.0) as usize).min(N - 1))
            };
            let ((x0, x1), (y0, y1)) = (span(0), span(1));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let u = ((px - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (py - a[1])) / area;
                    let v = ((b[0] - a[0]) * (py - a[1]) - (px - a[0]) * (b[1] - a[1])) / area;
                    if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                        f(t, y * N + x, a[2] * (1.0 - u - v) + b[2] * u + c[2] * v);
                    }
                }
            }
        }
    }

    fn depth(&self, m: &Mesh, cull: f32) -> Vec<f32> {
        let mut z = vec![f32::MAX; N * N];
        self.raster(m, cull, |_, at, d| z[at] = z[at].min(d));
        z
    }
}

/// How a LOD differs from what it is measured against, % of the pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Difference {
    /// Pixels gained or lost at the outline.
    pub outline: f32,

    /// Pixels well inside the outline where nothing, or only something far behind, is seen.
    pub holes: f32,
}

/// LOD 0's pictures.
pub(crate) struct Reference {
    eyes: Vec<Eye>,
    solid: Vec<Vec<f32>>,
    culled: Vec<Vec<f32>>,
    facing: f32,
}

impl Reference {
    pub fn new(m: &Mesh) -> Self {
        let (lo, hi) = m.bounds();
        let (centre, radius) = (mul(add(lo, hi), 0.5), (len(sub(hi, lo)) * 0.5).max(1e-6));
        let eyes: Vec<Eye> = directions().into_iter().map(|forward| Eye { centre, radius, forward }).collect();
        let facing = m.facing();
        Self {
            solid: eyes.iter().map(|e| e.depth(m, 0.0)).collect(),
            culled: eyes.iter().map(|e| e.depth(m, facing)).collect(),
            eyes,
            facing,
        }
    }

    pub fn compare(&self, m: &Mesh) -> Difference {
        self.compare_from(m, 0..self.eyes.len())
    }

    /// As [`Reference::compare`], seen level from the four sides only: neither from above nor from below.
    pub fn compare_from_sides(&self, m: &Mesh) -> Difference {
        self.compare_from(m, [0, 1, 4, 5].into_iter())
    }

    /// As [`Reference::compare`], but for the views from below: what stands on the ground is never seen so.
    pub fn compare_from_above(&self, m: &Mesh) -> Difference {
        self.compare_from(m, (0..self.eyes.len()).filter(|k| self.eyes[*k].forward[1] < 0.2))
    }

    fn compare_from(&self, m: &Mesh, eyes: impl Iterator<Item = usize>) -> Difference {
        let (mut shown, mut changed, mut inner, mut open) = (0usize, 0usize, 0usize, 0usize);
        for k in eyes {
            let eye = &self.eyes[k];
            for (a, b) in self.solid[k].iter().zip(&eye.depth(m, 0.0)) {
                let (a, b) = (*a != f32::MAX, *b != f32::MAX);
                shown += usize::from(a);
                changed += usize::from(a != b);
            }

            let (z0, z1, deep) = (&self.culled[k], eye.depth(m, self.facing), eye.radius * DEEP);
            for y in 2..N - 2 {
                for x in 2..N - 2 {
                    if (y - 2..=y + 2).any(|j| z0[j * N + x - 2..=j * N + x + 2].contains(&f32::MAX)) {
                        continue;
                    }

                    inner += 1;
                    open += usize::from(z1[y * N + x] > z0[y * N + x] + deep);
                }
            }
        }

        let percent = |n: usize, of: usize| 100.0 * n as f32 / of.max(1) as f32;
        Difference { outline: percent(changed, shown), holes: percent(open, inner) }
    }

    /// Of each part (`part[t]` is triangle `t`'s), the share of the picture that it alone covers: what the outline loses with it.
    pub fn alone(&self, m: &Mesh, part: &[u32], parts: usize) -> Vec<f64> {
        const NONE: u32 = u32::MAX;
        const SEVERAL: u32 = u32::MAX - 1;
        let mut out = vec![0.0; parts];
        for (k, eye) in self.eyes.iter().enumerate() {
            let mut who = vec![NONE; N * N];
            eye.raster(m, 0.0, |t, at, _| who[at] = if who[at] == NONE || who[at] == part[t] { part[t] } else { SEVERAL });
            let shown = self.solid[k].iter().filter(|z| **z != f32::MAX).count().max(1) as f64;
            for w in who.into_iter().filter(|w| *w < SEVERAL) {
                out[w as usize] += 1.0 / shown / self.eyes.len() as f64;
            }
        }

        out
    }
}
