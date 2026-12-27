//! What a `map.hex` needs of the map's other files, for the maps whose source was never released: the painted trade routes from
//! `trade_routes.ptd` (for each curve, the hexes that are fitted by that same curve) and the restriction levels from `pathfinding.ppd`.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use rayon::prelude::*;

use super::super::trade_routes::{Ptd, PtdSegment};
use super::ground::{Ground, opposite};
use super::map_hex::{Cell, MAIN_SLOT, MapHex, PORT_SLOT};
use super::trade_curves::{CORNER_HANDLE, Curve, EDGES, End, Fitter, HANDLE, HANDLES, TOLERANCE};
use super::trade_network::{Medium, inland};

/// How many steps are followed, and how many paths fitted, before a curve's path is given up and the nearest hexes are taken.
const MOST_PATHS: usize = 5_000;
const MOST_FITTED: usize = 200;
const MOST_VISITS: u8 = 24;

/// What a step costs along a road, and off one, besides the hex's distance to the curve.
const ROAD_COST: u32 = 1;
const STEP_COST: u32 = 40;

/// What a step on the coast costs a sea route: few are painted there.
const ASHORE_COST: u32 = 2000;

/// Sets every hex's restriction level from the levels' edges ([`super::super::pathfinding::Pathfinding::restrictions`]): a level's go from
/// the hexes up to it to those above.
pub fn paint_restrictions(m: &mut MapHex, levels: &[Vec<(u16, u16, u8)>]) -> Result<(), String> {
    let mut above = vec![0u8; m.cells.len()];
    {
        let g = Ground::new(m)?;
        for edges in levels {
            let mut walls = vec![0u8; g.count()];
            let mut open = Vec::new();
            for &(c, r, mask) in edges {
                if u32::from(c) >= g.grid.width || u32::from(r) >= g.grid.height {
                    return Err("pathfinding.ppd is of another map".to_owned());
                }

                let h = g.grid.at(c.into(), r.into());
                for (d, n) in g.neighbours(h).filter(|n| mask >> n.0 & 1 == 1) {
                    walls[h] |= 1 << d;
                    walls[n] |= 1 << opposite(d);
                    open.push(n);
                }
            }

            let mut inside = vec![false; g.count()];
            while let Some(h) = open.pop() {
                if !std::mem::replace(&mut inside[h], true) {
                    above[h] += 1;
                    open.extend(g.neighbours(h).filter(|n| walls[h] >> n.0 & 1 == 0).map(|n| n.1));
                }
            }
        }
    }
    m.cells.iter_mut().zip(above).for_each(|(c, level)| c.set_restriction(level));
    Ok(())
}

/// Paints the trade routes. Returns how many stretches have a curve no hexes were found for: those are painted by the hexes nearest to it.
///
/// # Errors
///
/// A hex without a region, or routes of another map.
pub fn paint_trade_routes(m: &mut MapHex, routes: &Ptd) -> Result<usize, String> {
    // The game's maps have a trade route on every road, whether a pair of regions trades by it or not.
    let mut masks: Vec<u8> = m.cells.iter().map(Cell::roads).collect();
    let found = {
        let g = &Ground::new(m)?;
        let found = stretches(g, routes)?;
        let mut join = |a: usize, b: usize| {
            if let Some((d, _)) = g.neighbours(a).find(|n| n.1 == b) {
                masks[a] |= 1 << d;
                masks[b] |= 1 << opposite(d);
            }
        };
        let by_table = [Medium::Land, Medium::Sea].into_iter().zip(&routes.tables);
        for (medium, r) in by_table.flat_map(|(m, t)| t.iter().map(move |r| (m, r))).filter(|(_, r)| !r.refs.is_empty()) {
            // A road says more than the hexes nearest to a land route's curve.
            let mut path = Vec::new();
            if r.refs
                .iter()
                .any(|&s| found.get(s as usize >> 1).is_some_and(|f| !f.exact && routes.segments[s as usize >> 1].flags[0] == 1))
            {
                continue;
            }
            for &s in &r.refs {
                let hexes = &found.get(s as usize >> 1).ok_or("trade_routes.ptd is broken")?.path;
                if s & 1 == 0 {
                    path.extend(hexes);
                } else {
                    path.extend(hexes.iter().rev());
                }
            }
            path.windows(2).for_each(|p| join(p[0], p[1]));
            for (region, end) in [(r.a, path.first()), (r.b, path.last())] {
                if let Some(&h) = end {
                    way_home(g, medium, region, h).windows(2).for_each(|p| join(p[0], p[1]));
                }
            }
        }

        // The routes are cut at a junction even when nobody trades by its third branch: at sea that one is lost, but for its first edge.
        for (s, f) in routes.segments.iter().zip(&found).filter(|(s, _)| s.flags[0] == 0 && corner(g, s).is_some()) {
            let h = f.path[0];
            let open = |&(_, n): &(usize, usize)| g.cells[n].is_sea() && masks[n] == 0;
            if masks[h].count_ones() == 2
                && is_turn(&s.curves[0])
                && let Some((d, _)) = g.neighbours(h).find(open)
            {
                masks[h] |= 1 << d;
            }
        }
        found
    };
    m.cells.iter_mut().zip(&masks).for_each(|(c, &mask)| c.set_trade_routes(mask));
    Ok(found.iter().filter(|s| !s.exact).count())
}

