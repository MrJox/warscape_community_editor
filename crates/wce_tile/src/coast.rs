//! A sea's coastline (docs/plans/shore_biomes.md, step 7): where the ground meets the sea's level, traced on the heights (the 0 m contour
//! on the sea's tile sets: docs/re/water.md), as polylines walked with the sea on their right (the land on their left, as a lake's outline
//! is walked: `crate::river_bed::lake_walk`), and the signed distance to it (negative: in the sea). The shores lay a coast's biome along
//! it as they lay a lake's (`crate::shores::Water::Coast`).

use std::collections::HashMap;

/// The size of the squares the distance's index keeps the coastline's segments in (metres), and how far from it a distance is measured
/// (metres; further: as far as that).
const BUCKET: f32 = 8.0;
pub const FAR: f32 = 40.0;

/// A traced coastline: its polylines (open where they leave the traced box, closed round an island or a pool: their first point again at
/// the end), the heights' grid it was traced on (for which side of it a place is), and its index.
pub struct Coastline {
    pub lines: Vec<Vec<[f32; 2]>>,
    pub level: f32,
    origin: [f32; 2],
    step: f32,
    size: (usize, usize),
    /// The heights over the level, row by row (z), `size.0` a row.
    over: Vec<f32>,
    /// The segments (line, index of its first point) in each bucket, and each bucket's ring distance to the nearest bucket with any
    /// (Chebyshev, in buckets; capped).
    buckets: HashMap<(i32, i32), Vec<(u32, u32)>>,
    rings: Vec<u8>,
    bucket_box: (i32, i32, usize, usize),
    hash: u64,
}

impl std::fmt::Debug for Coastline {
    /// Short: its lines' count, its length and a hash of its points (the shores' signatures print their waters).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Coastline({} lines, {:.0} m, {:016x})", self.lines.len(), self.length(), self.hash)
    }
}

impl PartialEq for Coastline {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash && self.lines == other.lines
    }
}

/// A grid edge a contour crosses: horizontal (from sample (i, j) to (i + 1, j)) or vertical (to (i, j + 1)).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum GridEdge {
    H(usize, usize),
    V(usize, usize),
}

