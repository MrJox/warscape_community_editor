//! Small pictures of a model being reduced, kept up to date triangle by triangle: what would the next step change in them?
//!
//! From 200 m on a building is some 100 pixels high at most, so that is how large the pictures are. Each pixel keeps every surface under it, so that a
//! step can be judged by the pixels it touches alone, and what comes to light behind a face that goes is known. Back faces are culled, as
//! the game does.

use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::geom::{Mesh, V3, Vert, add, cross, dot, len, mul, norm, sub};

/// The pictures' side, pixels.
const N: usize = 96;

/// What is narrower than this, seen from a side, doesn't fill the picture (a share of the radius).
const NARROW: f32 = 0.2;

/// Deeper than this under LOD 0's surface (a share of the radius) a pixel shows something else.
const DEEP: f32 = 0.12;

/// What a pixel that shows the right thing may lose at most by its depth, its shading and its place on the texture; a wrong one loses 1.
const DEPTH: f32 = 0.3;
const SHADING: f32 = 0.8;
const TEXTURE: f32 = 0.3;

/// Something in front of LOD 0's surface.
const IN_FRONT: f32 = 0.6;

/// Uvs this far apart are another part of the texture.
const UV: f32 = 1.0 / 7.0;

/// What one pixel shows: how deep, facing where, and which part of which texture.
#[derive(Clone, Copy)]
struct Sample {
    z: f32,
    n: V3,
    uv: [f32; 2],
    block: u32,
}

const EMPTY: Sample = Sample { z: f32::MAX, n: [0.0; 3], uv: [0.0; 2], block: 0 };

impl Sample {
    fn empty(&self) -> bool {
        self.z == f32::MAX
    }

    fn or_nearer(self, o: Self) -> Self {
        if o.z < self.z { o } else { self }
    }

    /// How wrong it is where LOD 0 shows `right`: 0 to 1.
    fn error(&self, right: &Self) -> f32 {
        if self.empty() || right.empty() {
            return if self.empty() == right.empty() { 0.0 } else { 1.0 };
        }

        let deeper = (self.z - right.z) / DEEP;
        if deeper > 1.0 {
            return 1.0;
        }

        let depth = if deeper < -1.0 { IN_FRONT } else { DEPTH * deeper.abs() };
        let turned = (1.0 - dot(self.n, right.n)).min(1.0);

        // Textures repeat: whole steps are none.
        let away = |k: usize| {
            let d = self.uv[k] - right.uv[k];
            (d - d.round()).abs()
        };
        let elsewhere = if self.block == right.block { ((away(0) + away(1)) / UV).min(1.0) } else { 1.0 };
        (depth + SHADING * turned + TEXTURE * elsewhere).min(1.0)
    }
}

struct View {
    /// Each vertex: x and y in pixels, depth in radii.
    at: Vec<V3>,
    right: Vec<Sample>,

    /// Of each pixel, the triangles over it, the nearest first.
    layers: Vec<Vec<(u32, Sample)>>,
}

impl View {
    /// Calls `f(pixel, weights of the corners)` for the pixels a triangle covers, if it faces the eye.
    fn raster(&self, t: [u32; 3], facing: f32, mut f: impl FnMut(usize, V3)) {
        let [a, b, c] = t.map(|i| self.at[i as usize]);
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
        if area * facing <= 1e-7 {
            return;
        }

        let span = |k: usize| {
            let (lo, hi) = (a[k].min(b[k]).min(c[k]), a[k].max(b[k]).max(c[k]));
            ((lo - 0.5).ceil().max(0.0) as usize, ((hi + 0.5).floor().max(0.0) as usize).min(N))
        };
        let ((x0, x1), (y0, y1)) = (span(0), span(1));
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let u = ((px - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (py - a[1])) / area;
                let v = ((b[0] - a[0]) * (py - a[1]) - (px - a[0]) * (b[1] - a[1])) / area;
                if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                    f(y * N + x, [1.0 - u - v, u, v]);
                }
            }
        }
    }

    /// What some triangles look like.
    fn picture(&self, v: &[Vert], t: &[[u32; 3]], facing: f32) -> Vec<Sample> {
        let mut out = vec![EMPTY; N * N];
        for t in t {
            let z = t.map(|i| self.at[i as usize][2]);
            self.raster(*t, facing, |at, w| {
                if z[0] * w[0] + z[1] * w[1] + z[2] * w[2] < out[at].z {
                    out[at] = self.sample(v, *t, w);
                }
            });
        }

        out
    }

    fn sample(&self, v: &[Vert], t: [u32; 3], w: V3) -> Sample {
        let q = t.map(|i| &v[i as usize]);
        let mix = |f: &dyn Fn(usize) -> f32| f(0) * w[0] + f(1) * w[1] + f(2) * w[2];
        Sample {
            z: mix(&|k| self.at[t[k] as usize][2]),
            n: norm(std::array::from_fn(|j| mix(&|k| q[k].n[j]))),
            uv: std::array::from_fn(|j| mix(&|k| q[k].uv[j])),
            block: q[0].block,
        }
    }
}

