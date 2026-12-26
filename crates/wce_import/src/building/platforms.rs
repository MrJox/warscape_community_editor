//! The platforms soldiers walk on: the triangles of the `platform` meshes, joined to polygons that are flat and convex.
//!
//! As BOB joins them: each triangle not used yet starts a polygon, which takes the first neighbour that keeps it flat and strictly convex
//! (seen from above), over and over. How often they come out the same: docs/re/bob_assets.md, "What is not as BOB has it".

use std::collections::HashMap;

use wce_formats::building_logic::Platform;

use super::parts::Item;
use crate::geometry::{cross, dot, minus, point, unit};

/// Cosine of the angle two triangles of one platform may differ by: a tenth of a degree.
const FLAT: f64 = 0.999_998_477;

/// The least sine of a corner.
const CONVEX: f64 = 1e-4;

/// A corner from above: the sine of its turn, positive where the polygon bulges.
fn turn(p: [f32; 3], q: [f32; 3], r: [f32; 3]) -> f64 {
    let d = |a: [f32; 3], b: [f32; 3]| [f64::from(b[0] - a[0]), f64::from(b[2] - a[2])];
    let (e, f) = (d(p, q), d(q, r));
    -(e[0] * f[1] - e[1] * f[0]) / (e[0].hypot(e[1]) * f[0].hypot(f[1]) + 1e-30)
}

/// The platforms of the meshes, and how many triangles looked down and were turned over.
pub fn platforms(items: &[&Item<'_>]) -> (Vec<Platform>, usize) {
    let mut points: Vec<[f32; 3]> = vec![];
    let mut known: HashMap<[i64; 3], usize> = HashMap::new();
    let mut triangles: Vec<(usize, [usize; 3], [f32; 3])> = vec![];
    let mut turned = 0;
    for (owner, item) in items.iter().enumerate() {
        let Some(mesh) = item.mesh() else { continue };
        for face in &mesh.faces {
            let mut corners = face.map(|v| point(&item.place, mesh.positions[v as usize]));
            let mut normal = unit(cross(minus(corners[1], corners[0]), minus(corners[2], corners[0])));
            if normal == [0.0; 3] {
                continue;
            }

            if normal[1] < 0.0 {
                corners.swap(1, 2);
                normal = normal.map(|v| -v);
                turned += 1;
            }

            let ids = corners.map(|p| {
                *known.entry(p.map(|v| (f64::from(v) * 1e3).round() as i64)).or_insert_with(|| {
                    points.push(p);
                    points.len() - 1
                })
            });
            if ids[0] != ids[1] && ids[1] != ids[2] && ids[2] != ids[0] {
                triangles.push((owner, ids, normal));
            }
        }
    }

    let mut edges: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, (_, t, _)) in triangles.iter().enumerate() {
        (0..3).for_each(|j| edges.entry((t[j], t[(j + 1) % 3])).or_default().push(i));
    }

    let convex = |p: &[usize]| {
        let at = |i: usize| points[p[i % p.len()]];
        (0..p.len()).all(|i| turn(at(i), at(i + 1), at(i + 2)) > CONVEX)
    };
    let mut used = vec![false; triangles.len()];
    let mut out = vec![];
    for i in 0..triangles.len() {
        if used[i] {
            continue;
        }

        used[i] = true;
        let (owner, first, normal) = triangles[i];
        let mut polygon = first.to_vec();
        let mut edge = 0;
        while edge < polygon.len() {
            let (p, q) = (polygon[edge], polygon[(edge + 1) % polygon.len()]);
            let joined = edges.get(&(q, p)).into_iter().flatten().find_map(|&o| {
                let (other, t, n) = triangles[o];
                if used[o] || other != owner || f64::from(dot(normal, n)) < FLAT {
                    return None;
                }

                let new = t.into_iter().find(|&v| v != p && v != q)?;
                if polygon.contains(&new) {
                    return None;
                }

                let mut larger = polygon.clone();
                if edge + 1 < larger.len() {
                    larger.insert(edge + 1, new);
                } else {
                    larger.pop();
                    larger.splice(0..0, [p, new]);
                }

                convex(&larger).then_some((o, larger))
            });
            if let Some((o, larger)) = joined {
                used[o] = true;
                polygon = larger;
                edge = 0;
            } else {
                edge += 1;
            }
        }

        out.push(Platform {
            normal,
            points: polygon.iter().map(|&v| points[v]).collect(),
            is_ground: u8::from(items[owner].role.starts_with("platform_ground")),
            ..Platform::default()
        });
    }

    (out, turned)
}

/// The platform under a point: the highest one not above it, if there is one. None is -1.
pub fn under(platforms: &[Platform], p: [f32; 3]) -> i32 {
    // As high as a line may lie below its platform.
    const SLACK: f32 = 0.5;
    let mut best: Option<(f32, usize)> = None;
    for (i, platform) in platforms.iter().enumerate() {
        let n = platform.points.len();
        let at = |k: usize| platform.points[k % n];
        let inside = (0..n).all(|k| {
            let (a, b) = (at(k), at(k + 1));
            (b[0] - a[0]) * (p[2] - a[2]) - (b[2] - a[2]) * (p[0] - a[0]) <= 1e-3
        });
        if !inside || platform.normal[1].abs() < 1e-6 {
            continue;
        }

        let (o, m) = (at(0), platform.normal);
        let height = o[1] - (m[0] * (p[0] - o[0]) + m[2] * (p[2] - o[2])) / m[1];
        if height <= p[1] + SLACK && best.is_none_or(|(h, _)| height > h) {
            best = Some((height, i));
        }
    }

    best.map_or(-1, |(_, i)| i as i32)
}
