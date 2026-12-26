//! The roads stage (docs/plans/tile_generator.md, P4): procedural roads over the generated ground, from the tile's road links.
//!
//! Two links or more: a road between the two farthest apart, routed over the ground (`road_route`: steep ground gone round, by
//! `grade_weight`) and kept on the tile's own ground (a masked tile's cells), each end leaving its link square to its edge; each other
//! link a branch to the nearest place of that road inside the edge band (the editor makes a T junction there). One link: a road from it
//! to a place `dead_end_length` metres into the tile, on the highest ground of the places tried. No link: with a chance of `dead_end`, a
//! dead end (a track, as the land profiles' `type` has it) from the middle of an edge to such a place. A turn of 45 degrees costs the
//! route `turn` metres (20), so it bends gently rather than in corners. The routed way is simplified and its points moved
//! sideways by up to `wander` metres where the grade stays within the road's maximum, so the road bends as roads do.
//!
//! A road's type is drawn from `type` (weights by road type name), its width is the type's times `width` (from and to), it is fenced on
//! both sides with a chance of `fences` (from and to), `fence_damage` of the fences destroyed. Its corridor (half its width and
//! `clearance` metres, 6) is claimed, so the stages after keep off it. `paint` (blend channels) asks for the kit's painted road to be
//! taken off the ground: the pixels whose weight in those channels is over a fifth, and `paint_reach` metres round them (8), take the
//! ground around them ([`unpaint`]), and the road's ground type is cleared.

use super::claims::Claim;
use super::noise::Rng;
use super::profile::Params;
use super::{Context, GenRoad, Knob, KnobKind, KnobUnit, Output, Stage};
use crate::river_tile_gen::distance_to_line;
use crate::road_route::{RouteSettings, route_within, simplify};

pub struct Roads;

/// The kit's paint to take off the ground ([`unpaint`]; a painted road, a river's bed): the blend channels it is painted with, how far
/// round them (metres), the ground types it set (cleared) and where (`near`: lines of x, z and a half width in metres, the paint
/// counted within its reach of them; none: anywhere).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unpaint {
    pub channels: Vec<usize>,
    pub reach: f64,
    pub ground: Vec<[u8; 3]>,
    pub near: Vec<Vec<[f64; 3]>>,
}

impl Unpaint {
    /// Whether the paint at a place (x, z on the tile) is taken off: anywhere without `near` lines, else within its reach of one.
    #[must_use]
    pub fn takes(&self, p: [f64; 2]) -> bool {
        self.near.is_empty()
            || self.near.iter().any(|line| {
                let river = super::claims::OldRiver { points: line.iter().map(|q| [q[0], q[1], q[2], 0.0]).collect() };
                river.inside(p) > -self.reach
            })
    }
}

/// How far a road's end runs straight in from its link before it is routed (metres): it leaves the tile square to its edge, as the
/// neighbour's road does.
const STUB_M: f64 = 20.0;

/// How far a road keeps from the cells outside a masked tile's mask (metres).
const OUTSIDE_MARGIN_M: f64 = 12.0;

/// A sample of the grade along a moved stretch, every so many metres.
const GRADE_STEP_M: f64 = 4.0;

/// A road's points stay this far apart at least (metres) before they wander: the route's little jogs go.
const MIN_SPACING_M: f64 = 12.0;

/// A point wanders at most this share of the distance to its nearer neighbour.
const WANDER_SHARE: f64 = 0.3;

/// The sharpest turn a wandering point may make at itself or its neighbours (degrees), unless it was sharper before.
const MAX_TURN_DEG: f64 = 50.0;

/// A road's stretches are cut to this length at most (metres): with its points [`MIN_SPACING_M`] apart at least, a point's curve
/// handle (a sixth of the way between its neighbours) stays shorter than its stretches.
const MAX_STRETCH_M: f64 = 30.0;

/// A free point turning sharper than this (degrees) goes, where it can.
const HAIRPIN_DEG: f64 = 75.0;

/// A branch ends where it first comes this near the road it joins (metres).
const JOIN_M: f64 = 8.0;

/// Places tried for a dead end's end.
const END_TRIES: usize = 16;

/// The weight (0 to 1) of the paint's channels over which a pixel is the kit's painted road.
const PAINT_THRESHOLD: f64 = 0.2;

