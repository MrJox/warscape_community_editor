//! The polygons' draped cover: a smooth surface over the terrain and the buildings under a polygon (or line), which its fill, edges and
//! point handles follow instead of the points' stored heights (display only: the file keeps its heights).
//!
//! The surface is a grid of nodes over the polygon's rectangle. A node is at least as high as the terrain in the cells around it, so the
//! cover never cuts into a hill between two nodes; the buildings add a bump (their tops over the ground, from the models' [`ModelTop`]s)
//! that is dilated and then box blurred by no more than the dilation, so it stays over every roof and falls off smoothly around it.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use rayon::prelude::*;
use wce_foundation::math::{Float3, Float4x4};
use wce_foundation::wce_prof;
use wce_scene::model_top::ModelTop;
use wce_scene::render_scene::{Overlay, Payload, RenderScene};

use super::Tile;

/// The finest node spacing (metres), and the most nodes a cover has (the spacing grows past it).
const MIN_CELL: f32 = 1.0;
const MAX_NODES: f32 = 65536.0;

/// The terrain is read every this many metres (finer than its pixels, so the highest sample in a cell is about its highest point), up to
/// this many samples a cover (coarser on large covers).
const SAMPLE_M: f32 = 0.5;
const MAX_SAMPLES: f32 = 1_000_000.0;

/// How far (metres) a building's bump spreads before it falls off.
const SMOOTH_M: f32 = 4.0;

/// How far from a wall's line the ground and buildings it is laid on reach (metres): its pieces' depth (the 8 m banks: 6), its height
/// layer's feather (4) and an attached end's building, with room to spare.
const WALL_GROUND_REACH: f64 = 30.0;

/// Over the surface: the fill, and the edges over the fill.
const FILL_LIFT: f32 = 0.25;

/// A fill is cut at blocks of cells where the cover is flat (its nodes within `FLAT_TOL` metres of the plane of the block's corners), of up
/// to `BLOCK_MAX` cells a side, instead of at every cell: a town's polygons were 1.6 million triangles at 1 m cells, 6 ms of GPU a frame on
/// an integrated GPU. Well under the lift, so the fill still never meets the cover or the ground.
const FLAT_TOL: f32 = 0.1;
const BLOCK_MAX: usize = 32;
const EDGE_LIFT: f32 = 0.35;

/// The edges' ribbon width (metres).
const RIBBON_M: f32 = 0.6;

/// A model piece standing in the cover's way, in the world.
#[derive(Clone)]
pub(crate) struct Solid {
    pub top: Arc<ModelTop>,
    pub world: Float4x4,
    pub elem: usize,
}

/// The cover's surface: node heights (world metres, lifts not included).
#[derive(Clone, Debug, Default)]
pub(crate) struct Cover {
    x0: f32,
    z0: f32,
    cell: f32,
    nx: usize,
    nz: usize,
    h: Vec<f32>,

    /// The elements whose pieces raised it.
    pub sources: BTreeSet<usize>,

    /// What it was built from (`Tile::cover_for`): a cover with the same key is the same surface.
    pub key: u64,

    /// The polygon's fill and edges drawn on it, and what they were drawn from (its points and look): drawn again only when that changed.
    pub drawn: Option<(u64, Overlay)>,
}

impl Cover {
    /// The rectangle a cover over `lo`..`hi` covers: with a margin for the edges' ribbons and the bumps' fall-off.
    pub(crate) fn extent(lo: [f32; 2], hi: [f32; 2]) -> ([f32; 2], [f32; 2]) {
        let margin = SMOOTH_M + RIBBON_M + MIN_CELL;
        ([lo[0] - margin, lo[1] - margin], [hi[0] + margin, hi[1] + margin])
    }

    /// Whether a solid stands in a cover's extent (it raises the cover then).
    pub(crate) fn touches(s: &Solid, lo: [f32; 2], hi: [f32; 2]) -> bool {
        let (a, b) = s.top.world_rect(&s.world);
        !(b[0] < lo[0] || a[0] > hi[0] || b[1] < lo[1] || a[1] > hi[1])
    }

    /// Over the rectangle `lo`..`hi` (x, z) and a margin for the edges' ribbons and the bumps' fall-off.
    pub fn build(lo: [f32; 2], hi: [f32; 2], terrain: &(dyn Fn(f32, f32) -> f32 + Sync), solids: &[Solid]) -> Self {
        wce_prof!("tile.cover");
        let (lo, hi) = Self::extent(lo, hi);
        let (w, d) = (hi[0] - lo[0], hi[1] - lo[1]);
        let cell = MIN_CELL.max((w * d / MAX_NODES).sqrt());
        let (nx, nz) = ((w / cell).ceil() as usize + 1, (d / cell).ceil() as usize + 1);
        let (cx, cz) = (nx - 1, nz - 1);

        // The terrain's highest sample in each cell, on a lattice k times finer than the nodes (k + 1 samples a side per cell).
        let k = ((cell / SAMPLE_M).ceil() as usize).min(((MAX_SAMPLES / (cx * cz) as f32).sqrt() as usize).max(1)).max(1);
        let (lx, lz) = (cx * k + 1, cz * k + 1);
        let step = cell / k as f32;
        // On the pool, as the rest of the build (a 500 m deployment zone's after a brush stroke was most of a 70 ms frame).
        let mut lattice = vec![0.0f32; lx * lz];
        lattice.par_chunks_mut(lx).enumerate().for_each(|(j, row)| {
            let z = lo[1] + j as f32 * step;
            for (i, h) in row.iter_mut().enumerate() {
                *h = terrain(lo[0] + i as f32 * step, z);
            }
        });
        let mut ground = vec![f32::MIN; cx * cz];
        ground.par_chunks_mut(cx).enumerate().for_each(|(j, cells)| {
            for (i, cell) in cells.iter_mut().enumerate() {
                let mut m = f32::MIN;
                for b in 0..=k {
                    let row = (j * k + b) * lx + i * k;
                    m = lattice[row..=row + k].iter().copied().fold(m, f32::max);
                }

                *cell = m;
            }
        });

        // The buildings' tops over that ground, per cell.
        let mut bump = vec![0.0f32; cx * cz];
        wce_prof!("tile.cover.bumps");
        let mut sources = BTreeSet::new();
        for s in solids {
            if !Self::touches(s, lo, hi) {
                continue;
            }

            sources.insert(s.elem);
            s.top.for_each_world_point(&s.world, |p| {
                let (fi, fj) = ((p.x - lo[0]) / cell, (p.z - lo[1]) / cell);
                if fi < 0.0 || fj < 0.0 || fi >= cx as f32 || fj >= cz as f32 {
                    return;
                }

                let c = fj as usize * cx + fi as usize;
                bump[c] = bump[c].max(p.y - ground[c]);
            });
        }

        // To the nodes: the highest of the (up to four) cells around each.
        let around = |f: &[f32], i: usize, j: usize| {
            let mut m = f32::MIN;
            for (a, b) in [(i.wrapping_sub(1), j.wrapping_sub(1)), (i, j.wrapping_sub(1)), (i.wrapping_sub(1), j), (i, j)] {
                if a < cx && b < cz {
                    m = m.max(f[b * cx + a]);
                }
            }

            m
        };

        let nodes = |f: &[f32]| {
            let mut out = vec![0.0f32; nx * nz];
            out.par_chunks_mut(nx).enumerate().for_each(|(j, row)| row.iter_mut().enumerate().for_each(|(i, v)| *v = around(f, i, j)));
            out
        };
        let node_ground = nodes(&ground);
        let mut node_bump = nodes(&bump);

        // The bump's envelope: dilated by r nodes, then two box blurs whose radii add up to r (every node in a window is within r of the
        // centre, so it is at least the centre's bump).
        if !sources.is_empty() {
            let r = (SMOOTH_M / cell).ceil() as usize;
            separable(&mut node_bump, nx, nz, r, |w| w.iter().copied().fold(f32::MIN, f32::max));
            for radius in [r.div_ceil(2), r / 2] {
                separable(&mut node_bump, nx, nz, radius, |w| w.iter().sum::<f32>() / w.len() as f32);
            }
        }

        let h = node_ground.iter().zip(&node_bump).map(|(g, b)| g + b.max(0.0)).collect();
        Self { x0: lo[0], z0: lo[1], cell, nx, nz, h, sources, key: 0, drawn: None }
    }