impl Coastline {
    /// The coastline of the ground `height` (metres) at `level` over a box (x0, z0, x1, z1) sampled every `step` metres. Ground at the
    /// level or under it is the sea's.
    #[must_use]
    pub fn trace(height: &dyn Fn(f32, f32) -> f32, bounds: [f32; 4], step: f32, level: f32) -> Self {
        let step = step.max(0.05);
        let [x0, z0, x1, z1] = bounds;
        let nx = (((x1 - x0) / step).floor() as usize + 1).max(2);
        let nz = (((z1 - z0) / step).floor() as usize + 1).max(2);
        let mut over = Vec::with_capacity(nx * nz);
        for j in 0..nz {
            for i in 0..nx {
                over.push(height(x0 + i as f32 * step, z0 + j as f32 * step) - level);
            }
        }

        let at = |i: usize, j: usize| over[j * nx + i];
        let point = |e: GridEdge| -> [f32; 2] {
            let (a, b, (ai, aj), (bi, bj)) = match e {
                GridEdge::H(i, j) => (at(i, j), at(i + 1, j), (i, j), (i + 1, j)),
                GridEdge::V(i, j) => (at(i, j), at(i, j + 1), (i, j), (i, j + 1)),
            };
            let t = if (a - b).abs() > 1e-12 { (a / (a - b)).clamp(0.0, 1.0) } else { 0.5 };
            let (x, z) = (ai as f32 + (bi as f32 - ai as f32) * t, aj as f32 + (bj as f32 - aj as f32) * t);
            [x0 + x * step, z0 + z * step]
        };

        // Each cell's segments, from one crossed edge to another, the land on their left.
        let mut segments: Vec<(GridEdge, GridEdge)> = vec![];
        for j in 0..nz - 1 {
            for i in 0..nx - 1 {
                let corners = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
                let land = corners.map(|(a, b)| at(a, b) > 0.0);
                if land.iter().all(|&l| l) || land.iter().all(|&l| !l) {
                    continue;
                }

                // The cell's edges: bottom (corners 0-1), right (1-2), top (3-2), left (0-3).
                let edges = [GridEdge::H(i, j), GridEdge::V(i + 1, j), GridEdge::H(i, j + 1), GridEdge::V(i, j)];
                let crossed = [land[0] != land[1], land[1] != land[2], land[3] != land[2], land[0] != land[3]];
                let mut pairs: Vec<(usize, usize, usize)> = vec![];
                if crossed.iter().filter(|&&c| c).count() == 4 {
                    // A saddle: the cell's mean says which two corners stand alone (each cut off by a segment).
                    let mean = corners.iter().map(|&(a, b)| at(a, b)).sum::<f32>() / 4.0;
                    if (mean > 0.0) == land[0] {
                        pairs.push((0, 1, 1));
                        pairs.push((2, 3, 3));
                    } else {
                        pairs.push((3, 0, 0));
                        pairs.push((1, 2, 2));
                    }
                } else {
                    let ends = (0..4).filter(|&k| crossed[k]).collect::<Vec<_>>();
                    // Any corner tells the sides (they are one side's or the other's whole).
                    pairs.push((ends[0], ends[1], 0));
                }

                for (a, b, corner) in pairs {
                    let (p, q) = (point(edges[a]), point(edges[b]));
                    let cross = |k: usize| {
                        let (ci, cj) = corners[k];
                        let r = [x0 + ci as f32 * step, z0 + cj as f32 * step];
                        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
                    };
                    // The corner furthest off the segment (one on it, the contour through a sample, tells nothing): any in a plain cell;
                    // in a saddle, the corner it cuts off or one beside it (the one across is beyond the other segment).
                    let saddle = crossed.iter().all(|&c| c);
                    let candidates = if saddle { vec![corner, (corner + 1) % 4, (corner + 3) % 4] } else { vec![0, 1, 2, 3] };
                    let corner = candidates.into_iter().max_by(|&m, &n| cross(m).abs().total_cmp(&cross(n).abs())).unwrap_or(corner);
                    let left_is_land = if cross(corner) > 0.0 { land[corner] } else { !land[corner] };
                    segments.push(if left_is_land { (edges[a], edges[b]) } else { (edges[b], edges[a]) });
                }
            }
        }

        // Chained: each segment's end edge is the next one's start edge.
        let mut by_start = HashMap::with_capacity(segments.len());
        for (k, s) in segments.iter().enumerate() {
            by_start.insert(s.0, k);
        }

        let ends = segments.iter().map(|s| s.1).collect::<std::collections::HashSet<_>>();
        let mut used = vec![false; segments.len()];
        let mut lines = vec![];
        let chain = |first: usize, used: &mut Vec<bool>| {
            let mut line = vec![point(segments[first].0)];
            let mut k = first;
            loop {
                used[k] = true;
                line.push(point(segments[k].1));
                match by_start.get(&segments[k].1) {
                    Some(&n) if !used[n] => k = n,
                    _ => break,
                }
            }

            line
        };
        // The open ones first (they start where the box cuts them), then the closed ones.
        for k in 0..segments.len() {
            if !used[k] && !ends.contains(&segments[k].0) {
                lines.push(chain(k, &mut used));
            }
        }

        for k in 0..segments.len() {
            if !used[k] {
                lines.push(chain(k, &mut used));
            }
        }

        let lines = lines.into_iter().map(|l| simplify(&l, step * 0.1)).filter(|l| l.len() >= 2).collect::<Vec<_>>();
        Self::with_lines(lines, level, [x0, z0], step, (nx, nz), over)
    }

