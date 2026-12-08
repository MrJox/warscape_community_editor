//! The walkway platforms of a warped piece: carved where the ground drops, cut into strips, welded and merged, wound as the game winds them.

use super::*;

/// A strip of a platform: its index among the new platforms, the x range it covers before the warp, and its outline on the ground (x,
/// z) before the warp.
pub(super) struct Strip {
    index: usize,
    x: (f32, f32),
    ground: Vec<[f32; 2]>,
}

/// Platforms less the boxes the steps replace (`drops`: their x ranges; `zy`: the cross-section, z then y; none: all of it), as the
/// pieces of each platform outside them (x before the range, after it, and within it the z on either side of the box). A platform wholly
/// outside every box is kept as it is. Per platform, its pieces.
pub(super) fn carve_platforms(old: &[Platform], drops: &[(f32, f32)], zy: Option<((f32, f32), (f32, f32))>) -> Vec<Vec<Platform>> {
    let ((z0, z1), (y0, y1)) = zy.unwrap_or(((f32::MIN, f32::MAX), (f32::MIN, f32::MAX)));
    let mut out = vec![];
    for p in old {
        let mut pieces = vec![outline(p.vertices())];
        for &(a, b) in drops {
            let mut next = vec![];
            for poly in pieces {
                let ys = poly.iter().fold((f32::MAX, f32::MIN), |(lo, hi), q| (lo.min(q[1]), hi.max(q[1])));
                if poly.iter().all(|q| q[0] <= a) || poly.iter().all(|q| q[0] >= b) || ys.1 < y0 || ys.0 > y1 {
                    next.push(poly);
                    continue;
                }

                let mid = half_plane(&half_plane(&poly, 0, a, false), 0, b, true);
                next.extend([
                    half_plane(&poly, 0, a, true),
                    half_plane(&poly, 0, b, false),
                    half_plane(&mid, 2, z0, true),
                    half_plane(&mid, 2, z1, false),
                ]);
            }

            pieces = next.into_iter().filter(|q| q.len() >= 3 && area_xz(q) > 1e-4).collect();
        }

        out.push(
            pieces
                .into_iter()
                .map(|poly| {
                    let mut q = p.clone();
                    set_outline(q.vertices_mut(), poly);
                    q
                })
                .collect(),
        );
    }

    out
}

/// A polygon cut by the plane `axis` = `at`, the side below it (`below`) or above it kept (Sutherland-Hodgman).
pub(super) fn half_plane(poly: &[[f32; 3]], axis: usize, at: f32, below: bool) -> Vec<[f32; 3]> {
    let inside = |q: &[f32; 3]| if below { q[axis] <= at } else { q[axis] >= at };
    let mut out = vec![];
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if inside(&a) {
            out.push(a);
        }

        if inside(&a) != inside(&b) {
            let t = (at - a[axis]) / (b[axis] - a[axis]);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]);
        }
    }

    out
}

/// A polygon's area on the ground (x, z).
pub(super) fn area_xz(poly: &[[f32; 3]]) -> f32 {
    (0..poly.len())
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            a[0] * b[2] - b[0] * a[2]
        })
        .sum::<f32>()
        .abs()
        / 2.0
}

/// Platforms (each given as its pieces) cut along x and warped, the strips whose middle `keep` refuses left out; per original platform,
/// the strips of all its pieces (indices from `offset`).
pub(super) fn platform_strips(
    old: &[Vec<Platform>],
    warp: &dyn Warp,
    cuts: &Cuts,
    keep: &dyn Fn([f32; 3]) -> bool,
    offset: usize,
    notes: &mut LogicNotes,
) -> (Vec<Platform>, Vec<Vec<Strip>>) {
    let mut new = vec![];
    let mut strips = vec![];
    for group in old {
        let mut mine = vec![];
        for p in group {
            let points = outline(p.vertices());
            let normal = p3(p.normal());
            let planes = warp.clip_planes();
            let mut slabs = slice_along_x(&points, cuts);
            if slabs.is_empty() {
                slabs = vec![points.clone()];
            }

            let faces = warp.corner_faces();
            let slabs = slabs.into_iter().map(|s| clip_to(&s, &planes, true)).filter(|s| s.len() >= 3).collect::<Vec<_>>();

            for s in slabs {
                let n = s.len() as f32;
                let mid = s.iter().fold([0.0; 3], |m, q| [m[0] + q[0] / n, m[1] + q[1] / n, m[2] + q[2] / n]);
                if !keep(mid) {
                    continue;
                }

                let x = s.iter().fold((f32::MAX, f32::MIN), |(lo, hi), q| (lo.min(q[0]), hi.max(q[0])));
                let w = on_face_grid(&s, &s.iter().map(|&q| warp.point(q)).collect::<Vec<_>>(), &faces);
                let mut nn = normalised(newell(&w));
                if nn[0] * normal[0] + nn[1] * normal[1] + nn[2] * normal[2] < 0.0 {
                    nn = [-nn[0], -nn[1], -nn[2]];
                }

                let mut q = p.clone();
                set_outline(q.vertices_mut(), w);
                q.set_normal(point3(nn));
                mine.push(Strip { index: offset + new.len(), x, ground: s.iter().map(|q| [q[0], q[2]]).collect() });
                new.push(q);
            }
        }

        strips.push(mine);
    }

    notes.platforms.0 += old.len();
    notes.platforms.1 += new.len();
    (new, strips)
}

