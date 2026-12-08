//! The generated pieces' logic made to meet in the world (`weld`): the game's ground triangulation merges points within 0.1 of each
//! other and of a side, and a battle on gondorianfieldcity crashed in it (2026-12-08) where neighbouring pieces' outlines, footprints,
//! platforms and firing lines came within a few millimetres of each other without meeting: two sets of points along one joint, a thin
//! wedge of one piece's outline at a slight mitre, a line clipped from the base's other end. Each piece is made alone; what meets its
//! neighbours exactly is made here, over all of them at once, in the world.

use std::collections::HashMap;

use wce_foundation::math::{Double3, Double3x3};

use super::*;

/// Points of two shapes nearer than this are one; a point nearer than this to another shape's side goes onto it (the game's tolerance).
const NEAR: f64 = 0.1;

/// A logic file and where its building stands in the world.
pub struct Placed<'a> {
    pub bytes: &'a mut Vec<u8>,
    pub position: Double3,
    pub rotation: Double3x3,
}

/// What was welded.
#[derive(Debug, Default)]
pub struct WeldNotes {
    /// Points made one with another shape's.
    pub merged: usize,

    /// Points put onto another shape's side.
    pub onto_sides: usize,

    /// Thin loops a ring lost where it came to touch itself.
    pub loops: usize,

    /// Shapes the welding left nothing of, taken out.
    pub gone: usize,
}

/// Which shapes are welded together: the same kind at the same level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Layer {
    Outline(usize, u8),
    Footprint(usize),
    Platform(usize),
    Line(usize),
    Pipe(usize),
}

/// Where a shape is in its file.
#[derive(Clone, Copy, Debug)]
enum Item {
    Outline(usize),
    Footprint(usize),
    Platform(usize),
    Line(usize),
    Pipe(usize),
}

/// A shape in the world: its points (a node each, shared by the points of all shapes that are one there) and their heights.
struct Shape {
    file: usize,
    piece: usize,
    destruct: usize,
    item: Item,
    closed: bool,

    /// Others' points may go onto its sides.
    takes: bool,
    nodes: Vec<usize>,
    heights: Vec<f64>,

    /// The point of the source each point comes from (an added one: its side's start).
    from: Vec<usize>,
}

