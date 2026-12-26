//! Edge collapses over the joined mesh, the cheapest first by quadrics of position, normal and uv (Garland and Heckbert 1997, Hoppe 1999).
//!
//! A vertex only ever moves onto another one that exists, so every vertex kept has its exact position, normal, tangent, uvs, bones and
//! weights. Seams (uv, hard edges, material borders) and open borders collapse along themselves; seams are crossed, at a price, only when
//! all else has become dear. Loose parts go when losing them costs less than the next collapse.

mod far;

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::geom::{Mesh, Vert, dot};
use crate::view::Reference;
pub(crate) use far::Far;

type D3 = [f64; 3];

/// What the attributes weigh against position (positions are in shares of the model's size).
const NORMAL: f64 = 0.5;
const UV: f64 = 1.0;
const SKIN: f64 = 1.0;
const ATTRIBUTES: f64 = 0.01;

/// How firmly open borders stay where they are; seams a tenth of it.
const BORDER: f64 = 10.0;

/// From this cost on seams may be crossed: before that they aren't, but a smooth wall is not to pay for rubble that is all hard edges.
const DEAR: f64 = 1e-5;

/// The price of a loose part: its area squared times this, and the share of the outline it alone covers, squared, times that.
const PART_AREA: f64 = 0.05;
const PART_OUTLINE: f64 = 0.1;