/// The spacing of a corner face's points along it, from the corner (`on_face_grid`).
pub(super) const FACE_GRID: f32 = 0.5;

/// A platform's warped points (`w`, from the source's `s`) with those on a corner's faces on one grid along the face, measured from the
/// corner: each slid along the face to the nearest multiple of `FACE_GRID`, and a point at every multiple along an edge that runs on
/// the face. Both pieces of a corner, whose faces are the same line, then have the same points on it, and their platforms share edges
/// across it (user 2026-11-05: the base's slanted platform edges crossed each face at points of its own, and a grid of depths across
/// each arm drifted apart where the arms meet the bisector at different angles; the corner's two sides shared no edge).
pub(super) fn on_face_grid(s: &[[f32; 3]], w: &[[f32; 3]], faces: &[CornerFace]) -> Vec<[f32; 3]> {
    let mut src = s.to_vec();
    let mut out = w.to_vec();
    for f in faces {
        let [a, b, c] = f.plane;
        // On the face: in the source, on its plane; or warped onto it (the warp puts the points near a face on it, `NEAR_FACE`).
        let on_line = |q: [f32; 3]| ((q[0] - f.at[0]) * f.dir[1] - (q[2] - f.at[1]) * f.dir[0]).abs() < 1e-3;
        let on_src = |p: [f32; 3]| (a * p[0] + b * p[2] - c).abs() < 1e-3;
        let along = |q: [f32; 3]| (q[0] - f.at[0]) * f.dir[0] + (q[2] - f.at[1]) * f.dir[1];
        let snap = |t: f32| (t / FACE_GRID).round() * FACE_GRID;
        let put = |t: f32, y: f32| [f.at[0] + f.dir[0] * t, y, f.at[1] + f.dir[1] * t];
        let (mut ns, mut nw) = (vec![], vec![]);
        for i in 0..out.len() {
            let j = (i + 1) % out.len();
            if !(on_src(src[i]) || on_line(out[i])) {
                ns.push(src[i]);
                nw.push(out[i]);
                continue;
            }

            let (tp, tq) = (snap(along(out[i])), snap(along(out[j])));
            ns.push(src[i]);
            nw.push(put(tp, out[i][1]));
            if on_src(src[j]) || on_line(out[j]) {
                let n = ((tq - tp) / FACE_GRID).round() as i32;
                for k in 1..n.abs() {
                    let t = tp + FACE_GRID * (k * n.signum()) as f32;
                    let u = ((t - tp) / (tq - tp)).clamp(0.0, 1.0);
                    ns.push(src[i]);
                    nw.push(put(t, out[i][1] + (out[j][1] - out[i][1]) * u));
                }
            }
        }

        // Points made one by the snap.
        let mut keep_s = vec![];
        let mut keep_w: Vec<[f32; 3]> = vec![];
        for (p, q) in ns.into_iter().zip(nw) {
            if keep_w.last() != Some(&q) {
                keep_s.push(p);
                keep_w.push(q);
            }
        }

        if keep_w.len() > 1 && keep_w.first() == keep_w.last() {
            keep_w.pop();
            keep_s.pop();
        }

        src = keep_s;
        out = keep_w;
    }

    out
}

/// The depth (z) grid of a firing line's end at a corner's face (`place_lines`).
const LINE_DEPTH_GRID: f32 = 0.01;

