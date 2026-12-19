//! What the game needs of a layout (docs/re/siege_ai.md, "The engine"), checked. The game reports nothing when a graph is broken, so
//! this is the only warning there is. Runs on CA's layouts too (the check example), to tell our rules from theirs.

use crate::raster::{area2, dist, inside, seg_dist};
use crate::{EdgeKind, Input, Layout, NodeKind, P};

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// What breaks the game's reading of the graph.
    pub problems: Vec<String>,

    /// What CA's layouts never do.
    pub notes: Vec<String>,
}

/// The open ground inside the perimeter no node and no street holds: free ground (no no-go region, building or fort piece) in no
/// Boundary and in no street's corridor (between its two sides), in pieces of `min_area` square units or more: a street the graph
/// misses. Each piece's middle and area (of its part at least 8 units wide).
pub fn uncovered(l: &Layout, input: &Input, min_area: f64) -> Vec<(P, f64)> {
    uncovered_outlines(l, input, min_area).into_iter().map(|(c, a, _)| (c, a)).collect()
}

/// [`uncovered`] with each piece's outlines.
pub fn uncovered_outlines(l: &Layout, input: &Input, min_area: f64) -> Vec<(P, f64, Vec<Vec<P>>)> {
    use crate::raster::Grid;
    if l.perimeter.len() < 3 {
        return vec![];
    }

    let lo = l.perimeter.iter().fold([f64::MAX; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
    let hi = l.perimeter.iter().fold([f64::MIN; 2], |a, p| [a[0].max(p[0]), a[1].max(p[1])]);
    let g = Grid::new(lo, hi, 2.0);
    let fill = |polys: &mut dyn Iterator<Item = &Vec<P>>| {
        let mut m = g.mask();
        for p in polys.filter(|p| p.len() >= 3) {
            g.fill_polygon(&mut m, p);
        }

        m
    };
    let inside = fill(&mut std::iter::once(&l.perimeter));
    let blocked = fill(&mut input.nogo.iter().chain(&input.obstacles).chain(input.walls.iter().flat_map(|w| w.footprint.iter())));
    let held = fill(&mut l.nodes.iter().map(|n| &n.boundary));
    let corridors: Vec<Vec<P>> = l
        .edges
        .iter()
        .filter(|e| e.sides.len() == 2)
        .map(|e| {
            let mut c = e.sides[0].clone();
            c.extend(e.sides[1].iter().rev());
            c
        })
        .collect();
    let streets = fill(&mut corridors.iter());
    let open: Vec<bool> = (0..g.len()).map(|k| inside[k] && !blocked[k] && !held[k] && !streets[k]).collect();
    // Ground 8 units wide or more (the margins left along the faces, between a street's side and the wall, don't count).
    let open = g.erode(&open, 4.0);
    let (label, sizes) = g.components(&open);
    let mut out = vec![];
    for (id, &n) in sizes.iter().enumerate() {
        let area = n as f64 * 4.0;
        if area < min_area {
            continue;
        }

        let cells: Vec<P> = (0..g.len()).filter(|&k| label[k] == id).map(|k| g.centre(k)).collect();
        let c =
            [cells.iter().map(|p| p[0]).sum::<f64>() / cells.len() as f64, cells.iter().map(|p| p[1]).sum::<f64>() / cells.len() as f64];
        let piece: Vec<bool> = label.iter().map(|&x| x == id).collect();
        out.push((c, area, g.contours(&piece)));
    }

    out
}

/// What is wrong with an outline (closed) or a line: a point repeated, a side going back over the one before (a spike), two sides that
/// cross. `None` when it is clean.
pub fn bad_ring(pts: &[P], closed: bool) -> Option<String> {
    let n = pts.len();
    if n < 2 {
        return None;
    }

    let sides = if closed { n } else { n - 1 };
    let side = |i: usize| (pts[i], pts[(i + 1) % n]);
    for i in 0..sides {
        let (a, b) = side(i);
        if dist(a, b) < 1e-4 {
            return Some(format!("repeats its point {i} at ({:.1}, {:.1})", a[0], a[1]));
        }
    }

    let cross = |o: P, a: P, b: P| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    for i in 0..sides {
        // A spike: the next side goes straight back along this one.
        if closed || i + 1 < sides {
            let (a, b) = side(i);
            let c = pts[(i + 2) % n];
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
            let along = u[0] * v[0] + u[1] * v[1];
            if along < 0.0 && cross(a, b, c).abs() < 1e-6 * (dist(a, b) * dist(b, c)).max(1e-9) {
                return Some(format!("doubles back at its point {} ({:.1}, {:.1})", (i + 1) % n, b[0], b[1]));
            }
        }
    }

    for i in 0..sides {
        for j in i + 1..sides {
            // Neighbouring sides share a point.
            if j == i + 1 || (closed && i == 0 && j == sides - 1) {
                continue;
            }

            let ((a, b), (c, d)) = (side(i), side(j));
            let (d1, d2, d3, d4) = (cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d));
            if (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0) && d1 != 0.0 && d2 != 0.0 && d3 != 0.0 && d4 != 0.0 {
                return Some(format!("crosses itself (sides {i} and {j}, near ({:.1}, {:.1}))", a[0], a[1]));
            }
        }
    }

    None
}

/// A node's rectangle as the game reads it (`FUN_102262a0`): centre the corners' mean, axis p3 -> p0, width |p1 - p0|, height |p2 - p1|.
fn rect_of(b: &[P; 4]) -> (P, P, f64, f64) {
    let c = [(b[0][0] + b[1][0] + b[2][0] + b[3][0]) / 4.0, (b[0][1] + b[1][1] + b[2][1] + b[3][1]) / 4.0];
    let a = [b[0][0] - b[3][0], b[0][1] - b[3][1]];
    let l = a[0].hypot(a[1]).max(1e-12);
    (c, [a[0] / l, a[1] / l], dist(b[0], b[1]), dist(b[1], b[2]))
}

/// Whether the game puts p in the rectangle: |d . axis| <= half the extent along both axes. The axis is p3 -> p0, which runs along
/// the height side (p1 -> p2); the width goes across it.
pub fn in_rect(b: &[P; 4], p: P) -> bool {
    let (c, u, w, h) = rect_of(b);
    let d = [p[0] - c[0], p[1] - c[1]];
    let along = d[0] * u[0] + d[1] * u[1];
    let across = -d[0] * u[1] + d[1] * u[0];
    along.abs() <= 0.5 * h && across.abs() <= 0.5 * w
}

fn overlap(a: &[P; 4], b: &[P; 4]) -> bool {
    let axes = |r: &[P; 4]| [[r[1][0] - r[0][0], r[1][1] - r[0][1]], [r[3][0] - r[0][0], r[3][1] - r[0][1]]];
    for axis in axes(a).into_iter().chain(axes(b)) {
        let proj = |cs: &[P; 4]| {
            cs.iter().map(|p| p[0] * axis[0] + p[1] * axis[1]).fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)))
        };
        let (pa, pb) = (proj(a), proj(b));
        if pa.1 <= pb.0 + 1e-9 || pb.1 <= pa.0 + 1e-9 {
            return false;
        }
    }

    true
}

