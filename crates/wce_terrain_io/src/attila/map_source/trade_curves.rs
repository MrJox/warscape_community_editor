//! `trade_routes.ptd`, the trade routes as the campaign map draws them, built from a [`MapHex`]: every route cut into the stretches it
//! shares with others, a Bézier spline fitted to each. The layout is in [`super::super::trade_routes`], which reads the file.
//!
//! Ported from CAIME's `PathSegmenter`, `SplinePool`, `CurveFitter` and `HexGeometry` (see THIRD_PARTY.md), with the game's rounding. The
//! arithmetic is single precision and in this order: a last bit's difference reaches the file. The stretches are the game's to the last
//! number; its land routes are in another order, each repeated once per neighbour of its first region, which nothing goes by.

use std::collections::{HashMap, HashSet};

use super::super::trade_routes::{Ptd, PtdRoute, PtdSegment};
use super::ground::Ground;
use super::map_hex::MapHex;
use super::trade_network::{Medium, Route, edges_meet, inland, routes};

/// How far a curve may pass from the hexes it follows, squared, in the file's units.
pub(super) const TOLERANCE: f32 = 100.0;

/// The handles' lengths, in tenths of their directions: a stretch's before it is fitted, and a corner's.
pub(super) const HANDLE: u32 = 10;
pub(super) const CORNER_HANDLE: u32 = 5;

/// Each edge's middle from its hex's centre, and the direction of a handle there, by the edge masks' directions.
pub(super) const EDGES: [(i32, i32); 6] = [(0, 4), (3, 2), (3, -2), (0, -4), (-3, -2), (-3, 2)];
pub(super) const HANDLES: [(i32, i32); 6] = [(0, -40), (-30, -20), (-30, 20), (0, 40), (30, 20), (30, -20)];

/// X0, Z0, H1 dx, dz, H2 dx, dz, X3, Z3, as in [`PtdSegment::curves`].
pub(super) type Curve = [i32; 8];

/// The `trade_routes.ptd` of a map.
///
/// # Errors
///
/// A hex without a region, or a painted route that ends halfway over a hex.
pub fn build(hex: &MapHex) -> Result<Ptd, String> {
    let g = &Ground::new(hex)?;
    let mut pool = Pool { g, segments: Vec::new(), by_ends: HashMap::new() };
    let [land, sea] = routes(g);
    let mut table = |routes: Vec<Route>, medium: Medium| -> Result<Vec<PtdRoute>, String> {
        let mut out = Vec::with_capacity(routes.len());
        for r in routes {
            let path = r.path.unwrap_or_default();
            let refs = pieces(g, &path, medium).iter().map(|p| pool.reference(&path, p)).collect::<Result<_, _>>()?;
            out.push(PtdRoute { a: r.from, b: r.to, refs });
        }
        Ok(out)
    };
    let tables = [table(land, Medium::Land)?, table(sea, Medium::Sea)?];
    Ok(Ptd { version: 1, keys: hex.land_regions.clone(), segments: pool.segments, tables, crc: 0, crc_ok: true })
}

/// The `trade_routes.ptd` of a map that was changed: the stretches the change left alone keep the file's curves.
///
/// # Errors
///
/// As [`build`].
pub fn rebuild(file: &Ptd, before: &MapHex, after: &MapHex) -> Result<Ptd, String> {
    let ends = |s: &PtdSegment| -> Option<([i32; 2], [i32; 2])> {
        let (a, b) = (s.curves.first()?, s.curves.last()?);
        Some(([a[0], a[1]], [b[6], b[7]]))
    };
    let sorted = |(a, b): ([i32; 2], [i32; 2])| (a.min(b), a.max(b));

    // The file's stretches by where they end, those that share both ends with another left out.
    let mut shipped: HashMap<_, Option<&PtdSegment>> = HashMap::new();
    for s in &file.segments {
        if let Some(e) = ends(s) {
            shipped.entry(sorted(e)).and_modify(|x| *x = None).or_insert(Some(s));
        }
    }
    let (old, new) = rayon::join(|| build(before), || build(after));
    let old = old?;
    let old: HashSet<&PtdSegment> = old.segments.iter().collect();
    let mut out = new?;
    let mut turned = vec![false; out.segments.len()];
    for (s, turned) in out.segments.iter_mut().zip(&mut turned) {
        let Some(e) = ends(s).filter(|_| old.contains(s)) else { continue };
        if let Some(&Some(kept)) = shipped.get(&sorted(e)) {
            *turned = ends(kept) != Some(e);
            *s = kept.clone();
        }
    }
    for r in out.tables.iter_mut().flatten().flat_map(|r| &mut r.refs) {
        *r ^= u32::from(turned[(*r >> 1) as usize]);
    }
    Ok(out)
}