impl Stage for Roads {
    fn kind(&self) -> &'static str {
        "roads"
    }

    fn knobs(&self) -> &'static [Knob] {
        &[
            Knob { key: "type", label: "Road type", help: "The procedural road type of the tile's roads", kind: KnobKind::Choice },
            Knob {
                key: "width",
                label: "Width",
                help: "The roads' width, times their road type's own",
                kind: KnobKind::Number { min: 0.6, max: 1.6, whole: false, unit: KnobUnit::Plain },
            },
            Knob {
                key: "fences",
                label: "Fences",
                help: "The chance that the roads are fenced on both sides",
                kind: KnobKind::Number { min: 0.0, max: 1.0, whole: false, unit: KnobUnit::Share },
            },
            Knob {
                key: "fence_damage",
                label: "Fence damage",
                help: "How many of the fences are destroyed",
                kind: KnobKind::Number { min: 0.0, max: 1.0, whole: false, unit: KnobUnit::Share },
            },
            Knob {
                key: "wander",
                label: "Wander",
                help: "How far the road's points move sideways off the routed way (where the grade allows)",
                kind: KnobKind::Number { min: 0.0, max: 30.0, whole: false, unit: KnobUnit::Metres },
            },
            Knob {
                key: "grade_weight",
                label: "Avoid slopes",
                help: "How much the route goes round hills rather than over them",
                kind: KnobKind::Number { min: 0.0, max: 30.0, whole: false, unit: KnobUnit::Plain },
            },
        ]
    }

    fn run(&self, cx: &Context, params: &Params, seed: u64) -> Result<Output, String> {
        let g = cx.grid;
        let cl = &cx.claims;
        let mut rng = Rng::new(seed);

        // Every draw is made whatever the tile has, so a setting changes its own draw alone.
        let types = params.weights("type", &[("dirt", 2.0), ("dirt_track", 1.0)]);
        let drawn_type = super::features::pick(&mut rng, &types).unwrap_or(crate::road_dirt::TYPE).to_owned();
        let width_times = rng.range(params.range("width", (0.9, 1.15))).clamp(0.2, 4.0);
        let fence_chance = rng.range(params.range("fences", (0.0, 0.0))).clamp(0.0, 1.0);
        let fenced = rng.unit() < fence_chance;
        let fence_damage = rng.range(params.range("fence_damage", (0.0, 0.3))).clamp(0.0, 1.0);
        let wander = rng.range(params.range("wander", (0.0, 8.0))).max(0.0);
        let grade_weight = rng.range(params.range("grade_weight", (4.0, 8.0))).max(0.0);
        let dead_end_roll = rng.unit();
        let dead_end_length = rng.range(params.range("dead_end_length", (150.0, 300.0))).max(40.0);
        let (route_seed, place_seed, jitter_seed) = (rng.next_u64(), rng.next_u64(), rng.next_u64());
        let dead_end = params.number("dead_end", 0.0).clamp(0.0, 1.0);
        let clearance = params.number("clearance", 6.0).max(0.0);
        let road_ground = crate::ground_types::GROUND_TYPES.iter().filter(|(n, _)| *n == "road").map(|(_, c)| *c).collect();
        let unpaint = paint_channels(params).map(|channels| Unpaint {
            channels,
            reach: params.number("paint_reach", 8.0).max(0.0),
            ground: road_ground,
            near: vec![],
        });

        let turn = params.number("turn", 20.0).max(0.0);
        let s = RouteSettings { grade_weight, turn, ..RouteSettings::default() };
        let outside = cl.distance_to(&[Claim::Outside]);
        let ground = |x: f64, z: f64| g.sample(&cx.heights, x, z) / g.unit_scale;
        let wet = |x: f64, z: f64| cl.has(x, z, Claim::Water);
        let allowed = |x: f64, z: f64| match cl.cell_at(x, z) {
            Some(c) => f64::from(outside[c]) >= OUTSIDE_MARGIN_M && !cl.cell_has(c, Claim::Building),
            None => true,
        };
        // How far a place is from the end of the tile's ground for the route: from its mask's outline (a building's place ends it too).
        let edge = |x: f64, z: f64| match cl.cell_at(x, z) {
            Some(c) if cl.cell_has(c, Claim::Building) => 0.0,
            Some(c) => f64::from(outside[c]) - (OUTSIDE_MARGIN_M - s.margin),
            None => f64::INFINITY,
        };
        let way = Way { g, s, ground: &ground, wet: &wet, allowed: &allowed, edge: &edge };

        let links = &cl.road_links;
        let mut lines: Vec<(Vec<[f64; 2]>, String)> = vec![];
        let mut notes = vec![];
        let mut jitter = Rng::new(jitter_seed);
        let mut places = Rng::new(place_seed);
        match links.len() {
            0 if dead_end_roll < dead_end => match dead_end_start(cx, &mut places, &allowed)
                .and_then(|from| way.dead_end(cx, from, dead_end_length, &mut places, route_seed))
            {
                Some(line) => lines.push((way.wandered(&line, 2, 1, wander, &mut jitter), drawn_type.clone())),
                None => notes.push("no room for a dead-end track".to_owned()),
            },
            0 => {}
            1 => match way.dead_end(cx, links[0], dead_end_length, &mut places, route_seed) {
                Some(line) => lines.push((way.wandered(&line, 2, 1, wander, &mut jitter), drawn_type.clone())),
                None => notes.push("no way in from its road link".to_owned()),
            },
            _ => {
                // The two links farthest apart: the through road.
                let mut pair = (0, 1);
                for a in 0..links.len() {
                    for b in a + 1..links.len() {
                        if dist(links[a], links[b]) > dist(links[pair.0], links[pair.1]) {
                            pair = (a, b);
                        }
                    }
                }

                let Some(main) = way.link_to_link(links[pair.0], links[pair.1], route_seed) else {
                    return Err(format!("no way from road link {} to road link {}", pair.0 + 1, pair.1 + 1));
                };
                let main = way.wandered(&main, 2, 2, wander, &mut jitter);

                // Each other link a branch onto it, inside the edge band.
                let mut branches = vec![];
                for (k, &link) in links.iter().enumerate().filter(|&(k, _)| k != pair.0 && k != pair.1) {
                    let Some(onto) = junction(cx, &main, link) else {
                        notes.push(format!("no place on the road for road link {}", k + 1));
                        continue;
                    };
                    match way.branch(link, onto, &main, route_seed ^ k as u64) {
                        Some(line) => branches.push(way.wandered(&line, 2, 1, wander, &mut jitter)),
                        None => notes.push(format!("no way from road link {}", k + 1)),
                    }
                }

                lines.push((main, drawn_type.clone()));
                lines.extend(branches.into_iter().map(|b| (b, drawn_type.clone())));
            }
        }

        // The roads, their corridors claimed.
        let mut roads = vec![];
        let mut claims = vec![];
        for (k, (points, road_type)) in lines.into_iter().enumerate() {
            let width = type_width(&road_type) * width_times;
            let half = width * 0.5 + clearance;
            for j in 0..cl.nz {
                for i in 0..cl.nx {
                    if distance_to_line(cl.centre(i, j), &points) < half {
                        claims.push((j * cl.nx + i, Claim::Road));
                    }
                }
            }

            let fences = if fenced { "both" } else { "none" }.to_owned();
            roads.push(GenRoad { points, road_type, width, fences, fence_damage, seed: (route_seed.wrapping_add(k as u64)) % 10_000 });
        }

        let summary = match roads.first() {
            None if links.is_empty() => "roads: none (no road links)".to_owned(),
            None => "roads: none".to_owned(),
            Some(r) => format!(
                "roads: {} {} road(s), {:.1} m wide{}, {}",
                roads.len(),
                r.road_type,
                r.width,
                if fenced { format!(", fenced ({:.0} % destroyed)", fence_damage * 100.0) } else { String::new() },
                match links.len() {
                    0 => "a dead end (no road links)".to_owned(),
                    1 => "from its road link".to_owned(),
                    n => format!("from {n} road links"),
                }
            ),
        };
        let summary = if notes.is_empty() { summary } else { format!("{summary} ({})", notes.join(", ")) };
        Ok(Output { roads, claims, unpaint, summary, ..Output::default() })
    }
}

