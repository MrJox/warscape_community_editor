//! BOB's river geometry ("Process Terry tile (heightmap)" for a battle tile, "Terry file" for a campaign map): a river spline as the
//! `.wsmodel.rigid_model_v2` BOB writes, byte for byte: in float32 and BOB's operation order.
//!
//! - the spline (utilitydll `SEGMENTED_SPLINE_3`): Bézier segments (p_i, p_i + tangent_out, p_i+1 + tangent_in, p_i+1), lengths over
//!   1000 steps, samples from `optimise_spline` (density 20, tolerance 0.02, extras k / 8, BOB's unique that never shrinks the list);
//! - `FUN_18015e9e0`: 5 vertices a sample across the river, BOB's halves, the snap pass, face normals, triangles at a vertex whose
//!   normal's y byte is under 0x82 dropped;
//! - `FUN_180146460` + MODEL_PROCESSOR: first-use renumbering, the winding flipped, x and z divided by the unit scale, positions about
//!   the bounds' centre.
//!
//! Gate: `tk_battle_terrain_parity` (the corpus's river tiles).

use crate::attila::river::{DEFAULT_FOAM, RiverRow, RiverSegment, f16};

mod snapped;
pub(crate) use snapped::move_snapped_height;

/// Bytes a vertex of a river model.
const VERTEX: usize = 48;

/// A point of a river spline, in the river entity's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RiverPoint {
    pub position: [f64; 3],
    pub tangent_in: [f64; 3],
    pub tangent_out: [f64; 3],
    pub width: f64,
}

/// A river entity (`ECRiverSpline` + `ECTransform`).
#[derive(Clone, Debug, PartialEq)]
pub struct RiverSpline {
    pub position: [f64; 3],
    /// The transform's rotation about y, degrees.
    pub yaw_degrees: f64,
    pub reverse: bool,
    /// The spline's own material ("" = the tile's `river_material`).
    pub material: String,
    pub points: Vec<RiverPoint>,
}

impl RiverSpline {
    /// The points in the order BOB walks them: a reversed river runs from its last point, each point's tangents swapped.
    pub fn points_in_order(&self) -> Vec<RiverPoint> {
        if !self.reverse {
            return self.points.clone();
        }
        self.points.iter().rev().map(|p| RiverPoint { tangent_in: p.tangent_out, tangent_out: p.tangent_in, ..p.clone() }).collect()
    }
}

const BASIS: [[f32; 4]; 4] = [[-1.0, 3.0, -3.0, 1.0], [3.0, -6.0, 3.0, 0.0], [-3.0, 3.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]];

type Segment = [[f32; 3]; 4];

fn weights(u3: f32, u2: f32, u1: f32, u0: f32) -> [f32; 4] {
    std::array::from_fn(|r| u3 * BASIS[r][0] + u2 * BASIS[r][1] + u1 * BASIS[r][2] + u0 * BASIS[r][3])
}

fn combine(p: &Segment, w: [f32; 4]) -> [f32; 3] {
    std::array::from_fn(|k| w[0] * p[0][k] + w[1] * p[1][k] + w[2] * p[2][k] + w[3] * p[3][k])
}

fn eval(p: &Segment, u: f32) -> [f32; 3] {
    let u2 = u * u;
    combine(p, weights(u * u2, u2, u, 1.0))
}

fn deriv(p: &Segment, u: f32) -> [f32; 3] {
    combine(p, weights(u * 3.0 * u, u + u, 1.0, 0.0))
}

/// `SEGMENTED_SPLINE_3`.
#[derive(Default)]
pub struct Spline {
    segments: Vec<Segment>,
    lengths: Vec<f32>,
    starts: Vec<f32>,
    total: f32,
}