fn d3(a: D3, b: D3) -> D3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dd(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cx(a: D3, b: D3) -> D3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The sum of `w (g.p + d - s)^2` over planes, `s` an attribute's value (0 for distances).
#[derive(Clone, Copy, Default)]
struct Quadric {
    a: [f64; 6],
    b: D3,
    c: f64,
    gs: D3,
    ds: f64,
    ss: f64,
}

impl Quadric {
    fn plane(g: D3, d: f64, w: f64, attribute: bool) -> Self {
        let s = if attribute { w } else { 0.0 };
        Self {
            a: [g[0] * g[0] * w, g[0] * g[1] * w, g[0] * g[2] * w, g[1] * g[1] * w, g[1] * g[2] * w, g[2] * g[2] * w],
            b: g.map(|x| x * d * w),
            c: d * d * w,
            gs: g.map(|x| x * s),
            ds: d * s,
            ss: s,
        }
    }

    fn add(&mut self, o: &Self) {
        for i in 0..6 {
            self.a[i] += o.a[i];
        }

        for i in 0..3 {
            self.b[i] += o.b[i];
            self.gs[i] += o.gs[i];
        }

        self.c += o.c;
        self.ds += o.ds;
        self.ss += o.ss;
    }

    fn at(&self, p: D3, s: f64) -> f64 {
        let a = &self.a;
        let square = a[0] * p[0] * p[0]
            + a[3] * p[1] * p[1]
            + a[5] * p[2] * p[2]
            + 2.0 * (a[1] * p[0] * p[1] + a[2] * p[0] * p[2] + a[4] * p[1] * p[2]);
        (square + 2.0 * dd(self.b, p) + self.c - 2.0 * s * (dd(self.gs, p) + self.ds) + s * s * self.ss).max(0.0)
    }
}

/// Normal x, y, z and uv.
const ATTRIBUTE_COUNT: usize = 5;

fn attributes(v: &Vert) -> [f64; ATTRIBUTE_COUNT] {
    let n = v.n.map(|x| f64::from(x) * NORMAL);
    [n[0], n[1], n[2], f64::from(v.uv[0]) * UV, f64::from(v.uv[1]) * UV]
}

/// The share of the bone weights that differs.
fn skin_difference(a: &Vert, b: &Vert) -> f64 {
    (0..4)
        .filter(|&i| a.w[i] > 0.0)
        .map(|i| {
            let same: f32 = (0..4).filter(|&j| b.bones[j] == a.bones[i]).map(|j| b.w[j]).sum();
            f64::from((a.w[i] - same).max(0.0))
        })
        .sum()
}

#[derive(Clone)]
struct Part {
    price: f64,
    t: Vec<u32>,
}

#[derive(Clone)]
pub(crate) struct Simplifier {
    v: Vec<Vert>,
    t: Vec<[u32; 3]>,
    alive: Vec<bool>,
    live: usize,

    /// A vertex's position class, the classes' positions (shares of the model's size) and triangles.
    class: Vec<u32>,
    p: Vec<D3>,
    around: Vec<Vec<u32>>,

    shape: Vec<Quadric>,
    look: Vec<[Quadric; ATTRIBUTE_COUNT]>,
    area: Vec<f64>,

    /// Collapses `(cost, from, onto)` with the versions of both classes they were priced at.
    heap: BinaryHeap<Reverse<(u64, u32, u32, u32, u32)>>,
    version: Vec<u32>,

    /// Seams may be crossed.
    loose: bool,

    /// Borders may move and sheets may join: whoever sets it judges the result.
    free: bool,

    /// The connected parts, the cheapest to lose last.
    parts: Vec<Part>,
}

/// A collapse: its cost, and the vertex each of the moving ones becomes.
type Collapse = (f64, Vec<(u32, u32)>);

impl Simplifier {
    pub fn new(m: &Mesh, reference: &Reference) -> Self {
        let (class, points) = m.weld();
        let p: Vec<D3> = points.iter().map(|p| p.map(f64::from)).collect();
        let mut s = Self {
            alive: vec![true; m.t.len()],
            live: 0,
            around: vec![vec![]; p.len()],
            shape: vec![Quadric::default(); p.len()],
            look: vec![[Quadric::default(); ATTRIBUTE_COUNT]; m.v.len()],
            area: vec![0.0; m.v.len()],
            heap: BinaryHeap::new(),
            version: vec![0; p.len()],
            loose: false,
            free: false,
            parts: vec![],
            v: m.v.clone(),
            t: m.t.clone(),
            class,
            p,
        };
        s.price_faces();
        s.find_parts(m, reference);
        for c in 0..s.p.len() as u32 {
            s.push_from(c);
        }

        s
    }

    fn classes(&self, t: usize) -> [u32; 3] {
        self.t[t].map(|x| self.class[x as usize])
    }

    fn price_faces(&mut self) {
        // (class, class, triangle, vertex, vertex), sorted: the same model always gives the same sums.
        let mut edges: Vec<(u32, u32, u32, u32, u32)> = vec![];
        for i in 0..self.t.len() {
            let c = self.classes(i);
            if c[0] == c[1] || c[1] == c[2] || c[0] == c[2] {
                self.alive[i] = false;
                continue;
            }

            self.live += 1;
            for x in c {
                self.around[x as usize].push(i as u32);
            }

            let p = c.map(|x| self.p[x as usize]);
            let (e1, e2) = (d3(p[1], p[0]), d3(p[2], p[0]));
            let n = cx(e1, e2);
            let l = dd(n, n).sqrt();
            if l < 1e-14 {
                continue;
            }

            let (n, area) = (n.map(|x| x / l), l * 0.5);
            let q = Quadric::plane(n, -dd(n, p[0]), area, false);
            for x in c {
                self.shape[x as usize].add(&q);
            }

            // Each attribute as a linear function over the face.
            let (d11, d12, d22) = (dd(e1, e1), dd(e1, e2), dd(e2, e2));
            let den = d11 * d22 - d12 * d12;
            if den > 1e-24 {
                let at = self.t[i].map(|x| attributes(&self.v[x as usize]));
                for k in 0..ATTRIBUTE_COUNT {
                    let (s1, s2) = (at[1][k] - at[0][k], at[2][k] - at[0][k]);
                    let (u, w) = ((d22 * s1 - d12 * s2) / den, (d11 * s2 - d12 * s1) / den);
                    let g: D3 = std::array::from_fn(|j| e1[j] * u + e2[j] * w);
                    let q = Quadric::plane(g, at[0][k] - dd(g, p[0]), area, true);
                    for x in self.t[i] {
                        self.look[x as usize][k].add(&q);
                    }
                }
            }

            for x in self.t[i] {
                self.area[x as usize] += area;
            }

            for k in 0..3 {
                let (a, b) = (c[k], c[(k + 1) % 3]);
                edges.push((a.min(b), a.max(b), i as u32, self.t[i][k], self.t[i][(k + 1) % 3]));
            }
        }

        // Open borders and seams: planes standing on the edge, so that both stay where they are.
        edges.sort_unstable();
        for run in edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
            let pair = |e: &(u32, u32, u32, u32, u32)| (e.3.min(e.4), e.3.max(e.4));
            let (border, seam) = (run.len() == 1, run.iter().any(|e| pair(e) != pair(&run[0])));
            if !border && !seam {
                continue;
            }

            let (a, b) = (run[0].0 as usize, run[0].1 as usize);
            let along = d3(self.p[b], self.p[a]);
            for e in run {
                let q = self.classes(e.2 as usize).map(|x| self.p[x as usize]);
                let m = cx(along, cx(d3(q[1], q[0]), d3(q[2], q[0])));
                let l = dd(m, m).sqrt();
                if l < 1e-20 {
                    continue;
                }

                let m = m.map(|x| x / l);
                let w = dd(along, along) * if border { BORDER } else { BORDER * 0.1 };
                let q = Quadric::plane(m, -dd(m, self.p[a]), w, false);
                self.shape[a].add(&q);
                self.shape[b].add(&q);
            }
        }
    }

    /// The connected parts' living triangles, and each triangle's part.
    fn connected(&self) -> (Vec<Vec<u32>>, Vec<Option<u32>>) {
        let (mut parts, mut part) = (vec![], vec![None; self.t.len()]);
        for first in 0..self.t.len() {
            if !self.alive[first] || part[first].is_some() {
                continue;
            }

            let id = Some(parts.len() as u32);
            let (mut all, mut next) = (vec![first as u32], 0);
            part[first] = id;
            while next < all.len() {
                for x in self.classes(all[next] as usize) {
                    for u in self.living(x) {
                        if part[u as usize].is_none() {
                            part[u as usize] = id;
                            all.push(u);
                        }
                    }
                }

                next += 1;
            }

            parts.push(all);
        }

        (parts, part)
    }

    fn find_parts(&mut self, m: &Mesh, reference: &Reference) {
        let (parts, part) = self.connected();
        let area = |t: &u32| {
            let q = self.classes(*t as usize).map(|x| self.p[x as usize]);
            let n = cx(d3(q[1], q[0]), d3(q[2], q[0]));
            0.5 * dd(n, n).sqrt()
        };
        let areas: Vec<f64> = parts.iter().map(|t| t.iter().map(area).sum()).collect();

        // Triangles without area count for no part, but are rasterised (as nothing): any id does.
        let ids: Vec<u32> = part.iter().map(|p| p.unwrap_or(0)).collect();
        let alone = if parts.len() > 1 { reference.alone(m, &ids, parts.len()) } else { vec![0.0; parts.len()] };
        self.parts = parts
            .into_iter()
            .zip(areas)
            .zip(alone)
            .map(|((t, area), share)| Part { price: area * area * PART_AREA + share * share * PART_OUTLINE, t })
            .collect();
        self.parts.sort_by(|a, b| b.price.total_cmp(&a.price));
    }

    fn living(&self, c: u32) -> impl Iterator<Item = u32> + '_ {
        self.around[c as usize].iter().copied().filter(|t| self.alive[*t as usize])
    }

    fn neighbours(&self, c: u32) -> Vec<u32> {
        let mut out: Vec<u32> = self.living(c).flat_map(|t| self.classes(t as usize)).filter(|x| *x != c).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    fn push_from(&mut self, a: u32) {
        for b in self.neighbours(a) {
            for (x, y) in [(a, b), (b, a)] {
                if let Some((e, _)) = self.price(x, y) {
                    self.heap.push(Reverse((e.to_bits(), x, y, self.version[x as usize], self.version[y as usize])));
                }
            }
        }
    }

    /// The collapse of class `a` onto class `b`; none when it would tear a border or a seam, or turn a face over.
    fn price(&self, a: u32, b: u32) -> Option<Collapse> {
        let mut map: Vec<(u32, u32)> = vec![];
        let (mut used, mut ring) = (vec![], vec![]);
        let mut third: Vec<u32> = vec![];
        for t in self.living(a) {
            let tri = self.t[t as usize];
            let (mut from, mut onto) = (0, None);
            for x in tri {
                match self.class[x as usize] {
                    c if c == a => from = x,
                    c => {
                        ring.push(c);
                        if c == b {
                            onto = Some(x);
                        }
                    }
                }
            }

            if !used.contains(&from) {
                used.push(from);
            }

            if let Some(onto) = onto {
                third.extend(self.classes(t as usize).into_iter().filter(|c| *c != a && *c != b));
                if !map.contains(&(from, onto)) {
                    map.push((from, onto));
                }
            }
        }

        if map.is_empty() {
            return None;
        }

        third.sort_unstable();
        third.dedup();

        // On an open border: only along it.
        ring.sort_unstable();
        let mut border = ring.chunk_by(|x, y| x == y).filter(|r| r.len() == 1).map(|r| r[0]).peekable();
        if !self.free && border.peek().is_some() && !border.any(|c| c == b) {
            return None;
        }

        let mut jump = 0.0;
        for u in &used {
            if map.iter().filter(|m| m.0 == *u).count() == 1 {
                continue;
            }

            if !self.loose {
                return None;
            }

            // Across a seam: onto the most alike vertex there of the same material, and the jump in uv and direction is paid for.
            let x = &self.v[*u as usize];
            let unlike = |w: u32| {
                let y = &self.v[w as usize];
                let uv = (x.uv[0] - y.uv[0]).powi(2) + (x.uv[1] - y.uv[1]).powi(2);
                f64::from(uv) * 4.0 + f64::from(1.0 - dot(x.n, y.n)) * 0.05
            };
            let best = self
                .living(b)
                .flat_map(|t| self.t[t as usize])
                .filter(|w| self.class[*w as usize] == b && self.v[*w as usize].block == x.block)
                .min_by(|p, q| unlike(*p).total_cmp(&unlike(*q)))?;
            jump += unlike(best) * self.area[*u as usize] * 0.02;
            map.retain(|m| m.0 != *u);
            map.push((*u, best));
        }

        // The two share no neighbours but their common triangles' third corners (four triangles on an edge, a sheet's two sides, are fine).
        let (na, nb) = (self.neighbours(a), self.neighbours(b));
        if !self.free && na.iter().filter(|x| nb.binary_search(x).is_ok()).count() != third.len() {
            return None;
        }

        let to = self.p[b as usize];
        for t in self.living(a) {
            let c = self.classes(t as usize);
            if c.contains(&b) {
                continue;
            }

            let p = c.map(|x| self.p[x as usize]);
            let q = c.map(|x| if x == a { to } else { self.p[x as usize] });
            let (n0, n1) = (cx(d3(p[1], p[0]), d3(p[2], p[0])), cx(d3(q[1], q[0]), d3(q[2], q[0])));
            let (l0, l1) = (dd(n0, n0).sqrt(), dd(n1, n1).sqrt());
            if l1 < 1e-14 || (l0 > 1e-14 && dd(n0, n1) < 0.2 * l0 * l1) {
                return None;
            }
        }

        let along = d3(to, self.p[a as usize]);
        let length = dd(along, along);
        let mut cost = self.shape[a as usize].at(to, 0.0) + jump + length * 1e-12;
        for (from, onto) in &map {
            let at = attributes(&self.v[*onto as usize]);
            let look: f64 = self.look[*from as usize].iter().zip(at).map(|(q, s)| q.at(to, s)).sum();
            let skin = SKIN * skin_difference(&self.v[*from as usize], &self.v[*onto as usize]);
            cost += look * ATTRIBUTES + skin * skin * length * self.area[*from as usize];
        }

        Some((cost, map))
    }

    fn collapse(&mut self, a: u32, b: u32, map: &[(u32, u32)]) {
        for t in std::mem::take(&mut self.around[a as usize]) {
            if !self.alive[t as usize] {
                continue;
            }

            if self.classes(t as usize).contains(&b) {
                self.alive[t as usize] = false;
                self.live -= 1;
                continue;
            }

            for x in &mut self.t[t as usize] {
                if let Some(m) = map.iter().find(|m| m.0 == *x) {
                    *x = m.1;
                }
            }

            self.around[b as usize].push(t);
        }

        let q = self.shape[a as usize];
        self.shape[b as usize].add(&q);
        for &(from, onto) in map {
            let look = self.look[from as usize];
            for (k, q) in look.iter().enumerate() {
                self.look[onto as usize][k].add(q);
            }

            self.area[onto as usize] += self.area[from as usize];
        }

        let alive = &self.alive;
        self.around[b as usize].retain(|t| alive[*t as usize]);
        self.version[a as usize] += 1;
        self.version[b as usize] += 1;
    }

    fn drop_part(&mut self) {
        for t in self.parts.pop().map(|p| p.t).unwrap_or_default() {
            self.kill(t);
        }
    }

    fn kill(&mut self, t: u32) {
        if std::mem::take(&mut self.alive[t as usize]) {
            self.live -= 1;
        }
    }

    /// Goes down to `target` triangles, or as near as it gets. Called again with a smaller target it goes on from there, and arrives at
    /// what one call would have.
    pub fn run(&mut self, target: usize) {
        while self.live > target {
            let next = self.heap.pop();
            if !self.loose && next.is_none_or(|x| f64::from_bits(x.0.0) > DEAR) {
                self.heap.extend(next);
                self.loose = true;
                for c in 0..self.p.len() as u32 {
                    self.push_from(c);
                }

                continue;
            }

            let Some(Reverse((_, a, b, va, vb))) = next else {
                if self.parts.len() < 2 {
                    return;
                }

                self.drop_part();
                continue;
            };

            if self.version[a as usize] != va || self.version[b as usize] != vb {
                continue;
            }

            let Some((cost, map)) = self.price(a, b) else { continue };
            if self.parts.len() > 1 && self.parts.last().is_some_and(|p| p.price < cost) {
                self.drop_part();
                self.push_from(a);
                continue;
            }

            self.collapse(a, b, &map);
            self.push_from(b);
        }
    }

    pub fn triangles(&self) -> Vec<[u32; 3]> {
        self.t.iter().zip(&self.alive).filter(|x| *x.1).map(|x| *x.0).collect()
    }
}