/// Firing lines cut where the platforms are (a line along the wall, the length of the piece, would be a chord of a curve: off the
/// walkway; user 2026-11-04), moved and turned, each part on the strip of its platform that is under it; those whose middle `keep`
/// refuses, or whose platform kept no strip, left out.
pub(super) fn place_lines(
    old: &[EFLine],
    warp: &dyn Warp,
    cuts: &Cuts,
    strips: &[Vec<Strip>],
    keep: &dyn Fn([f32; 3]) -> bool,
    notes: &mut LogicNotes,
) -> Vec<EFLine> {
    let mut parts = vec![];
    for l in old {
        let (s, e) = (p3(l.start()), p3(l.end()));
        let bounds = cuts.bounds(s[0].min(e[0]), s[0].max(e[0]));
        if bounds.len() <= 2 || (e[0] - s[0]).abs() < 1e-4 {
            parts.push(l.clone());
            continue;
        }

        // In the line's own order, start to end.
        let xs: Vec<f32> = if s[0] <= e[0] { bounds } else { bounds.into_iter().rev().collect() };
        let at = |x: f32| {
            let t = (x - s[0]) / (e[0] - s[0]);
            [x, s[1] + (e[1] - s[1]) * t, s[2] + (e[2] - s[2]) * t]
        };
        for w in xs.windows(2) {
            if (w[1] - w[0]).abs() < 0.05 {
                continue;
            }

            let mut q = l.clone();
            q.set_start(point3(at(w[0])));
            q.set_end(point3(at(w[1])));
            parts.push(q);
        }
    }

    // Each part cut to the piece's faces (a corner's mitre, an attached end): a part kept by its middle reached past the bisector over
    // the other side's walkway, and units sent there stuck at the corner's inner side (user 2026-11-05).
    let planes = warp.clip_planes();
    let parts = parts
        .into_iter()
        .filter_map(|mut l| {
            let (mut s, mut e) = (p3(l.start()), p3(l.end()));
            for &[a, b, c] in &planes {
                let (fs, fe) = (a * s[0] + b * s[2] - c, a * e[0] + b * e[2] - c);
                if fs > 1e-4 && fe > 1e-4 {
                    return None;
                }

                if fs > 1e-4 || fe > 1e-4 {
                    let t = fs / (fs - fe);
                    let m = [s[0] + (e[0] - s[0]) * t, s[1] + (e[1] - s[1]) * t, s[2] + (e[2] - s[2]) * t];
                    if fs > 1e-4 { s = m } else { e = m }
                }
            }

            if (e[0] - s[0]).hypot(e[2] - s[2]) < 0.05 {
                return None;
            }

            // An end on a corner's face, or near it (the warp puts it on the face), at a depth on a grid of `LINE_DEPTH_GRID`: the base's
            // lines are not quite level across the wall (7.49996 at one end of `barbarian_fort_straight`'s, 7.49918 at the other), and a
            // corner's two pieces clip theirs from opposite ends of the base, so they met the face 0.8 mm apart.
            for q in [&mut s, &mut e] {
                if planes.iter().any(|&[a, b, c]| a.abs() > 1e-6 && ((a * q[0] + b * q[2] - c) / a).abs() < crate::pieces::NEAR_FACE as f32)
                {
                    q[2] = (q[2] / LINE_DEPTH_GRID).round() * LINE_DEPTH_GRID;
                }
            }

            l.set_start(point3(s));
            l.set_end(point3(e));
            Some(l)
        })
        .collect::<Vec<_>>();

    let mut out = vec![];
    for l in &parts {
        let (s, e) = (p3(l.start()), p3(l.end()));
        let mid = [(s[0] + e[0]) / 2.0, (s[1] + e[1]) / 2.0, (s[2] + e[2]) / 2.0];
        if !keep(mid) {
            continue;
        }

        let parent = *l.platform_id() as usize;
        let Some(mine) = strips.get(parent).filter(|m| !m.is_empty()) else {
            notes.orphan_lines += 1;
            continue;
        };

        // The strip under it (a carved platform has several over the same x: its sides of a step), else one over its x.
        let inside = mine
            .iter()
            .find(|s| in_ring(&s.ground, [mid[0], mid[2]]))
            .or_else(|| mine.iter().find(|s| s.x.0 - 1e-3 <= mid[0] && mid[0] <= s.x.1 + 1e-3));
        let strip = inside.unwrap_or_else(|| {
            notes.orphan_lines += 1;
            mine.iter().min_by(|a, b| gap(a, mid[0]).total_cmp(&gap(b, mid[0]))).expect("not empty")
        });

        let a = warp.yaw(mid);
        let mut q = l.clone();
        q.set_start(point3(warp.point(s)));
        q.set_end(point3(warp.point(e)));
        let dir = p3(l.direction());
        let t = turn([dir[0], dir[2]], a);
        q.set_direction(point3([t[0], dir[1], t[1]]));
        q.set_platform_id(strip.index as u32);
        out.push(q);
    }

    out
}

/// If a point (x, z) is inside a ring, its edges included.
pub(super) fn in_ring(ring: &[[f32; 2]], p: [f32; 2]) -> bool {
    let mut inside = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let len2 = dx * dx + dz * dz;
        let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / len2).clamp(0.0, 1.0) } else { 0.0 };
        if (a[0] + dx * t - p[0]).hypot(a[1] + dz * t - p[1]) < 1e-3 {
            return true;
        }

        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + dx * (p[1] - a[1]) / dz {
            inside = !inside;
        }
    }

    inside
}

pub(super) fn gap(s: &Strip, x: f32) -> f32 {
    (s.x.0 - x).max(x - s.x.1).max(0.0)
}

/// A 3D outline with points along its edges, warped; closed when it has more than two points.
pub(super) fn warp_outline(o: &mut Outline3d, warp: &dyn Warp, step: f32, planes: &[[f32; 3]]) {
    let points = outline(o);
    let closed = points.len() > 2;
    let points = clip_to(&points, planes, closed);
    // A closed outline the corner's faces cut away whole (what is left, the cut's line) is none: kept, it was a line along the mitre
    // written as an outline.
    if closed && points.len() < 3 {
        set_outline(o, std::iter::empty());
        return;
    }

    let faces = warp.joint_lines();
    let warped = subdivide(&points, closed, step).into_iter().map(|(p, _)| warp.point(p)).collect::<Vec<_>>();
    let warped = face_edges_on_grid(&warped, closed, &faces).into_iter().map(|(p, _)| p).collect::<Vec<_>>();
    set_outline(o, clean_xz(&warped, closed, &faces));
}

