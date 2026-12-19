//! The raster the generator works on: a grid of square cells over the map (scene units), masks on it, and what is done to them
//! (polygons filled, distance transform, flood fill, geodesic split, thinning, contours).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

use crate::P;

/// The grid: cell (i, j) covers x in [x0 + i cell, x0 + (i + 1) cell), the same for z with j.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub x0: f64,
    pub z0: f64,
    pub cell: f64,
    pub w: usize,
    pub h: usize,
}

/// One flag per cell, row by row (index j w + i).
pub type Mask = Vec<bool>;

pub const N4: [(isize, isize); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
pub const N8: [(isize, isize); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

impl Grid {
    /// A grid covering [lo, hi] with cells of `cell`.
    pub fn new(lo: P, hi: P, cell: f64) -> Self {
        let w = (((hi[0] - lo[0]) / cell).ceil() as usize).max(1);
        let h = (((hi[1] - lo[1]) / cell).ceil() as usize).max(1);
        Self { x0: lo[0], z0: lo[1], cell, w, h }
    }

    pub fn len(&self) -> usize {
        self.w * self.h
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn mask(&self) -> Mask {
        vec![false; self.len()]
    }

    pub fn centre(&self, k: usize) -> P {
        [self.x0 + ((k % self.w) as f64 + 0.5) * self.cell, self.z0 + ((k / self.w) as f64 + 0.5) * self.cell]
    }

    /// The cell holding a point, `None` off the grid.
    pub fn at(&self, p: P) -> Option<usize> {
        let (i, j) = (((p[0] - self.x0) / self.cell).floor(), ((p[1] - self.z0) / self.cell).floor());
        (i >= 0.0 && j >= 0.0 && (i as usize) < self.w && (j as usize) < self.h).then(|| j as usize * self.w + i as usize)
    }

    /// The cell nearest a point, clamped onto the grid.
    pub fn clamp(&self, p: P) -> usize {
        let i = (((p[0] - self.x0) / self.cell).floor().max(0.0) as usize).min(self.w - 1);
        let j = (((p[1] - self.z0) / self.cell).floor().max(0.0) as usize).min(self.h - 1);
        j * self.w + i
    }

    /// The neighbour of cell k at offset (di, dj), `None` off the grid.
    pub fn step(&self, k: usize, (di, dj): (isize, isize)) -> Option<usize> {
        let (i, j) = ((k % self.w) as isize + di, (k / self.w) as isize + dj);
        (i >= 0 && j >= 0 && (i as usize) < self.w && (j as usize) < self.h).then(|| j as usize * self.w + i as usize)
    }

    pub fn on_border(&self, k: usize) -> bool {
        let (i, j) = (k % self.w, k / self.w);
        i == 0 || j == 0 || i + 1 == self.w || j + 1 == self.h
    }

    /// Sets the cells whose centres are inside the closed polygon (even-odd).
    pub fn fill_polygon(&self, m: &mut Mask, poly: &[P]) {
        for k in self.polygon_cells(poly) {
            m[k] = true;
        }
    }

    /// The cells whose centres are inside the closed polygon (even-odd).
    pub fn polygon_cells(&self, poly: &[P]) -> Vec<usize> {
        let mut out = vec![];
        if poly.len() < 3 {
            return out;
        }

        let (zmin, zmax) = poly.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])));
        let j0 = (((zmin - self.z0) / self.cell - 0.5).ceil().max(0.0)) as usize;
        let j1 = (((zmax - self.z0) / self.cell - 0.5).floor()).min(self.h as f64 - 1.0);
        if j1 < 0.0 {
            return out;
        }

        let mut xs = vec![];
        for j in j0..=j1 as usize {
            let z = self.z0 + (j as f64 + 0.5) * self.cell;
            xs.clear();
            for e in 0..poly.len() {
                let (a, b) = (poly[e], poly[(e + 1) % poly.len()]);
                if (a[1] <= z) != (b[1] <= z) {
                    xs.push(a[0] + (z - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
                }
            }

            xs.sort_by(f64::total_cmp);
            for pair in xs.as_chunks::<2>().0 {
                let i0 = ((pair[0] - self.x0) / self.cell - 0.5).ceil().max(0.0) as usize;
                let i1 = ((pair[1] - self.x0) / self.cell - 0.5).floor();
                if i1 < 0.0 {
                    continue;
                }

                for i in i0..=(i1 as usize).min(self.w - 1) {
                    out.push(j * self.w + i);
                }
            }
        }

        out
    }

    /// Sets the cells within `r` of the polyline.
    pub fn fill_line(&self, m: &mut Mask, line: &[P], r: f64) {
        for s in line.windows(2) {
            let (a, b) = (s[0], s[1]);
            let lo = [a[0].min(b[0]) - r, a[1].min(b[1]) - r];
            let hi = [a[0].max(b[0]) + r, a[1].max(b[1]) + r];
            let (k0, k1) = (self.clamp(lo), self.clamp(hi));
            for j in k0 / self.w..=k1 / self.w {
                for i in k0 % self.w..=k1 % self.w {
                    let k = j * self.w + i;
                    if seg_dist(self.centre(k), a, b) <= r {
                        m[k] = true;
                    }
                }
            }
        }
    }

    /// The distance (scene units) from each cell to the nearest set cell of `m` (exact Euclidean, Felzenszwalb and Huttenlocher);
    /// `f64::MAX` everywhere when nothing is set.
    pub fn distance(&self, m: &Mask) -> Vec<f64> {
        const INF: f64 = 1e20;
        let mut d: Vec<f64> = m.iter().map(|&s| if s { 0.0 } else { INF }).collect();
        let n = self.w.max(self.h);
        let (mut f, mut out, mut v, mut z) = (vec![0.0; n], vec![0.0; n], vec![0usize; n], vec![0.0; n + 1]);
        for j in 0..self.h {
            f[..self.w].copy_from_slice(&d[j * self.w..(j + 1) * self.w]);
            edt_1d(&f[..self.w], &mut out[..self.w], &mut v, &mut z);
            d[j * self.w..(j + 1) * self.w].copy_from_slice(&out[..self.w]);
        }

        for i in 0..self.w {
            for j in 0..self.h {
                f[j] = d[j * self.w + i];
            }

            edt_1d(&f[..self.h], &mut out[..self.h], &mut v, &mut z);
            for j in 0..self.h {
                d[j * self.w + i] = out[j];
            }
        }

        d.into_iter().map(|s| if s >= INF / 2.0 { f64::MAX } else { s.sqrt() * self.cell }).collect()
    }

    /// The cells within `r` of a set cell.
    pub fn dilate(&self, m: &Mask, r: f64) -> Mask {
        self.distance(m).into_iter().map(|d| d <= r).collect()
    }

    /// The set cells further than `r` from every unset cell (and from the grid's edge).
    pub fn erode(&self, m: &Mask, r: f64) -> Mask {
        let inv: Mask = m.iter().enumerate().map(|(k, &s)| !s || self.on_border(k)).collect();

        self.distance(&inv).into_iter().zip(m).map(|(d, &s)| s && d > r).collect()
    }

    /// Dilated then eroded: gaps narrower than 2 r closed.
    pub fn close(&self, m: &Mask, r: f64) -> Mask {
        if r <= 0.0 {
            return m.clone();
        }

        self.erode(&self.dilate(m, r), r)
    }

    /// The cells reachable from `seeds` through cells where `pass` is set (4-connected).
    pub fn flood(&self, pass: &Mask, seeds: impl IntoIterator<Item = usize>) -> Mask {
        let mut out = self.mask();
        let mut q = VecDeque::new();
        for s in seeds {
            if pass[s] && !out[s] {
                out[s] = true;
                q.push_back(s);
            }
        }

        while let Some(k) = q.pop_front() {
            for d in N4 {
                if let Some(n) = self.step(k, d)
                    && pass[n]
                    && !out[n]
                {
                    out[n] = true;
                    q.push_back(n);
                }
            }
        }

        out
    }

    /// The mask with its holes (unset cells not reachable from the grid's edge through unset cells) set.
    pub fn fill_holes(&self, m: &Mask) -> Mask {
        let pass: Mask = m.iter().map(|&s| !s).collect();
        let outside = self.flood(&pass, (0..self.len()).filter(|&k| self.on_border(k)));
        outside.into_iter().map(|o| !o).collect()
    }

    /// The 8-connected components of the set cells: a label per cell (`usize::MAX` unset) and their sizes.
    pub fn components(&self, m: &Mask) -> (Vec<usize>, Vec<usize>) {
        let mut label = vec![usize::MAX; self.len()];
        let mut sizes = vec![];
        let mut q = VecDeque::new();
        for s in 0..self.len() {
            if !m[s] || label[s] != usize::MAX {
                continue;
            }

            let id = sizes.len();
            label[s] = id;
            q.push_back(s);
            let mut n = 0;
            while let Some(k) = q.pop_front() {
                n += 1;
                for d in N8 {
                    if let Some(c) = self.step(k, d)
                        && m[c]
                        && label[c] == usize::MAX
                    {
                        label[c] = id;
                        q.push_back(c);
                    }
                }
            }

            sizes.push(n);
        }

        (label, sizes)
    }

    /// The set cells' split between sources: each cell reachable from a source through set cells (8-connected, steps of their length)
    /// within the source's reach gets the nearest one's index; `usize::MAX` elsewhere. Also the distance to it.
    pub fn geodesic_split(&self, m: &Mask, sources: &[(usize, f64)]) -> (Vec<usize>, Vec<f64>) {
        let mut owner = vec![usize::MAX; self.len()];
        let mut dist = vec![f64::MAX; self.len()];
        let mut heap = BinaryHeap::new();
        let key = |d: f64| Reverse((d * 1000.0) as u64);
        for (s, &(k, _)) in sources.iter().enumerate() {
            if dist[k] > 0.0 {
                dist[k] = 0.0;
                owner[k] = s;
                heap.push((key(0.0), k, s));
            }
        }

        while let Some((Reverse(dk), k, s)) = heap.pop() {
            let d = dk as f64 / 1000.0;
            if owner[k] != s || d > dist[k] + 1e-6 {
                continue;
            }

            for (di, dj) in N8 {
                let Some(n) = self.step(k, (di, dj)) else { continue };
                if !m[n] {
                    continue;
                }

                let nd = d + self.cell * if di != 0 && dj != 0 { std::f64::consts::SQRT_2 } else { 1.0 };
                if nd < dist[n] && nd <= sources[s].1 {
                    dist[n] = nd;
                    owner[n] = s;
                    heap.push((key(nd), n, s));
                }
            }
        }

        (owner, dist)
    }

    /// The mask thinned to lines one cell wide (Zhang and Suen), its topology kept.
    pub fn thin(&self, m: &Mask) -> Mask {
        let mut m: Mask = m.iter().enumerate().map(|(k, &s)| s && !self.on_border(k)).collect();

        let mut gone = vec![];
        loop {
            let mut changed = false;
            for pass in 0..2 {
                gone.clear();
                for k in 0..self.len() {
                    if !m[k] || self.on_border(k) {
                        continue;
                    }

                    // P2..P9 clockwise from north (north is -z here; the rule is symmetric under the flip).
                    let w = self.w;
                    let p = [m[k - w], m[k - w + 1], m[k + 1], m[k + w + 1], m[k + w], m[k + w - 1], m[k - 1], m[k - w - 1]];
                    let b = p.iter().filter(|&&x| x).count();
                    if !(2..=6).contains(&b) {
                        continue;
                    }

                    let a = (0..8).filter(|&i| !p[i] && p[(i + 1) % 8]).count();
                    if a != 1 {
                        continue;
                    }

                    let ok = if pass == 0 {
                        !(p[0] && p[2] && p[4]) && !(p[2] && p[4] && p[6])
                    } else {
                        !(p[0] && p[2] && p[6]) && !(p[0] && p[4] && p[6])
                    };
                    if ok {
                        gone.push(k);
                    }
                }

                for &k in &gone {
                    m[k] = false;
                }

                changed |= !gone.is_empty();
            }

            if !changed {
                return m;
            }
        }
    }

    /// The outlines of the set cells: closed loops through the cell corners, all turning the same way around the set cells (holes the
    /// other way).
    pub fn contours(&self, m: &Mask) -> Vec<Vec<P>> {
        let (w, h) = (self.w, self.h);
        let set = |i: isize, j: isize| i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h && m[j as usize * w + i as usize];

        // Directed boundary edges between corners (corner (i, j) at x0 + i cell): a set cell's side towards an unset one, set on the left
        // going around. Start corner -> direction.
        let mut next: std::collections::HashMap<(isize, isize), Vec<(isize, isize)>> = std::collections::HashMap::new();
        for j in 0..h as isize {
            for i in 0..w as isize {
                if !set(i, j) {
                    continue;
                }

                if !set(i, j - 1) {
                    next.entry((i + 1, j)).or_default().push((i, j));
                }

                if !set(i, j + 1) {
                    next.entry((i, j + 1)).or_default().push((i + 1, j + 1));
                }

                if !set(i - 1, j) {
                    next.entry((i, j)).or_default().push((i, j + 1));
                }

                if !set(i + 1, j) {
                    next.entry((i + 1, j + 1)).or_default().push((i + 1, j));
                }
            }
        }

        let mut loops = vec![];
        let mut starts: Vec<(isize, isize)> = next.keys().copied().collect();
        starts.sort_unstable();
        for s in starts {
            while next.get(&s).is_some_and(|v| !v.is_empty()) {
                let mut lp = vec![];
                let mut at = s;
                let mut prev_dir = (0isize, 0isize);
                while let Some(outs) = next.get_mut(&at).filter(|v| !v.is_empty()) {
                    // At a corner touched by two loops (cells meeting diagonally), turn the same way every time.
                    let pick = if outs.len() > 1 {
                        let turn = |t: &(isize, isize)| {
                            let d = (t.0 - at.0, t.1 - at.1);
                            prev_dir.0 * d.1 - prev_dir.1 * d.0
                        };
                        (0..outs.len()).max_by_key(|&i| turn(&outs[i])).unwrap_or(0)
                    } else {
                        0
                    };
                    let to = outs.swap_remove(pick);
                    prev_dir = (to.0 - at.0, to.1 - at.1);
                    lp.push([self.x0 + at.0 as f64 * self.cell, self.z0 + at.1 as f64 * self.cell]);
                    at = to;
                    if at == s {
                        break;
                    }
                }

                if lp.len() >= 4 {
                    loops.push(lp);
                }
            }
        }

        loops
    }
}

/// One row of the squared distance transform (`f`: 0 at features, a large number elsewhere; in cells).
fn edt_1d(f: &[f64], d: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f64::MIN;
    z[1] = f64::MAX;
    for q in 1..n {
        let s = loop {
            let p = v[k];
            let s = ((f[q] + (q * q) as f64) - (f[p] + (p * p) as f64)) / (2.0 * q as f64 - 2.0 * p as f64);
            if s <= z[k] && k > 0 {
                k -= 1;
            } else {
                break s;
            }
        };

        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::MAX;
    }

    k = 0;
    for (q, out) in d.iter_mut().enumerate().take(n) {
        while z[k + 1] < q as f64 {
            k += 1;
        }

        let p = v[k];
        *out = (q as f64 - p as f64).powi(2) + f[p];
    }
}

pub fn seg_dist(p: P, a: P, b: P) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dz * dz;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dz)
}

