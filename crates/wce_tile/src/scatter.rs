//! What the generated detail (the biomes' areas, the waters' shores) is scattered with (docs/plans/shore_biomes.md, step 1): numbers of a
//! grid cell (a hash: a place keeps what it has when something elsewhere changes), a smooth noise over the ground, a small random
//! sequence, and the polygon helpers they measure with.

/// Four numbers in [0, 1) of a grid cell and a seed (a hash: the same cell gives the same numbers).
#[must_use]
pub fn cell_numbers(seed: u64, i: i64, j: i64) -> [f32; 4] {
    let mut h = seed ^ (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (j as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    let mut out = [0.0; 4];
    for v in &mut out {
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^= h >> 33;
        h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        h ^= h >> 33;
        *v = (h >> 40) as f32 / (1u64 << 24) as f32;
    }

    out
}

/// A smooth noise in [0, 1) over the ground, its features about `size` metres across (value noise: a lattice of the seed's numbers,
/// smoothly interpolated).
#[must_use]
pub fn noise(seed: u64, x: f32, z: f32, size: f32) -> f32 {
    let (u, v) = (x / size, z / size);
    let (i, j) = (u.floor() as i64, v.floor() as i64);
    let (fu, fv) = (u - u.floor(), v - v.floor());
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let at = |di: i64, dj: i64| cell_numbers(seed ^ 0x5bd1_e995, i + di, j + dj)[0];
    let (a, b) = (at(0, 0) + (at(1, 0) - at(0, 0)) * s(fu), at(0, 1) + (at(1, 1) - at(0, 1)) * s(fu));
    a + (b - a) * s(fv)
}

/// A small random sequence (xorshift, seeded through splitmix), as the ground coverage's.
pub struct Random(u64);

impl Random {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        Self((z ^ (z >> 31)) | 1)
    }

    /// The next number, in [0, 1).
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Whether a point is inside a polygon (x, z; closed implicitly; even-odd).
#[must_use]
pub fn inside(poly: &[(f32, f32)], x: f32, z: f32) -> bool {
    let mut is = false;
    let mut j = poly.len().wrapping_sub(1);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.1 > z) != (b.1 > z) && x < (b.0 - a.0) * (z - a.1) / (b.1 - a.1) + a.0 {
            is = !is;
        }

        j = i;
    }

    is
}

/// Metres from a point to a polygon's boundary.
#[must_use]
pub fn boundary_distance(poly: &[(f32, f32)], x: f32, z: f32) -> f32 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let (dx, dz) = (b.0 - a.0, b.1 - a.1);
            let l2 = (dx * dx + dz * dz).max(1e-12);
            let t = (((x - a.0) * dx + (z - a.1) * dz) / l2).clamp(0.0, 1.0);
            (x - (a.0 + dx * t)).hypot(z - (a.1 + dz * t))
        })
        .fold(f32::INFINITY, f32::min)
}

/// How far a point is from a segment.
#[must_use]
pub fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dz * dz;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dz)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_keeps_its_numbers_and_the_noise_is_smooth() {
        assert_eq!(cell_numbers(7, 3, -4), cell_numbers(7, 3, -4));
        assert_ne!(cell_numbers(7, 3, -4), cell_numbers(8, 3, -4));
        assert!(cell_numbers(1, 2, 3).iter().all(|v| (0.0..1.0).contains(v)));
        let (a, b) = (noise(5, 10.0, 10.0, 8.0), noise(5, 10.1, 10.0, 8.0));
        assert!((a - b).abs() < 0.05, "{a} {b}");
    }

    #[test]
    fn polygons_measure() {
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        assert!(inside(&square, 5.0, 5.0) && !inside(&square, 15.0, 5.0));
        assert!((boundary_distance(&square, 5.0, 2.0) - 2.0).abs() < 1e-6);
        assert!((segment_distance([5.0, 3.0], [0.0, 0.0], [10.0, 0.0]) - 3.0).abs() < 1e-6);
        assert!((segment_distance([-3.0, 4.0], [0.0, 0.0], [0.0, 0.0]) - 5.0).abs() < 1e-6);
    }
}