/// What a road is routed over.
struct Way<'a> {
    g: &'a super::Grid,
    s: RouteSettings,

    /// The ground (metres), the water, the places a road may go.
    ground: &'a dyn Fn(f64, f64) -> f64,
    wet: &'a dyn Fn(f64, f64) -> bool,
    allowed: &'a dyn Fn(f64, f64) -> bool,

    /// How far a place is from the end of the tile's ground, for the route ([`route_within`]).
    edge: &'a dyn Fn(f64, f64) -> f64,
}

impl Way<'_> {
    /// A routed and simplified way from `from` (going `inward`) to `to` (going `arrive` there, if given).
    fn routed(&self, from: [f64; 2], inward: [f64; 2], to: [f64; 2], arrive: Option<[f64; 2]>, seed: u64) -> Option<Vec<[f64; 2]>> {
        let way = route_within(from, inward, to, arrive, self.g.extent, self.ground, self.wet, self.edge, seed, &self.s)?;
        Some(simplify(&way, self.wet, self.s.tolerance))
    }

    /// From one link to another: each end straight in from its link, the way between them routed.
    fn link_to_link(&self, a: [f64; 2], b: [f64; 2], seed: u64) -> Option<Vec<[f64; 2]>> {
        let (ia, ib) = (inward(a, self.g.extent), inward(b, self.g.extent));
        let (sa, sb) = (step(a, ia, STUB_M), step(b, ib, STUB_M));
        let mid = self.routed(sa, ia, sb, Some([-ib[0], -ib[1]]), seed)?;
        let mut line = vec![a];
        line.extend(mid);
        line.push(b);
        Some(line)
    }

    /// From a link to a place on the road `main`: straight in from the link, then routed, ending where it first comes onto the road
    /// (on it, at its nearest place), not along it.
    fn branch(&self, link: [f64; 2], onto: [f64; 2], main: &[[f64; 2]], seed: u64) -> Option<Vec<[f64; 2]>> {
        let i = inward(link, self.g.extent);
        let from = step(link, i, STUB_M);
        let mut way = route_within(from, i, onto, None, self.g.extent, self.ground, self.wet, self.edge, seed, &self.s)?;
        if let Some(at) = way.iter().position(|&q| dist(q, link) > STUB_M * 2.0 && distance_to_line(q, main) < JOIN_M) {
            way.truncate(at + 1);
            way[at] = nearest_point(way[at], main);
        }

        let mut line = vec![link];
        line.extend(simplify(&way, self.wet, self.s.tolerance));
        Some(line)
    }

    /// From a link to a place on the tile: straight in from the link, then routed.
    fn link_in(&self, link: [f64; 2], to: [f64; 2], seed: u64) -> Option<Vec<[f64; 2]>> {
        let i = inward(link, self.g.extent);
        let mut line = vec![link];
        line.extend(self.routed(step(link, i, STUB_M), i, to, None, seed)?);
        Some(line)
    }

    /// From a place on an edge (a link) to the highest of the places tried about `length` metres in, off the edge band, the water and
    /// what the tile holds.
    fn dead_end(&self, cx: &Context, from: [f64; 2], length: f64, rng: &mut Rng, seed: u64) -> Option<Vec<[f64; 2]>> {
        let g = self.g;
        let i = inward(from, g.extent);
        let mut best: Option<([f64; 2], f64)> = None;
        for _ in 0..END_TRIES {
            let turn = rng.range((-0.7, 0.7));
            let reach = length * rng.range((0.75, 1.15));
            let (c, s) = (turn.cos(), turn.sin());
            let dir = [i[0] * c - i[1] * s, i[0] * s + i[1] * c];
            let q = step(from, dir, reach);
            let free = cx.claims.free_of(q[0], q[1], &[Claim::Water, Claim::Building, Claim::Outside, Claim::Road]);
            if !free || cx.claims.edge_distance(q[0], q[1], g.extent) < super::EDGE_BAND_M || !(self.allowed)(q[0], q[1]) {
                continue;
            }

            let h = (self.ground)(q[0], q[1]);
            if best.is_none_or(|(_, b)| h > b) {
                best = Some((q, h));
            }
        }

        self.link_in(from, best?.0, seed)
    }

    /// A line's points moved sideways by up to `wander` metres each, where the grade on either side stays within the road's maximum
    /// (or no worse than it was), the place is the road's and dry; the first `keep_start` and last `keep_end` points stay.
    fn wandered(&self, line: &[[f64; 2]], keep_start: usize, keep_end: usize, wander: f64, rng: &mut Rng) -> Vec<[f64; 2]> {
        // No hairpins: a free point turning sharper than a road can goes, where the way straight past it is the road's and dry.
        let mut line = line.to_vec();
        loop {
            let n = line.len();
            let worst = (keep_start.max(1)..n.saturating_sub(keep_end.max(1)))
                .map(|k| (k, turn_deg(line[k - 1], line[k], line[k + 1])))
                .filter(|&(k, t)| t > HAIRPIN_DEG && self.clear(line[k - 1], line[k + 1]))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            match worst {
                Some((k, _)) => {
                    line.remove(k);
                }
                None => break,
            }
        }

        // The points kept apart (those kept as they are stay).
        let n = line.len();
        let mut out: Vec<[f64; 2]> = vec![];
        for (k, &p) in line.iter().enumerate() {
            let fixed = k < keep_start || k + keep_end >= n;
            if fixed || out.last().is_none_or(|&last| dist(last, p) >= MIN_SPACING_M) {
                out.push(p);
            }
        }

        // A free point too near the fixed end goes.
        if out.len() > keep_start + keep_end && n > keep_end {
            let first_end = out.len() - keep_end;
            if first_end > keep_start && dist(out[first_end - 1], out[first_end]) < MIN_SPACING_M {
                out.remove(first_end - 1);
            }
        }

        if wander <= 0.0 || out.len() < keep_start + keep_end + 1 {
            return subdivided(&out);
        }

        let margin = self.s.margin;
        let e = self.g.extent;
        for k in keep_start..out.len() - keep_end {
            let (a, p, b) = (out[k - 1], out[k], out[k + 1]);
            let reach = wander.min(WANDER_SHARE * dist(a, p).min(dist(p, b)));
            let offset = rng.range((-reach, reach));
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dz);
            if len < 1e-6 {
                continue;
            }

            let q = [p[0] - dz / len * offset, p[1] + dx / len * offset];
            let inside = q[0] >= margin && q[1] >= margin && q[0] <= e.0 - margin && q[1] <= e.1 - margin;
            if !inside || !(self.allowed)(q[0], q[1]) || (self.wet)(q[0], q[1]) {
                continue;
            }

            // Its turns, and its neighbours': no sharper than the most allowed, or than they were.
            let turns = |q: [f64; 2]| {
                let before = if k >= 2 { turn_deg(out[k - 2], a, q) } else { 0.0 };
                let after = if k + 2 < out.len() { turn_deg(q, b, out[k + 2]) } else { 0.0 };
                before.max(turn_deg(a, q, b)).max(after)
            };
            let grade_before = self.grade(a, p).max(self.grade(p, b));
            let grade_after = self.grade(a, q).max(self.grade(q, b));
            if grade_after <= self.s.max_grade.max(grade_before) && turns(q) <= MAX_TURN_DEG.max(turns(p)) {
                out[k] = q;
            }
        }

        subdivided(&out)
    }

    /// Whether a straight stretch is the road's ground and dry all along (sampled).
    fn clear(&self, a: [f64; 2], b: [f64; 2]) -> bool {
        let n = ((dist(a, b) / GRADE_STEP_M).ceil() as usize).max(1);
        (0..=n).all(|k| {
            let t = k as f64 / n as f64;
            let q = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            (self.allowed)(q[0], q[1]) && !(self.wet)(q[0], q[1])
        })
    }

    /// The steepest grade along a stretch (rise over run, sampled).
    fn grade(&self, a: [f64; 2], b: [f64; 2]) -> f64 {
        let len = dist(a, b);
        let n = ((len / GRADE_STEP_M).ceil() as usize).max(1);
        let at = |t: f64| (self.ground)(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
        (0..n).map(|k| (at((k + 1) as f64 / n as f64) - at(k as f64 / n as f64)).abs() / (len / n as f64).max(1e-6)).fold(0.0, f64::max)
    }
}

