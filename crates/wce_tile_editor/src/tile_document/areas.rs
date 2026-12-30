//! The shapes of the polygons' and lines' areas (`Overlay::surface`): the fill of an outline less its holes, and its edges as soft ribbons.
//! They are flat (x, z): the renderer paints them on whatever surface it shows there, so no height is looked up, and neither a stroke on
//! the ground nor a moved building touches them.

use wce_foundation::math::Float3;
use wce_scene::render_scene::{Overlay, SurfaceShape};

use super::Tile;

/// The edges' ribbon half width (metres).
pub(crate) const EDGE_HALF: f32 = 0.3;

/// The colours of [`edge_strip`]: the ribbon's middle (it fades to nothing at its sides), and the line along it and the corners.
#[derive(Clone, Copy, Debug)]
pub struct EdgeColours {
    pub middle: u32,
    pub line: u32,
}

/// How much wider a corner's disc is than the ribbon (its radius over the ribbon's half width).
const CORNER_SCALE: f32 = 1.5;

/// A polygon's area less its holes, in `rgba`.
pub(crate) fn fill(points: &[Float3], holes: &[Vec<Float3>], rgba: u32, o: &mut Overlay) {
    let flat = |ps: &[Float3]| ps.iter().map(|p| [p.x, p.z]).collect::<Vec<_>>();
    let outline = bridge_holes(&flat(points), &holes.iter().map(|h| flat(h)).collect::<Vec<_>>());
    o.surface.extend(ear_clip(&outline).into_iter().map(|[a, b, c]| SurfaceShape::Fill { corners: [a, b, c, c], rgba }));
}

/// A polyline's edges as a soft ribbon `half` metres to each side, with a line along its middle.
///
/// Nothing in it is painted twice (overlapping, the blending made joins and corners darker): with `corners`, each point is a disc in
/// `colours.line` (a little wider than the ribbon, as large as its shorter edge leaves room for) and each edge's ribbon runs from disc to
/// disc; without (a curve's samples), the ribbon is one strip, mitred at its points.
pub fn edge_strip(points: &[Float3], closed: bool, corners: bool, half: f32, colours: EdgeColours, o: &mut Overlay) {
    let mut pts = points.iter().map(|p| [p.x, p.z]).collect::<Vec<_>>();
    pts.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-4);
    let n = pts.len();
    if n < 2 {
        return;
    }

    let closed = closed && n > 2;
    let segments = if closed { n } else { n - 1 };
    let len = |s: usize| {
        let (a, b) = (pts[s], pts[(s + 1) % n]);
        (b[0] - a[0]).hypot(b[1] - a[1])
    };
    let normal = |s: usize| {
        let (a, b) = (pts[s], pts[(s + 1) % n]);
        let l = len(s).max(1e-9);
        [-(b[1] - a[1]) / l, (b[0] - a[0]) / l]
    };
    let EdgeColours { middle, line } = colours;

    // The edges before and after a point.
    let around = |i: usize| {
        let before = if i > 0 {
            Some(i - 1)
        } else if closed {
            Some(n - 1)
        } else {
            None
        };
        (before, (i < n - 1 || closed).then_some(i))
    };

    if corners {
        // Each point's disc: as wide as asked, but no more than half its shorter edge (two discs never meet).
        let radius = |i: usize| {
            let (before, after) = around(i);
            let room = before.into_iter().chain(after).map(len).fold(f32::MAX, f32::min) * 0.5;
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
            let ends = [[a[0] + d[0] * ra, a[1] + d[1] * ra], [b[0] - d[0] * rb, b[1] - d[1] * rb]];
            o.surface.push(SurfaceShape::Ribbon { ends, across: [normal(s); 2], half, middle, line });
        }

        o.surface.extend(pts.iter().enumerate().map(|(i, &centre)| SurfaceShape::Disc { centre, radius: radius(i), rgba: line }));
        return;
    }

    // One strip, cut at each point halfway between its two edges' normals.
    let across = |i: usize| match around(i) {
        (Some(a), Some(b)) => {
            let (a, b) = (normal(a), normal(b));
            let (x, z) = (a[0] + b[0], a[1] + b[1]);
            let l = x.hypot(z);
            if l < 1e-4 { b } else { [x / l, z / l] }
        }
        (Some(s), None) | (None, Some(s)) => normal(s),
        (None, None) => [0.0, 0.0],
    };
    for s in 0..segments {
        let e = (s + 1) % n;
        o.surface.push(SurfaceShape::Ribbon { ends: [pts[s], pts[e]], across: [across(s), across(e)], half, middle, line });
    }
}

fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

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

/// Triangles of a simple polygon (either winding) by ear clipping. A self-crossing polygon stops where no ear is left: what was cut so far
/// is returned.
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
    /// A polygon's points where their handles are: on the ground, whatever heights the file has for them.
    pub fn polygon_display_points(&self, elem: usize) -> Vec<Float3> {
        self.polygon_world_points(elem).into_iter().map(|p| Float3::new(p.x, self.terrain_height(p.x, p.z), p.z)).collect()
    }
}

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
    fn an_edge_is_painted_once_along_its_whole_length() {
        let points = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].map(|[x, z]| Float3::new(x, 5.0, z));
        let colours = EdgeColours { middle: 1, line: 2 };
        let ribbon = |s: &SurfaceShape| match *s {
            SurfaceShape::Ribbon { ends: [a, b], across, .. } => Some((a, b, across)),
            _ => None,
        };

        // With corners: four edges from disc to disc, four discs, together the outline's length.
        let mut o = Overlay::default();
        edge_strip(&points, true, true, 0.3, colours, &mut o);
        let edges: f32 = o.surface.iter().filter_map(ribbon).map(|(a, b, _)| (b[0] - a[0]).hypot(b[1] - a[1])).sum();
        let discs = o.surface.iter().filter_map(|s| if let SurfaceShape::Disc { radius, .. } = s { Some(2.0 * radius) } else { None });
        let discs = discs.collect::<Vec<_>>();
        assert_eq!((o.surface.len(), discs.len()), (8, 4));
        assert!((edges + discs.iter().sum::<f32>() - 40.0).abs() < 1e-3);

        // Without: each stretch starts where the last ended, cut the same way (the painting gives the seam to one of the two).
        let mut o = Overlay::default();
        edge_strip(&points, true, false, 0.3, colours, &mut o);
        let edges = o.surface.iter().filter_map(ribbon).collect::<Vec<_>>();
        assert_eq!(edges.len(), 4);
        for k in 0..4 {
            let (a, b) = (edges[k], edges[(k + 1) % 4]);
            assert_eq!((a.1, a.2[1]), (b.0, b.2[0]));
        }

        assert!(o.lines.is_empty() && o.triangles.is_empty(), "nothing of it is in the air");
    }
}