    fn with_lines(lines: Vec<Vec<[f32; 2]>>, level: f32, origin: [f32; 2], step: f32, size: (usize, usize), over: Vec<f32>) -> Self {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |v: u32| hash = (hash ^ u64::from(v)).wrapping_mul(0x0100_0000_01b3);
        mix(level.to_bits());
        for l in &lines {
            mix(l.len() as u32);
            l.iter().for_each(|p| {
                mix(p[0].to_bits());
                mix(p[1].to_bits());
            });
        }

        let mut buckets: HashMap<(i32, i32), Vec<(u32, u32)>> = HashMap::new();
        for (li, l) in lines.iter().enumerate() {
            for (si, w) in l.windows(2).enumerate() {
                let (a, b) = (w[0], w[1]);
                let (bx0, bx1) = ((a[0].min(b[0]) / BUCKET).floor() as i32, (a[0].max(b[0]) / BUCKET).floor() as i32);
                let (bz0, bz1) = ((a[1].min(b[1]) / BUCKET).floor() as i32, (a[1].max(b[1]) / BUCKET).floor() as i32);
                for bz in bz0..=bz1 {
                    for bx in bx0..=bx1 {
                        buckets.entry((bx, bz)).or_default().push((li as u32, si as u32));
                    }
                }
            }
        }

        // Each bucket's ring distance to the nearest with segments (over the traced box and a margin), by passes of a chamfer.
        let w = size.0 as f32 * step;
        let h = size.1 as f32 * step;
        let margin = (FAR / BUCKET).ceil() as i32 + 1;
        let bx0 = (origin[0] / BUCKET).floor() as i32 - margin;
        let bz0 = (origin[1] / BUCKET).floor() as i32 - margin;
        let bw = ((w / BUCKET).ceil() as i32 + 2 * margin + 1) as usize;
        let bh = ((h / BUCKET).ceil() as i32 + 2 * margin + 1) as usize;
        let cap = u8::MAX;
        let mut rings = vec![cap; bw * bh];
        for &(bx, bz) in buckets.keys() {
            let (i, j) = (bx - bx0, bz - bz0);
            if i >= 0 && j >= 0 && (i as usize) < bw && (j as usize) < bh {
                rings[j as usize * bw + i as usize] = 0;
            }
        }

        for pass in 0..2 {
            let order: Box<dyn Iterator<Item = usize>> = if pass == 0 { Box::new(0..bw * bh) } else { Box::new((0..bw * bh).rev()) };
            for k in order {
                let (i, j) = ((k % bw) as i32, (k / bw) as i32);
                let mut best = rings[k];
                for (di, dj) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let (a, b) = (i + di, j + dj);
                    if a >= 0 && b >= 0 && (a as usize) < bw && (b as usize) < bh {
                        best = best.min(rings[b as usize * bw + a as usize].saturating_add(1));
                    }
                }

                rings[k] = best;
            }
        }