/// Welds the logic files' shapes, each level's kinds with the same of the others ([`Layer`]), in the world.
///
/// # Errors
///
/// A file doesn't read or write back.
pub fn weld(files: &mut [Placed]) -> Result<WeldNotes, String> {
    let mut notes = WeldNotes::default();
    let mut parsed = vec![];
    for f in files.iter() {
        parsed.push(Cs2Parsed::decode(&mut Cursor::new(&f.bytes[..]), &None).map_err(|e| format!("cs2.parsed: {e}"))?);
    }

    let world = |f: usize, p: [f32; 3]| {
        let w = files[f].position + files[f].rotation * Double3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        [w.x, w.y, w.z]
    };

    // Every shape, its points as nodes of their own to begin with.
    let mut pos: Vec<[f64; 2]> = vec![];
    let mut shapes: Vec<(Layer, Shape)> = vec![];
    let mut add = |layer: Layer, file: usize, piece: usize, destruct: usize, item: Item, closed: bool, takes: bool, pts: Vec<[f64; 3]>| {
        let nodes = (pos.len()..pos.len() + pts.len()).collect();
        pos.extend(pts.iter().map(|p| [p[0], p[2]]));
        let n = pts.len();
        let heights = pts.iter().map(|p| p[1]).collect();
        shapes.push((layer, Shape { file, piece, destruct, item, closed, takes, nodes, heights, from: (0..n).collect() }));
    };
    for (f, v) in parsed.iter().enumerate() {
        for (pi, piece) in v.pieces().iter().enumerate() {
            for (di, d) in piece.destructs().iter().enumerate() {
                let level = *d.index() as usize;
                for (i, o) in d.collision_outlines().iter().enumerate() {
                    let name = o.name().to_lowercase();
                    let kind = if name.contains("hard") {
                        0
                    } else if name.contains("soft") {
                        1
                    } else {
                        2
                    };
                    let pts = outline(o.vertices()).into_iter().map(|p| world(f, p)).collect::<Vec<_>>();
                    let closed = pts.len() > 2 && kind != 2;
                    add(Layer::Outline(level, kind), f, pi, di, Item::Outline(i), closed, true, pts);
                }

                for (i, ring) in d.footprints().iter().enumerate() {
                    let pts = ring.iter().map(|c| world(f, [*c.vertex().x(), 0.0, *c.vertex().y()])).collect::<Vec<_>>();
                    add(Layer::Footprint(level), f, pi, di, Item::Footprint(i), true, true, pts);
                }

                for (i, p) in d.platforms().iter().enumerate() {
                    let pts = outline(p.vertices()).into_iter().map(|q| world(f, q)).collect::<Vec<_>>();
                    add(Layer::Platform(level), f, pi, di, Item::Platform(i), true, true, pts);
                }

                for (i, l) in d.ef_lines().iter().enumerate() {
                    add(Layer::Line(level), f, pi, di, Item::Line(i), false, false, vec![world(f, p3(l.start())), world(f, p3(l.end()))]);
                }

                for (i, pipe) in d.pipes().iter().enumerate() {
                    let pts = outline(pipe.line()).into_iter().map(|q| world(f, q)).collect::<Vec<_>>();
                    add(Layer::Pipe(level), f, pi, di, Item::Pipe(i), false, false, pts);
                }
            }
        }
    }

    let mut layers: HashMap<Layer, Vec<usize>> = HashMap::new();
    for (i, (layer, _)) in shapes.iter().enumerate() {
        layers.entry(*layer).or_default().push(i);
    }

    let mut shapes = shapes.into_iter().map(|(_, s)| s).collect::<Vec<_>>();
    let mut layers = layers.into_values().collect::<Vec<_>>();
    layers.sort();
    for members in &layers {
        weld_layer(&mut shapes, members, &mut pos, &mut notes);
    }

    // Back into each file, in its building's frame.
    let local = |f: usize, p: [f64; 3]| -> [f32; 3] {
        let q = files[f].rotation.transpose() * (Double3::new(p[0], p[1], p[2]) - files[f].position);
        [q.x as f32, q.y as f32, q.z as f32]
    };
    // Shapes the welding made nothing (a line whose ends are one, a ring of under three points) go, the last first in each list.
    let mut gone: Vec<(usize, usize, usize, Item)> = vec![];
    for s in &shapes {
        if s.nodes.len() < if s.closed { 3 } else { 2 } && !matches!(s.item, Item::Platform(_)) {
            gone.push((s.file, s.piece, s.destruct, s.item));
            continue;
        }

        let pts = s.nodes.iter().zip(&s.heights).map(|(&n, &y)| local(s.file, [pos[n][0], y, pos[n][1]])).collect::<Vec<_>>();
        let Some(d) = parsed[s.file].pieces_mut().get_mut(s.piece).and_then(|p| p.destructs_mut().get_mut(s.destruct)) else { continue };
        match s.item {
            Item::Outline(i) => {
                if let Some(o) = d.collision_outlines_mut().get_mut(i) {
                    set_outline(o.vertices_mut(), pts);
                }
            }
            Item::Footprint(i) => {
                if let Some(ring) = d.footprints_mut().get_mut(i) {
                    let old = std::mem::take(ring);
                    *ring = pts
                        .iter()
                        .zip(&s.from)
                        .map(|(q, &k)| {
                            let mut c = old.get(k).or(old.first()).cloned().unwrap_or_default();
                            c.set_vertex(point2(q[0], q[2]));
                            c
                        })
                        .collect();
                }
            }
            Item::Platform(i) => {
                if let Some(p) = d.platforms_mut().get_mut(i) {
                    set_outline(p.vertices_mut(), pts);
                }
            }
            Item::Line(i) => {
                if let (Some(l), [a, b]) = (d.ef_lines_mut().get_mut(i), pts.as_slice()) {
                    l.set_start(point3(*a));
                    l.set_end(point3(*b));
                }
            }
            Item::Pipe(i) => {
                if let Some(pipe) = d.pipes_mut().get_mut(i) {
                    set_outline(pipe.line_mut(), pts);
                }
            }
        }
    }

    gone.sort_by_key(|&(f, p, d, item)| {
        let (kind, i) = match item {
            Item::Outline(i) => (0, i),
            Item::Footprint(i) => (1, i),
            Item::Platform(i) => (2, i),
            Item::Line(i) => (3, i),
            Item::Pipe(i) => (4, i),
        };
        std::cmp::Reverse((f, p, d, kind, i))
    });
    for (f, p, d, item) in gone {
        let Some(d) = parsed[f].pieces_mut().get_mut(p).and_then(|p| p.destructs_mut().get_mut(d)) else { continue };
        match item {
            Item::Outline(i) => drop(d.collision_outlines_mut().remove(i)),
            Item::Footprint(i) => drop(d.footprints_mut().remove(i)),
            // Platforms go with `drop_folded` below (the firing lines count them).
            Item::Platform(_) => {}
            Item::Line(i) => drop(d.ef_lines_mut().remove(i)),
            Item::Pipe(i) => drop(d.pipes_mut().remove(i)),
        }
        notes.gone += 1;
    }

    // Platforms the welding folded (under three points, or no area) go, their firing lines onto the platform under them.
    for v in &mut parsed {
        for piece in v.pieces_mut() {
            for d in piece.destructs_mut() {
                drop_folded(d);
            }
        }
    }

    for (f, mut v) in files.iter_mut().zip(parsed) {
        let mut out = vec![];
        v.encode(&mut out, &None).map_err(|e| format!("cs2.parsed: {e}"))?;
        *f.bytes = out;
    }

    Ok(notes)
}