/// A dead-end track's start on a tile with no road link: the middle part of an edge, on the tile's own ground.
fn dead_end_start(cx: &Context, rng: &mut Rng, allowed: &dyn Fn(f64, f64) -> bool) -> Option<[f64; 2]> {
    let e = cx.grid.extent;
    for _ in 0..END_TRIES {
        let side = (rng.unit() * 4.0) as u32;
        let t = rng.range((0.3, 0.7));
        let p = match side {
            0 => [0.0, t * e.1],
            1 => [t * e.0, 0.0],
            2 => [e.0, t * e.1],
            _ => [t * e.0, e.1],
        };
        let q = step(p, inward(p, e), STUB_M);
        if allowed(q[0], q[1]) && cx.claims.free_of(q[0], q[1], &[Claim::Water, Claim::Outside]) {
            return Some(p);
        }
    }

    None
}

/// Where a branch from `link` meets the road `main`: its nearest place inside the edge band (else anywhere on it but its ends).
fn junction(cx: &Context, main: &[[f64; 2]], link: [f64; 2]) -> Option<[f64; 2]> {
    let mut samples = vec![];
    for w in main.windows(2) {
        let n = ((dist(w[0], w[1]) / GRADE_STEP_M).ceil() as usize).max(1);
        samples.extend((0..n).map(|k| {
            let t = k as f64 / n as f64;
            [w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t]
        }));
    }

    let inside = |p: &&[f64; 2]| cx.claims.edge_distance(p[0], p[1], cx.grid.extent) >= super::EDGE_BAND_M;
    let nearest = |it: &mut dyn Iterator<Item = &[f64; 2]>| it.min_by(|a, b| dist(**a, link).total_cmp(&dist(**b, link))).copied();
    let ends = STUB_M * 2.0;
    nearest(&mut samples.iter().filter(inside))
        .or_else(|| nearest(&mut samples.iter().filter(|p| dist(**p, main[0]) > ends && dist(**p, main[main.len() - 1]) > ends)))
}