/// Room to judge a step in: `now` marks the pixels it touches in a view, `step` the triangles it takes away.
struct Scratch {
    seen: Vec<u32>,
    now: u32,
    pixels: Vec<u32>,
    come: Vec<Sample>,
    gone: Vec<u32>,
    step: u32,
}

/// Where a model's vertices are, and the directions it is looked at from there.
pub(crate) type Pose = (Vec<V3>, Vec<V3>);

pub(crate) struct Pictures {
    v: Vec<Vert>,
    facing: f32,
    views: Vec<View>,

    /// Pixels LOD 0 shows on.
    shown: f64,
    scratch: RefCell<Scratch>,
}

impl Pictures {
    /// Empty pictures, to become like those of `m`; `ids`: the triangles' ids are below that.
    pub fn new(m: &Mesh, poses: &[Pose], ids: usize) -> Self {
        let mut out = Self {
            v: m.v.clone(),
            facing: m.facing(),
            views: vec![],
            shown: 0.0,
            scratch: RefCell::new(Scratch {
                seen: vec![0; N * N],
                now: 0,
                pixels: vec![],
                come: vec![EMPTY; N * N],
                gone: vec![0; ids],
                step: 0,
            }),
        };
        for (places, directions) in poses {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            let corners = || m.t.iter().flatten().map(|i| places[*i as usize]);
            for p in corners() {
                lo = std::array::from_fn(|k| lo[k].min(p[k]));
                hi = std::array::from_fn(|k| hi[k].max(p[k]));
            }

            let centre = mul(add(lo, hi), 0.5);
            let radius = corners().map(|p| len(sub(p, centre))).fold(1e-6, f32::max);
            for forward in directions {
                let right = norm(cross(if forward[1].abs() > 0.95 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }, *forward));
                let up = cross(*forward, right);
                let half = N as f32 * 0.5;
                let place = |p: &V3| {
                    let d = mul(sub(*p, centre), 1.0 / radius);
                    [dot(d, right), -dot(d, up), dot(d, *forward)]
                };

                // The model fills the picture, whatever its shape: a tower's columns would be thinner than a pixel.
                let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
                for q in corners().map(|p| place(&p)) {
                    lo = std::array::from_fn(|k| lo[k].min(q[k]));
                    hi = std::array::from_fn(|k| hi[k].max(q[k]));
                }

                let scale: [f32; 2] = std::array::from_fn(|k| half / ((hi[k] - lo[k]) * 0.5).max(NARROW));
                let at = |p: &V3| {
                    let q = place(p);
                    let on = |k: usize| half + (q[k] - (lo[k] + hi[k]) * 0.5) * scale[k];
                    [on(0), on(1), q[2]]
                };
                let mut view = View { at: places.iter().map(at).collect(), right: vec![EMPTY; N * N], layers: vec![vec![]; N * N] };
                let picture = view.picture(&m.v, &m.t, out.facing);
                out.shown += picture.iter().filter(|s| !s.empty()).count() as f64;
                view.right = picture;
                out.views.push(view);
            }
        }