impl Spline {
    fn add(&mut self, p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], p3: [f32; 3]) {
        let mut p = [p0, p1, p2, p3];
        let (e01, e23) = (p[0] == p[1], p[2] == p[3]);
        if e01 && !e23 {
            for k in 0..3 {
                p[1][k] = (p[2][k] + p[0][k]) * 0.5;
            }
        } else if e23 && !e01 {
            for k in 0..3 {
                p[2][k] = (p[1][k] + p[3][k]) * 0.5;
            }
        } else if e01 && e23 {
            for k in 0..3 {
                p[1][k] = (p[3][k] + p[0][k]) * 0.5;
            }
            p[2] = p[1];
        }
        self.segments.push(p);
        let length = if e01 || e23 {
            let (d0, d1, d2) = (p[0][0] - p[3][0], p[0][1] - p[3][1], p[0][2] - p[3][2]);
            (d1 * d1 + d0 * d0 + d2 * d2).sqrt()
        } else {
            let du = 1.0f32 / 1000.0;
            let (mut u, mut acc) = (0f32, 0f32);
            while u < 1.0 {
                let d = deriv(&p, u);
                acc += (d[1] * d[1] + d[0] * d[0] + d[2] * d[2]).sqrt();
                u += du;
            }
            acc * du
        };
        self.lengths.push(length);
        self.starts.push(self.total);
        self.total += length;
    }

    /// The two searches in BOB round the length fractions differently. Keep each operation in its original order.
    fn interval(&self, t: f32, fraction: impl Fn(f32) -> f32) -> (usize, f32) {
        if self.total == 0.0 {
            return (0, 0.0);
        }

        let mut acc = 0f32;
        let mut i = 0;
        for (k, &l) in self.lengths.iter().enumerate() {
            // Two rows can share a centre and differ in width. Their interval has no length, even at an end.
            // The sum can fall just short of 1, so keep the last nonempty interval as the fallback.
            if l == 0.0 {
                continue;
            }

            i = k;
            let ok = acc <= t;
            acc += fraction(l);
            if ok && t <= acc {
                break;
            }
        }
        (i, (self.total * t - self.starts[i]) / self.lengths[i])
    }

    fn locate(&self, t: f32) -> (usize, f32) {
        self.interval(t, |l| 1.0 / self.total * l)
    }

    fn at(&self, t: f32) -> [f32; 3] {
        let (i, u) = self.interval(t, |l| l / self.total);
        eval(&self.segments[i], u)
    }

    /// `optimise_spline(density 20, tolerance 0.02)` with the extras k / 8 and BOB's in-place unique.
    fn optimise(&self) -> Vec<f32> {
        let (density, tolerance) = (20f32, 0.02f32);
        let mut n = density * self.total;
        n = if n > 0.0 { n + 0.5 } else { n - 0.5 };
        let count = n as i32;
        let mut out = vec![0f32];
        if count > 3 {
            let step = 1.0 / (count - 1) as f32;
            let mut last = 1;
            let limit = 1.0 - tolerance;
            for k in 2..count {
                let a = self.at(*out.last().unwrap());
                let b = self.at(last as f32 * step);
                let c = self.at((k - 1) as f32 * step);
                let d = self.at(k as f32 * step);
                let (v10, v11, v12) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
                let (v20, v21, v22) = (d[0] - c[0], d[1] - c[1], d[2] - c[2]);
                let i1 = 1.0 / (v11 * v11 + v10 * v10 + v12 * v12).sqrt();
                let i2 = 1.0 / (v21 * v21 + v20 * v20 + v22 * v22).sqrt();
                let dot = i2 * v20 * v10 * i1 + i2 * v21 * v11 * i1 + i2 * v22 * v12 * i1;
                if dot < limit {
                    out.push((k - 1) as f32 * step);
                    last = k;
                }
            }
        }
        out.push(1.0);
        let mut extra = 0f32;
        for _ in 0..7 {
            out.push(extra);
            extra += 1.0 / 8.0;
        }
        out.sort_by(f32::total_cmp);
        // BOB's unique compacts in place but never shrinks the list: the old tail values stay
        if let Some(first) = (1..out.len()).find(|&k| out[k] == out[k - 1]) {
            let mut w = first - 1;
            for r in first + 1..out.len() {
                if out[r] != out[w] {
                    w += 1;
                    out[w] = out[r];
                }
            }
        }
        out
    }

    /// The spline BOB builds for a river: world = turn(local) + position, the tangents turned too.
    pub fn of(river: &RiverSpline) -> Self {
        let yaw = river.yaw_degrees * std::f64::consts::PI / 180.0;
        let (c, s) = (yaw.cos() as f32, yaw.sin() as f32);
        let turn = |t: [f64; 3]| -> [f32; 3] {
            let (x, y, z) = (t[0] as f32, t[1] as f32, t[2] as f32);
            if yaw == 0.0 { [x, y, z] } else { [x * c + z * s, y, -x * s + z * c] }
        };
        let world = |p: [f64; 3]| {
            let q = turn(p);
            [q[0] + river.position[0] as f32, q[1] + river.position[1] as f32, q[2] + river.position[2] as f32]
        };
        let control = |w: [f32; 3], t: [f64; 3]| {
            let q = turn(t);
            [w[0] + q[0], w[1] + q[1], w[2] + q[2]]
        };
        let mut spline = Self::default();
        let points = river.points_in_order();
        for pair in points.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let (w0, w3) = (world(a.position), world(b.position));
            spline.add(w0, control(w0, a.tangent_out), control(w3, b.tangent_in), w3);
        }
        spline
    }
}

/// The 32-byte vertices and the index list `FUN_18015e9e0` makes for one river.
pub struct RawMesh {
    vertices: Vec<u8>,
    indices: Vec<usize>,
}

fn encode_normal(v: f32) -> u8 {
    (v * 0.5 * 255.0 + 127.5) as i32 as u8
}

fn encode_unit(v: f32) -> u8 {
    ((v + 1.0) * 127.5) as i32 as u8
}