/// The way into the tile from the edge nearest to a place (a unit direction).
fn inward(p: [f64; 2], extent: (f64, f64)) -> [f64; 2] {
    let edge = [p[0], p[1], extent.0 - p[0], extent.1 - p[1]];
    match (0..4).min_by(|&a, &b| edge[a].total_cmp(&edge[b])) {
        Some(0) => [1.0, 0.0],
        Some(1) => [0.0, 1.0],
        Some(2) => [-1.0, 0.0],
        _ => [0.0, -1.0],
    }
}

/// A line with each stretch longer than [`MAX_STRETCH_M`] cut into equal parts: a road's curve is a uniform Catmull-Rom through its
/// points, which loops past a point whose stretches differ much in length.
fn subdivided(line: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out = line.first().copied().into_iter().collect::<Vec<_>>();
    for w in line.windows(2) {
        let n = ((dist(w[0], w[1]) / MAX_STRETCH_M).ceil() as usize).max(1);
        out.extend((1..=n).map(|k| {
            let t = k as f64 / n as f64;
            [w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t]
        }));
    }

    out
}

/// How far a line turns at `b`, coming from `a` and going on to `c` (degrees, 0 straight on).
fn turn_deg(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
    let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
    if lu < 1e-9 || lv < 1e-9 {
        return 0.0;
    }

    ((u[0] * v[0] + u[1] * v[1]) / (lu * lv)).clamp(-1.0, 1.0).acos().to_degrees()
}