/// The hexes from a route's last one to the town of its region, or its port by sea, that one included. When the last hex but the town is a junction the file has no stretch over it, and the town is two steps away.
fn way_home(g: &Ground, medium: Medium, region: u32, from: usize) -> Vec<usize> {
    let its = |h: usize, slot: u8| g.cells[h].slot() == Some(slot) && !g.cells[h].is_sea() && g.regions[h] == region;
    let around = |h: usize| g.neighbours(h).map(|n| n.1);
    let home = |h: usize| match medium {
        Medium::Land => its(h, MAIN_SLOT) && inland(g, h),
        Medium::Sea => g.cells[h].is_sea() && g.cells[h].slot() == Some(PORT_SLOT) && around(h).any(|n| its(n, PORT_SLOT)),
    };
    let by_road = |a: usize, b: usize| g.neighbours(a).any(|(d, n)| n == b && g.cells[a].roads() >> d & 1 == 1);
    let near = |h: usize| around(h).filter(|&n| home(n)).max_by_key(|&n| by_road(h, n));
    if let Some(town) = near(from) {
        return vec![from, town];
    }

    let between = around(from).filter(|&n| !medium.ends(g, n)).filter_map(|n| Some((n, near(n)?)));
    let best = between.max_by_key(|&(n, town)| u8::from(by_road(from, n)) + u8::from(by_road(n, town)));
    best.map_or(vec![from], |(n, town)| vec![from, n, town])
}

/// A stretch's hexes, and whether they are fitted by its curves.
struct Stretch {
    path: Vec<usize>,
    exact: bool,
}

/// Every stretch's hexes. On land the routes are the roads; at sea nothing else tells, and a stretch keeps off the hexes of those before
/// it, the shortest first: two that touched would be cut there.
fn stretches(g: &Ground, routes: &Ptd) -> Result<Vec<Stretch>, String> {
    let free = vec![false; g.count()];
    let is_open = |s: &PtdSegment| s.flags[0] == 0 && corner(g, s).is_none();
    let mut found: Vec<Option<Stretch>> =
        routes.segments.par_iter().map(|s| (!is_open(s)).then(|| stretch(g, s, &free)).transpose()).collect::<Result<_, _>>()?;
    let mut taken = free;
    let take = |s: &Stretch, taken: &mut Vec<bool>| s.path.iter().for_each(|&h| taken[h] = true);
    found.iter().flatten().for_each(|s| take(s, &mut taken));

    let mut left: Vec<usize> = (0..found.len()).filter(|&i| found[i].is_none()).collect();
    left.sort_by_key(|&i| {
        let long = |c: &Curve| (c[6] - c[0]).abs() + (c[7] - c[1]).abs();
        routes.segments[i].curves.iter().map(long).sum::<i32>()
    });
    for i in left {
        let s = stretch(g, &routes.segments[i], &taken)?;
        take(&s, &mut taken);
        found[i] = Some(s);
    }
    Ok(found.into_iter().flatten().collect())
}

/// A corner, or a stretch of one hex: both ends on its edges, the handles into it.
fn corner(g: &Ground, s: &PtdSegment) -> Option<usize> {
    let [c] = s.curves[..] else { return None };
    let to = edges_at(g, (c[6], c[7]), (c[4], c[5]));
    edges_at(g, (c[0], c[1]), (c[2], c[3])).into_iter().map(|a| a.0).find(|&a| to.iter().any(|b| b.0 == a))
}