/// `WARSCAPE::contains` on (x, z): a crossing test in BOB's order.
#[allow(clippy::too_many_arguments)]
fn contains(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> bool {
    let mut r = false;
    if (py <= ay) != (py <= cy) {
        r = px <= (py - ay) * (cx - ax) / (cy - ay) + ax;
    }
    if (py <= by) != (py <= ay) && px <= (py - by) * (ax - bx) / (ay - by) + bx {
        r = !r;
    }
    if (py <= cy) != (py <= by) && px <= (bx - cx) * (py - cy) / (by - cy) + cx {
        r = !r;
    }
    r
}

/// One river's raw mesh; `bounds` = (min x, min z, max x, max z) of the world uv (a battle tile: 0 .. cells · 256).
pub fn build_raw(river: &RiverSpline, bounds: (f32, f32, f32, f32)) -> RawMesh {
    let spline = Spline::of(river);
    let widths: Vec<f32> = river.points_in_order().iter().map(|p| p.width as f32).collect();
    let ts = spline.optimise();
    let n = ts.len() * 5;
    let (mut x, mut z, mut y, mut off, mut t) = (vec![0f32; n], vec![0f32; n], vec![0f32; n], vec![0f32; n], vec![0f32; n]);
    let mut tan = vec![[0f32; 3]; n];
    for (s, &ts_s) in ts.iter().enumerate() {
        let (i, u) = spline.locate(ts_s);
        let uc = u.clamp(0.0, 1.0);
        let (wa, wb) = (widths[i], widths[i + 1]);
        let width = (wb - wa) * uc + wa;
        let p = eval(&spline.segments[i], u);
        let d = deriv(&spline.segments[i], u);
        let l2 = d[2] * d[2] + d[0] * d[0];
        let (mut dx, mut dz) = (d[0], d[2]);
        if l2 > 0.0 {
            let inv = 1.0 / l2.sqrt();
            dx = d[0] * inv;
            dz = inv * d[2];
        }
        let o0 = width * -0.5;
        let span = width * 0.5 - o0;
        for j in 0..5 {
            let v = s * 5 + j;
            off[v] = j as f32 * 0.25 * span + o0;
            x[v] = dz * off[v] + p[0];
            z[v] = -(dx * off[v]) + p[2];
            y[v] = p[1];
            t[v] = ts_s;
            tan[v] = d;
        }
    }
    let half = super::terrain::half_bits;
    let mut pos: Vec<[u16; 4]> = (0..n).map(|v| [half(x[v]), half(y[v]), half(z[v]), 2]).collect();
    let mut idx = vec![];
    for s in 0..ts.len().saturating_sub(1) {
        for j in 0..4 {
            let c = 5 * s + 6 + j;
            idx.extend([c - 1, c - 6, c, c - 6, c - 5, c]);
        }
    }

    // the snap pass, in place, triangle by triangle
    for q in (0..idx.len()).step_by(3) {
        let (ia, ib, ic) = (idx[q], idx[q + 1], idx[q + 2]);
        let hv = |pos: &[[u16; 4]], v: usize, k: usize| f16(pos[v][k]);
        let (ax, az) = (hv(&pos, ia, 0), hv(&pos, ia, 2));
        let (bx, bz) = (hv(&pos, ib, 0), hv(&pos, ib, 2));
        let (cx, cz) = (hv(&pos, ic, 0), hv(&pos, ic, 2));
        for v in 0..n {
            if v == ia || v == ib || v == ic {
                continue;
            }
            let (px, pz) = (hv(&pos, v, 0), hv(&pos, v, 2));
            if !contains(px, pz, ax, az, bx, bz, cx, cz) {
                continue;
            }
            let mut d0 = ((pz - az) * (pz - az) + (px - ax) * (px - ax)).sqrt();
            let mut sel: i32 = 0;
            if f32::MAX <= d0 {
                sel = -1;
                d0 = f32::MAX;
            }
            let d1 = ((pz - bz) * (pz - bz) + (px - bx) * (px - bx)).sqrt();
            let (mut m, mut s17) = (d1, 1);
            if d0 <= d1 {
                m = d0;
                s17 = sel;
            }
            let k = if m <= ((pz - cz) * (pz - cz) + (px - cx) * (px - cx)).sqrt() { s17 } else { 2 };
            let src = match k {
                0 => ia,
                1 => ib,
                _ => ic,
            };
            pos[v] = pos[src];
        }
    }

    // face normals (only those with y != 0 count)
    let h = |v: usize, k: usize| f16(pos[v][k]);
    let mut acc = vec![[0f32; 3]; n];
    for q in (0..idx.len()).step_by(3) {
        let (ia, ib, ic) = (idx[q], idx[q + 1], idx[q + 2]);
        let (xa, ya, za) = (h(ia, 0), h(ia, 1), h(ia, 2));
        let (xb, yb, zb) = (h(ib, 0), h(ib, 1), h(ib, 2));
        let (xc, yc, zc) = (h(ic, 0), h(ic, 1), h(ic, 2));
        let nx = (zb - za) * (yc - ya) - (yb - ya) * (zc - za);
        let nz = (xc - xa) * (yb - ya) - (xb - xa) * (yc - ya);
        let ny = (xb - xa) * (zc - za) - (xc - xa) * (zb - za);
        let l = ny * ny + nx * nx + nz * nz;
        let (mut fx, mut fy, mut fz) = (0f32, 1f32, 0f32);
        if l > 0.0 {
            let r = 1.0 / l.sqrt();
            (fx, fy, fz) = (r * nx, r * ny, r * nz);
        }
        if fy == 0.0 {
            continue;
        }
        for i in [ia, ib, ic] {
            acc[i][0] += fx;
            acc[i][1] += fy;
            acc[i][2] += fz;
        }
    }
    let mut raw = vec![0u8; n * 32];
    let tk = spline.total * 0.1;
    for v in 0..n {
        let o = &mut raw[v * 32..v * 32 + 32];
        for e in 0..4 {
            o[e * 2..e * 2 + 2].copy_from_slice(&pos[v][e].to_le_bytes());
        }
        let put = |o: &mut [u8], at: usize, f: f32| o[at..at + 2].copy_from_slice(&half(f).to_le_bytes());
        put(o, 8, off[v] * 0.1);
        put(o, 10, tk * t[v]);
        put(o, 12, (x[v] - bounds.0) / (bounds.2 - bounds.0));
        put(o, 14, (z[v] - bounds.1) / (bounds.3 - bounds.1));
        let [ax, ay, az] = acc[v];
        let l = ax * ax + ay * ay + az * az;
        let (mut nx, mut ny, mut nz) = (0f32, 1f32, 0f32);
        if l > 0.0 {
            let r = 1.0 / l.sqrt();
            (nx, ny, nz) = (ax * r, ay * r, az * r);
        }
        let [mut tx, mut ty, mut tz] = tan[v];
        let length = (ty * ty + tx * tx + tz * tz).sqrt();
        if length > 0.0 {
            let rt = 1.0 / length;
            ty *= rt;
            tz *= rt;
            tx *= rt;
        }
        o[16..20].copy_from_slice(&[encode_normal(nz), encode_normal(ny), encode_normal(nx), 0xff]);
        o[20..24].copy_from_slice(&[encode_unit(tz), encode_unit(ty), encode_unit(tx), 0xff]);
        let (bx, by, bz) = (ny * tz - nz * ty, nz * tx - nx * tz, nx * ty - ny * tx);
        o[24..28].copy_from_slice(&[encode_unit(bz), encode_unit(by), encode_unit(bx), 0xff]);
        o[28..32].copy_from_slice(&[0xff; 4]);
    }
    let kept: Vec<usize> = idx.chunks_exact(3).filter(|tri| tri.iter().all(|&i| raw[i * 32 + 17] >= 0x82)).flatten().copied().collect();
    RawMesh { vertices: raw, indices: kept }
}

impl RawMesh {
    fn position(&self, i: usize, k: usize) -> f32 {
        f16(u16::from_le_bytes([self.vertices[i * 32 + k * 2], self.vertices[i * 32 + k * 2 + 1]]))
    }

    /// The bounds of the vertices the indices use.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &i in &self.indices {
            for k in 0..3 {
                let f = self.position(i, k);
                lo[k] = lo[k].min(f);
                hi[k] = hi[k].max(f);
            }
        }
        (lo, hi)
    }
}