/// One layer's shapes welded: their points within [`NEAR`] of another shape's made one node (at their middle), then each node within
/// [`NEAR`] of a side of a shape that takes points (not at the side's ends) moved onto it and put in it, until none is left; a ring
/// that comes to touch itself keeps its larger loop.
fn weld_layer(shapes: &mut [Shape], members: &[usize], pos: &mut [[f64; 2]], notes: &mut WeldNotes) {
    let cell = |p: [f64; 2]| ((p[0] / NEAR).floor() as i64, (p[1] / NEAR).floor() as i64);
    for _ in 0..10 {
        // Points of different shapes within NEAR: one node.
        let mut grid: HashMap<(i64, i64), Vec<(usize, usize)>> = HashMap::new();
        for &s in members {
            for (k, &n) in shapes[s].nodes.iter().enumerate() {
                grid.entry(cell(pos[n])).or_default().push((s, k));
            }
        }

        let mut parent: HashMap<usize, usize> = HashMap::new();
        fn root(parent: &mut HashMap<usize, usize>, n: usize) -> usize {
            let mut r = n;
            while let Some(&p) = parent.get(&r) {
                if p == r {
                    break;
                }
                r = p;
            }
            parent.insert(n, r);
            r
        }

        let mut joined = 0;
        for (&(cx, cz), list) in &grid {
            for &(s, k) in list {
                let n = shapes[s].nodes[k];
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        let Some(other) = grid.get(&(cx + dx, cz + dz)) else { continue };
                        for &(t, j) in other {
                            let m = shapes[t].nodes[j];
                            if t == s || m == n || dist(pos[n], pos[m]) >= NEAR {
                                continue;
                            }

                            let (a, b) = (root(&mut parent, n), root(&mut parent, m));
                            if a != b {
                                parent.insert(a.max(b), a.min(b));
                                joined += 1;
                            }
                        }
                    }
                }
            }
        }

        // Each group's middle.
        let all = members.iter().flat_map(|&s| shapes[s].nodes.clone()).collect::<Vec<_>>();
        let mut distinct: HashMap<usize, Vec<usize>> = HashMap::new();
        for &n in &all {
            if parent.contains_key(&n) {
                let r = root(&mut parent, n);
                let v = distinct.entry(r).or_default();
                if !v.contains(&n) {
                    v.push(n);
                }
            }
        }

        for (r, group) in &distinct {
            let mid = group.iter().fold([0.0; 2], |m, &n| [m[0] + pos[n][0], m[1] + pos[n][1]]);
            pos[*r] = [mid[0] / group.len() as f64, mid[1] / group.len() as f64];
        }

        for &s in members {
            for n in &mut shapes[s].nodes {
                if parent.contains_key(n) {
                    *n = root(&mut parent, *n);
                }
            }
        }

        notes.merged += joined;
        for &s in members {
            dedup(&mut shapes[s]);
        }

        // Nodes near another shape's side: onto it, and into it.
        let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        for &s in members {
            for &n in &shapes[s].nodes {
                if seen.insert(n) {
                    grid.entry(cell(pos[n])).or_default().push(n);
                }
            }
        }

        let owners = {
            let mut o: HashMap<usize, Vec<usize>> = HashMap::new();
            for &s in members {
                for &n in &shapes[s].nodes {
                    let v = o.entry(n).or_default();
                    if !v.contains(&s) {
                        v.push(s);
                    }
                }
            }
            o
        };

        // (shape, side, along, node), and each node's nearest side.
        let mut puts: Vec<(usize, usize, f64, usize)> = vec![];
        let mut nearest: HashMap<usize, (f64, [f64; 2])> = HashMap::new();
        for &s in members.iter().filter(|&&s| shapes[s].takes) {
            let sh = &shapes[s];
            let sides = if sh.closed { sh.nodes.len() } else { sh.nodes.len().saturating_sub(1) };
            if sh.nodes.len() < 2 {
                continue;
            }

            for i in 0..sides {
                let (a, b) = (sh.nodes[i], sh.nodes[(i + 1) % sh.nodes.len()]);
                let (pa, pb) = (pos[a], pos[b]);
                let (lo, hi) =
                    (cell([pa[0].min(pb[0]) - NEAR, pa[1].min(pb[1]) - NEAR]), cell([pa[0].max(pb[0]) + NEAR, pa[1].max(pb[1]) + NEAR]));
                for cx in lo.0..=hi.0 {
                    for cz in lo.1..=hi.1 {
                        let Some(list) = grid.get(&(cx, cz)) else { continue };
                        for &n in list {
                            // A ring's own point near another of its sides goes into it too: the ring then touches itself there, and
                            // the thin loop between goes (`drop_pinches`); a line's own points stay.
                            if n == a || n == b || (!sh.closed && owners.get(&n).is_some_and(|o| o.contains(&s))) {
                                continue;
                            }

                            let (t, q, d) = project(pos[n], pa, pb);
                            if d >= NEAR || t <= 1e-6 || t >= 1.0 - 1e-6 {
                                continue;
                            }

                            puts.push((s, i, t, n));
                            if nearest.get(&n).is_none_or(|&(e, _)| d < e) {
                                nearest.insert(n, (d, q));
                            }
                        }
                    }
                }
            }
        }

        if joined == 0 && puts.is_empty() {
            break;
        }

        notes.onto_sides += nearest.len();
        for (&n, &(_, q)) in &nearest {
            pos[n] = q;
        }

        // Into the sides, in order along each.
        puts.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2)));
        let mut by_shape: HashMap<usize, Vec<(usize, f64, usize)>> = HashMap::new();
        for (s, i, t, n) in puts {
            by_shape.entry(s).or_default().push((i, t, n));
        }

        for (s, list) in by_shape {
            let sh = &mut shapes[s];
            let (mut nodes, mut heights, mut from) = (vec![], vec![], vec![]);
            let len = sh.nodes.len();
            for i in 0..len {
                nodes.push(sh.nodes[i]);
                heights.push(sh.heights[i]);
                from.push(sh.from[i]);
                let j = (i + 1) % len;
                for &(_, t, n) in list.iter().filter(|p| p.0 == i) {
                    if nodes.last() == Some(&n) {
                        continue;
                    }

                    nodes.push(n);
                    heights.push(sh.heights[i] + (sh.heights[j] - sh.heights[i]) * t);
                    from.push(sh.from[i]);
                }
            }

            sh.nodes = nodes;
            sh.heights = heights;
            sh.from = from;
        }

        for &s in members {
            dedup(&mut shapes[s]);
            notes.loops += drop_pinches(&mut shapes[s], pos);
        }
    }
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Where `p` falls on the side `a b`: how far along (0 to 1), the point there, and how far from it.
fn project(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> (f64, [f64; 2], f64) {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dz * dz;
    let t = if l2 > 1e-18 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let q = [a[0] + dx * t, a[1] + dz * t];
    (t, q, dist(p, q))
}

/// A shape's repeated nodes one after another made one.
fn dedup(s: &mut Shape) {
    let mut k = 0;
    while s.nodes.len() > 1 && k < s.nodes.len() {
        let next = if k + 1 < s.nodes.len() {
            k + 1
        } else if s.closed {
            0
        } else {
            break;
        };
        if next != k && s.nodes[k] == s.nodes[next] {
            s.nodes.remove(next);
            s.heights.remove(next);
            s.from.remove(next);
            continue;
        }

        k += 1;
    }
}

/// A closed shape that passes a node twice: the loop between with the smaller area taken out, until none is left. How many went.
fn drop_pinches(s: &mut Shape, pos: &[[f64; 2]]) -> usize {
    if !s.closed {
        return 0;
    }

    let area = |idx: &[usize]| {
        (0..idx.len())
            .map(|i| {
                let (a, b) = (pos[idx[i]], pos[idx[(i + 1) % idx.len()]]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            .abs()
            / 2.0
    };
    let mut gone = 0;
    'again: loop {
        let n = s.nodes.len();
        for i in 0..n {
            for j in i + 1..n {
                if s.nodes[i] != s.nodes[j] {
                    continue;
                }

                // The loop i..j and the rest j..i (each with the node once).
                let inner = (i..j).collect::<Vec<_>>();
                let outer = (j..n).chain(0..i).collect::<Vec<_>>();
                let (ai, ao) = (
                    area(&inner.iter().map(|&k| s.nodes[k]).collect::<Vec<_>>()),
                    area(&outer.iter().map(|&k| s.nodes[k]).collect::<Vec<_>>()),
                );
                let keep = if ai > ao { inner } else { outer };
                s.heights = keep.iter().map(|&k| s.heights[k]).collect();
                s.from = keep.iter().map(|&k| s.from[k]).collect();
                s.nodes = keep.iter().map(|&k| s.nodes[k]).collect();
                gone += 1;
                continue 'again;
            }
        }

        return gone;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shape over these points (x, z), each its own node.
    fn shape(pos: &mut Vec<[f64; 2]>, pts: &[[f64; 2]], closed: bool) -> Shape {
        let nodes = (pos.len()..pos.len() + pts.len()).collect();
        pos.extend_from_slice(pts);
        Shape {
            file: 0,
            piece: 0,
            destruct: 0,
            item: Item::Outline(0),
            closed,
            takes: closed,
            nodes,
            heights: vec![0.0; pts.len()],
            from: (0..pts.len()).collect(),
        }
    }

    fn at(pos: &[[f64; 2]], s: &Shape) -> Vec<[f64; 2]> {
        s.nodes.iter().map(|&n| pos[n]).collect()
    }

    #[test]
    fn two_rings_points_nearer_than_the_tolerance_become_one() {
        // Two squares side by side, the second's corners on the joint 0.05 off the first's.
        let mut pos = vec![];
        let a = shape(&mut pos, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], true);
        let b = shape(&mut pos, &[[10.05, 0.0], [20.0, 0.0], [20.0, 10.0], [10.03, 10.0]], true);
        let mut shapes = vec![a, b];
        weld_layer(&mut shapes, &[0, 1], &mut pos, &mut WeldNotes::default());
        assert_eq!(shapes[0].nodes[1], shapes[1].nodes[0]);
        assert_eq!(shapes[0].nodes[2], shapes[1].nodes[3]);
        let p = at(&pos, &shapes[0]);
        assert!((p[1][0] - 10.025).abs() < 1e-9 && (p[2][0] - 10.015).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn a_point_near_another_rings_side_goes_onto_it_and_into_it() {
        // The second square's corner 0.05 from the middle of the first's right side.
        let mut pos = vec![];
        let a = shape(&mut pos, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], true);
        let b = shape(&mut pos, &[[10.05, 5.0], [20.0, 5.0], [20.0, 15.0], [10.05, 15.0]], true);
        let mut shapes = vec![a, b];
        weld_layer(&mut shapes, &[0, 1], &mut pos, &mut WeldNotes::default());
        let corner = shapes[1].nodes[0];
        assert_eq!(pos[corner], [10.0, 5.0]);
        assert_eq!(shapes[0].nodes.len(), 5);
        assert_eq!(shapes[0].nodes[2], corner, "between the side's ends");
    }

    #[test]
    fn a_ring_pinched_by_its_own_thin_part_keeps_its_larger_loop() {
        // A square with a thin tongue whose tip comes back within 0.05 of the square's own side.
        let mut pos = vec![];
        let a = shape(
            &mut pos,
            &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [5.0, 10.0], [5.0, 10.5], [9.0, 10.5], [9.0, 10.05], [0.0, 10.0]],
            true,
        );
        let mut shapes = vec![a];
        let mut notes = WeldNotes::default();
        weld_layer(&mut shapes, &[0], &mut pos, &mut notes);
        assert!(notes.loops > 0);
        let p = at(&pos, &shapes[0]);
        assert!(
            p.len() == 6 && p.iter().all(|q| q[1] <= 10.0 + NEAR),
            "the tongue went (the pinch moved onto the side, under NEAR): {p:?}"
        );
    }

    #[test]
    fn a_line_whose_ends_become_one_has_no_points_left_to_keep() {
        let mut pos = vec![];
        let a = shape(&mut pos, &[[0.0, 0.0], [5.0, 0.0]], false);
        let b = shape(&mut pos, &[[5.0, 0.0], [5.04, 0.0]], false);
        let mut shapes = vec![a, b];
        weld_layer(&mut shapes, &[0, 1], &mut pos, &mut WeldNotes::default());
        assert_eq!(shapes[1].nodes.len(), 1, "both its ends joined the first line's end");
    }
}
