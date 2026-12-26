//! The generators' noise (docs/plans/tile_generator.md): value noise and its fractal sums by a seed, shared by the tile generator's
//! stages, the river tile generator (`river_tile_gen`) and the road router (`road_route`). Moved here from `river_tile_gen` unchanged:
//! the same seeds give the same numbers.

/// A number from -1 to 1 of a seed and a grid corner.
#[must_use]
pub fn corner(seed: u64, i: i64, j: i64) -> f64 {
    let mut z = seed ^ (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (j as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 52) as f64 - 1.0
}

/// Smooth value noise, -1 to 1, of cells `size` across.
fn value_noise(seed: u64, x: f64, z: f64, size: f64) -> f64 {
    let (u, v) = (x / size, z / size);
    let (i, j) = (u.floor() as i64, v.floor() as i64);
    let (fu, fv) = (u - u.floor(), v - v.floor());
    let s = |t: f64| t * t * (3.0 - 2.0 * t);
    let (su, sv) = (s(fu), s(fv));
    let a = corner(seed, i, j) + (corner(seed, i + 1, j) - corner(seed, i, j)) * su;
    let b = corner(seed, i, j + 1) + (corner(seed, i + 1, j + 1) - corner(seed, i, j + 1)) * su;
    a + (b - a) * sv
}

/// Fractal noise: four octaves, each half the size and half the weight of the last; about -1 to 1.
#[must_use]
pub fn fbm(seed: u64, x: f64, z: f64, size: f64) -> f64 {
    let (mut sum, mut weight, mut total, mut s) = (0.0, 1.0, 0.0, size);
    for k in 0..4u64 {
        sum += value_noise(seed.wrapping_add(k.wrapping_mul(0x51_7cc1_b727_220a)), x, z, s) * weight;
        total += weight;
        weight *= 0.5;
        s *= 0.5;
    }

    sum / total
}

/// Fractal noise of `octaves` octaves, each half the size and `gain` times the weight of the last; about -1 to 1.
#[must_use]
pub fn fbm_octaves(seed: u64, x: f64, z: f64, size: f64, octaves: u32, gain: f64) -> f64 {
    let (mut sum, mut weight, mut total, mut s) = (0.0, 1.0, 0.0, size);
    for k in 0..u64::from(octaves.max(1)) {
        sum += value_noise(seed.wrapping_add(k.wrapping_mul(0x51_7cc1_b727_220a)), x, z, s) * weight;
        total += weight;
        weight *= gain;
        s *= 0.5;
    }

    sum / total
}

/// Ridged fractal noise: sharp crests where a noise crosses 0, rounded valleys between; 0 to 1. Each octave is weighted by the crest
/// under it, so the fine ridges run on the big ones' crests and the valleys stay smooth.
#[must_use]
pub fn ridged(seed: u64, x: f64, z: f64, size: f64, octaves: u32) -> f64 {
    let (mut sum, mut weight, mut total, mut s, mut prev) = (0.0, 1.0, 0.0, size, 1.0);
    for k in 0..u64::from(octaves.max(1)) {
        let n = 1.0 - value_noise(seed.wrapping_add(k.wrapping_mul(0x2545_f491_4f6c_dd1d)), x, z, s).abs();
        let n = n * n;
        sum += n * weight * prev;
        total += weight;
        prev = n;
        weight *= 0.5;
        s *= 0.5;
    }

    (sum / total).clamp(0.0, 1.0)
}

/// Fractal noise read at a place pushed aside by two other fractal noises (domain warping): `warp` is how far, as a share of `size`.
/// Hills lose the grid's regularity: they bend, stretch into ridges and run into one another.
#[must_use]
pub fn warped_fbm(seed: u64, x: f64, z: f64, size: f64, warp: f64) -> f64 {
    if warp <= 0.0 {
        return fbm(seed, x, z, size);
    }

    let qx = fbm(seed ^ WARP_X_SALT, x, z, size * 0.8);
    let qz = fbm(seed ^ WARP_Z_SALT, x, z, size * 0.8);
    fbm(seed, x + qx * warp * size, z + qz * warp * size, size)
}

const WARP_X_SALT: u64 = 0x3a7b_0000_0000_0011;
const WARP_Z_SALT: u64 = 0x3a7b_0000_0000_0012;

/// A small seeded random source (splitmix64): the stages' draws (a value in a range, a pick).
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From 0 to 1 (1 left out).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A value from a range (from, to).
    pub fn range(&mut self, r: (f64, f64)) -> f64 {
        r.0 + (r.1 - r.0) * self.unit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warping_bends_the_noise_and_none_leaves_it() {
        assert_eq!(warped_fbm(7, 30.0, 40.0, 200.0, 0.0), fbm(7, 30.0, 40.0, 200.0));
        let differs =
            (0..20).any(|i| (warped_fbm(7, f64::from(i) * 13.0, 5.0, 200.0, 0.4) - fbm(7, f64::from(i) * 13.0, 5.0, 200.0)).abs() > 0.01);
        assert!(differs);
        let mut r = Rng::new(3);
        let v = (0..100).map(|_| r.range((10.0, 30.0))).collect::<Vec<_>>();
        assert!(v.iter().all(|v| (10.0..30.0).contains(v)));
        assert_eq!(Rng::new(3).unit(), Rng::new(3).unit());
    }
}