/// A river part of an RMV2: its 48-byte vertices, indices, bounds and pivot.
pub struct RiverPart {
    vertices: Vec<u8>,
    indices: Vec<u16>,
    bounds: ([f32; 3], [f32; 3]),
    pivot: [f32; 3],
}

/// `FUN_180146460` and the writer: the raw mesh renumbered by first use, x and z over `unit_scale` (battle tiles 2, campaign 1), about
/// the centre of `shared` bounds (a battle tile's rivers share the union of their bounds) or of its own.
pub fn to_part(mesh: &RawMesh, unit_scale: f32, shared: Option<([f32; 3], [f32; 3])>) -> RiverPart {
    let mut remap = std::collections::HashMap::new();
    let mut order = vec![];
    for &i in &mesh.indices {
        remap.entry(i).or_insert_with(|| {
            order.push(i);
            order.len() - 1
        });
    }
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let pos: Vec<[f32; 3]> = order
        .iter()
        .map(|&i| {
            let p = [mesh.position(i, 0), mesh.position(i, 1), mesh.position(i, 2)];
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
            p
        })
        .collect();
    if let Some((l, h)) = shared {
        (lo, hi) = (l, h);
    }
    let pivot: [f32; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) * 0.5);
    let reencode = |b: u8| {
        let t = f32::from(b) * (1.0 / 255.0);
        encode_unit(t + t - 1.0)
    };
    let mut vertices = vec![0u8; order.len() * VERTEX];
    for (v, &src) in order.iter().enumerate() {
        let o = &mut vertices[v * VERTEX..][..VERTEX];
        let r = &mesh.vertices[src * 32..src * 32 + 32];
        for k in 0..3 {
            let p = if k == 1 || unit_scale == 1.0 { pos[v][k] } else { pos[v][k] / unit_scale };
            o[k * 4..k * 4 + 4].copy_from_slice(&(p - pivot[k]).to_le_bytes());
        }
        o[12..16].copy_from_slice(&1f32.to_le_bytes());
        for k in 0..4 {
            let f = f16(u16::from_le_bytes([r[8 + k * 2], r[9 + k * 2]]));
            o[16 + k * 4..20 + k * 4].copy_from_slice(&f.to_le_bytes());
        }
        for g in 0..3 {
            for c in 0..3 {
                o[32 + 4 * g + c] = reencode(r[16 + 4 * g + c]);
            }
        }
    }
    let mut indices = Vec::with_capacity(mesh.indices.len());
    for tri in mesh.indices.chunks_exact(3) {
        indices.extend([remap[&tri[0]] as u16, remap[&tri[2]] as u16, remap[&tri[1]] as u16]);
    }
    RiverPart { vertices, indices, bounds: (lo, hi), pivot }
}