/// Douglas and Peucker: the points of an open line kept within `tol` of it.
pub fn simplify(line: &[P], tol: f64) -> Vec<P> {
    if line.len() <= 2 {
        return line.to_vec();
    }

    let mut keep = vec![false; line.len()];
    keep[0] = true;
    keep[line.len() - 1] = true;
    let mut stack = vec![(0usize, line.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (mut far, mut at) = (0.0, 0);
        for i in a + 1..b {
            let d = seg_dist(line[i], line[a], line[b]);
            if d > far {
                (far, at) = (d, i);
            }
        }

        if far > tol {
            keep[at] = true;
            stack.push((a, at));
            stack.push((at, b));
        }
    }

    line.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// A closed loop simplified: split at its two most distant points, each half simplified.
pub fn simplify_loop(lp: &[P], tol: f64) -> Vec<P> {
    if lp.len() <= 4 {
        return lp.to_vec();
    }

    let far = (1..lp.len()).max_by(|&a, &b| dist(lp[0], lp[a]).total_cmp(&dist(lp[0], lp[b]))).unwrap_or(1);
    let mut first = simplify(&lp[..=far], tol);
    let mut second = lp[far..].to_vec();
    second.push(lp[0]);
    let second = simplify(&second, tol);
    first.pop();
    first.extend_from_slice(&second[..second.len() - 1]);
    first
}

/// An outline (closed) or a line made clean for the engine, which sweeps and triangulates them (a degenerate one crashes it): points
/// repeated and spikes (a side going straight back over the one before, within half a degree) taken out; where two sides cross, the loop
/// between them cut off at the crossing (a line keeps its two ends; an outline its larger part). Repeated until none is left.
pub fn clean(pts: &[P], closed: bool) -> Vec<P> {
    let mut p = pts.to_vec();
    let cross = |o: P, a: P, b: P| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    for _ in 0..200 {
        let min = if closed { 3 } else { 2 };
        // Repeats.
        p.dedup_by(|a, b| dist(*a, *b) < 1e-3);
        if closed && p.len() > 1 && dist(p[0], p[p.len() - 1]) < 1e-3 {
            p.pop();
        }

        if p.len() <= min {
            return p;
        }

        // A spike: its point taken out.
        let n = p.len();
        let range = if closed { 0..n } else { 1..n - 1 };
        let spike = range.into_iter().find(|&i| {
            let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
            let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
            u[0] * v[0] + u[1] * v[1] < 0.0 && cross(a, b, c).abs() <= 0.01 * lu * lv
        });
        if let Some(i) = spike {
            p.remove(i);
            continue;
        }

        // Two sides that cross: the loop between them cut off.
        let sides = if closed { n } else { n - 1 };
        let mut cut = None;
        'find: for i in 0..sides {
            for j in i + 2..sides {
                if closed && i == 0 && j == sides - 1 {
                    continue;
                }

                let (a, b, c, d) = (p[i], p[(i + 1) % n], p[j], p[(j + 1) % n]);
                let (d1, d2, d3, d4) = (cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d));
                if (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0) && d1 != 0.0 && d2 != 0.0 && d3 != 0.0 && d4 != 0.0 {
                    let t = d1 / (d1 - d2);
                    cut = Some((i, j, [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]));
                    break 'find;
                }
            }
        }

        let Some((i, j, x)) = cut else { return p };
        let mut outer: Vec<P> = p[..=i].to_vec();
        outer.push(x);
        outer.extend_from_slice(&p[(j + 1).min(n)..]);
        if closed {
            let mut inner: Vec<P> = vec![x];
            inner.extend_from_slice(&p[i + 1..=j]);
            p = if area2(&inner).abs() > area2(&outer).abs() { inner } else { outer };
        } else {
            p = outer;
        }
    }

    p
}