/// A footprint ring (its corners' `vertex`: x, and z as y) with points along its edges, warped; an added point takes the type of the
/// point that starts its edge.
pub(super) fn warp_footprint(ring: &mut Vec<FootprintCorner>, warp: &dyn Warp, step: f32, planes: &[[f32; 3]]) {
    let old = std::mem::take(ring);
    let points = old
        .iter()
        .map(|v| {
            let p = p2(v.vertex());
            [p[0], 0.0, p[1]]
        })
        .collect::<Vec<_>>();
    let was_closed = points.len() > 2;
    let points = clip_to(&points, planes, was_closed);
    // A ring the corner's faces cut away whole is none (left, the cut's line became a ring of points along the mitre: 279 in
    // gondorianfieldcity's export, 2026-12-08).
    if was_closed && points.len() < 3 {
        ring.clear();
        return;
    }

    let closed = points.len() > 2;
    let faces = warp.joint_lines();
    let warped = subdivide(&points, closed, step).into_iter().map(|(p, from)| (warp.point(p), from)).collect::<Vec<_>>();
    let warped = face_edges_on_grid(&warped.iter().map(|w| w.0).collect::<Vec<_>>(), closed, &faces)
        .into_iter()
        .map(|(p, i)| (p, warped[i].1))
        .collect::<Vec<_>>();
    // Made clean as the outlines are; each kept point keeps the type of the corner it came from.
    let kept = clean_xz(&warped.iter().map(|w| w.0).collect::<Vec<_>>(), closed, &faces);
    *ring = kept
        .into_iter()
        .map(|q| {
            let from = warped.iter().find(|w| w.0 == q).map_or(0, |w| w.1);
            let mut v = old.get(from).or(old.first()).cloned().unwrap_or_default();
            v.set_vertex(point2(q[0], q[2]));
            v
        })
        .collect();
}

/// A warped outline's or ring's edges along a corner's face (`faces`, in the piece's frame) with the same points from both pieces of the
/// corner: the edge's ends kept (both pieces have them), its own points between them dropped, and a point at every multiple of
/// `FACE_GRID` from the corner put between, none within `SHORTEST_SIDE` of an end. Each piece subdivides the edge by its own step, and
/// the two sets of points fell a few centimetres apart on one line (8 cm on gondorianfieldcity's tight corners). Each point with the
/// index of the point it comes from (an added one, its edge's start).
pub(super) fn face_edges_on_grid(w: &[[f32; 3]], closed: bool, faces: &[CornerFace]) -> Vec<([f32; 3], usize)> {
    let n = w.len();
    let face_of = |q: [f32; 3]| faces.iter().position(|f| ((q[0] - f.at[0]) * f.dir[1] - (q[2] - f.at[1]) * f.dir[0]).abs() < 1e-3);
    let on: Vec<Option<usize>> = w.iter().map(|&q| face_of(q)).collect();
    let same = |i: usize, j: usize| on[i].is_some() && on[i] == on[j];
    let prev = |i: usize| {
        if i > 0 {
            Some(i - 1)
        } else if closed {
            Some(n - 1)
        } else {
            None
        }
    };
    let next = |i: usize| {
        if i + 1 < n {
            Some(i + 1)
        } else if closed {
            Some(0)
        } else {
            None
        }
    };
    // A point between two others on its face is the edge's own: dropped.
    let kept: Vec<usize> = (0..n).filter(|&i| !(prev(i).is_some_and(|p| same(p, i)) && next(i).is_some_and(|q| same(i, q)))).collect();
    if n < 2 || faces.is_empty() || kept.len() < 2 {
        return w.iter().copied().zip(0..).collect();
    }

    let mut out = vec![];
    let edges = if closed { kept.len() } else { kept.len() - 1 };
    for e in 0..kept.len() {
        let a = kept[e];
        out.push((w[a], a));
        if e >= edges {
            continue;
        }

        let b = kept[(e + 1) % kept.len()];
        if !same(a, b) {
            continue;
        }

        let f = &faces[on[a].expect("on a face")];
        let along = |q: [f32; 3]| (q[0] - f.at[0]) * f.dir[0] + (q[2] - f.at[1]) * f.dir[1];
        let (ta, tb) = (along(w[a]), along(w[b]));
        if (tb - ta).abs() < 1e-6 {
            continue;
        }

        let (lo, hi) = (ta.min(tb) + SHORTEST_SIDE, ta.max(tb) - SHORTEST_SIDE);
        let mut grid: Vec<f32> = ((lo / FACE_GRID).ceil() as i32..=(hi / FACE_GRID).floor() as i32).map(|k| k as f32 * FACE_GRID).collect();
        if tb < ta {
            grid.reverse();
        }

        for t in grid {
            let u = (t - ta) / (tb - ta);
            out.push(([f.at[0] + f.dir[0] * t, w[a][1] + (w[b][1] - w[a][1]) * u, f.at[1] + f.dir[1] * t], a));
        }
    }

    out
}

/// Sides shorter than this (units, seen from above) are one point: the game's ground triangulation merges points within 0.1 (2026-12-08:
/// generated pieces' outlines with such sides, spikes and crossings, and a battle crashing in that triangulation).
const SHORTEST_SIDE: f32 = 0.1;