/// The place on a line nearest to a point.
fn nearest_point(p: [f64; 2], line: &[[f64; 2]]) -> [f64; 2] {
    let mut best = (f64::INFINITY, p);
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dz * dz;
        let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let q = [a[0] + dx * t, a[1] + dz * t];
        if dist(p, q) < best.0 {
            best = (dist(p, q), q);
        }
    }

    best.1
}

fn step(p: [f64; 2], dir: [f64; 2], by: f64) -> [f64; 2] {
    [p[0] + dir[0] * by, p[1] + dir[1] * by]
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// A road type's own width (metres): the road types' table, else dirt's.
fn type_width(road_type: &str) -> f64 {
    crate::road_dirt::styles().iter().find(|s| s.name == road_type).map_or(crate::road_dirt::DIRT.width, |s| s.width)
}

/// The blend channels `paint` names (0 to 15), None with none.
pub(crate) fn paint_channels(params: &Params) -> Option<Vec<usize>> {
    let channels = match params.0.get("paint") {
        Some(toml::Value::Array(a)) => a.iter().filter_map(toml::Value::as_integer).collect::<Vec<_>>(),
        Some(toml::Value::Integer(i)) => vec![*i],
        _ => vec![],
    };
    let channels = channels.into_iter().filter(|c| (0..16).contains(c)).map(|c| c as usize).collect::<Vec<_>>();
    (!channels.is_empty()).then_some(channels)
}

/// Takes a kit's paint off a blend map (`blend`: 16 weights a pixel, row after row, `w` x `h` pixels of `mpp` metres, the first
/// `border` metres before the tile's corner): the pixels whose weight in the paint's channels is over a fifth (where
/// [`Unpaint::takes`] them), and those within its reach of them, take the ground around them, filled in from the outside of that region
/// inwards (each pixel the mean of its neighbours outside it or filled already). The pixels changed and their new weights (summing to
/// 65535), in order.
#[must_use]
pub fn unpaint(blend: &[u16], w: u32, h: u32, mpp: f64, border: f64, u: &Unpaint) -> Vec<(u32, u32, [u16; 16])> {
    let (w, h) = (w as usize, h as usize);
    let n = w * h;
    if blend.len() < n * 16 || u.channels.is_empty() {
        return vec![];
    }

    // The painted pixels, then the region within reach of them.
    let painted = (0..n)
        .map(|i| {
            u.channels.iter().map(|&c| f64::from(blend[i * 16 + c])).sum::<f64>() / 65535.0 > PAINT_THRESHOLD
                && u.takes([(i % w) as f64 * mpp - border, (i / w) as f64 * mpp - border])
        })
        .collect::<Vec<_>>();
    if !painted.contains(&true) {
        return vec![];
    }

    let reach = u.reach / mpp.max(1e-6);
    let from_paint = chamfer(&painted, w, h);
    let region = from_paint.iter().map(|&d| d <= reach).collect::<Vec<_>>();
    let to_edge = chamfer(&region.iter().map(|r| !r).collect::<Vec<_>>(), w, h);

    // Filled in from the outside inwards.
    let mut order = (0..n).filter(|&i| region[i]).collect::<Vec<_>>();
    order.sort_by(|&a, &b| to_edge[a].total_cmp(&to_edge[b]).then(a.cmp(&b)));
    let mut out = blend[..n * 16].to_vec();
    let mut known = region.iter().map(|r| !r).collect::<Vec<_>>();
    let mut changed = vec![];
    for &i in &order {
        let (x, y) = (i % w, i / w);
        let mut sum = [0.0f64; 16];
        let mut count = 0.0;
        for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
            let (u, v) = (x as i64 + dx, y as i64 + dy);
            if u < 0 || v < 0 || u >= w as i64 || v >= h as i64 {
                continue;
            }

            let j = v as usize * w + u as usize;
            if known[j] {
                for (s, &o) in sum.iter_mut().zip(&out[j * 16..j * 16 + 16]) {
                    *s += f64::from(o);
                }
                count += 1.0;
            }
        }

        if count == 0.0 {
            continue;
        }

        let mut px = [0u16; 16];
        for (p, s) in px.iter_mut().zip(&sum) {
            *p = (s / count).round().min(65535.0) as u16;
        }

        // A pixel sums to 65535: what the rounding left goes on its strongest channel.
        let total = px.iter().map(|&v| i64::from(v)).sum::<i64>();
        if let Some(top) = px.iter_mut().max() {
            *top = (i64::from(*top) + 65535 - total).clamp(0, 65535) as u16;
        }

        out[i * 16..i * 16 + 16].copy_from_slice(&px);
        known[i] = true;
        changed.push((x as u32, y as u32, px));
    }

    changed
}