/// Whether a curve over one hex is a corner's: its handles are half as long as a straight stretch's or less.
fn is_turn(c: &Curve) -> bool {
    HANDLES.iter().any(|&(x, y)| (c[2], c[3]) == (x * CORNER_HANDLE as i32, y * CORNER_HANDLE as i32))
}

fn stretch(g: &Ground, s: &PtdSegment, taken: &[bool]) -> Result<Stretch, String> {
    let other_map = || "trade_routes.ptd is of another map".to_owned();
    let (Some(first), Some(last)) = (s.curves.first(), s.curves.last()) else { return Err(other_map()) };
    let (start, end) = ((first[0], first[1]), (last[6], last[7]));

    if let Some(h) = corner(g, s) {
        return Ok(Stretch { path: vec![h], exact: true });
    }

    let (from, to) = (edges_at(g, start, (first[2], first[3])), edges_at(g, end, (last[4], last[5])));
    let (Some(&a), Some(&b)) = (from.first(), to.first()) else { return Err(other_map()) };
    let medium = if s.flags[0] == 1 { Medium::Land } else { Medium::Sea };
    let start = Stop { hex: a.0, end: edge(g, a), step: None };
    let mut finder = Finder { g, taken, medium, tolerance: TOLERANCE, curves: &s.curves, last: b };
    if let Some(path) = finder.path(0, start) {
        return Ok(Stretch { path, exact: true });
    }

    // Over the others' hexes, then.
    let free = vec![false; g.count()];
    finder.taken = &free;
    if let Some(path) = finder.path(0, start) {
        return Ok(Stretch { path, exact: true });
    }

    // The hexes nearest to each curve, however far.
    finder.tolerance = f32::MAX;
    let mut path = vec![a.0];
    for (i, c) in s.curves.iter().enumerate() {
        let to = if i + 1 == s.curves.len() { b.0 } else { hex_at(g, (c[6], c[7])).ok_or_else(other_map)? };
        let from = path.pop().unwrap_or(a.0);
        path.extend(finder.paths(c, from, to, None, None, 1).pop().unwrap_or_else(|| vec![from, to]));
    }
    Ok(Stretch { path, exact: false })
}

/// The hex whose centre is at a place.
fn hex_at(g: &Ground, (x, y): (i32, i32)) -> Option<usize> {
    let c = u32::try_from(x - 4).ok().filter(|c| c % 6 == 0)? / 6;
    let r = u32::try_from(y - 4 - 4 * (c & 1) as i32).ok().filter(|r| r % 8 == 0)? / 8;
    (c < g.grid.width && r < g.grid.height).then(|| g.grid.at(c, r))
}

/// The hexes with an edge's middle at a place, a handle there going into them.
fn edges_at(g: &Ground, (x, y): (i32, i32), handle: (i32, i32)) -> Vec<(usize, usize)> {
    let into = |d: usize| handle.0 * EDGES[d].0 + handle.1 * EDGES[d].1 < 0;
    (0..6).filter(|&d| into(d)).filter_map(|d| Some((hex_at(g, (x - EDGES[d].0, y - EDGES[d].1))?, d))).collect()
}

fn edge(g: &Ground, (h, d): (usize, usize)) -> End {
    Fitter { g, path: &[], curves: Vec::new() }.edge(h, d, HANDLE)
}

/// Where a curve starts: at a hex, with the handle it is fitted with, and the direction of the first step when it is known.
#[derive(Clone, Copy)]
struct Stop {
    hex: usize,
    end: End,
    step: Option<usize>,
}

struct Finder<'a> {
    g: &'a Ground<'a>,
    taken: &'a [bool],
    medium: Medium,
    tolerance: f32,
    curves: &'a [Curve],

    /// The hex and the edge the stretch ends at.
    last: (usize, usize),
}