    /// The surface's height at (x, z), clamped to the grid.
    pub fn at(&self, x: f32, z: f32) -> f32 {
        let fi = ((x - self.x0) / self.cell).clamp(0.0, (self.nx - 1) as f32);
        let fj = ((z - self.z0) / self.cell).clamp(0.0, (self.nz - 1) as f32);
        let (i, j) = ((fi as usize).min(self.nx.saturating_sub(2)), (fj as usize).min(self.nz.saturating_sub(2)));
        let (u, v) = (fi - i as f32, fj - j as f32);
        let h = |a: usize, b: usize| self.h[(b.min(self.nz - 1)) * self.nx + a.min(self.nx - 1)];
        (h(i, j) * (1.0 - u) + h(i + 1, j) * u) * (1.0 - v) + (h(i, j + 1) * (1.0 - u) + h(i + 1, j + 1) * u) * v
    }

    /// The spacing of its nodes (metres).
    pub(crate) fn cell(&self) -> f32 {
        self.cell
    }

    /// The height a fill is drawn at over (x, z).
    pub(crate) fn fill_height(&self, x: f32, z: f32) -> f32 {
        self.at(x, z) + FILL_LIFT
    }

    /// A point on the cover (where the handles stand).
    pub fn drape(&self, p: Float3) -> Float3 {
        Float3::new(p.x, self.at(p.x, p.z) + EDGE_LIFT, p.z)
    }

    /// The x, z rectangle the cover's nodes span.
    pub fn rect(&self) -> ([f32; 2], [f32; 2]) {
        ([self.x0, self.z0], [self.x0 + (self.nx - 1) as f32 * self.cell, self.z0 + (self.nz - 1) as f32 * self.cell])
    }

    /// Whether the block of `n` x `n` cells from node (i, j) is flat: inside the grid, every node within `FLAT_TOL` of the plane through
    /// three of its corners.
    fn flat_block(&self, i: usize, j: usize, n: usize) -> bool {
        if i + n >= self.nx || j + n >= self.nz {
            return false;
        }

        let h = |a: usize, b: usize| self.h[b * self.nx + a];
        let (h00, dx, dz) = (h(i, j), (h(i + n, j) - h(i, j)) / n as f32, (h(i, j + n) - h(i, j)) / n as f32);
        (0..=n).all(|b| (0..=n).all(|a| (h(i + a, j + b) - (h00 + dx * a as f32 + dz * b as f32)).abs() <= FLAT_TOL))
    }

    /// The blocks a fill is cut at (`FLAT_TOL`): (first cell x, first cell z, cells a side), and the block of each cell.
    fn blocks(&self) -> (Vec<(usize, usize, usize)>, Vec<u32>) {
        let (cx, cz) = (self.nx - 1, self.nz - 1);
        let mut blocks = vec![];
        let mut of = vec![0u32; cx * cz];
        let mut stack = vec![];
        for j in (0..cz).step_by(BLOCK_MAX) {
            for i in (0..cx).step_by(BLOCK_MAX) {
                stack.push((i, j, BLOCK_MAX));
            }
        }

        while let Some((i, j, n)) = stack.pop() {
            if i >= cx || j >= cz {
                continue;
            }

            if n > 1 && !self.flat_block(i, j, n) {
                let h = n / 2;
                stack.extend([(i, j, h), (i + h, j, h), (i, j + h, h), (i + h, j + h, h)]);
                continue;
            }

            for b in j..(j + n).min(cz) {
                for a in i..(i + n).min(cx) {
                    of[b * cx + a] = blocks.len() as u32;
                }
            }

            blocks.push((i, j, n));
        }

        (blocks, of)
    }