/// A bent outline (closed) or line made clean seen from above (x, z; heights kept): points within 0.01 of the one before dropped, a
/// side under `SHORTEST_SIDE` made one point, spikes (a side going straight back over the one before, within half a degree) taken out,
/// and where two sides of a closed outline cross, the loop between them cut off at the crossing, the larger part kept. Repeated until
/// none is left. A line keeps its two ends; a closed outline with no area (under 0.01 square units) is none (empty). Of two points made
/// one, a point on a corner's face (`faces`, in the piece's frame) is the one kept: the neighbour piece has the same point there, and
/// the other would stay a few centimetres from it (8 cm on gondorianfieldcity).
pub(super) fn clean_xz(points: &[[f32; 3]], closed: bool, faces: &[CornerFace]) -> Vec<[f32; 3]> {
    let mut p = points.to_vec();
    let on_face = |q: [f32; 3]| faces.iter().any(|f| ((q[0] - f.at[0]) * f.dir[1] - (q[2] - f.at[1]) * f.dir[0]).abs() < 1e-3);
    let xz = |a: [f32; 3]| [f64::from(a[0]), f64::from(a[2])];
    let dist = |a: [f32; 3], b: [f32; 3]| (f64::from(a[0]) - f64::from(b[0])).hypot(f64::from(a[2]) - f64::from(b[2]));
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let area = |r: &[[f32; 3]]| {
        (0..r.len())
            .map(|i| {
                let (a, b) = (xz(r[i]), xz(r[(i + 1) % r.len()]));
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            .abs()
    };
    for _ in 0..1000 {
        let min = if closed { 3 } else { 2 };
        p.dedup_by(|a, b| {
            let one = dist(*a, *b) < 0.01;
            if one && on_face(*a) && !on_face(*b) {
                *b = *a;
            }

            one
        });
        if closed && p.len() > 1 && dist(p[0], p[p.len() - 1]) < 0.01 {
            let last = p.pop().expect("more than one");
            if on_face(last) && !on_face(p[0]) {
                p[0] = last;
            }
        }

        // A closed outline with no area (its points on one line: a corner copy's sliver along the mitre) bounds nothing.
        if closed && area(&p) < 0.02 {
            return vec![];
        }

        if p.len() <= min {
            return p;
        }

        let n = p.len();
        let sides = if closed { n } else { n - 1 };
        // A short side: its end taken out (a line's last point stays: its start goes).
        if let Some(i) = (0..sides).find(|&i| dist(p[i], p[(i + 1) % n]) < f64::from(SHORTEST_SIDE)) {
            let j = (i + 1) % n;
            // The side's end goes, unless it is on a face and its start is not (a line's ends stay as they are).
            let drop = if !closed && j == n - 1 {
                i
            } else if !closed && i == 0 {
                j
            } else if on_face(p[j]) && !on_face(p[i]) {
                i
            } else {
                j
            };
            if closed || (drop != 0 && drop != n - 1) {
                p.remove(drop);
                continue;
            }
        }

        // A spike.
        let range = if closed { 0..n } else { 1..n - 1 };
        let spike = range.into_iter().find(|&i| {
            let (a, b, c) = (xz(p[(i + n - 1) % n]), xz(p[i]), xz(p[(i + 1) % n]));
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
            u[0] * v[0] + u[1] * v[1] < 0.0 && cross(a, b, c).abs() <= 0.01 * u[0].hypot(u[1]) * v[0].hypot(v[1])
        });
        if let Some(i) = spike {
            p.remove(i);
            continue;
        }

        if !closed {
            return p;
        }

        // Two sides that cross: the loop between them cut off.
        let mut cut = None;
        'find: for i in 0..n {
            for j in i + 2..n {
                if i == 0 && j == n - 1 {
                    continue;
                }

                let (a, b, c, d) = (xz(p[i]), xz(p[(i + 1) % n]), xz(p[j]), xz(p[(j + 1) % n]));
                let (d1, d2, d3, d4) = (cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d));
                if (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0) && d1 != 0.0 && d2 != 0.0 && d3 != 0.0 && d4 != 0.0 {
                    let t = (d1 / (d1 - d2)) as f32;
                    let (a3, b3) = (p[i], p[(i + 1) % n]);
                    cut = Some((i, j, [a3[0] + (b3[0] - a3[0]) * t, a3[1] + (b3[1] - a3[1]) * t, a3[2] + (b3[2] - a3[2]) * t]));
                    break 'find;
                }
            }
        }

        let Some((i, j, x)) = cut else { return p };
        let mut outer = p[..=i].to_vec();
        outer.push(x);
        outer.extend_from_slice(&p[j + 1..]);
        let mut inner = vec![x];
        inner.extend_from_slice(&p[i + 1..=j]);
        p = if area(&inner) > area(&outer) { inner } else { outer };
    }

    p
}

/// How near two platform corners are one, and a corner is on another platform's edge.
pub(super) const WELD: f32 = 0.01;

