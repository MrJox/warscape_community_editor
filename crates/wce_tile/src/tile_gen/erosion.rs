//! Erosion of a height grid (docs/plans/tile_generator.md, "Natural tiles rework"): what makes generated ground look worn by weather
//! rather than drawn by a noise.
//!
//! - [`hydraulic`]: water droplets dropped at random run downhill with some inertia, picking up ground where they speed up and laying
//!   it down where they slow or the ground rises: gullies down the sides, soft feet, fans and flat floors in the hollows.
//! - [`thermal`]: ground steeper than a talus angle slides to its lower neighbours, so no slope stays steeper than loose ground holds.
//!
//! [`hydraulic`]'s settings are for ground spanning about 1 over a grid of a few hundred cells: deeper ground (heights in cells, say)
//! lets a hollow's drop grow the droplets' capacity until they dig it without end. [`thermal`] takes the heights in cells (a cell's
//! height over its width: a slope of 1 is 45 degrees). A weight per cell (0 to 1) scales what each does there: 0 leaves the cell as
//! it was (the tile's edges, its water). Deterministic: the same seed gives the same ground.

use super::noise::Rng;

/// A droplet run's settings (the common ones of particle erosion; the defaults suit a grid of about a metre or a few a cell).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hydraulic {
    /// Droplets per cell of the grid.
    pub droplets: f64,
    /// Steps a droplet lives at most.
    pub lifetime: usize,
    /// How much a droplet keeps its way (0: straight down the slope, 1: never turns).
    pub inertia: f64,
    /// How much ground a droplet carries per unit of its speed, water and drop.
    pub capacity: f64,
    pub min_capacity: f64,
    /// Shares of the difference to its capacity it lays down or picks up a step.
    pub deposit: f64,
    pub erode: f64,
    /// The share of its water it loses a step.
    pub evaporate: f64,
    pub gravity: f64,
    /// The radius (cells) it picks ground up over.
    pub radius: usize,
}

impl Default for Hydraulic {
    fn default() -> Self {
        Self {
            droplets: 1.0,
            lifetime: 40,
            inertia: 0.05,
            capacity: 4.0,
            min_capacity: 0.01,
            deposit: 0.3,
            erode: 0.3,
            evaporate: 0.02,
            gravity: 4.0,
            radius: 3,
        }
    }
}

/// The height and the slope (x, z) at a place of the grid (bilinear over its cell).
fn sample(h: &[f64], w: usize, x: f64, z: f64) -> (f64, f64, f64) {
    let (i, j) = (x as usize, z as usize);
    let (u, v) = (x - i as f64, z - j as f64);
    let at = |i: usize, j: usize| h[j * w + i];
    let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
    let gx = (b - a) * (1.0 - v) + (d - c) * v;
    let gz = (c - a) * (1.0 - u) + (d - b) * u;
    let height = a * (1.0 - u) * (1.0 - v) + b * u * (1.0 - v) + c * (1.0 - u) * v + d * u * v;
    (height, gx, gz)
}

/// Runs droplets over a `w` x `d` grid of heights `h` (cells), each cell's change scaled by `weight`.
pub fn hydraulic(h: &mut [f64], w: usize, d: usize, weight: &[f64], s: &Hydraulic, seed: u64) {
    if w < 3 || d < 3 || h.len() != w * d || weight.len() != w * d {
        return;
    }

    // The brush a droplet picks ground up with: the cells within its radius, nearer ones more.
    let r = s.radius.max(1) as isize;
    let mut brush = vec![];
    for dz in -r..=r {
        for dx in -r..=r {
            let dist = ((dx * dx + dz * dz) as f64).sqrt();
            if dist < r as f64 {
                brush.push((dx, dz, r as f64 - dist));
            }
        }
    }
    let total = brush.iter().map(|b| b.2).sum::<f64>();
    for b in &mut brush {
        b.2 /= total;
    }

    let mut rng = Rng::new(seed);
    let count = (s.droplets.max(0.0) * (w * d) as f64) as usize;
    let (maxx, maxz) = ((w - 2) as f64, (d - 2) as f64);
    for _ in 0..count {
        let (mut x, mut z) = (rng.unit() * maxx, rng.unit() * maxz);
        if weight[z as usize * w + x as usize] <= 0.0 {
            continue;
        }

        let (mut dx, mut dz, mut speed, mut water, mut sediment) = (0.0, 0.0, 1.0, 1.0, 0.0);
        for _ in 0..s.lifetime {
            let (ci, cj) = (x as usize, z as usize);
            let (u, v) = (x - ci as f64, z - cj as f64);
            let (height, gx, gz) = sample(h, w, x, z);
            dx = dx * s.inertia - gx * (1.0 - s.inertia);
            dz = dz * s.inertia - gz * (1.0 - s.inertia);
            let len = dx.hypot(dz);
            if len < 1e-9 {
                break;
            }

            dx /= len;
            dz /= len;
            let (nx, nz) = (x + dx, z + dz);
            if nx < 0.0 || nz < 0.0 || nx >= maxx || nz >= maxz {
                break;
            }

            let drop = sample(h, w, nx, nz).0 - height;
            let capacity = (-drop * speed * water * s.capacity).max(s.min_capacity);
            if sediment > capacity || drop > 0.0 {
                // Laid down over the four corners of its cell: into a rise, as much as fills it.
                let amount = if drop > 0.0 { drop.min(sediment) } else { (sediment - capacity) * s.deposit };
                sediment -= amount;
                for (k, share) in [
                    (cj * w + ci, (1.0 - u) * (1.0 - v)),
                    (cj * w + ci + 1, u * (1.0 - v)),
                    ((cj + 1) * w + ci, (1.0 - u) * v),
                    ((cj + 1) * w + ci + 1, u * v),
                ] {
                    h[k] += amount * share * weight[k];
                }
            } else {
                // Picked up over the brush, never more than the drop (no pits dug).
                let amount = ((capacity - sediment) * s.erode).min(-drop);
                for &(bx, bz, bw) in &brush {
                    let (i, j) = (ci as isize + bx, cj as isize + bz);
                    if i < 0 || j < 0 || i >= w as isize || j >= d as isize {
                        continue;
                    }

                    let k = j as usize * w + i as usize;
                    let take = amount * bw * weight[k];
                    h[k] -= take;
                    sediment += take;
                }
            }

            speed = (speed * speed + drop * s.gravity).max(0.0).sqrt();
            water *= 1.0 - s.evaporate;
            x = nx;
            z = nz;
        }

        // What it still carries when it dries up or stops is laid where it is.
        let (ci, cj) = (x as usize, z as usize);
        let (u, v) = (x - ci as f64, z - cj as f64);
        for (k, share) in [
            (cj * w + ci, (1.0 - u) * (1.0 - v)),
            (cj * w + ci + 1, u * (1.0 - v)),
            ((cj + 1) * w + ci, (1.0 - u) * v),
            ((cj + 1) * w + ci + 1, u * v),
        ] {
            h[k] += sediment * share * weight[k];
        }
    }
}