    /// The fill of a closed polygon (x, z of `points`) less its `holes` as triangles on the cover, cut at the grid's cells so they follow it
    /// (at blocks of them where it is flat). A block no edge crosses is all in or all out of the polygon: one in is a quad of its own; the
    /// polygon's triangles are cut only at the blocks its edges cross (a long thin triangle cut at every block it crossed made most of a
    /// large polygon's fill).
    pub fn fill(&self, points: &[Float3], holes: &[Vec<Float3>], rgba: u32, o: &mut Overlay) {
        let flat = |ps: &[Float3]| ps.iter().map(|p| [p.x, p.z]).collect::<Vec<_>>();
        let pts = bridge_holes(&flat(points), &holes.iter().map(|h| flat(h)).collect::<Vec<_>>());
        if pts.len() < 3 {
            return;
        }

        let (blocks, block_of) = self.blocks();
        let (cx, cz) = (self.nx - 1, self.nz - 1);
        let v = |p: [f32; 2]| Float3::new(p[0], self.at(p[0], p[1]) + FILL_LIFT, p[1]);
        let rect = |k: usize| {
            let (bi, bj, bn) = blocks[k];
            let side = bn as f32 * self.cell;
            let (x0, z0) = (self.x0 + bi as f32 * self.cell, self.z0 + bj as f32 * self.cell);
            ([x0, z0], [x0 + side, z0 + side])
        };

        // The blocks the edges (the bridges to the holes too) touch: those cells' blocks, a hair wider so that one along a block's side
        // counts for both.
        let cell_of = |v: f32, o: f32, n: usize| (((v - o) / self.cell).floor().max(0.0) as usize).min(n - 2);
        let mut crossed = vec![false; blocks.len()];
        for (k, &a) in pts.iter().enumerate() {
            let b = pts[(k + 1) % pts.len()];
            let (i0, i1) = (cell_of(a[0].min(b[0]) - 1e-3, self.x0, self.nx), cell_of(a[0].max(b[0]) + 1e-3, self.x0, self.nx));
            let (j0, j1) = (cell_of(a[1].min(b[1]) - 1e-3, self.z0, self.nz), cell_of(a[1].max(b[1]) + 1e-3, self.z0, self.nz));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let blk = block_of[j * cx + i] as usize;
                    if crossed[blk] {
                        continue;
                    }

                    let (x0, z0) = (self.x0 + i as f32 * self.cell - 1e-3, self.z0 + j as f32 * self.cell - 1e-3);
                    let side = self.cell + 2e-3;
                    crossed[blk] |= segment_hits_rect(a, b, [x0, z0], [x0 + side, z0 + side]);
                }
            }
        }

        // The rest: a quad where the block's middle is in the polygon (even-odd over the bridged outline: a bridge is walked both ways).
        for (k, _) in crossed.iter().enumerate().filter(|(_, c)| !**c) {
            let (lo, hi) = rect(k);
            if lo[0] >= self.x0 + cx as f32 * self.cell || lo[1] >= self.z0 + cz as f32 * self.cell {
                continue;
            }

            if inside(&pts, [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5]) {
                let (a, b, c, d) = (v(lo), v([hi[0], lo[1]]), v(hi), v([lo[0], hi[1]]));
                o.triangle(a, b, c, rgba);
                o.triangle(a, c, d, rgba);
            }
        }

        let mut seen = vec![u32::MAX; blocks.len()];
        let mut piece = Vec::with_capacity(8);
        let mut next = Vec::with_capacity(8);
        for (n, t) in ear_clip(&pts).into_iter().enumerate() {
            let (a, b) = (
                [t[0][0].min(t[1][0]).min(t[2][0]), t[0][1].min(t[1][1]).min(t[2][1])],
                [t[0][0].max(t[1][0]).max(t[2][0]), t[0][1].max(t[1][1]).max(t[2][1])],
            );
            let (i0, i1) = (cell_of(a[0], self.x0, self.nx), cell_of(b[0], self.x0, self.nx));
            let (j0, j1) = (cell_of(a[1], self.z0, self.nz), cell_of(b[1], self.z0, self.nz));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    // Each block the triangle's cells are in, once; only the blocks an edge crosses (the others have their quads).
                    let k = block_of[j * cx + i] as usize;
                    if !crossed[k] || std::mem::replace(&mut seen[k], n as u32) == n as u32 {
                        continue;
                    }

                    let ([cx0, cz0], [cx1, cz1]) = rect(k);
                    piece.clear();
                    piece.extend_from_slice(&t);
                    for (axis, edge, above) in [(0, cx0, true), (0, cx1, false), (1, cz0, true), (1, cz1, false)] {
                        clip2(&piece, &mut next, axis, edge, above);
                        std::mem::swap(&mut piece, &mut next);
                        if piece.len() < 3 {
                            break;
                        }
                    }

                    if piece.len() < 3 {
                        continue;
                    }

                    for k in 1..piece.len() - 1 {
                        o.triangle(v(piece[0]), v(piece[k]), v(piece[k + 1]), rgba);
                    }
                }
            }
        }
    }

    /// The edges of a polyline (closing it when `closed`) on the cover (`edge_strip`): `colours.middle` along their middle fading to
    /// `colours.side` (the same colour, transparent) at their sides, with a 1 px line along their middle in `colours.line` (it stays
    /// visible from afar), and a disc on each point in `colours.line` when `corners` (not on a spline's curve samples).
    pub fn edges(&self, points: &[Float3], closed: bool, corners: bool, colours: EdgeColours, o: &mut Overlay) {
        let height = |x: f32, z: f32| self.at(x, z) + EDGE_LIFT;
        edge_strip(points, closed, corners, RIBBON_M * 0.5, self.cell.min(2.0), &height, colours, o);
    }
}

/// The colours of `edge_strip`: the ribbon's middle, its sides (the same colour, transparent: it fades to them), and the line along the
/// middle and the corners.
#[derive(Clone, Copy, Debug)]
pub struct EdgeColours {
    pub middle: u32,
    pub side: u32,
    pub line: u32,
}

impl EdgeColours {
    /// `middle` and `line` (overlay colours or table entries) over a ribbon of colour `rgb`.
    pub fn new(middle: u32, line: u32, [r, g, b]: [f32; 3]) -> Self {
        let mut side = wce_scene::render_scene::overlay_colour(r, g, b, 0.0);

        // A transparent colour with the table's green and blue bytes would read as a table entry.
        if (side >> 8) & 0xFF == 0xAB && (side >> 16) & 0xFF == 0xCD {
            side ^= 1 << 8;
        }

        Self { middle, side, line }
    }
}

/// How much wider a corner's disc is than the ribbon (its radius over the ribbon's half width).
const CORNER_SCALE: f32 = 1.5;