/// A stretch of a path from its hex `first` to `last`: a run between two junctions, or the corner over the hex between them.
struct Piece {
    first: usize,
    last: usize,
    corner: bool,
    flags: [u8; 4],
}

/// Cuts a path at its junctions and where it meets the water.
fn pieces(g: &Ground, path: &[usize], medium: Medium) -> Vec<Piece> {
    let land = medium == Medium::Land;
    let mut out: Vec<Piece> = Vec::new();
    let Some(last) = path.len().checked_sub(1) else { return out };
    let mut add = |first: usize, to: usize, corner: bool, water: bool, ends: bool| {
        let flags = [land, land && water, out.is_empty(), ends].map(u8::from);
        out.push(Piece { first, last: to, corner, flags });
    };
    let (mut start, mut water) = (0, !land);
    for (i, &h) in path.iter().enumerate() {
        let wet = !inland(g, h) || path.get(i + 1).is_some_and(|&n| !inland(g, n));
        if g.cells[h].trade_routes().count_ones() >= 3 || wet != water {
            if i > start {
                add(start, i - 1, false, water, i == last);
            }
            if i != 0 && i != last {
                add(i - 1, i + 1, true, water, false);
            }
            start = i + 1;
        }
        water = wet;
    }
    if start <= last {
        add(start, last, false, water, true);
    }
    out
}

/// The file's segments: a stretch between two hexes is fitted once, whichever routes use it.
struct Pool<'a> {
    g: &'a Ground<'a>,
    segments: Vec<PtdSegment>,

    /// By the two end hexes, the lower first: the segment, and the hex it starts at.
    by_ends: HashMap<(usize, usize), (usize, usize)>,
}

impl Pool<'_> {
    fn reference(&mut self, path: &[usize], piece: &Piece) -> Result<u32, String> {
        let (first, last) = (path[piece.first], path[piece.last]);
        let key = (first.min(last), first.max(last));
        if let Some(&(segment, start)) = self.by_ends.get(&key) {
            return Ok((segment as u32) << 1 | u32::from(start != first));
        }

        let mut fit = Fitter { g: self.g, path, curves: Vec::new() };
        if piece.corner {
            let middle = piece.first + 1;
            fit.curves.push(curve(&fit.facing(middle, piece.first, CORNER_HANDLE)?, &fit.facing(middle, piece.last, CORNER_HANDLE)?));
        } else if piece.first == piece.last {
            fit.one_hex(first)?;
        } else {
            let ends = [(piece.first, piece.first + 1), (piece.last, piece.last - 1)].map(|(h, inner)| fit.outwards(path[h], path[inner]));
            let [start, end] = ends;
            fit.range(piece.first, piece.last, start?, end?)?;
        }
        self.by_ends.insert(key, (self.segments.len(), first));
        self.segments.push(PtdSegment { flags: piece.flags, curves: fit.curves });
        Ok((self.segments.len() as u32 - 1) << 1)
    }
}

/// An end of a curve: its place, its handle's direction, and the handle's length along it.
#[derive(Clone, Copy)]
pub(super) struct End {
    pub(super) at: (i32, i32),
    pub(super) direction: (i32, i32),
    pub(super) length: u32,
}

impl End {
    /// The handle as the file has it: 16 bits, wrapped.
    fn handle(&self) -> (i32, i32) {
        let wrap = |d: i32| i32::from(d.wrapping_mul(self.length as i32) as i16);
        (wrap(self.direction.0), wrap(self.direction.1))
    }