/// How far each pixel is from the nearest that `from` takes (pixels; 8-way chamfer), infinite with none.
fn chamfer(from: &[bool], w: usize, h: usize) -> Vec<f64> {
    let mut d = from.iter().map(|&f| if f { 0.0 } else { f64::INFINITY }).collect::<Vec<_>>();
    let diag = std::f64::consts::SQRT_2;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            for (dx, dy, c) in [(-1i64, 0i64, 1.0), (0, -1, 1.0), (-1, -1, diag), (1, -1, diag)] {
                let (u, v) = (x as i64 + dx, y as i64 + dy);
                if u >= 0 && v >= 0 && u < w as i64 {
                    d[i] = d[i].min(d[v as usize * w + u as usize] + c);
                }
            }
        }
    }

    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            for (dx, dy, c) in [(1i64, 0i64, 1.0), (0, 1, 1.0), (1, 1, diag), (-1, 1, diag)] {
                let (u, v) = (x as i64 + dx, y as i64 + dy);
                if u >= 0 && u < w as i64 && v < h as i64 {
                    d[i] = d[i].min(d[v as usize * w + u as usize] + c);
                }
            }
        }
    }

    d
}

#[cfg(test)]
mod tests {
    use super::super::profile::{Profile, StageConfig};
    use super::super::record::Record;
    use super::super::run;
    use super::super::tests::{claims_of, grid};
    use super::*;

    fn profile(roads: &str) -> Profile {
        let stage =
            |kind: &str, params: &str| StageConfig { kind: kind.to_owned(), id: String::new(), params: toml::from_str(params).unwrap() };
        Profile {
            name: "test".to_owned(),
            description: String::new(),
            tile_sets: vec![],
            relief: (40.0, 60.0),
            stages: vec![stage("landform", "droplets = 0\ntalus = 90"), stage("roads", roads)],
        }
    }

    fn roads_of(p: &Profile, claims: super::super::claims::Claims, seed: u64) -> Output {
        let g = grid(4);
        let outs = run(p, &g, &vec![0.0; g.pixels()], claims, &Record { seed, ..Record::default() }, &|_| false).unwrap();
        outs[1].output.clone()
    }

    #[test]
    fn a_road_runs_from_link_to_link_and_a_third_link_branches_onto_it() {
        let g = grid(4);
        let mut claims = claims_of(&g);
        claims.road_links = vec![[0.0, 192.0], [512.0, 320.0]];
        let p = profile("type = \"dirt\"\nwander = [4, 8]\nfences = 1");
        for seed in 1..4 {
            let out = roads_of(&p, claims.clone(), seed);
            assert_eq!(out.roads.len(), 1, "seed {seed}: {}", out.summary);
            let r = &out.roads[0];
            assert_eq!((r.points[0], r.points[r.points.len() - 1]), ([0.0, 192.0], [512.0, 320.0]));
            // Square to its edges at both ends.
            assert_eq!(r.points[1], [STUB_M, 192.0]);
            assert_eq!(r.points[r.points.len() - 2], [512.0 - STUB_M, 320.0]);
            assert!((r.width - 6.0 * 0.9..=6.0 * 1.15).contains(&r.width) && r.fences == "both" && r.road_type == "dirt");
            assert!(!out.claims.is_empty() && out.unpaint.is_none());
            assert_eq!(out, roads_of(&p, claims.clone(), seed), "deterministic");
        }

        claims.road_links.push([320.0, 512.0]);
        for seed in 1..6 {
            for r in &roads_of(&p, claims.clone(), seed).roads {
                assert!(r.points.windows(2).all(|w| dist(w[0], w[1]) <= MAX_STRETCH_M + 1e-9), "seed {seed}: {:?}", r.points);
                for w in r.points.windows(3) {
                    // No hairpins (a road's own corners round off turns up to about a right angle).
                    assert!(turn_deg(w[0], w[1], w[2]) < 90.0, "seed {seed}: a sharp turn at {:?} in {:?}", w[1], r.points);
                }
            }
        }

        let out = roads_of(&p, claims, 2);
        assert_eq!(out.roads.len(), 2, "{}", out.summary);
        let (main, branch) = (&out.roads[0].points, &out.roads[1].points);
        assert_eq!(branch[0], [320.0, 512.0]);
        let end = branch[branch.len() - 1];
        assert!(distance_to_line(end, main) < 0.5, "the branch ends on the road: {end:?}");
    }