        Self { lines, level, origin, step, size, over, buckets, rings, bucket_box: (bx0, bz0, bw, bh), hash }
    }

    /// Its length (metres).
    #[must_use]
    pub fn length(&self) -> f32 {
        self.lines.iter().map(|l| l.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum::<f32>()).sum()
    }

    /// Its points' bounds (x0, z0, x1, z1), grown by `grow` metres but kept within the traced box (a coast laid along it stops at the
    /// box's edge: a tile's, where its lines leave it); none without a line.
    #[must_use]
    pub fn bounds(&self, grow: f32) -> Option<[f32; 4]> {
        let [x0, z0] = self.origin;
        let (x1, z1) = (x0 + (self.size.0 - 1) as f32 * self.step, z0 + (self.size.1 - 1) as f32 * self.step);
        self.lines
            .iter()
            .flatten()
            .map(|p| [p[0] - grow, p[1] - grow, p[0] + grow, p[1] + grow])
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
            .map(|b| [b[0].max(x0), b[1].max(z0), b[2].min(x1), b[3].min(z1)])
    }

    /// The ground over the level at a place, as traced (bilinear; clamped to the traced box).
    fn over_at(&self, x: f32, z: f32) -> f32 {
        let (nx, nz) = self.size;
        let fx = ((x - self.origin[0]) / self.step).clamp(0.0, (nx - 1) as f32);
        let fz = ((z - self.origin[1]) / self.step).clamp(0.0, (nz - 1) as f32);
        let (i, j) = ((fx as usize).min(nx - 2), (fz as usize).min(nz - 2));
        let (tx, tz) = (fx - i as f32, fz - j as f32);
        let v = |a: usize, b: usize| self.over[b * nx + a];
        let top = v(i, j) + (v(i + 1, j) - v(i, j)) * tx;
        let bottom = v(i, j + 1) + (v(i + 1, j + 1) - v(i, j + 1)) * tx;
        top + (bottom - top) * tz
    }

    /// How far a place is from the coastline (metres, up to [`FAR`]): positive on the land, negative in the sea.
    #[must_use]
    pub fn edge(&self, x: f32, z: f32) -> f32 {
        let sign = if self.over_at(x, z) > 0.0 { 1.0 } else { -1.0 };
        sign * self.distance(x, z).min(FAR)
    }

    /// The distance to the nearest segment (metres; [`FAR`] or more when none is that near).
    fn distance(&self, x: f32, z: f32) -> f32 {
        let (bx, bz) = ((x / BUCKET).floor() as i32, (z / BUCKET).floor() as i32);
        let (x0, z0, bw, bh) = self.bucket_box;
        let (i, j) = (bx - x0, bz - z0);
        let near = if i >= 0 && j >= 0 && (i as usize) < bw && (j as usize) < bh { self.rings[j as usize * bw + i as usize] } else { 0 };
        // The nearest bucket with segments is `near` rings off: past the reach, as far as that.
        if f32::from(near.saturating_sub(1)) * BUCKET > FAR {
            return FAR;
        }

        // Rings out to where a nearer segment could still be (a bucket `near` rings off may hold one up to √2 that far).
        let most = (i32::from(near) * 3 / 2 + 2).min((FAR / BUCKET).ceil() as i32 + 1);
        let mut best = f32::INFINITY;
        for dz in -most..=most {
            for dx in -most..=most {
                let Some(list) = self.buckets.get(&(bx + dx, bz + dz)) else { continue };
                for &(li, si) in list {
                    let l = &self.lines[li as usize];
                    let (a, b) = (l[si as usize], l[si as usize + 1]);
                    best = best.min(crate::scatter::segment_distance([x, z], a, b));
                }
            }
        }

        best
    }

    /// The walk along its lines every `step` metres from half a step in (each line's own; the stations' count and how far along go on
    /// from one line to the next, with a step between): (count, how far along, place, way along).
    #[must_use]
    pub fn stations(&self, step: f32) -> Vec<(i64, f32, [f32; 2], [f32; 2])> {
        let mut out = vec![];
        let (mut base, mut k) = (0.0f32, 0i64);
        for l in &self.lines {
            let mut along = step * 0.5;
            let (mut si, mut start) = (0usize, 0.0f32);
            while si + 1 < l.len() {
                let (a, b) = (l[si], l[si + 1]);
                let len = (b[0] - a[0]).hypot(b[1] - a[1]);
                if along > start + len {
                    start += len;
                    si += 1;
                    continue;
                }

                let t = if len > 1e-6 { (along - start) / len } else { 0.0 };
                let dir = if len > 1e-6 { [(b[0] - a[0]) / len, (b[1] - a[1]) / len] } else { [1.0, 0.0] };
                out.push((k, base + along, [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], dir));
                along += step;
                k += 1;
            }

            base += start + step;
        }

        out
    }
}