/// A level's platforms joined as the game's are, edge to edge (the game connects platforms on shared edges: the stepped bastion's stair
/// shares its top edge's two corners with the landing; ours met the walkway's pieces partway along their edges, and units did not go
/// from one to the other; user 2026-11-05): corners within `WELD` of each other become one point, and a corner on another platform's
/// edge becomes a corner of that edge too. Their order, their count and everything else is kept.
pub(super) fn weld_platforms(platforms: &mut [Platform]) {
    let mut outlines = platforms.iter().map(|p| outline(p.vertices())).collect::<Vec<_>>();

    // One point for corners that are one (the first met stands for them).
    let mut points: Vec<[f32; 3]> = vec![];
    for o in &mut outlines {
        for q in o.iter_mut() {
            match points.iter().find(|p| (0..3).all(|i| (p[i] - q[i]).abs() <= WELD)) {
                Some(p) => *q = *p,
                None => points.push(*q),
            }
        }
    }

    // Every corner lying on an edge (not at its ends) goes into it, in order along it.
    for o in &mut outlines {
        let others = points.iter().copied().filter(|p| !o.contains(p)).collect::<Vec<_>>();
        let mut out = vec![];
        for i in 0..o.len() {
            let (a, b) = (o[i], o[(i + 1) % o.len()]);
            out.push(a);
            let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let len2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            if len2 < 1e-8 {
                continue;
            }

            let mut on = others
                .iter()
                .filter_map(|&p| {
                    let t = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1] + (p[2] - a[2]) * d[2]) / len2;
                    let off = [a[0] + d[0] * t - p[0], a[1] + d[1] * t - p[1], a[2] + d[2] * t - p[2]];
                    let dist = (off[0] * off[0] + off[1] * off[1] + off[2] * off[2]).sqrt();
                    (t > 1e-4 && t < 1.0 - 1e-4 && dist <= WELD).then_some((t, p))
                })
                .collect::<Vec<_>>();
            on.sort_by(|x, y| x.0.total_cmp(&y.0));
            out.extend(on.into_iter().map(|(_, p)| p));
        }

        // A snap may have made two corners in a row one.
        out.dedup();
        if out.len() > 1 && out.first() == out.last() {
            out.pop();
        }

        *o = out;
    }

    // A sliver the snap folded into a line stays so (`drop_folded` takes it out): its neighbours' corners are one now, their edges shared.
    for (p, o) in platforms.iter_mut().zip(outlines) {
        set_outline(p.vertices_mut(), o);
    }
}

/// A level's neighbouring platforms merged where they lie in one plane, have the same flags, share edges and stay convex, the thinnest
/// first, their firing lines renumbered. The game's pieces have few, solid, convex platforms (2530 in the fort pieces: none concave, 11
/// under 0.2 across); cutting along a wall left hundreds of strips and slivers, and at a corner soldiers spun from one to another or
/// fell where they were thinnest (user 2026-11-05). Corners on the outline stay, even in a straight line: other platforms share them.
pub(super) fn merge_platforms(d: &mut Destruct) {
    let mut list = std::mem::take(d.platforms_mut());
    let n0 = list.len();
    let mut map: Vec<usize> = (0..n0).collect();
    let mut outlines = list.iter().map(|p| outline(p.vertices())).collect::<Vec<_>>();
    let mut alive = vec![true; n0];
    let flags = |p: &Platform| (*p.no_teleport(), *p.is_ground(), *p.disabled());
    let width = |o: &[[f32; 3]]| {
        let per = (0..o.len())
            .map(|i| {
                let (a, b) = (o[i], o[(i + 1) % o.len()]);
                (b[0] - a[0]).hypot(b[2] - a[2])
            })
            .sum::<f32>();
        2.0 * area_xz(o) / per.max(1e-6)
    };

    loop {
        let mut order = (0..n0).filter(|&i| alive[i]).collect::<Vec<_>>();
        order.sort_by(|&a, &b| width(&outlines[a]).total_cmp(&width(&outlines[b])));
        let mut merged = false;
        'all: for &i in &order {
            let mut partners = order.iter().copied().filter(|&j| j != i && flags(&list[i]) == flags(&list[j])).collect::<Vec<_>>();
            partners.sort_by(|&a, &b| width(&outlines[a]).total_cmp(&width(&outlines[b])));
            for j in partners {
                if let Some(o) = merged_outline(&outlines[i], &outlines[j]) {
                    outlines[i] = o;
                    alive[j] = false;
                    map.iter_mut().filter(|m| **m == j).for_each(|m| *m = i);
                    merged = true;
                    break 'all;
                }
            }
        }

        if !merged {
            break;
        }
    }

    // What is left, in order.
    let mut index = vec![0; n0];
    let mut kept = vec![];
    for i in (0..n0).filter(|&i| alive[i]) {
        index[i] = kept.len();
        let mut p = std::mem::take(&mut list[i]);
        set_outline(p.vertices_mut(), outlines[i].iter().copied());
        kept.push(p);
    }

    for l in d.ef_lines_mut() {
        if let Some(&m) = map.get(*l.platform_id() as usize) {
            l.set_platform_id(index[m] as u32);
        }
    }

    d.set_platforms(kept);
}

/// How far (scene units) a corner may lie off the line through its two neighbours and still go in [`simplify_platforms`].
pub(super) const STRAIGHT: f32 = 5e-3;