    fn reach(&self) -> f32 {
        length(self.direction)
    }
}

fn length((x, y): (i32, i32)) -> f32 {
    f64::from(x * x + y * y).sqrt() as f32
}

/// The handle of `tenths` tenths of a chord's length: the ratio is rounded once, at its end, or one that comes out whole falls short.
fn bound(chord: f32, tenths: f64, e: &End) -> f32 {
    (f64::from(chord) * tenths / f64::from(e.reach())) as f32
}

fn curve(start: &End, end: &End) -> Curve {
    let (h, k) = (start.handle(), end.handle());
    [start.at.0, start.at.1, h.0, h.1, k.0, k.1, end.at.0, end.at.1]
}

fn chord(c: &Curve) -> (i32, i32) {
    (c[6] - c[0], c[7] - c[1])
}

/// A curve's four points along an axis (0 or 1).
fn points(c: &Curve, axis: usize) -> [f32; 4] {
    let (p0, p3) = (c[axis] as f32, c[6 + axis] as f32);
    [p0, p0 + c[2 + axis] as f32 / 100.0, p3 + c[4 + axis] as f32 / 100.0, p3]
}

pub(super) struct Fitter<'a> {
    pub(super) g: &'a Ground<'a>,
    pub(super) path: &'a [usize],
    pub(super) curves: Vec<Curve>,
}