/// The nodes whose rectangles hold p (the game takes the last).
fn holders(l: &Layout, p: P) -> Vec<usize> {
    (0..l.nodes.len()).filter(|&i| in_rect(&l.nodes[i].bbox, p)).collect()
}

pub fn check(l: &Layout) -> Report {
    let mut r = Report::default();
    if l.perimeter.len() < 3 {
        r.problems.push("no fort perimeter (the game reportedly crashes without one)".to_owned());
    }

    for (i, n) in l.nodes.iter().enumerate() {
        if area2(&n.bbox).abs() / 2.0 < 0.01 {
            r.problems.push(format!("node {i}: its rectangle has no area (the game drops it)"));
        }

        if n.boundary.len() < 3 {
            r.problems.push(format!("node {i}: no Boundary"));
        }
    }

    for i in 0..l.nodes.len() {
        for j in i + 1..l.nodes.len() {
            if overlap(&l.nodes[i].bbox, &l.nodes[j].bbox) {
                r.notes.push(format!("nodes {i} and {j}: their rectangles overlap"));
            }
        }
    }

    // Boundaries that overlap (a point of one more than 2 units inside the other), and edges (their lines, a street's sides) through a
    // third node's Boundary.
    let deep_in = |p: P, poly: &[P]| {
        poly.len() >= 3 && inside(p, poly) && (0..poly.len()).all(|k| seg_dist(p, poly[k], poly[(k + 1) % poly.len()]) > 2.0)
    };
    for i in 0..l.nodes.len() {
        for j in 0..l.nodes.len() {
            if let Some(p) = l.nodes[i].boundary.iter().find(|&&p| i != j && deep_in(p, &l.nodes[j].boundary)) {
                r.notes.push(format!("nodes {i} and {j}: their Boundaries overlap (at ({:.0}, {:.0}))", p[0], p[1]));
            }
        }
    }

    for (e, edge) in l.edges.iter().enumerate().filter(|(_, e)| matches!(e.kind, EdgeKind::Street | EdgeKind::AreaConnection)) {
        let (a, b) = edge.nodes.unwrap_or((usize::MAX, usize::MAX));
        for side in edge.sides.iter().chain([&edge.line]) {
            let pts = crate::generate::resample_line(side, 2.0);
            let through = (0..l.nodes.len())
                .filter(|&k| k != a && k != b)
                .find_map(|k| pts.iter().find(|&&p| deep_in(p, &l.nodes[k].boundary)).map(|p| (k, *p)));
            if let Some((k, p)) = through {
                let what = if std::ptr::eq(side, &edge.line) { "its line" } else { "a street side" };
                r.notes
                    .push(format!("edge {e} ({:?}): {what} runs through node {k}'s Boundary (at ({:.0}, {:.0}))", edge.kind, p[0], p[1]));
            }
        }
    }

    // Outlines the engine triangulates or sweeps: no side crossing another, no point repeated, no spike doubling back.
    for (i, n) in l.nodes.iter().enumerate() {
        if let Some(why) = bad_ring(&n.boundary, true) {
            r.problems.push(format!("node {i}: its Boundary {why}"));
        }
    }

    for (e, edge) in l.edges.iter().enumerate() {
        for side in &edge.sides {
            if let Some(why) = bad_ring(side, false) {
                r.problems.push(format!("edge {e}: a street side {why}"));
            }
        }
    }

    if let Some(why) = bad_ring(&l.perimeter, true) {
        r.problems.push(format!("the fort perimeter {why}"));
    }

    for (who, d) in [("defender", &l.defender), ("attacker", &l.attacker)] {
        for (k, (_, poly)) in d.polygons.iter().enumerate() {
            if let Some(why) = bad_ring(poly, true) {
                r.problems.push(format!("the {who}'s deployment polygon {k} {why}"));
            }
        }
    }

    // Battlefield zones sharing ground: a building in two is refreshed in one only when a gate opens or closes, the battle crashes later.
    for (j, b) in l.wall_zones.iter().enumerate() {
        for (i, a) in l.wall_zones[..j].iter().enumerate() {
            if crate::raster::polygons_overlap(a, b) {
                r.problems.push(format!("battlefield zones {i} and {j} overlap (a building in both can crash the battle)"));
            }
        }
    }

    let mut joined = vec![];
    for (e, edge) in l.edges.iter().enumerate() {
        if edge.line.len() < 2 {
            r.problems.push(format!("edge {e}: its line has fewer than 2 points"));
            continue;
        }

        if matches!(edge.kind, EdgeKind::Wall | EdgeKind::Palisade) {
            continue;
        }

        let (first, last) = (edge.line[0], edge.line[edge.line.len() - 1]);
        let (a, b) = (holders(l, first), holders(l, last));
        if a.is_empty() || b.is_empty() {
            r.problems.push(format!(
                "edge {e} ({:?}): an end in no node's rectangle (at ({:.0}, {:.0}))",
                edge.kind,
                if a.is_empty() { first[0] } else { last[0] },
                if a.is_empty() { first[1] } else { last[1] }
            ));
            continue;
        }

        if a.len() > 1 || b.len() > 1 {
            r.notes.push(format!("edge {e}: an end in {} rectangles (the game takes the last)", a.len().max(b.len())));
        }

        let (na, nb) = (a[a.len() - 1], b[b.len() - 1]);
        if na == nb {
            r.problems.push(format!("edge {e}: both ends in node {na}"));
            continue;
        }

        joined.push((na, nb));
        if edge.kind == EdgeKind::Street {
            if edge.sides.len() < 2 {
                r.problems.push(format!("edge {e}: a street without its two sides"));
            }

            for s in &edge.sides {
                let (sa, sb) = (s[0], s[s.len() - 1]);
                let (ba, bb) = (&l.nodes[na].boundary, &l.nodes[nb].boundary);
                let fits = (inside(sa, ba) && inside(sb, bb)) || (inside(sb, ba) && inside(sa, bb));
                if !fits {
                    r.notes.push(format!(
                        "edge {e}: a side's ends are not in the two nodes' Boundaries (({:.1}, {:.1}) and ({:.1}, {:.1}))",
                        sa[0], sa[1], sb[0], sb[1]
                    ));
                }
            }
        }
    }

    // The street graph in one piece.
    let n = l.nodes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }

        x
    }

    for (a, b) in joined {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        parent[ra] = rb;
    }

    let parts = (0..n).filter(|&x| find(&mut parent, x) == x).count();
    if parts > 1 {
        r.notes.push(format!("the street graph is in {parts} parts"));
    }

    r
}