/// The river model: one LOD of the parts (an RMV2 without LODs when there are none).
pub fn model_bytes(parts: &[RiverPart]) -> Vec<u8> {
    if parts.is_empty() {
        return super::terrain::empty_model();
    }
    const MESH_START: usize = 0xA8;
    const SHADER: usize = 0xD8 - MESH_START;
    const MATERIAL: usize = 0xF8 - MESH_START;
    const MATERIAL_LEN: usize = 860;
    let sizes: Vec<usize> = parts.iter().map(|p| MATERIAL + MATERIAL_LEN + p.vertices.len() + p.indices.len() * 2).collect();
    let mut out = vec![0u8; MESH_START + sizes.iter().sum::<usize>()];
    let put = |o: &mut [u8], at: usize, v: u32| o[at..at + 4].copy_from_slice(&v.to_le_bytes());
    out[..4].copy_from_slice(b"RMV2");
    put(&mut out, 4, 8);
    put(&mut out, 8, 1);
    put(&mut out, 0x8C, parts.len() as u32);
    put(&mut out, 0x90, parts.iter().map(|p| p.vertices.len()).sum::<usize>() as u32);
    put(&mut out, 0x94, parts.iter().map(|p| p.indices.len() * 2).sum::<usize>() as u32);
    put(&mut out, 0x98, MESH_START as u32);
    out[0x9C..0xA0].copy_from_slice(&1e6f32.to_le_bytes());
    out[0xA4..0xA8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF]);
    let mut start = MESH_START;
    for (p, size) in parts.iter().zip(&sizes) {
        let s = &mut out[start..start + size];
        let vertex_offset = MATERIAL + MATERIAL_LEN;
        let index_offset = vertex_offset + p.vertices.len();
        s[..2].copy_from_slice(&68u16.to_le_bytes());
        put(s, 4, *size as u32);
        put(s, 8, vertex_offset as u32);
        put(s, 0xC, (p.vertices.len() / VERTEX) as u32);
        put(s, 0x10, index_offset as u32);
        put(s, 0x14, p.indices.len() as u32);
        let b = [p.bounds.0[0], p.bounds.0[1], p.bounds.0[2], p.bounds.1[0], p.bounds.1[1], p.bounds.1[2]];
        for (i, v) in b.iter().enumerate() {
            s[0x18 + i * 4..0x1C + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        s[SHADER..SHADER + 13].copy_from_slice(b"rigid_default");
        s[SHADER + 15] = 0x8D;
        s[SHADER + 24] = 0x9E;
        s[SHADER + 25] = 0xD4;
        // the 860-byte material: vertex format 13, "River", texture folder "/", the pivot, three identity 3 x 4 matrices, -1, -1
        let m = &mut s[MATERIAL..MATERIAL + MATERIAL_LEN];
        m[..2].copy_from_slice(&13u16.to_le_bytes());
        m[2..7].copy_from_slice(b"River");
        m[34] = b'/';
        let mut o = 0x224;
        for k in 0..3 {
            m[o + k * 4..o + k * 4 + 4].copy_from_slice(&p.pivot[k].to_le_bytes());
        }
        o += 12;
        for _ in 0..3 {
            for r in 0..3 {
                let at = o + (r * 4 + r) * 4;
                m[at..at + 4].copy_from_slice(&1f32.to_le_bytes());
            }
            o += 48;
        }
        m[o..o + 4].copy_from_slice(&(-1i32).to_le_bytes());
        m[o + 4..o + 8].copy_from_slice(&(-1i32).to_le_bytes());
        s[vertex_offset..index_offset].copy_from_slice(&p.vertices);
        for (i, v) in p.indices.iter().enumerate() {
            s[index_offset + i * 2..index_offset + i * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }
        start += size;
    }
    out
}

/// BOB's `.wsmodel` (LF, no final newline): `<materials/>` without parts.
pub fn wsmodel_xml(geometry: &str, materials: &[String]) -> String {
    let mut s = format!("<model version=\"1\">\n  <geometry>{geometry}</geometry>\n");
    if materials.is_empty() {
        s += "  <materials/>\n";
    } else {
        s += "  <materials>\n";
        for (i, m) in materials.iter().enumerate() {
            s += &format!("    <material lod_index=\"0\" part_index=\"{i}\">{m}</material>\n");
        }
        s += "  </materials>\n";
    }
    s + "</model>"
}

/// The material a tile's rivers have in the kit's projects (`river_material`).
pub const DEFAULT_MATERIAL: &str = "materials/campaign_water_plane_default.xml.material";

/// A battle tile's river files (`river_mesh.wsmodel(.rigid_model_v2)` and the same as `outfield_river_mesh`): every river a part,
/// sharing the union of their bounds; world uv over the tile (`cells` · 256). `geometry_dir` is the tile's folder in the packs.
pub fn battle_river_files(
    rivers: &[RiverSpline],
    cells: (usize, usize),
    river_material: &str,
    geometry_dir: &str,
) -> Vec<(String, Vec<u8>)> {
    const UNIT_SCALE: f32 = 2.0;
    let bounds = (0.0, 0.0, cells.0 as f32 * 256.0, cells.1 as f32 * 256.0);
    let raws: Vec<RawMesh> = rivers.iter().map(|r| build_raw(r, bounds)).collect();
    let model = if raws.is_empty() {
        super::terrain::empty_model()
    } else {
        let each: Vec<_> = raws.iter().map(RawMesh::bounds).collect();
        let lo = std::array::from_fn(|k| each.iter().map(|b| b.0[k]).fold(f32::MAX, f32::min));
        let hi = std::array::from_fn(|k| each.iter().map(|b| b.1[k]).fold(f32::MIN, f32::max));
        let parts: Vec<RiverPart> = raws.iter().map(|r| to_part(r, UNIT_SCALE, Some((lo, hi)))).collect();
        model_bytes(&parts)
    };
    let materials: Vec<String> =
        rivers.iter().map(|r| if r.material.is_empty() { river_material.to_owned() } else { r.material.clone() }).collect();
    let mut out = vec![];
    for stem in ["outfield_river_mesh", "river_mesh"] {
        out.push((format!("{stem}.wsmodel.rigid_model_v2"), model.clone()));
        out.push((
            format!("{stem}.wsmodel"),
            wsmodel_xml(&format!("{geometry_dir}/{stem}.wsmodel.rigid_model_v2"), &materials).into_bytes(),
        ));
    }
    out
}

/// A river (a part) of a river model as the file holds it.
struct ModelPart<'a> {
    vertices: &'a [u8],
    vertex_start: usize,
    /// Bytes a vertex: [`VERTEX`], 32 in an older model.
    stride: usize,
    indices: Vec<u32>,
    pivot: [f32; 3],
}

impl ModelPart<'_> {
    /// A vertex' position in the files' frame.
    fn position(&self, vertex: &[u8]) -> [f32; 3] {
        std::array::from_fn(|k| f32_at(vertex, k * 4).unwrap_or(0.0) + self.pivot[k])
    }
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..)?.first_chunk().map(|b| u32::from_le_bytes(*b))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    u32_at(b, at).map(f32::from_bits)
}