/// A polyline's edges as a soft ribbon `half` metres to each side on the ground `height` gives (cut every `step` metres so that it
/// follows it): the middle in `colours.middle`, fading to `colours.side` at its sides, and a 1 px line along its middle.
///
/// Nothing in it is drawn twice (overlapping, the overlay's blending made joins and corners darker): with `corners`, each point is a disc
/// in `colours.line` (a little wider than the ribbon, as large as its shorter edge leaves room for) and each edge's ribbon runs from disc
/// to disc; without (a curve's samples), the ribbon is one strip, mitred at its points.
#[allow(clippy::too_many_arguments)]
pub fn edge_strip(
    points: &[Float3],
    closed: bool,
    corners: bool,
    half: f32,
    step: f32,
    height: &dyn Fn(f32, f32) -> f32,
    colours: EdgeColours,
    o: &mut Overlay,
) {
    let mut pts = points.iter().map(|p| [p.x, p.z]).collect::<Vec<_>>();
    pts.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-4);
    let n = pts.len();
    if n < 2 {
        return;
    }

    let closed = closed && n > 2;
    let segments = if closed { n } else { n - 1 };
    let on = |x: f32, z: f32| Float3::new(x, height(x, z), z);
    let len = |s: usize| {
        let (a, b) = (pts[s], pts[(s + 1) % n]);
        (b[0] - a[0]).hypot(b[1] - a[1])
    };

    // A cross-section (left side, middle, right side: `off` across), and the ribbon between two of them.
    let section = |c: [f32; 2], off: [f32; 2]| (on(c[0] + off[0], c[1] + off[1]), on(c[0], c[1]), on(c[0] - off[0], c[1] - off[1]));
    let quad = |a: (Float3, Float3, Float3), b: (Float3, Float3, Float3), o: &mut Overlay| {
        let (EdgeColours { middle, side, .. }, (l0, m0, r0), (l1, m1, r1)) = (colours, a, b);
        o.triangle_colours([l0, m0, m1], [side, middle, middle]);
        o.triangle_colours([l0, m1, l1], [side, middle, side]);
        o.triangle_colours([m0, r0, r1], [middle, side, side]);
        o.triangle_colours([m0, r1, m1], [middle, side, middle]);
    };

    // A straight piece from c0 to c1 (offsets across at each end), cut every `step`.
    let piece = |c0: [f32; 2], c1: [f32; 2], off0: [f32; 2], off1: [f32; 2], o: &mut Overlay| {
        let l = (c1[0] - c0[0]).hypot(c1[1] - c0[1]);
        let k = (l / step.max(0.1)).ceil().max(1.0) as usize;
        let at = |t: f32| {
            (
                [c0[0] + (c1[0] - c0[0]) * t, c0[1] + (c1[1] - c0[1]) * t],
                [off0[0] + (off1[0] - off0[0]) * t, off0[1] + (off1[1] - off0[1]) * t],
            )
        };
        let mut prev = section(c0, off0);
        for i in 1..=k {
            let (c, off) = at(i as f32 / k as f32);
            let next = section(c, off);
            quad(prev, next, o);
            prev = next;
        }
    };

    let normal = |s: usize| {
        let (a, b) = (pts[s], pts[(s + 1) % n]);
        let l = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-9);
        [-(b[1] - a[1]) / l, (b[0] - a[0]) / l]
    };

    if corners {
        // Each point's disc: as wide as asked, but no more than half its shorter edge (two discs never meet).
        let radius = |i: usize| {
            let before = if i > 0 {
                Some(len(i - 1))
            } else if closed {
                Some(len(n - 1))
            } else {
                None
            };
            let after = if i < n - 1 || closed { Some(len(i % n)) } else { None };
            let room = before.into_iter().chain(after).fold(f32::MAX, f32::min) * 0.5;
            (half * CORNER_SCALE).min(room)
        };

        for s in 0..segments {
            let (a, b) = (pts[s], pts[(s + 1) % n]);
            let l = len(s);
            let (ra, rb) = (radius(s), radius((s + 1) % n));
            if l <= ra + rb + 1e-4 {
                continue;
            }

            let d = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
            let nm = normal(s);
            let off = [nm[0] * half, nm[1] * half];
            piece([a[0] + d[0] * ra, a[1] + d[1] * ra], [b[0] - d[0] * rb, b[1] - d[1] * rb], off, off, o);
        }

        // The discs, fans of triangles on the ground.
        const SIDES: usize = 16;
        for (i, &c) in pts.iter().enumerate() {
            let r = radius(i);
            let rim = |k: usize| {
                let t = k as f32 * std::f32::consts::TAU / SIDES as f32;
                on(c[0] + r * t.cos(), c[1] + r * t.sin())
            };
            let centre = on(c[0], c[1]);
            for k in 0..SIDES {
                o.triangle(centre, rim(k), rim(k + 1), colours.line);
            }
        }
    } else {
        // One strip, mitred at the points (at most twice as wide as the ribbon there, on very sharp turns).
        let miter = |i: usize| {
            let prev = if i > 0 {
                Some(i - 1)
            } else if closed {
                Some(n - 1)
            } else {
                None
            };
            let next = if i < n - 1 || closed { Some(i % n) } else { None };
            let m = match (prev.map(normal), next.map(normal)) {
                (Some(a), Some(b)) => {
                    let (sx, sz) = (a[0] + b[0], a[1] + b[1]);
                    let l = sx.hypot(sz);
                    if l < 1e-4 {
                        b
                    } else {
                        let m = [sx / l, sz / l];
                        let cos = (m[0] * b[0] + m[1] * b[1]).max(0.5);
                        [m[0] / cos, m[1] / cos]
                    }
                }
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => [0.0, 0.0],
            };
            [m[0] * half, m[1] * half]
        };

        for s in 0..segments {
            let (i, j) = (s, (s + 1) % n);
            piece(pts[i], pts[j], miter(i), miter(j), o);
        }
    }

    // The line along the middle.
    let lift = Float3::new(0.0, 0.02, 0.0);
    for s in 0..segments {
        let (a, b) = (pts[s], pts[(s + 1) % n]);
        let k = (len(s) / step.max(0.1)).ceil().max(1.0) as usize;
        let at = |t: f32| on(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t) + lift;
        for i in 0..k {
            o.line(at(i as f32 / k as f32), at((i + 1) as f32 / k as f32), colours.line);
        }
    }
}