/// Captures in the street graph: each one inside the perimeter and not on a fort piece (nor a tower's) in a node's rectangle (the user, 2026-12-07);
/// the main one, wherever it is, in an area's Boundary. Those on the walls are left out by CA too.
pub fn check_captures(l: &Layout, input: &Input) -> Vec<String> {
    let on_fort = |p: P| crate::generate::on_fort_piece(input, p, &[]);
    let in_box = |p: P| l.nodes.iter().any(|n| inside(p, &n.bbox));
    let mut out = vec![];
    for c in &input.captures {
        if c.tower {
            continue;
        }

        if l.perimeter.len() >= 3 && inside(c.at, &l.perimeter) && !on_fort(c.at) {
            if !in_box(c.at) {
                out.push(format!("the capture point at ({:.0}, {:.0}) is in no node's Bounding Box", c.at[0], c.at[1]));
            }
        } else if c.major && !l.nodes.iter().any(|n| n.kind == NodeKind::Area && n.boundary.len() >= 3 && inside(c.at, &n.boundary)) {
            out.push(format!("the main capture point at ({:.0}, {:.0}) is in no area", c.at[0], c.at[1]));
        }
    }

    out
}

/// The streets, area connections and nodes on the steep ground the game will not walk (`Input::steep`, outlines filled even-odd): units
/// sent along them never get there.
pub fn check_steep(l: &Layout, steep: &[Vec<P>]) -> Vec<String> {
    let on = |p: P| steep.iter().filter(|o| o.len() >= 3 && inside(p, o)).count() % 2 == 1;
    let mut out = vec![];
    for (i, n) in l.nodes.iter().enumerate() {
        if on(n.centre) {
            out.push(format!("node {i} stands on steep ground at ({:.0}, {:.0})", n.centre[0], n.centre[1]));
        }
    }

    for (i, e) in l.edges.iter().enumerate().filter(|(_, e)| matches!(e.kind, EdgeKind::Street | EdgeKind::AreaConnection)) {
        let crossing = e.line.windows(2).find_map(|w| {
            let steps = (dist(w[0], w[1]) / 2.0).ceil().max(1.0);
            (0..=steps as usize)
                .map(|k| {
                    let t = k as f64 / steps;
                    [w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t]
                })
                .find(|&p| on(p))
        });
        if let Some(p) = crossing {
            out.push(format!("edge {i} ({:?}) crosses steep ground at ({:.0}, {:.0})", e.kind, p[0], p[1]));
        }
    }

    out
}