/// A level's platforms (every piece's) without the corners they only pass straight through. Merging leaves such corners where the
/// smaller platforms met: the gondorean walls' curved strips had 8 corners across the walkway, 4 of them in a straight line (user
/// 2026-12-06, gondorianfieldcity: units stuck on the walkway; the game's own platforms have at most 6). Two neighbours then shared a
/// chain of edges, and the game links one shared edge per pair of platforms, corner for corner (docs/re/platforms_and_bridges.md,
/// "5. Platform ↔ platform"): units crossed through one part of the boundary only. A corner goes when every platform that has it passes
/// straight through it ([`STRAIGHT`]) between the same two neighbours, and at least two have it: one shared edge is left between
/// them, the same in both. A corner of one platform alone stays (a joint's corners: the next building's platforms link to them), and
/// so does one where a third platform has a corner of its own. Nothing else changes: the platforms, their order and their lines.
pub(super) fn simplify_platforms(platforms: &mut [Platform]) {
    let mut outlines = platforms.iter().map(|p| outline(p.vertices())).collect::<Vec<_>>();
    let off_line = |a: [f32; 3], p: [f32; 3], b: [f32; 3]| {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let len2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        if len2 < 1e-12 {
            return f32::MAX;
        }

        let t = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1] + (p[2] - a[2]) * d[2]) / len2;
        if !(0.0..=1.0).contains(&t) {
            return f32::MAX;
        }

        let q = [a[0] + d[0] * t - p[0], a[1] + d[1] * t - p[1], a[2] + d[2] * t - p[2]];
        (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt()
    };

    // One corner at a time, until none goes: dropping one makes its neighbours' lines new.
    loop {
        let mut uses: Vec<([f32; 3], Vec<(usize, usize)>)> = vec![];
        for (i, o) in outlines.iter().enumerate() {
            for (k, &p) in o.iter().enumerate() {
                match uses.iter_mut().find(|(q, _)| *q == p) {
                    Some((_, at)) => at.push((i, k)),
                    None => uses.push((p, vec![(i, k)])),
                }
            }
        }

        let neighbours = |i: usize, k: usize| {
            let o = &outlines[i];
            (o[(k + o.len() - 1) % o.len()], o[(k + 1) % o.len()])
        };
        let goes = uses.iter().find(|(p, at)| {
            let (a, b) = neighbours(at[0].0, at[0].1);
            at.len() >= 2
                && at.iter().all(|&(i, k)| {
                    let (u, v) = neighbours(i, k);
                    outlines[i].len() > 3 && ((u, v) == (a, b) || (u, v) == (b, a)) && off_line(u, *p, v) <= STRAIGHT
                })
        });
        let Some((_, at)) = goes else { break };
        let mut at = at.clone();
        at.sort_by_key(|&(_, k)| std::cmp::Reverse(k));
        for (i, k) in at {
            outlines[i].remove(k);
        }
    }

    for (p, o) in platforms.iter_mut().zip(outlines) {
        if o.len() != p.vertices().outline().len() {
            set_outline(p.vertices_mut(), o);
        }
    }
}

/// Two platforms' outline as one, when they lie in one plane, share one run of edges (each the other way round) and the result is convex.
pub(super) fn merged_outline(a: &[[f32; 3]], b: &[[f32; 3]]) -> Option<Vec<[f32; 3]>> {
    const NEAR: f32 = 1e-3;
    let same = |p: [f32; 3], q: [f32; 3]| (0..3).all(|k| (p[k] - q[k]).abs() < NEAR);

    // In one plane: b's points on a's.
    let n = normalised(newell(a));
    if n.iter().all(|v| v.abs() < 1e-6)
        || b.iter().any(|q| ((q[0] - a[0][0]) * n[0] + (q[1] - a[0][1]) * n[1] + (q[2] - a[0][2]) * n[2]).abs() > 2e-3)
    {
        return None;
    }

    // The directed edges of both less those that meet their reverse; what is left must be one loop.
    let edges = a
        .iter()
        .enumerate()
        .map(|(i, &p)| (p, a[(i + 1) % a.len()]))
        .chain(b.iter().enumerate().map(|(i, &p)| (p, b[(i + 1) % b.len()])))
        .collect::<Vec<_>>();
    let open = edges.iter().copied().filter(|&(p, q)| !edges.iter().any(|&(u, v)| same(p, v) && same(q, u))).collect::<Vec<_>>();
    if open.len() == edges.len() || open.len() < 3 {
        return None;
    }

    let mut out = vec![open[0].0];
    let mut at = open[0].1;
    while !same(at, out[0]) {
        if out.len() > open.len() {
            return None;
        }

        out.push(at);
        at = open.iter().find(|e| same(e.0, at))?.1;
    }

    if out.len() != open.len() {
        return None;
    }

    // Convex, either way round, with corners in a straight line allowed; going round once. An outline that turns back on itself has a
    // sine of 0 there too, as a straight corner: it is a spike over its neighbours (user 2026-12-06, gondorianfieldcity: a platform
    // folded back along a corner's face lay over two others), not convex.
    // A hairpin turning the same way as the other corners passes the signs: the turns must add up to one turn.
    let mut back = false;
    let mut total = 0.0f32;
    let turns = (0..out.len())
        .map(|i| {
            let (p, q, r) = (out[(i + out.len() - 1) % out.len()], out[i], out[(i + 1) % out.len()]);
            let (u, v) = ([q[0] - p[0], q[2] - p[2]], [r[0] - q[0], r[2] - q[2]]);
            let (cross, dot) = (u[0] * v[1] - u[1] * v[0], u[0] * v[0] + u[1] * v[1]);
            let sine = cross / (u[0].hypot(u[1]) * v[0].hypot(v[1])).max(1e-9);
            back |= dot < 0.0 && sine.abs() <= CONVEX;
            total += cross.atan2(dot);
            sine
        })
        .collect::<Vec<_>>();
    let once = (total.abs() - std::f32::consts::TAU).abs() < 0.1;
    let convex = !back && once && (turns.iter().all(|&t| t <= CONVEX) || turns.iter().all(|&t| t >= -CONVEX));
    convex.then_some(out)
}