/// A polyline with the points within `tolerance` metres of the line between their neighbours dropped (Douglas-Peucker); its ends kept.
fn simplify(line: &[[f32; 2]], tolerance: f32) -> Vec<[f32; 2]> {
    if line.len() < 3 {
        return line.to_vec();
    }

    let mut keep = vec![false; line.len()];
    keep[0] = true;
    keep[line.len() - 1] = true;
    let mut stack = vec![(0usize, line.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }

        let (mut far, mut at) = (0.0f32, a);
        for k in a + 1..b {
            let d = crate::scatter::segment_distance(line[k], line[a], line[b]);
            if d > far {
                far = d;
                at = k;
            }
        }

        if far > tolerance {
            keep[at] = true;
            stack.push((a, at));
            stack.push((at, b));
        }
    }

    line.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A beach along z = 50 (land past it, rising a metre every ten) and a round island in the sea.
    fn ground(x: f32, z: f32) -> f32 {
        let beach = (z - 50.0) * 0.1;
        let island = 2.0 - (x - 40.0).hypot(z - 20.0) * 0.25;
        beach.max(island)
    }

    #[test]
    fn a_coastline_is_traced_with_the_land_on_its_left() {
        let c = Coastline::trace(&ground, [0.0, 0.0, 100.0, 100.0], 1.0, 0.0);
        assert_eq!(c.lines.len(), 2, "the beach and the island");
        let beach = c.lines.iter().find(|l| l.first() != l.last()).expect("an open line");
        assert!(beach.iter().all(|p| (p[1] - 50.0).abs() < 0.05), "on the contour");
        // Walked with the land (z > 50) on the left: x falls along it (x right, z up: left of -x is -z... the cross product's sign says).
        let (a, b) = (beach[0], beach[beach.len() - 1]);
        let cross = (b[0] - a[0]) * (60.0 - a[1]) - (b[1] - a[1]) * (50.0 - a[0]);
        assert!(cross > 0.0, "land on the left: {a:?} -> {b:?}");
        let island = c.lines.iter().find(|l| l.first() == l.last()).expect("a closed line");
        assert!(island.iter().all(|p| ((p[0] - 40.0).hypot(p[1] - 20.0) - 8.0).abs() < 0.1), "round the island, 8 m out");
        let length = c.length();
        assert!((length - (100.0 + 2.0 * std::f32::consts::PI * 8.0)).abs() < 2.0, "{length}");
    }

    #[test]
    fn its_edge_is_signed_and_capped() {
        let c = Coastline::trace(&ground, [0.0, 0.0, 100.0, 100.0], 1.0, 0.0);
        assert!((c.edge(70.0, 60.0) - 10.0).abs() < 0.1, "10 m up the beach: {}", c.edge(70.0, 60.0));
        assert!((c.edge(70.0, 45.0) + 5.0).abs() < 0.1, "5 m out to sea: {}", c.edge(70.0, 45.0));
        assert!((c.edge(40.0, 20.0) - 8.0).abs() < 0.1, "the island's top, 8 m in: {}", c.edge(40.0, 20.0));
        assert!((c.edge(90.0, 5.0) + FAR).abs() < 1e-3, "far out: as far as it measures");
        assert_eq!(c.bounds(24.0).map(|b| b.map(f32::round)), Some([0.0, 0.0, 100.0, 74.0]), "within the traced box");
    }

    #[test]
    fn its_stations_walk_each_line_with_the_land_on_their_left() {
        let c = Coastline::trace(&ground, [0.0, 0.0, 100.0, 100.0], 1.0, 0.0);
        let st = c.stations(4.0);
        let n = (c.length() / 4.0).round() as usize;
        assert!(st.len().abs_diff(n) <= 2, "{} stations, ~{n}", st.len());
        for (_, _, p, dir) in &st {
            // A step to the left is up the land.
            let left = [p[0] - dir[1] * 2.0, p[1] + dir[0] * 2.0];
            assert!(ground(left[0], left[1]) > 0.0, "{p:?} {dir:?}");
        }

        assert!(st.windows(2).all(|w| w[1].0 == w[0].0 + 1 && w[1].1 > w[0].1), "counted and along, on and on");
    }
}