/// The parts of a river model ([`model_bytes`]): none for a tile without a river, `None` when the file is no such model.
fn model_parts(model: &[u8]) -> Option<Vec<ModelPart<'_>>> {
    if !model.starts_with(b"RMV2") || u32_at(model, 8)? > 1 {
        return None;
    }

    if u32_at(model, 8)? == 0 {
        return Some(vec![]);
    }

    let mut rest = model.get(u32_at(model, 0x98)? as usize..)?;
    let mut parts = vec![];
    for _ in 0..u32_at(model, 0x8C)? {
        let [size, from, count, to, triangles] = [4, 8, 0xC, 0x10, 0x14].map(|at| u32_at(rest, at).map(|v| v as usize));
        let (part, next) = rest.split_at_checked(size?)?;
        let (vertices, count) = (part.get(from?..to?)?, count?);
        let indices: Vec<u32> =
            part.get(to?..)?.as_chunks::<2>().0.iter().take(triangles?).map(|b| u16::from_le_bytes(*b).into()).collect();
        let stride = vertices.len() / count.max(1);
        if (count > 0 && stride < 12) || indices.iter().any(|&i| i as usize >= count) {
            return None;
        }

        // the pivot, in the material behind the 0x50 bytes of the part's header
        let [x, y, z] = [0x274, 0x278, 0x27C].map(|at| f32_at(part, at));
        parts.push(ModelPart {
            vertices,
            vertex_start: model.len() - rest.len() + from?,
            stride: stride.max(1),
            indices,
            pivot: [x?, y?, z?],
        });
        rest = next;
    }

    Some(parts)
}

/// Keep the original vertices and triangles of unedited battle rivers. Fitting a model's centre lines and sampling them
/// again need not give the same geometry, even where the project file is untouched. All the parts share bounds and a
/// pivot. Rebase the coordinates to that pivot, checking that the vertex positions in the tile stay exactly the same.
pub(crate) fn keep_river_parts(original: &[u8], rebuilt: &[u8], keep: &[Option<usize>]) -> Option<Vec<u8>> {
    let old = model_parts(original)?;
    let made = model_parts(rebuilt)?;
    if made.len() != keep.len() || made.is_empty() {
        return None;
    }

    let mut parts = Vec::with_capacity(keep.len());
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for (new, source) in made.iter().zip(keep) {
        let part = match source {
            Some(n) => old.get(*n)?,
            None => new,
        };
        if part.stride != VERTEX || part.indices.is_empty() || !part.vertices.len().is_multiple_of(VERTEX) {
            return None;
        }
        // The bounds use the river's frame, the positions the file's (half the horizontal units).
        for v in part.vertices.chunks_exact(VERTEX) {
            let [x, y, z] = part.position(v);
            for (k, f) in [x * 2.0, y, z * 2.0].into_iter().enumerate() {
                if !f.is_finite() {
                    return None;
                }
                lo[k] = lo[k].min(f);
                hi[k] = hi[k].max(f);
            }
        }
        parts.push(part);
    }

    let pivot = std::array::from_fn(|k| (lo[k] + hi[k]) * 0.5);
    let mut joined = Vec::with_capacity(parts.len());
    for part in parts {
        let mut vertices = part.vertices.to_vec();
        for vertex in vertices.chunks_exact_mut(VERTEX) {
            for (k, p) in part.position(vertex).into_iter().enumerate() {
                let relative = p - pivot[k];
                if relative + pivot[k] != p {
                    return None;
                }
                vertex[k * 4..k * 4 + 4].copy_from_slice(&relative.to_le_bytes());
            }
        }
        let indices = part.indices.iter().map(|&i| i as u16).collect();
        joined.push(RiverPart { vertices, indices, pivot, bounds: (lo, hi) });
    }
    Some(model_bytes(&joined))
}

/// `hf_water_map.compressed_map`: a field of -1000 with the river model (+ pivot, model units = pixels) rasterised in, normalised to
/// its range. None without a river (BOB writes no water map).
pub fn hf_water_map(river_model: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    const NO_WATER: f32 = -1000.0;
    let parts = model_parts(river_model).filter(|parts| !parts.is_empty())?;
    let mut field = vec![NO_WATER; w * h];
    for part in parts {
        let v: Vec<[f32; 3]> = part.vertices.chunks_exact(part.stride).map(|vertex| part.position(vertex)).collect();
        super::terrain::rasterise(&mut field, w, h, &v, part.indices.as_chunks::<3>().0, 1.0);
    }
    let (lo, hi) = field.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let mut px = vec![0u16; w * h];
    if hi > lo {
        let inv = 1.0 / (hi - lo);
        for (p, &v) in px.iter_mut().zip(&field) {
            *p = ((v - lo) * inv * 65535.0) as u16;
        }
    }
    Some(wce_formats::compressed_map::CompressedMap::from_pixels(w as u32, h as u32, (16, 16), [0.0, lo, 0.0, 0.0, hi, 0.0], &px).write())
}

