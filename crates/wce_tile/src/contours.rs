//! Contour lines (docs/tools/tile/view_ground_and_minimap.md, *Contour lines*): the heights' lines every `interval` metres, by marching
//! squares over a grid of samples, as segments in the caller's coordinates; every `major_every`-th level is a major one (drawn stronger,
//! labelled).

/// The segments of one level.
#[derive(Clone, Debug, Default)]
pub struct Contour {
    /// Its height (metres).
    pub level: f64,

    /// Every `major_every`-th level from 0.
    pub major: bool,

    /// Its pieces, each from one point to the other (x, z).
    pub segments: Vec<[[f32; 2]; 2]>,
}

/// The contour lines of `w` x `h` samples (`at(x, y)`: the height in metres), every `interval` metres, a level whose index is a multiple of
/// `major_every` (0: none) major; the samples taken every `stride` (1: each), the cells' corners mapped to the caller's coordinates by
/// `to_xz`. A saddle cell (diagonal corners above, the others below) is resolved by its centre's height. Levels by height, low first.
pub fn contours(
    w: u32,
    h: u32,
    at: impl Fn(u32, u32) -> f64,
    to_xz: impl Fn(f64, f64) -> [f32; 2],
    interval: f64,
    major_every: u32,
    stride: u32,
) -> Vec<Contour> {
    if w < 2 || h < 2 || interval <= 0.0 {
        return vec![];
    }

    let stride = stride.max(1);
    let xs: Vec<u32> = (0..w).step_by(stride as usize).chain((!(w - 1).is_multiple_of(stride)).then_some(w - 1)).collect();
    let ys: Vec<u32> = (0..h).step_by(stride as usize).chain((!(h - 1).is_multiple_of(stride)).then_some(h - 1)).collect();
    let grid: Vec<f64> = ys.iter().flat_map(|&y| xs.iter().map(move |&x| (x, y))).map(|(x, y)| at(x, y)).collect();
    let (nx, ny) = (xs.len(), ys.len());
    let v = |i: usize, j: usize| grid[j * nx + i];

    let mut levels: std::collections::BTreeMap<i64, Vec<[[f32; 2]; 2]>> = std::collections::BTreeMap::new();
    for j in 0..ny - 1 {
        for i in 0..nx - 1 {
            // The corners: 0 (i, j), 1 (i + 1, j), 2 (i + 1, j + 1), 3 (i, j + 1).
            let c = [v(i, j), v(i + 1, j), v(i + 1, j + 1), v(i, j + 1)];
            let p = [
                (f64::from(xs[i]), f64::from(ys[j])),
                (f64::from(xs[i + 1]), f64::from(ys[j])),
                (f64::from(xs[i + 1]), f64::from(ys[j + 1])),
                (f64::from(xs[i]), f64::from(ys[j + 1])),
            ];
            let lo = c.iter().copied().fold(f64::MAX, f64::min);
            let hi = c.iter().copied().fold(f64::MIN, f64::max);
            let (k0, k1) = ((lo / interval).ceil() as i64, (hi / interval).floor() as i64);
            for k in k0..=k1 {
                let level = k as f64 * interval;

                // A corner exactly on the level counts as above, so that a flat cell at a level draws nothing.
                let above = c.map(|h| h >= level);
                let n = above.iter().filter(|&&a| a).count();
                if n == 0 || n == 4 {
                    continue;
                }

                // Where the level crosses an edge (a, b).
                let cross = |a: usize, b: usize| {
                    let t = ((level - c[a]) / (c[b] - c[a])).clamp(0.0, 1.0);
                    to_xz(p[a].0 + (p[b].0 - p[a].0) * t, p[a].1 + (p[b].1 - p[a].1) * t)
                };
                let edges: Vec<(usize, usize)> = (0..4).filter(|&e| above[e] != above[(e + 1) % 4]).map(|e| (e, (e + 1) % 4)).collect();
                let out = levels.entry(k).or_default();
                if edges.len() == 2 {
                    out.push([cross(edges[0].0, edges[0].1), cross(edges[1].0, edges[1].1)]);
                } else {
                    // A saddle: the centre decides which pairs of edges join.
                    let centre = c.iter().sum::<f64>() / 4.0;
                    let joined = (centre >= level) == above[0];
                    let (a, b, d, e) = if joined { (0, 1, 2, 3) } else { (0, 3, 1, 2) };
                    out.push([cross(edges[a].0, edges[a].1), cross(edges[b].0, edges[b].1)]);
                    out.push([cross(edges[d].0, edges[d].1), cross(edges[e].0, edges[e].1)]);
                }
            }
        }
    }

    levels
        .into_iter()
        .map(|(k, segments)| Contour {
            level: k as f64 * interval,
            major: major_every > 0 && k.rem_euclid(i64::from(major_every)) == 0,
            segments,
        })
        .collect()
}

/// Where to label a level: a segment's middle, the next at least `spacing` from every one before it (the caller's units).
pub fn label_points(c: &Contour, spacing: f32) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = vec![];
    for [a, b] in &c.segments {
        let m = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        if out.iter().all(|p| (p[0] - m[0]).hypot(p[1] - m[1]) >= spacing) {
            out.push(m);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cone_s_contours_are_circles_at_their_heights() {
        // A cone 40 m high at (50.37, 50.61) (off the samples, so that none is exactly on a level), falling 1 m a sample.
        let (cx, cy) = (50.37f32, 50.61f32);
        let at = |x: u32, y: u32| (40.0 - (f64::from(x) - f64::from(cx)).hypot(f64::from(y) - f64::from(cy))).max(0.0);
        let lines = contours(101, 101, at, |x, y| [x as f32, y as f32], 5.0, 5, 1);
        let levels: Vec<f64> = lines.iter().map(|c| c.level).collect();
        // Not 0: the plain around is at it (a sample on a level counts as above it), so it has no line; nor 40: no sample reaches the tip.
        assert_eq!(levels, vec![5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0]);
        for c in lines.iter().filter(|c| c.level > 0.0 && c.level < 40.0) {
            let r = 40.0 - c.level;
            for [a, b] in &c.segments {
                for p in [a, b] {
                    let d = f64::from(p[0] - cx).hypot(f64::from(p[1] - cy));
                    assert!((d - r).abs() < 0.4, "level {}: a point {d} from the top, not {r}", c.level);
                }
            }

            // Closed: every end meets another's.
            let ends: Vec<[f32; 2]> = c.segments.iter().flat_map(|s| [s[0], s[1]]).collect();
            for e in &ends {
                let meets = ends.iter().filter(|o| (o[0] - e[0]).hypot(o[1] - e[1]) < 1e-4).count();
                assert_eq!(meets, 2, "level {} open at {e:?}", c.level);
            }
        }

        let majors: Vec<f64> = lines.iter().filter(|c| c.major).map(|c| c.level).collect();
        assert!(majors.iter().all(|l| l % 25.0 == 0.0) && majors.contains(&25.0));

        // Coarser samples: the same circles, roughly.
        let coarse = contours(101, 101, at, |x, y| [x as f32, y as f32], 5.0, 5, 4);
        let c20 = coarse.iter().find(|c| c.level == 20.0).unwrap();
        assert!(c20.segments.iter().all(|[a, _]| (f64::from(a[0] - cx).hypot(f64::from(a[1] - cy)) - 20.0).abs() < 1.5));
        assert!(!label_points(c20, 15.0).is_empty() && label_points(c20, 15.0).len() < c20.segments.len());
    }
}