/// How much (the sine of the angle) a merged platform's outline may turn the wrong way at a corner: float noise on a straight edge.
pub(super) const CONVEX: f32 = 2e-3;

/// A platform's corners in the order the game's go round (every platform of the game's pieces, its stairs too: clockwise seen from
/// above, a negative area over x and z). Two neighbours then run their shared edge opposite ways; the stairs, made the other way round,
/// were the only platforms that did not, and units never stepped onto them (user 2026-11-05).
pub(crate) fn wind_as_the_game(p: &mut Platform) {
    let o = outline(p.vertices());
    let area = (0..o.len())
        .map(|i| {
            let (a, b) = (o[(i + o.len() - 1) % o.len()], o[i]);
            a[0] * b[2] - b[0] * a[2]
        })
        .sum::<f32>();
    if area > 0.0 {
        set_outline(p.vertices_mut(), o.into_iter().rev());
    }
}

/// A level's platforms the weld folded (a sliver: fewer than 3 corners, or no area) taken out, its firing lines' platforms renumbered
/// (a line on a folded one goes to the platform under its middle, else the nearest). Pipes name no platforms (a polyline and its type).
pub(super) fn drop_folded(d: &mut Destruct) {
    let outlines = d.platforms().iter().map(|p| outline(p.vertices())).collect::<Vec<_>>();
    let folded = |o: &[[f32; 3]]| o.len() < 3 || area_xz(o) < 1e-4;
    if !outlines.iter().any(|o| folded(o)) {
        return;
    }

    let mut new_index = vec![None; outlines.len()];
    let mut kept = vec![];
    for (i, (p, o)) in std::mem::take(d.platforms_mut()).into_iter().zip(&outlines).enumerate() {
        if !folded(o) {
            new_index[i] = Some(kept.len());
            kept.push(p);
        }
    }

    let kept_outlines = kept.iter().map(|p| outline(p.vertices())).collect::<Vec<_>>();
    let under = |m: [f32; 3]| {
        let ring = |o: &[[f32; 3]]| o.iter().map(|q| [q[0], q[2]]).collect::<Vec<_>>();
        kept_outlines.iter().position(|o| in_ring(&ring(o), [m[0], m[2]])).or_else(|| {
            (0..kept_outlines.len()).min_by(|&a, &b| {
                let d = |o: &[[f32; 3]]| o.iter().map(|q| (q[0] - m[0]).hypot(q[2] - m[2])).fold(f32::MAX, f32::min);
                d(&kept_outlines[a]).total_cmp(&d(&kept_outlines[b]))
            })
        })
    };

    for l in d.ef_lines_mut() {
        let old = *l.platform_id() as usize;
        let (s, e) = (p3(l.start()), p3(l.end()));
        let mid = [(s[0] + e[0]) / 2.0, (s[1] + e[1]) / 2.0, (s[2] + e[2]) / 2.0];
        if let Some(n) = new_index.get(old).copied().flatten().or_else(|| under(mid)) {
            l.set_platform_id(n as u32);
        }
    }

    d.set_platforms(kept);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A corner copy's footprint laid along the mitre line (no area: every point on one line) cleans down to nothing that bounds; a bent
    /// rectangle keeps its shape.
    #[test]
    fn clean_takes_a_ring_without_area_down_and_keeps_a_real_one() {
        let line = [
            [23.57, 4.72],
            [22.5, 3.58],
            [21.44, 2.43],
            [20.37, 1.29],
            [19.31, 0.15],
            [18.24, -1.0],
            [17.18, -2.14],
            [16.11, -3.29],
            [15.05, -4.43],
        ]
        .map(|q: [f32; 2]| [q[0], 0.0, q[1]]);
        assert!(clean_xz(&line, true, &[]).is_empty(), "{:?}", clean_xz(&line, true, &[]));
        let rect = [[10.0, 0.0, 10.5], [-10.0, 0.0, 10.5], [-10.0, 0.0, -2.0], [10.0, 0.0, -2.0]];
        assert_eq!(clean_xz(&rect, true, &[]).len(), 4);
    }
}