    #[test]
    fn a_tile_without_links_gets_a_dead_end_track_by_its_chance() {
        let g = grid(4);
        let none = roads_of(&profile("dead_end = 0"), claims_of(&g), 3);
        assert!(none.roads.is_empty() && none.summary.contains("no road links"), "{}", none.summary);
        for seed in 1..4 {
            let out = roads_of(&profile("dead_end = 1\ntype = \"dirt_track\"\npaint = [8]"), claims_of(&g), seed);
            assert_eq!(out.roads.len(), 1, "seed {seed}: {}", out.summary);
            let r = &out.roads[0];
            assert_eq!(r.road_type, "dirt_track");
            let (a, b) = (r.points[0], r.points[r.points.len() - 1]);
            assert!(a[0].min(a[1]).min(512.0 - a[0]).min(512.0 - a[1]) < 1e-9, "starts on an edge: {a:?}");
            assert!(b[0].min(b[1]).min(512.0 - b[0]).min(512.0 - b[1]) >= super::super::EDGE_BAND_M, "ends inside: {b:?}");
            let u = out.unpaint.as_ref().unwrap();
            assert_eq!((u.channels.as_slice(), u.reach, u.ground.as_slice()), (&[8][..], 8.0, &[[255, 96, 0]][..]));
        }
    }

    #[test]
    fn a_road_keeps_to_a_masked_tiles_own_ground() {
        let g = grid(4);
        let mut claims = claims_of(&g);
        // An L: the top right quarter is the neighbours'.
        claims.mask_out(|p| p[0] > 256.0 && p[1] < 256.0, super::super::EDGE_BAND_M);
        claims.road_links = vec![[0.0, 64.0], [448.0, 512.0]];
        for seed in 1..4 {
            let out = roads_of(&profile("wander = 10"), claims.clone(), seed);
            let r = &out.roads[0];
            for w in r.points.windows(2) {
                for k in 0..=20 {
                    let t = f64::from(k) / 20.0;
                    let q = [w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t];
                    assert!(!(q[0] > 262.0 && q[1] < 250.0), "seed {seed}: {q:?} is outside the mask");
                }
            }
        }
    }

    #[test]
    fn the_kits_painted_road_takes_the_ground_around_it() {
        let (w, h) = (40u32, 30u32);
        let mut blend = vec![0u16; (w * h * 16) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 16) as usize;
                if y == 15 {
                    blend[i + 8] = 65535;
                } else if (y as i32 - 15).abs() <= 2 {
                    (blend[i + 9], blend[i + 6]) = (30000, 35535);
                } else {
                    blend[i + 6] = 65535;
                }
            }
        }

        let changed = unpaint(&blend, w, h, 1.0, 0.0, &Unpaint { channels: vec![8], reach: 3.0, ..Unpaint::default() });
        // The line and 3 pixels either side of it.
        assert_eq!(changed.len(), (w * 7) as usize);
        for (_, y, px) in &changed {
            assert!((12..=18).contains(y));
            assert_eq!(px.iter().map(|&v| u32::from(v)).sum::<u32>(), 65535);
            assert!(px[8] == 0 && px[6] > 60000, "{px:?}");
        }

        assert!(unpaint(&blend, w, h, 1.0, 0.0, &Unpaint { channels: vec![3], reach: 3.0, ..Unpaint::default() }).is_empty());

        // Near a line only: the paint's left half (x under 20) taken off, the rest kept.
        let near = Unpaint { channels: vec![8], reach: 3.0, near: vec![vec![[0.0, 15.0, 1.0], [12.0, 15.0, 1.0]]], ..Unpaint::default() };
        let changed = unpaint(&blend, w, h, 1.0, 0.0, &near);
        assert!(!changed.is_empty() && changed.iter().all(|(x, ..)| *x < 20), "{:?}", changed.iter().map(|c| c.0).max());
    }
}