impl Fitter<'_> {
    fn centre(&self, h: usize) -> (i32, i32) {
        let (c, r) = (self.g.grid.column(h) as i32, self.g.grid.row(h) as i32);
        (c * 6 + 4, (r * 2 + (c & 1)) * 4 + 4)
    }

    pub(super) fn edge(&self, h: usize, d: usize, length: u32) -> End {
        let (c, e) = (self.centre(h), EDGES[d]);
        End { at: (c.0 + e.0, c.1 + e.1), direction: HANDLES[d], length }
    }

    fn broken(&self, h: usize) -> String {
        format!("the trade route breaks off at {}, {}", self.g.grid.column(h), self.g.grid.row(h))
    }

    /// The edge from a hex of the path to another beside it.
    fn facing(&self, hex: usize, to: usize, length: u32) -> Result<End, String> {
        let (h, n) = (self.path[hex], self.path[to]);
        let d = self.g.neighbours(h).find(|e| e.1 == n).ok_or_else(|| self.broken(h))?.0;
        Ok(self.edge(h, d, length))
    }

    /// The edge a stretch comes in by at its end hex, `inner` the one after it.
    fn outwards(&self, h: usize, inner: usize) -> Result<End, String> {
        let mut on = self.g.neighbours(h).filter(|&(_, n)| n != inner && edges_meet(self.g, h, n));
        on.next().map(|(d, _)| self.edge(h, d, HANDLE)).ok_or_else(|| self.broken(h))
    }

    /// A stretch of a single hex: straight across it.
    fn one_hex(&mut self, h: usize) -> Result<(), String> {
        let ends: Vec<(i32, i32)> =
            self.g.neighbours(h).filter(|e| edges_meet(self.g, h, e.1)).take(2).map(|(d, _)| self.edge(h, d, 0).at).collect();
        let [a, b] = ends[..] else { return Err(self.broken(h)) };
        let wrap = |v: i32| i32::from(v as i16);
        let (x, y) = (wrap((b.0 - a.0) * 50), wrap((b.1 - a.1) * 50));
        self.curves.push([a.0, a.1, x, y, wrap(-x), wrap(-y), b.0, b.1]);
        Ok(())
    }

    /// One curve through the middle of the range, or two that meet at the hex it would pass furthest from.
    pub(super) fn range(&mut self, first: usize, last: usize, mut start: End, mut end: End) -> Result<(), String> {
        let trial = curve(&start, &end);
        let count = last - first + 1;
        if count <= 2 {
            self.curves.push(trial);
            return Ok(());
        }

        let half = self.centre(self.path[first + count / 2]);
        let target = if count % 2 == 1 {
            half
        } else {
            let before = self.centre(self.path[first + count / 2 - 1]);
            ((before.0 + half.0) / 2, (before.1 + half.1) / 2)
        };
        let middle = |axis: usize| {
            let p = points(&trial, axis);
            (p[0] + 3.0 * p[1] + 3.0 * p[2] + p[3]) / 8.0
        };
        let (dx, dy) = (target.0 as f32 - middle(0), target.1 as f32 - middle(1));
        let [sx, sy, ex, ey] = [trial[2], trial[3], trial[4], trial[5]].map(|v| v as f32 / 100.0);
        let across = sy * ex - sx * ey;
        let straight = length(chord(&trial));
        if across == 0.0 {
            let long = |e: &End| bound(straight, 30.0, e).max(10.5) as u32;
            (start.length, end.length) = (long(&start), long(&end));
            return self.keep_or_split(first, last, start, end, |off| off < TOLERANCE);
        }

        let along_end = (sy * dx - sx * dy) / across;
        let along_start = if sx != 0.0 {
            (dx - ex * along_end) / sx
        } else if sy != 0.0 {
            (dy - ey * along_end) / sy
        } else {
            return self.keep_or_split(first, last, start, end, |off| off < TOLERANCE);
        };
        let fitted = |along: f32, e: &End| {
            let along = if along < 0.0 { 0.0 } else { along } * 10.0;
            let (least, most) = (bound(straight, 20.0, e), bound(straight, 40.0, e));
            let v = along * 8.0 / 3.0 + 10.5;
            let v = if v < least { least } else { v };
            (if v > most { most } else { v }) as u32
        };
        (start.length, end.length) = (fitted(along_start, &start), fitted(along_end, &end));

        // A curve as far off as the tolerance is good here, and not above.
        self.keep_or_split(first, last, start, end, |off| off <= TOLERANCE)
    }

    fn keep_or_split(&mut self, first: usize, last: usize, mut start: End, mut end: End, good: impl Fn(f32) -> bool) -> Result<(), String> {
        let c = curve(&start, &end);
        let (mut worst, mut at) = (0.0, first + 1);
        for i in first + 1..last {
            let off = self.off(self.path[i], &c)?;
            if off > worst {
                (worst, at) = (off, i);
            }
        }
        if good(worst) {
            self.curves.push(c);
            return Ok(());
        }

        (start.length, end.length) = (HANDLE, HANDLE);
        let (back, on) = (self.facing(at, at - 1, HANDLE)?.handle(), self.facing(at, at + 1, HANDLE)?.handle());
        let tangent = ((on.0 - back.0 + 10) / 20, (on.1 - back.1 + 10) / 20);
        let join = End { at: self.centre(self.path[at]), direction: tangent, length: HANDLE };
        self.range(first, at, start, join)?;
        self.range(at, last, End { direction: (-tangent.0, -tangent.1), ..join }, end)
    }

    /// How far a hex's centre is from the curve where its foot on the chord falls, squared.
    pub(super) fn off(&self, h: usize, c: &Curve) -> Result<f32, String> {
        let p = self.centre(h);
        let (cx, cy) = chord(c);
        let dot = |x: i32, y: i32| x.wrapping_mul(cx).wrapping_add(y.wrapping_mul(cy));
        let square = dot(cx, cy);
        if square == 0 {
            return Err(self.broken(h));
        }

        let t = dot(p.0, p.1).wrapping_sub(dot(c[0], c[1])) as f32 / square as f32;
        let t2 = t * t;
        let t3 = t2 * t;
        let weights = [3.0 * (t2 - t) + 1.0 - t3, 3.0 * (t3 + t - 2.0 * t2), 3.0 * (t2 - t3), t3];
        let on = |axis: usize| {
            let q = points(c, axis);
            weights[3] * q[3] + weights[2] * q[2] + weights[1] * q[1] + weights[0] * q[0]
        };
        let (x, y) = (p.0 as f32 - on(0), p.1 as f32 - on(1));
        Ok(x * x + y * y)
    }
}