impl Finder<'_> {
    /// The hexes of the curves from the `at`th on, each curve the very one its hexes are fitted with.
    fn path(&self, at: usize, start: Stop) -> Option<Vec<usize>> {
        let c = &self.curves[at];
        if at + 1 == self.curves.len() {
            return self.fitted(c, start, self.last.0, None, edge(self.g, self.last));
        }

        // The next curve goes on from a hex's centre, its direction there from the edges the path comes and leaves by.
        let to = hex_at(self.g, (c[6], c[7]))?;
        let next = &self.curves[at + 1];
        let roads = if self.medium == Medium::Land { self.g.cells[to].roads() } else { 0 };
        let mut turns: Vec<(usize, usize)> =
            (0..6).flat_map(|back| (0..6).map(move |on| (back, on))).filter(|(back, on)| back != on).collect();
        turns.sort_by_key(|&(back, on)| Reverse((roads >> back & 1) + (roads >> on & 1)));
        for (back, on) in turns {
            let turn = |a: i32, b: i32| ((b - a) * HANDLE as i32 + 10) / 20;
            let tangent = (turn(HANDLES[back].0, HANDLES[on].0), turn(HANDLES[back].1, HANDLES[on].1));
            let along = |x: i32, y: i32| x * tangent.1 == y * tangent.0 && x * tangent.0 + y * tangent.1 > 0;
            if !along(c[4], c[5]) || !along(-next[2], -next[3]) {
                continue;
            }

            let join = End { at: (c[6], c[7]), direction: tangent, length: HANDLE };
            let Some(mut path) = self.fitted(c, start, to, Some(back), join) else { continue };
            let resume = End { direction: (-tangent.0, -tangent.1), ..join };
            if let Some(rest) = self.path(at + 1, Stop { hex: to, end: resume, step: Some(on) }) {
                path.pop();
                path.extend(rest);
                return Some(path);
            }
        }
        None
    }

    /// The first path to be fitted with the curve alone.
    fn fitted(&self, c: &Curve, start: Stop, to: usize, back: Option<usize>, end: End) -> Option<Vec<usize>> {
        self.paths(c, start.hex, to, start.step, back, MOST_FITTED).into_iter().find(|path| {
            let mut fit = Fitter { g: self.g, path, curves: Vec::new() };
            fit.range(0, path.len() - 1, start.end, end).is_ok() && fit.curves.len() == 1 && fit.curves[0] == *c
        })
    }

    /// Paths between two hexes near a curve, the nearest first: `step` the first one's direction, `back` the last's, backwards.
    fn paths(&self, c: &Curve, from: usize, to: usize, step: Option<usize>, back: Option<usize>, most: usize) -> Vec<Vec<usize>> {
        let fit = Fitter { g: self.g, path: &[], curves: Vec::new() };

        // Each path's cost so far and the least it takes to the end; a hex is gone on from by its best paths alone.
        let least = if self.medium == Medium::Land { ROAD_COST } else { STEP_COST };
        let ahead = |h: usize| self.g.grid.distance(h, to) * least;
        let mut nodes = vec![(from, usize::MAX, 0)];
        let mut open = BinaryHeap::from([(Reverse(ahead(from)), 0usize)]);
        let mut out = Vec::new();
        let mut followed = 0;
        let any = self.tolerance == f32::MAX;
        let mut visits: HashMap<usize, u8> = HashMap::new();
        while let Some((_, i)) = open.pop() {
            let (h, _, cost) = nodes[i];
            let path = || std::iter::successors(Some(i), |&i| Some(nodes[i].1).filter(|&b| b != usize::MAX)).map(|i| nodes[i].0);
            if h == to && i != 0 {
                let mut p: Vec<usize> = path().collect();
                p.reverse();
                out.push(p);
                if out.len() >= most {
                    break;
                }
                continue;
            }

            followed += 1;
            if followed > MOST_PATHS && !any {
                break;
            }
            let visits = visits.entry(h).or_default();
            *visits += 1;
            if *visits > if any { 1 } else { MOST_VISITS } {
                continue;
            }
            let mut next = Vec::new();
            for (d, n) in self.g.neighbours(h) {
                if i == 0 && step.is_some_and(|s| s != d) || n == to && back.is_some_and(|b| b != opposite(d)) || path().any(|p| p == n) {
                    continue;
                }

                let off = if n == to { 0.0 } else { fit.off(n, c).unwrap_or(f32::MAX) };
                if off <= self.tolerance && !self.medium.ends(self.g, n) && (n == to || !self.taken[n]) {
                    let step = match self.medium {
                        Medium::Land if self.g.cells[h].roads() >> d & 1 == 1 => ROAD_COST,
                        Medium::Sea if !self.g.cells[n].is_sea() => ASHORE_COST,
                        _ => off.min(1e6) as u32 + STEP_COST,
                    };
                    next.push((n, cost + step));
                }
            }
            for (n, cost) in next {
                nodes.push((n, i, cost));
                open.push((Reverse(cost + ahead(n)), nodes.len() - 1));
            }
        }
        out
    }
}