/// Whether a tile's `hf_water_map.compressed_map` holds more water than its river model's: a sample of water with none of the rivers' in
/// or next to it (`resource_han_tools_a`'s ponds; the wells and fields of tiles without a river).
pub fn holds_other_water(water_map: &[u8], river_model: &[u8]) -> bool {
    use wce_formats::compressed_map::CompressedMap;
    let Ok(map) = CompressedMap::parse(water_map) else { return false };
    let (w, h) = (map.width as usize, map.height as usize);
    let Ok(all) = map.pixels() else { return false };
    let rivers = hf_water_map(river_model, w, h).and_then(|m| CompressedMap::parse(&m).ok()?.pixels().ok()).unwrap_or(vec![0; w * h]);
    let near = |v: usize, n: usize| v.saturating_sub(1)..=(v + 1).min(n - 1);
    all.iter().enumerate().any(|(i, &v)| v > 0 && !near(i / w, h).any(|y| near(i % w, w).any(|x| rivers[y * w + x] > 0)))
}

/// How far a curve fitted to a river model's rows may pass from them (the files' units): BOB rounds the positions to half floats.
pub const FIT_TOLERANCE: f32 = 0.25;

/// A battle tile's rivers read back from its river model (`river_mesh.wsmodel.rigid_model_v2`, [`model_bytes`]), per part (a river)
/// its rows of five vertices across in order along, in the files' frame (the model's positions plus the part's pivot: x and z the
/// river's over `unit_scale`, as [`to_part`] wrote them; the rows of the tile's height map): the centre vertex, the width from the
/// rows' offsets across (exact where the snap pass moved a vertex), `along` the row's share of the river's length. Rows missing a
/// vertex (their triangles dropped) are left out; flow, alpha and foam are not in the model (TEd's defaults). `None` when one of the
/// rivers does not read: an older vertex (one test tile) has no distance along.
pub fn model_rows(model: &[u8], unit_scale: f32) -> Option<Vec<Vec<RiverRow>>> {
    model_parts(model)?.iter().map(|part| part_rows(part, unit_scale)).collect()
}

fn part_rows(part: &ModelPart, unit_scale: f32) -> Option<Vec<RiverRow>> {
    if part.stride != VERTEX {
        return None;
    }

    // per distance along (x 0.1, the river's units): the vertices' positions and offsets across (x 0.1)
    let mut by_along: std::collections::BTreeMap<u32, Vec<([f32; 3], f32)>> = std::collections::BTreeMap::new();
    let mut total = 0f32;
    for vertex in part.vertices.chunks_exact(VERTEX) {
        let (position, across, along) = (part.position(vertex), f32_at(vertex, 16)?, f32_at(vertex, 20)?);
        if !position.iter().chain([&across, &along]).all(|v| v.is_finite()) {
            return None;
        }

        total = total.max(along);
        by_along.entry(along.to_bits()).or_default().push((position, across));
    }

    let mut rows: Vec<RiverRow> = by_along
        .into_iter()
        .filter_map(|(along, mut row)| {
            row.sort_by(|a, b| a.1.total_cmp(&b.1));
            row.dedup_by(|a, b| a.1 == b.1);
            (row.len() == 5).then(|| RiverRow {
                centre: row[2].0,
                along: if total > 0.0 { f32::from_bits(along) / total } else { 0.0 },
                width: (row[4].1 - row[0].1) * 10.0 / unit_scale,
                flow: 1.0,
                alpha: 1.0,
                foam: DEFAULT_FOAM,
                marked: false,
            })
        })
        .collect();
    rows.sort_by(|a, b| a.along.total_cmp(&b.along));
    (rows.len() >= 2).then_some(rows)
}