/// The distance from p to a closed ring's outline.
pub fn seg_dist_ring(p: P, ring: &[P]) -> f64 {
    (0..ring.len()).map(|i| seg_dist(p, ring[i], ring[(i + 1) % ring.len()])).fold(f64::MAX, f64::min)
}

pub fn dist(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Even-odd point in polygon.
pub fn inside(p: P, poly: &[P]) -> bool {
    let mut c = false;
    for e in 0..poly.len() {
        let (a, b) = (poly[e], poly[(e + 1) % poly.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            c = !c;
        }
    }

    c
}

/// Twice the signed area (shoelace).
pub fn area2(poly: &[P]) -> f64 {
    (0..poly.len())
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum()
}

/// Whether two outlines (closed) share ground: a side of one crosses a side of the other, a point of one is inside the other, or the
/// area centroid of one (when inside it) is inside the other (the same outline twice). Outlines only touching do not.
pub fn polygons_overlap(a: &[P], b: &[P]) -> bool {
    if a.len() < 3 || b.len() < 3 {
        return false;
    }

    let (lo_a, hi_a) = extent(a);
    let (lo_b, hi_b) = extent(b);
    if lo_a[0] >= hi_b[0] || lo_b[0] >= hi_a[0] || lo_a[1] >= hi_b[1] || lo_b[1] >= hi_a[1] {
        return false;
    }

    let cross = |o: P, p: P, q: P| (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]);
    for i in 0..a.len() {
        let (p, q) = (a[i], a[(i + 1) % a.len()]);
        for j in 0..b.len() {
            let (r, s) = (b[j], b[(j + 1) % b.len()]);
            let (d1, d2, d3, d4) = (cross(r, s, p), cross(r, s, q), cross(p, q, r), cross(p, q, s));
            if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
                return true;
            }
        }
    }

    let strictly_inside = |p: P, poly: &[P]| inside(p, poly) && seg_dist_ring(p, poly) > 1e-6;
    if a.iter().any(|&p| strictly_inside(p, b)) || b.iter().any(|&p| strictly_inside(p, a)) {
        return true;
    }

    [(a, b), (b, a)].into_iter().any(|(x, y)| centroid(x).is_some_and(|c| strictly_inside(c, x) && strictly_inside(c, y)))
}