/// Lets ground steeper than `talus` (a slope, height over width) slide to its lower neighbours, `iterations` times, each cell's change
/// scaled by `weight`.
pub fn thermal(h: &mut [f64], w: usize, d: usize, weight: &[f64], talus: f64, iterations: usize) {
    if w < 3 || d < 3 || h.len() != w * d || weight.len() != w * d {
        return;
    }

    let steps: [(isize, isize, f64); 8] = [
        (1, 0, 1.0),
        (-1, 0, 1.0),
        (0, 1, 1.0),
        (0, -1, 1.0),
        (1, 1, std::f64::consts::SQRT_2),
        (-1, 1, std::f64::consts::SQRT_2),
        (1, -1, std::f64::consts::SQRT_2),
        (-1, -1, std::f64::consts::SQRT_2),
    ];
    let mut moved = vec![0.0; w * d];
    for _ in 0..iterations {
        moved.iter_mut().for_each(|m| *m = 0.0);
        for j in 1..d - 1 {
            for i in 1..w - 1 {
                let k = j * w + i;
                let wt = weight[k];
                if wt <= 0.0 {
                    continue;
                }

                // The excess over the talus to each lower neighbour; half of the greatest is shared out by the excesses.
                let mut excess = [0.0; 8];
                let (mut sum, mut most) = (0.0, 0.0f64);
                for (n, &(di, dj, dist)) in steps.iter().enumerate() {
                    let o = (j as isize + dj) as usize * w + (i as isize + di) as usize;
                    let e = h[k] - h[o] - talus * dist;
                    if e > 0.0 {
                        excess[n] = e;
                        sum += e;
                        most = most.max(e);
                    }
                }

                if sum <= 0.0 {
                    continue;
                }

                let amount = most * 0.5 * wt;
                moved[k] -= amount;
                for (n, &(di, dj, _)) in steps.iter().enumerate() {
                    if excess[n] > 0.0 {
                        let o = (j as isize + dj) as usize * w + (i as isize + di) as usize;
                        moved[o] += amount * excess[n] / sum;
                    }
                }
            }
        }

        for (a, m) in h.iter_mut().zip(&moved) {
            *a += m;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cone 40 cells across, 20 high.
    fn cone(n: usize) -> Vec<f64> {
        let c = n as f64 * 0.5;
        (0..n * n)
            .map(|k| {
                let (i, j) = ((k % n) as f64, (k / n) as f64);
                (20.0 - (i - c).hypot(j - c)).max(0.0)
            })
            .collect()
    }

    #[test]
    fn droplets_cut_into_the_sides_and_keep_the_ground_where_weight_is_0() {
        let n = 48;
        let mut h = cone(n);
        let before = h.clone();
        let weight = (0..n * n).map(|k| if k % n < 8 { 0.0 } else { 1.0 }).collect::<Vec<_>>();
        hydraulic(&mut h, n, n, &weight, &Hydraulic { droplets: 4.0, ..Hydraulic::default() }, 7);
        let changed = h.iter().zip(&before).filter(|(a, b)| (*a - *b).abs() > 1e-3).count();
        assert!(changed > n * n / 4, "{changed}");
        assert!((0..n * n).filter(|k| k % n < 8).all(|k| h[k] == before[k]), "weight 0 kept");
        // The ground taken and laid stays about the same.
        let (s0, s1) = (before.iter().sum::<f64>(), h.iter().sum::<f64>());
        assert!((s1 - s0).abs() < s0 * 0.05, "{s0} -> {s1}");
        // The same seed, the same ground.
        let mut again = cone(n);
        hydraulic(&mut again, n, n, &weight, &Hydraulic { droplets: 4.0, ..Hydraulic::default() }, 7);
        assert_eq!(h, again);
    }

    #[test]
    fn the_talus_pass_lowers_steep_slopes_towards_its_angle() {
        let n = 32;
        // A step 10 high.
        let mut h = (0..n * n).map(|k| if k % n < 16 { 10.0 } else { 0.0 }).collect::<Vec<_>>();
        let weight = vec![1.0; n * n];
        let steepest = |h: &[f64]| (1..n).map(|i| (h[16 * n + i - 1] - h[16 * n + i]).abs()).fold(0.0, f64::max);
        assert!(steepest(&h) > 9.0);
        thermal(&mut h, n, n, &weight, 0.7, 200);
        assert!(steepest(&h) < 1.0, "{}", steepest(&h));
    }
}