/// The project's rivers (its `river_spline<n>.xml`: per `SPLINE` the Bézier points `POINT0` .. `POINT3` in the files' frame,
/// `attila::river::river_splines`) as the river entities BOB builds from (the river's frame: x, z and the width times `unit_scale`; the
/// heights as they are).
pub fn splines_of(rivers: &[Vec<RiverSegment>], unit_scale: f32) -> Vec<RiverSpline> {
    let scene = |p: [f32; 3]| [f64::from(p[0] * unit_scale), f64::from(p[1]), f64::from(p[2] * unit_scale)];
    let less = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    rivers
        .iter()
        .filter(|segments| !segments.is_empty())
        .map(|segments| {
            let mut points = vec![];
            for k in 0..=segments.len() {
                let (position, tangent_out, width) = match segments.get(k) {
                    Some(s) => (scene(s.points[0]), less(scene(s.points[1]), scene(s.points[0])), s.width[0]),
                    None => (scene(segments[k - 1].points[3]), [0.0; 3], segments[k - 1].width[1]),
                };
                let tangent_in = if k == 0 { [0.0; 3] } else { less(scene(segments[k - 1].points[2]), scene(segments[k - 1].points[3])) };
                points.push(RiverPoint { position, tangent_in, tangent_out, width: f64::from(width * unit_scale) });
            }

            RiverSpline { position: [0.0; 3], yaw_degrees: 0.0, reverse: false, material: String::new(), points }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renumbered_river_keeps_its_geometry_after_the_shared_pivot_moves() {
        let river = |z: f64| RiverSpline {
            position: [0.0; 3],
            yaw_degrees: 0.0,
            reverse: false,
            material: String::new(),
            points: [32.0, 224.0]
                .map(|x| RiverPoint { position: [x, -2.0, z], tangent_in: [0.0; 3], tangent_out: [0.0; 3], width: 20.0 })
                .to_vec(),
        };
        let model = |a, b| battle_river_files(&[river(a), river(b)], (1, 1), "m", "d").remove(0).1;
        let old = model(40.0, 120.0);
        let made = model(124.0, 216.0);
        let joined = keep_river_parts(&old, &made, &[Some(1), None]).unwrap();
        let kept = model_parts(&joined).unwrap();
        let previous = model_parts(&old).unwrap();
        let fresh = model_parts(&made).unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].pivot, kept[1].pivot);
        assert_ne!(kept[0].pivot, previous[1].pivot);
        for (a, b) in [(&kept[0], &previous[1]), (&kept[1], &fresh[1])] {
            assert_eq!(a.indices, b.indices);
            assert_eq!(a.vertices.len(), b.vertices.len());
            assert!(!a.vertices.is_empty());
            for (v, w) in a.vertices.chunks_exact(VERTEX).zip(b.vertices.chunks_exact(VERTEX)) {
                assert_eq!(a.position(v), b.position(w));
                assert_eq!(v[12..], w[12..]);
            }
        }
        assert!(keep_river_parts(&old, &made, &[Some(2), None]).is_none());
        assert!(keep_river_parts(&old, &made, &[Some(1)]).is_none());
    }

    #[test]
    fn river_sampling_skips_repeated_endpoints() {
        // At the start the first interval already ends at zero. At the other end the three nonzero fractions
        // add to just under one in both of BOB's searches. The widths change at the repeated points.
        let points = [(0.0, 9.0), (0.0, 10.0), (2.0, 10.0), (34.0, 10.0), (83.0, 10.0), (83.0, 11.0)].map(|(x, width)| RiverPoint {
            position: [x, -2.0, 32.0],
            tangent_in: [0.0; 3],
            tangent_out: [0.0; 3],
            width,
        });
        let river = RiverSpline { position: [0.0; 3], yaw_degrees: 0.0, reverse: false, material: String::new(), points: points.to_vec() };
        let spline = Spline::of(&river);
        assert_eq!(spline.locate(0.0), (1, 0.0));
        assert_eq!(spline.locate(1.0), (3, 1.0));
        assert_eq!(spline.at(0.0), [0.0, -2.0, 32.0]);
        assert_eq!(spline.at(1.0), [83.0, -2.0, 32.0]);
        let files = battle_river_files(&[river], (1, 1), "m", "d");
        let model = &files.iter().find(|(n, _)| n == "river_mesh.wsmodel.rigid_model_v2").unwrap().1;
        let rows = model_rows(model, 2.0).expect("the rebuilt river is readable");
        assert_eq!(rows.len(), 1);
        assert!(rows[0].iter().all(|r| (r.width - 5.0).abs() < 0.01));
    }

    /// A curving river of width 52 across a 2 x 2 tile, through BOB's model and back: the rows' centres and widths, then the fitted
    /// splines' curve within a unit of the original's at the original's samples.
    #[test]
    fn river_model_rows_fit_back_to_the_spline() {
        let point = |x: f64, z: f64, t: [f64; 3]| RiverPoint {
            position: [x, -2.5, z],
            tangent_in: [-t[0], 0.0, -t[2]],
            tangent_out: t,
            width: 52.0,
        };
        let river = RiverSpline {
            position: [0.0; 3],
            yaw_degrees: 0.0,
            reverse: false,
            material: String::new(),
            points: vec![
                point(0.0, 384.0, [60.0, 0.0, 0.0]),
                point(256.0, 300.0, [80.0, 0.0, -20.0]),
                point(512.0, 384.0, [60.0, 0.0, 0.0]),
            ],
        };
        let files = battle_river_files(std::slice::from_ref(&river), (2, 2), "m", "d");
        let model = &files.iter().find(|(n, _)| n == "river_mesh.wsmodel.rigid_model_v2").unwrap().1;
        let rows = model_rows(model, 2.0).expect("reads");
        assert_eq!(rows.len(), 1);
        assert!(rows[0].len() >= 10, "{} rows", rows[0].len());
        for r in &rows[0] {
            assert!((r.width - 26.0).abs() < 0.05, "width {}", r.width);
        }

        let segments = crate::attila::river::fit_splines_within(&rows[0], FIT_TOLERANCE);
        let back = splines_of(&[segments], 2.0);
        assert_eq!(back.len(), 1);
        assert!((back[0].points[0].width - 52.0).abs() < 0.1);
        let (a, b) = (Spline::of(&river), Spline::of(&back[0]));
        // Distances to the fitted curve: its nearest of 2000 samples (the parameters drift along). The rows (BOB's samples, river units)
        // within the fit's tolerance and the half-floats' step; the original curve between them within 4 units, 8 % of the width: BOB keeps
        // few rows on a gentle bend (13 over 512 units here) and the fit places a row by its share of the length, so between rows the
        // curve is only near the original (3.35 units at worst here, whatever the tolerance; the rows' across direction, unused, could
        // pin the tangents).
        let fitted: Vec<[f32; 3]> = (0..=2000).map(|k| b.at(k as f32 / 2000.0)).collect();
        let off = |p: [f32; 3]| fitted.iter().map(|q| (p[0] - q[0]).hypot(p[2] - q[2])).fold(f32::MAX, f32::min);
        for r in &rows[0] {
            let p = [r.centre[0] * 2.0, r.centre[1], r.centre[2] * 2.0];
            assert!(off(p) < 0.8, "row {p:?} is {} from the fitted curve", off(p));
        }
        for k in 0..=40 {
            let p = a.at(k as f32 / 40.0);
            assert!(off(p) < 4.0, "sample {k}: {p:?} is {} from the fitted curve", off(p));
        }
    }
}