        out.shown = out.shown.max(1.0);
        out
    }

    pub fn put(&mut self, id: u32, t: [u32; 3]) {
        for view in &mut self.views {
            let mut layers = std::mem::take(&mut view.layers);
            view.raster(t, self.facing, |at, w| {
                let new = view.sample(&self.v, t, w);
                let place = layers[at].partition_point(|l| l.1.z <= new.z);
                layers[at].insert(place, (id, new));
            });
            view.layers = layers;
        }
    }

    pub fn take(&mut self, id: u32, t: [u32; 3]) {
        for view in &mut self.views {
            let mut layers = std::mem::take(&mut view.layers);
            view.raster(t, self.facing, |at, _| layers[at].retain(|l| l.0 != id));
            view.layers = layers;
        }
    }

    /// How wrong the pictures are as they stand: the share of the model's pixels, 0 to 1.
    pub fn wrong(&self) -> f64 {
        let of = |view: &View| {
            let shown = view.layers.iter().map(|l| l.first().map_or(EMPTY, |l| l.1));
            shown.zip(&view.right).map(|(now, right)| f64::from(now.error(right))).sum::<f64>()
        };
        self.views.iter().map(of).sum::<f64>() / self.shown
    }

    /// As [`Self::wrong`], for these triangles instead.
    pub fn judge(&self, t: &[[u32; 3]]) -> f64 {
        let mut sum = 0.0;
        for view in &self.views {
            let picture = view.picture(&self.v, t, self.facing);

            sum += picture.iter().zip(&view.right).map(|(now, right)| f64::from(now.error(right))).sum::<f64>();
        }

        sum / self.shown
    }

    /// How much more wrong the pictures get (a share of the model's pixels) when some triangles go and others come.
    pub fn change(&self, go: &[(u32, [u32; 3])], come: &[[u32; 3]]) -> f64 {
        let s = &mut *self.scratch.borrow_mut();
        s.step += 1;
        for (id, _) in go {
            s.gone[*id as usize] = s.step;
        }

        let mut sum = 0.0;
        for view in &self.views {
            s.now += 1;
            s.pixels.clear();
            let mut touch = |at: usize, new: Sample| {
                if s.seen[at] != s.now {
                    s.seen[at] = s.now;
                    s.come[at] = EMPTY;
                    s.pixels.push(at as u32);
                }

                s.come[at] = s.come[at].or_nearer(new);
            };
            for (_, t) in go {
                view.raster(*t, self.facing, |at, _| touch(at, EMPTY));
            }

            for t in come {
                view.raster(*t, self.facing, |at, w| touch(at, view.sample(&self.v, *t, w)));
            }

            for at in s.pixels.iter().map(|at| *at as usize) {
                let layers = &view.layers[at];
                let before = layers.first().map_or(EMPTY, |l| l.1);
                let stays = layers.iter().find(|l| s.gone[l.0 as usize] != s.step).map_or(EMPTY, |l| l.1);
                let after = s.come[at].or_nearer(stays);
                sum += f64::from(after.error(&view.right[at]) - before.error(&view.right[at]));
            }
        }

        sum / self.shown
    }
}

/// Views in a ring: how many, how far down they look (radians) and where the first is.
const RINGS: [(usize, f32, f32); 3] = [(8, 0.08, 0.2), (6, 0.6, 0.5), (3, 1.25, 0.9)];

/// From all sides, from level to high above: how what stands on the ground is seen.
fn from_above() -> Vec<V3> {
    let ring = |(count, down, turn): (usize, f32, f32)| {
        (0..count).map(move |i| {
            let a = turn + i as f32 / count as f32 * std::f32::consts::TAU;
            [a.cos() * down.cos(), -down.sin(), a.sin() * down.cos()]
        })
    };
    RINGS.into_iter().flat_map(ring).collect()
}

/// Also from below: how what turns or falls is seen.
fn from_all_round() -> Vec<V3> {
    let mut out = from_above();
    let below: Vec<V3> = out[RINGS[0].0..].iter().map(|d| mul(*d, -1.0)).collect();
    out.extend(below);
    out
}

/// How a model is to be looked at. What moves by bones is seen from below too, and what falls apart into pieces also in pieces: the faces
/// between them come to light. None: it bends, and no picture at rest tells what shows.
pub(crate) fn poses(m: &Mesh, moves: bool) -> Option<Vec<Pose>> {
    let whole: Vec<V3> = m.v.iter().map(|v| v.p).collect();
    if !moves {
        return Some(vec![(whole, from_above())]);
    }

    let bone = |v: &Vert| v.bones[(0..4).fold(0, |a, b| if v.w[b] > v.w[a] { b } else { a })];
    let of = |i: u32| bone(&m.v[i as usize]);
    let mut pieces: BTreeMap<u8, (V3, f32)> = BTreeMap::new();
    for i in m.t.iter().flatten() {
        let piece = pieces.entry(of(*i)).or_default();
        piece.0 = add(piece.0, m.v[*i as usize].p);
        piece.1 += 1.0;
    }

    if pieces.len() < 2 {
        return Some(vec![(whole, from_all_round())]);
    }

    let rigid = m.t.iter().filter(|t| of(t[0]) == of(t[1]) && of(t[1]) == of(t[2])).count();
    if rigid * 10 < m.t.len() * 9 {
        return None;
    }

    // Twice as far from the middle.
    let (lo, hi) = m.bounds();
    let centre = mul(add(lo, hi), 0.5);
    let away = |v: &Vert| pieces.get(&bone(v)).map_or([0.0; 3], |(sum, count)| sub(mul(*sum, 1.0 / count), centre));
    let apart = m.v.iter().map(|v| add(v.p, away(v))).collect();
    Some(vec![(whole, from_above()), (apart, from_all_round())])
}