/// The bounding box of points.
fn extent(pts: &[P]) -> (P, P) {
    pts.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]))
}

/// The area centroid of an outline; none for one without area.
fn centroid(poly: &[P]) -> Option<P> {
    let a2 = area2(poly);
    if a2.abs() < 1e-9 {
        return None;
    }

    let (mut cx, mut cz) = (0.0, 0.0);
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        let c = p[0] * q[1] - q[0] * p[1];
        cx += (p[0] + q[0]) * c;
        cz += (p[1] + q[1]) * c;
    }

    Some([cx / (3.0 * a2), cz / (3.0 * a2)])
}

/// An outline (closed) cut to the side of the line through `at` that `normal` points to, `gap` back from it (Sutherland-Hodgman, one
/// side). Empty when nothing of it is on that side.
pub fn clip_half_plane(poly: &[P], at: P, normal: P, gap: f64) -> Vec<P> {
    let side = |p: P| (p[0] - at[0]) * normal[0] + (p[1] - at[1]) * normal[1] - gap;
    let mut out = vec![];
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (da, db) = (side(a), side(b));
        if da >= 0.0 {
            out.push(a);
        }

        if (da >= 0.0) != (db >= 0.0) {
            let t = da / (da - db);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_is_euclidean() {
        let g = Grid::new([0.0, 0.0], [20.0, 20.0], 1.0);
        let mut m = g.mask();
        m[g.at([5.5, 5.5]).unwrap()] = true;
        let d = g.distance(&m);
        assert!((d[g.at([8.5, 9.5]).unwrap()] - 5.0).abs() < 1e-9);
    }

    #[test]
    fn square_contour_and_fill() {
        let g = Grid::new([0.0, 0.0], [20.0, 20.0], 1.0);
        let mut m = g.mask();
        g.fill_polygon(&mut m, &[[4.0, 4.0], [10.0, 4.0], [10.0, 10.0], [4.0, 10.0]]);
        assert_eq!(m.iter().filter(|&&s| s).count(), 36);
        let c = g.contours(&m);
        assert_eq!(c.len(), 1);
        let s = simplify_loop(&c[0], 0.1);
        assert_eq!(s.len(), 4);
        assert!((area2(&s).abs() / 2.0 - 36.0).abs() < 1e-9);
    }

    #[test]
    fn thin_bar_is_a_line() {
        let g = Grid::new([0.0, 0.0], [40.0, 20.0], 1.0);
        let mut m = g.mask();
        g.fill_polygon(&mut m, &[[2.0, 7.0], [38.0, 7.0], [38.0, 13.0], [2.0, 13.0]]);
        let t = g.thin(&m);
        let n = t.iter().filter(|&&s| s).count();
        assert!((25..=36).contains(&n), "{n}");
    }

    /// What the engine cannot take is taken out of an outline: a repeated point, a spike, a loop where two sides cross (its larger part
    /// kept); a line keeps its ends.
    #[test]
    fn clean_takes_out_repeats_spikes_and_loops() {
        let square = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 0.0], [10.0, 10.0], [10.0, 15.0], [10.0, 10.0], [0.0, 10.0]];
        assert_eq!(clean(&square, true), vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);

        // A bow tie with a small loop: the large part stays.
        let tie = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [4.0, 10.0], [6.0, 12.0], [6.0, 9.0], [0.0, 10.0]];
        let c = clean(&tie, true);
        assert!(crate::check::bad_ring(&c, true).is_none(), "{c:?}");
        assert!(area2(&c).abs() / 2.0 > 90.0, "{c:?}");

        // A line with a loop: its ends kept.
        let line = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [5.0, 5.0], [5.0, -5.0], [20.0, -5.0]];
        let c = clean(&line, false);
        assert!(crate::check::bad_ring(&c, false).is_none(), "{c:?}");
        assert_eq!((c[0], c[c.len() - 1]), ([0.0, 0.0], [20.0, -5.0]));
    }

    /// Outlines overlap when they share ground: crossing sides, one inside the other, the same one twice; not when they only touch.
    #[test]
    fn polygons_overlap_only_when_sharing_ground() {
        let sq = |x: f64, z: f64, s: f64| vec![[x, z], [x + s, z], [x + s, z + s], [x, z + s]];
        assert!(polygons_overlap(&sq(0.0, 0.0, 10.0), &sq(5.0, 5.0, 10.0)));
        assert!(polygons_overlap(&sq(0.0, 0.0, 10.0), &sq(2.0, 2.0, 2.0)));
        assert!(polygons_overlap(&sq(0.0, 0.0, 10.0), &sq(0.0, 0.0, 10.0)));
        assert!(!polygons_overlap(&sq(0.0, 0.0, 10.0), &sq(10.0, 0.0, 10.0)));
        assert!(!polygons_overlap(&sq(0.0, 0.0, 10.0), &sq(20.0, 0.0, 10.0)));
        // A cross: no point of either inside the other.
        let (a, b) = (vec![[0.0, 4.0], [10.0, 4.0], [10.0, 6.0], [0.0, 6.0]], vec![[4.0, 0.0], [6.0, 0.0], [6.0, 10.0], [4.0, 10.0]]);
        assert!(polygons_overlap(&a, &b));

        let half = clip_half_plane(&sq(0.0, 0.0, 10.0), [5.0, 0.0], [1.0, 0.0], 1.0);
        assert!((area2(&half).abs() / 2.0 - 40.0).abs() < 1e-9, "{half:?}");
    }
}