/// `f` over windows of `radius` nodes to each side along x, then along z (the windows shrink at the borders).
fn separable(v: &mut [f32], nx: usize, nz: usize, radius: usize, f: impl Fn(&[f32]) -> f32 + Sync) {
    if radius == 0 {
        return;
    }

    let window = |line: &[f32], a: usize| f(&line[a.saturating_sub(radius)..(a + radius + 1).min(line.len())]);
    v.par_chunks_mut(nx).for_each_init(Vec::new, |line, row| {
        line.clear();
        line.extend_from_slice(row);
        row.iter_mut().enumerate().for_each(|(a, x)| *x = window(line, a));
    });

    // Along z: each column's result as a row, then back.
    let mut columns = vec![0.0f32; nx * nz];
    let rows = &*v;
    columns.par_chunks_mut(nz).enumerate().for_each_init(Vec::new, |line, (i, column)| {
        line.clear();
        line.extend((0..nz).map(|j| rows[j * nx + i]));
        column.iter_mut().enumerate().for_each(|(a, x)| *x = window(line, a));
    });
    v.par_chunks_mut(nx).enumerate().for_each(|(j, row)| row.iter_mut().enumerate().for_each(|(i, x)| *x = columns[i * nz + j]));
}

/// Sutherland-Hodgman of a convex x, z polygon against one axis-aligned line (`axis` 0: x, 1: z).
fn clip2(input: &[[f32; 2]], out: &mut Vec<[f32; 2]>, axis: usize, edge: f32, keep_above: bool) {
    out.clear();
    let inside = |p: &[f32; 2]| if keep_above { p[axis] >= edge } else { p[axis] <= edge };
    for k in 0..input.len() {
        let (a, b) = (input[k], input[(k + 1) % input.len()]);
        let (ia, ib) = (inside(&a), inside(&b));
        if ia {
            out.push(a);
        }

        if ia != ib {
            let t = (edge - a[axis]) / (b[axis] - a[axis]);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
}

/// Whether the segment a-b meets the rectangle lo-hi (Liang-Barsky).
fn segment_hits_rect(a: [f32; 2], b: [f32; 2], lo: [f32; 2], hi: [f32; 2]) -> bool {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for axis in 0..2 {
        let d = b[axis] - a[axis];
        for (p, q) in [(-d, a[axis] - lo[axis]), (d, hi[axis] - a[axis])] {
            if p == 0.0 {
                if q < 0.0 {
                    return false;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    t0 = t0.max(r);
                } else {
                    t1 = t1.min(r);
                }
            }
        }
    }

    t0 <= t1
}

/// Whether a point is in a closed outline (even-odd).
fn inside(pts: &[[f32; 2]], p: [f32; 2]) -> bool {
    let mut odd = false;
    for (k, &a) in pts.iter().enumerate() {
        let b = pts[(k + 1) % pts.len()];
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            odd = !odd;
        }
    }

    odd
}

fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Triangles of a simple polygon (either winding) by ear clipping. A self-crossing polygon stops where no ear is left: what was cut so far
/// is returned.
/// One outline of a polygon with holes, for [`ear_clip`]: each hole joined to the outline (or to a hole joined before) by a cut from its
/// rightmost point to the nearest point it sees, walked the other way round from the outline. Holes are taken rightmost first.
pub(crate) fn bridge_holes(outer: &[[f32; 2]], holes: &[Vec<[f32; 2]>]) -> Vec<[f32; 2]> {
    let signed = |ps: &[[f32; 2]]| (0..ps.len()).map(|k| cross([0.0, 0.0], ps[k], ps[(k + 1) % ps.len()])).sum::<f32>();
    let mut merged = outer.to_vec();
    if signed(&merged) < 0.0 {
        merged.reverse();
    }

    let mut holes = holes
        .iter()
        .filter(|h| h.len() >= 3)
        .map(|h| {
            let mut h = h.clone();
            if signed(&h) > 0.0 {
                h.reverse();
            }
            h
        })
        .collect::<Vec<_>>();
    let right = |h: &[[f32; 2]]| (0..h.len()).max_by(|&a, &b| h[a][0].total_cmp(&h[b][0])).unwrap_or(0);
    holes.sort_by(|a, b| b[right(b)][0].total_cmp(&a[right(a)][0]));

    let crosses = |p: [f32; 2], q: [f32; 2], ring: &[[f32; 2]]| {
        (0..ring.len()).any(|k| {
            let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
            if a == p || a == q || b == p || b == q {
                return false;
            }

            let (d1, d2) = (cross(p, q, a), cross(p, q, b));
            let (d3, d4) = (cross(a, b, p), cross(a, b, q));
            d1 * d2 < 0.0 && d3 * d4 < 0.0
        })
    };

    for i in 0..holes.len() {
        let h = &holes[i];
        let m = right(h);
        let hm = h[m];
        let mut order = (0..merged.len()).collect::<Vec<_>>();
        let d2 = |p: [f32; 2]| (p[0] - hm[0]).powi(2) + (p[1] - hm[1]).powi(2);
        order.sort_by(|&a, &b| d2(merged[a]).total_cmp(&d2(merged[b])));
        let sees = |v: usize| !crosses(hm, merged[v], &merged) && holes.iter().all(|o| !crosses(hm, merged[v], o));
        let Some(v) = order.into_iter().find(|&v| sees(v)) else { continue };
        let mut spliced = merged[..=v].to_vec();
        spliced.extend((0..=h.len()).map(|k| h[(m + k) % h.len()]));
        spliced.push(merged[v]);
        spliced.extend_from_slice(&merged[v + 1..]);
        merged = spliced;
    }

    merged
}

pub(crate) fn ear_clip(points: &[[f32; 2]]) -> Vec<[[f32; 2]; 3]> {
    let mut idx = (0..points.len()).collect::<Vec<_>>();
    idx.dedup_by(|a, b| points[*a] == points[*b]);
    if idx.len() > 1 && points[idx[0]] == points[idx[idx.len() - 1]] {
        idx.pop();
    }

    let area = (0..idx.len())
        .map(|k| {
            let (p, q) = (points[idx[k]], points[idx[(k + 1) % idx.len()]]);
            p[0] * q[1] - q[0] * p[1]
        })
        .sum::<f32>();
    let sign = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut out = Vec::with_capacity(idx.len().saturating_sub(2));
    let mut k = 0;
    let mut stuck = 0;
    while idx.len() > 3 && stuck < idx.len() {
        let n = idx.len();
        let (ia, ib, ic) = (idx[(k + n - 1) % n], idx[k % n], idx[(k + 1) % n]);
        let (a, b, c) = (points[ia], points[ib], points[ic]);
        let convex = cross(a, b, c) * sign > 0.0;
        let empty = convex
            && idx.iter().all(|&j| {
                if j == ia || j == ib || j == ic {
                    return true;
                }

                // A copy of a corner (a hole's bridge doubles two points) is not in the ear.
                let p = points[j];
                p == a
                    || p == b
                    || p == c
                    || !(cross(a, b, p) * sign >= 0.0 && cross(b, c, p) * sign >= 0.0 && cross(c, a, p) * sign >= 0.0)
            });

        if empty {
            out.push([a, b, c]);
            idx.remove(k % n);
            stuck = 0;
        } else {
            // A degenerate (collinear) corner goes without a triangle.
            if cross(a, b, c).abs() < 1e-9 {
                idx.remove(k % n);
                stuck = 0;
                continue;
            }

            k += 1;
            stuck += 1;
        }

        k %= idx.len().max(1);
    }

    if idx.len() == 3 {
        out.push([points[idx[0]], points[idx[1]], points[idx[2]]]);
    }

    out
}

impl Tile {
    /// The building pieces the covers go over, none when the display keeps them on the terrain (and the paths of the tops not known yet, asked for at the next [`Tile::poll_tops`]).
    pub(crate) fn cover_solids(&mut self, scene: &RenderScene) -> Vec<Solid> {
        if !self.display.polygon_over_buildings {
            return vec![];
        }

        self.building_solids(scene)
    }

    /// The building pieces drawn (the buildings', the procedural walls' previews) with their tops, as [`Tile::cover_solids`] but whatever
    /// the display (the sight views stop at them too).
    pub(crate) fn building_solids(&mut self, scene: &RenderScene) -> Vec<Solid> {
        let mut out = vec![];
        let mut pieces = vec![];
        for &e in &self.instances {
            if self.first_entity.get(e).is_none_or(|&f| f == 0) || self.tscene().type_of(e) != "BUILDING_INSTANCE" {
                continue;
            }

            for k in 0..u32::from(self.entity_count[e]) {
                pieces.push((e, self.first_entity[e] + k));
            }
        }

        for (&e, ids) in self.wall_preview.entities_by_wall() {
            pieces.extend(ids.iter().map(|&id| (e, id)));
        }

        for (e, id) in pieces {
            let Some(en) = scene.find(id).filter(|en| scene.drawable(en)) else { continue };
            let Payload::MeshInstance(mi) = &en.payload else { continue };
            match self.tops.get(&mi.model) {
                Some(Some(top)) => out.push(Solid { top: top.clone(), world: en.world, elem: e }),
                Some(None) => {}
                None => {
                    self.tops_wanted.insert(mi.model.clone());
                }
            }
        }

        out
    }

    /// Per frame: the model tops asked for by the covers (`peek` says `None` while a model loads, `Some(None)` for one without a top). The
    /// covers are rebuilt when tops came, at most once a second or so while models keep coming.
    pub fn poll_tops(&mut self, peek: &dyn Fn(&str) -> Option<Option<Arc<ModelTop>>>) {
        if self.tops_wanted.is_empty() {
            return;
        }

        let mut came = false;
        self.tops_wanted.retain(|path| match peek(path) {
            Some(top) => {
                self.tops.insert(path.clone(), top);
                came = true;
                false
            }
            None => true,
        });

        self.tops_polls += 1;
        self.tops_came |= came;
        if self.tops_came && (self.tops_wanted.is_empty() || self.tops_polls >= 60) {
            self.tops_came = false;
            self.tops_polls = 0;
            self.polygons_dirty = true;
        }
    }

    /// A polygon's cover over `lo`..`hi`: its own (`own`, the one it had) or one kept across a rebuild of every polygon (adding one
    /// building to a city made its 277 covers be built twice, 0.3 s) when built from the same terrain and buildings, else a new one.
    pub(crate) fn cover_for(&mut self, lo: [f32; 2], hi: [f32; 2], solids: &[Solid], own: Option<Cover>) -> Cover {
        let (elo, ehi) = Cover::extent(lo, hi);
        let near = solids.iter().filter(|s| Cover::touches(s, elo, ehi)).collect::<Vec<_>>();
        // The heights under it (its extent's, as `terrain_height` reads them): a cover over ground that did not change is kept when the
        // terrain changes elsewhere (a combined project's variations shown: most covers stand where the levels are the same).
        let ground = self.project.height_region_hash([f64::from(elo[0]), f64::from(elo[1])], [f64::from(ehi[0]), f64::from(ehi[1])]);
        let mix = |h: u64, v: u64| (h ^ v).wrapping_mul(0x0100_0000_01b3);
        let mut key = [lo[0], lo[1], hi[0], hi[1]].iter().fold(mix(0xcbf2_9ce4_8422_2325, ground), |h, v| mix(h, u64::from(v.to_bits())));
        for s in &near {
            key = mix(key, Arc::as_ptr(&s.top) as u64);
            key = s.world.m.iter().flatten().fold(key, |h, v| mix(h, u64::from(v.to_bits())));
        }

        // The same surface; its sources are the elements now (an insert renumbers them). Its own first: a deployment zone's polygons
        // are each rebuilt with every other of the zone (a hole of one is another), and the first took the others' kept covers (14 of
        // wildmen_city_a/medium's, 500 m across, built again on every full publish: 131 ms).
        if let Some(mut c) = own.filter(|c| c.key == key && key != 0).or_else(|| self.cover_spare.remove(&key)) {
            c.sources = near.iter().map(|s| s.elem).collect();
            return c;
        }

        // As `terrain_height` reads them (on the pool).
        let (project, unit) = (&self.project, self.unit());
        let mut c = Cover::build(lo, hi, &|x, z| (project.height_at(f64::from(x), f64::from(z)) / unit) as f32, solids);
        c.key = key;
        c
    }

    /// Keeps the covers for `cover_for` before every polygon is rebuilt (`end_spare_covers` drops the ones not used again), with the hash
    /// of the heights they were built on.
    pub(crate) fn spare_covers(&mut self) {
        let covers = std::mem::take(&mut self.covers);
        self.cover_spare.extend(covers.into_values().filter(|c| c.key != 0).map(|c| (c.key, c)));
    }

    /// After the rebuild of every polygon: the covers not used again go (a single polygon's rebuild builds its own).
    pub(crate) fn end_spare_covers(&mut self) {
        self.cover_spare.clear();
    }

    /// The elements were renumbered: the covers follow, and what stood on a removed building is made again.
    pub(crate) fn covers_shifted(&mut self, map: &super::shift::ElementMap) {
        map.keys(&mut self.covers);
        map.sorted(&mut self.covers_dirty);
        for (&e, c) in &mut self.covers {
            if c.sources.iter().any(|&s| map.map(s).is_none()) {
                self.covers_dirty.insert(e);
            }

            c.sources = c.sources.iter().filter_map(|&s| map.map(s)).collect();
        }
    }

    /// The polygons whose cover `elem` (a building) raised or may raise now, rebuilt at the next update.
    pub(crate) fn building_moved(&mut self, elem: usize) {
        // Covers on the terrain only (Polygons over buildings off): no building raises them.
        if !self.display.polygon_over_buildings {
            return;
        }

        let p = self.world_position(elem);
        let reach = self.model_of(elem).map_or(10.0, |m| {
            let e = m.bmax - m.bmin;
            (e.x.abs().max(e.y.abs()).max(e.z.abs()) / self.unit() as f32).max(1.0)
        });

        let hit = self
            .covers
            .iter()
            .filter(|(_, c)| {
                let (lo, hi) = c.rect();
                c.sources.contains(&elem) || (p.x + reach >= lo[0] && p.x - reach <= hi[0] && p.z + reach >= lo[1] && p.z - reach <= hi[1])
            })
            .map(|(&e, _)| e)
            .collect::<Vec<_>>();
        self.covers_dirty.extend(hit);
    }

    /// The ground changed over a rectangle of the height map's samples (`HeightField::touched_rect`: a stroke): the polygons' covers over
    /// it are built again and the walls near it laid again, as a moved building's are, instead of every polygon and wall of the tile (a
    /// siege layout's thousand polygons, each frame of a stroke).
    pub(crate) fn ground_changed(&mut self, rect: (u32, u32, u32, u32)) {
        let p = &self.project;
        let world = |x: u32, y: u32| [(f64::from(x) * p.mpp_x() - p.border_m()) as f32, (f64::from(y) * p.mpp_z() - p.border_m()) as f32];
        let (lo, hi) = (world(rect.0.saturating_sub(1), rect.1.saturating_sub(1)), world(rect.2 + 1, rect.3 + 1));
        let hit = self
            .covers
            .iter()
            .filter(|(_, c)| {
                let (a, b) = c.rect();
                a[0] <= hi[0] && b[0] >= lo[0] && a[1] <= hi[1] && b[1] >= lo[1]
            })
            .map(|(&e, _)| e)
            .collect::<Vec<_>>();
        self.covers_dirty.extend(hit);
        self.walls_near_changed(lo, hi);
    }

    /// A wall's height layer wrote the height map over a rectangle of samples ([`Tile::layers_rect`]).
    pub(crate) fn layers_written(&mut self, r: (u32, u32, u32, u32)) {
        self.layers_rect = Some(self.layers_rect.map_or(r, |c| (c.0.min(r.0), c.1.min(r.1), c.2.max(r.2), c.3.max(r.3))));
    }

    /// The walls whose points come within [`WALL_GROUND_REACH`] of a rectangle (world x, z) are laid again (their height layers and
    /// ends follow the ground and the buildings there).
    pub(crate) fn walls_near_changed(&mut self, lo: [f32; 2], hi: [f32; 2]) {
        let u = self.unit();
        let r = WALL_GROUND_REACH as f32;
        let near = wce_walls::scene::all_walls(self.tscene())
            .into_iter()
            .filter(|&e| {
                let (pts, _) = wce_walls::scene::wall_points(self.tscene(), e);
                let w = pts.iter().map(|q| [(q[0] / u) as f32, (q[1] / u) as f32]).collect::<Vec<_>>();
                let a = w.iter().fold([f32::MAX; 2], |m, q| [m[0].min(q[0]), m[1].min(q[1])]);
                let b = w.iter().fold([f32::MIN; 2], |m, q| [m[0].max(q[0]), m[1].max(q[1])]);
                !w.is_empty() && a[0] - r <= hi[0] && b[0] + r >= lo[0] && a[1] - r <= hi[1] && b[1] + r >= lo[1]
            })
            .collect::<Vec<_>>();
        for e in near {
            self.wall_changed(e);
        }
    }

    /// Where a polygon point is drawn: on its cover (the point's own position until the cover is built).
    pub fn draped_point(&self, elem: usize, p: Float3) -> Float3 {
        self.covers.get(&elem).map_or(p, |c| c.drape(p))
    }

    /// The polygon's points where they are drawn (see [`Tile::draped_point`]).
    pub fn polygon_display_points(&self, elem: usize) -> Vec<Float3> {
        let pts = self.polygon_world_points(elem);
        match self.covers.get(&elem) {
            Some(c) => pts.into_iter().map(|p| c.drape(p)).collect(),
            None => pts,
        }
    }
}

/// The draped covers by polygon element.
pub(crate) type Covers = HashMap<usize, Cover>;

#[cfg(test)]
mod tests {
    use super::*;

    fn area(t: &[[f32; 2]; 3]) -> f32 {
        cross(t[0], t[1], t[2]).abs() * 0.5
    }

    #[test]
    fn a_hole_is_left_out_of_the_fill() {
        // 10 x 10 less a 4 x 4 hole in the middle (area 84), and two holes (area 100 - 2 x 4); the holes either way round.
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[3.0, 3.0], [7.0, 3.0], [7.0, 7.0], [3.0, 7.0]];
        let tris = ear_clip(&bridge_holes(&outer, std::slice::from_ref(&hole)));
        assert!((tris.iter().map(area).sum::<f32>() - 84.0).abs() < 1e-3, "{}", tris.iter().map(area).sum::<f32>());
        let centre_in = |t: &[[f32; 2]; 3]| {
            let c = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0];
            (3.0..7.0).contains(&c[0]) && (3.0..7.0).contains(&c[1])
        };
        assert!(!tris.iter().any(centre_in));

        let two = [vec![[1.0, 1.0], [3.0, 1.0], [3.0, 3.0], [1.0, 3.0]], vec![[8.0, 8.0], [6.0, 8.0], [6.0, 6.0], [8.0, 6.0]]];
        let tris = ear_clip(&bridge_holes(&outer, &two));
        assert!((tris.iter().map(area).sum::<f32>() - 92.0).abs() < 1e-3, "{}", tris.iter().map(area).sum::<f32>());
    }

    #[test]
    fn ear_clipping_covers_a_concave_polygon() {
        // An L: 3 x 3 minus its 2 x 2 top right corner (area 5), both windings.
        let l = [[0.0, 0.0], [3.0, 0.0], [3.0, 1.0], [1.0, 1.0], [1.0, 3.0], [0.0, 3.0]];
        for pts in [l.to_vec(), l.iter().rev().copied().collect()] {
            let tris = ear_clip(&pts);
            assert_eq!(tris.len(), 4);
            assert!((tris.iter().map(area).sum::<f32>() - 5.0).abs() < 1e-4);
        }
    }

    #[test]
    fn the_cover_stays_over_the_terrain_and_a_roof() {
        let terrain = |x: f32, z: f32| (x * 0.3).sin() * 3.0 + (z * 0.2).cos() * 2.0;
        let roof = ModelTop::from_triangles(&[
            [Float3::new(-2.0, 6.0, -2.0), Float3::new(2.0, 6.0, -2.0), Float3::new(2.0, 6.0, 2.0)],
            [Float3::new(-2.0, 6.0, -2.0), Float3::new(2.0, 6.0, 2.0), Float3::new(-2.0, 6.0, 2.0)],
        ])
        .expect("a roof");
        let mut world = Float4x4::IDENTITY;
        world.m[0][3] = 20.0;
        world.m[2][3] = 20.0;
        let solids = [Solid { top: Arc::new(roof), world, elem: 1 }];
        let c = Cover::build([0.0, 0.0], [40.0, 40.0], &terrain, &solids);
        for j in 0..160 {
            for i in 0..160 {
                let (x, z) = (i as f32 * 0.25, j as f32 * 0.25);
                assert!(c.at(x, z) >= terrain(x, z) - 0.02, "under the terrain at {x} {z}");
            }
        }

        // Over the roof (6 m) everywhere on it.
        assert!(c.at(20.0, 20.0) >= 6.0 - 1e-3);
        assert!(c.at(20.0 + 1.9, 20.0 - 1.9) >= 6.0 - 1e-3);

        // Far from the roof it hugs the ground.
        assert!(c.at(5.0, 5.0) - terrain(5.0, 5.0) < 1.0);
    }

    /// The fill's triangles (x, z) and their centres' heights over the cover's fill height.
    fn fill_of(c: &Cover, outer: &[[f32; 2]], holes: &[Vec<[f32; 2]>]) -> (Vec<[[f32; 2]; 3]>, f32) {
        let p3 = |ps: &[[f32; 2]]| ps.iter().map(|p| Float3::new(p[0], 0.0, p[1])).collect::<Vec<_>>();
        let mut o = Overlay::default();
        c.fill(&p3(outer), &holes.iter().map(|h| p3(h)).collect::<Vec<_>>(), 0, &mut o);
        let mut worst = 0.0f32;
        let tris = o
            .triangles
            .chunks(3)
            .map(|t| {
                let centre = (t[0].p + t[1].p + t[2].p) * (1.0 / 3.0);
                worst = worst.max((centre.y - c.fill_height(centre.x, centre.z)).abs());
                [[t[0].p.x, t[0].p.z], [t[1].p.x, t[1].p.z], [t[2].p.x, t[2].p.z]]
            })
            .collect();
        (tris, worst)
    }

    #[test]
    fn a_fill_covers_its_polygon_once_and_follows_the_cover() {
        // A hill on one side, flat ground on the other, a roof in the middle; a concave polygon with a hole over all of it.
        let terrain = |x: f32, z: f32| if x < 30.0 { ((x * 0.3).sin() * 3.0 + (z * 0.2).cos() * 2.0) * (30.0 - x) / 30.0 } else { 0.0 };
        let roof = ModelTop::from_triangles(&[
            [Float3::new(-2.0, 6.0, -2.0), Float3::new(2.0, 6.0, -2.0), Float3::new(2.0, 6.0, 2.0)],
            [Float3::new(-2.0, 6.0, -2.0), Float3::new(2.0, 6.0, 2.0), Float3::new(-2.0, 6.0, 2.0)],
        ])
        .expect("a roof");
        let mut world = Float4x4::IDENTITY;
        world.m[0][3] = 25.0;
        world.m[2][3] = 25.0;
        let c = Cover::build([0.0, 0.0], [60.0, 60.0], &terrain, &[Solid { top: Arc::new(roof), world, elem: 1 }]);
        let outer = [[2.3, 2.1], [57.6, 3.4], [56.2, 57.9], [31.7, 57.1], [30.2, 20.4], [3.1, 56.8]];
        let hole = vec![[40.2, 10.3], [50.1, 10.7], [49.6, 20.2], [40.4, 19.8]];
        let (tris, worst) = fill_of(&c, &outer, std::slice::from_ref(&hole));

        // As much area as the polygon less its hole: no gap, no part drawn twice.
        let polygon = ear_clip(&outer).iter().map(area).sum::<f32>() - ear_clip(&hole).iter().map(area).sum::<f32>();
        let filled = tris.iter().map(area).sum::<f32>();
        assert!((filled - polygon).abs() < polygon * 1e-4, "filled {filled}, polygon {polygon}");

        // Within the flatness tolerance of the cover inside each triangle.
        assert!(worst <= FLAT_TOL + 1e-3, "{worst} off the cover");

        // The flat side is cut at big blocks: far fewer triangles than two per cell over the polygon.
        assert!(tris.len() < (polygon / (c.cell() * c.cell())) as usize, "{} triangles", tris.len());
    }
}
