//! The rivers stage (docs/plans/tile_generator.md, Phase 8): a river tile's kit river replaced by a meandering one between the same ends.
//!
//! Each kit river ([`Claims::old_rivers`]) gives one new river. An end of the kit river by a river link ([`Claims::river_links`]) is
//! that link's (its water and its width the link's); an end inside the tile (a river start's spring, a mouth's sea, the place where a
//! Y tile's rivers meet) stays where the kit has it, so river starts, mouths and Y tiles keep their layout. Between its ends the river
//! runs along `river_tile_gen::river_line` (square to the edges at the links, meandering by `meander`), its width `width` varied by
//! `width_variation` along it (the link's width at a link). Its corners are cut and its bends eased until each turns on at least 1.5
//! times its half width, so the inner bank never folds.
//!
//! The ground: the kit river's old bed is filled from its banks (the region within `fill_reach` of its water, filled from the outside
//! in, then smoothed); the new river's valley floor is put a little over its water (`floor` metres) along its line (to `bank` past its
//! water), the ground beyond lowered towards it out to `valley` metres (never raised there). Both fade out over the edge band: at the
//! links, where the old and the new river both join the neighbour, the kit's ground stays. The editor cuts the river's bed itself.
//!
//! It claims [`Claim::Water`] along the new river (to `bank` past its water) and gives back the kit river's water elsewhere; the kit's
//! bed paint (blend channels `paint`, `paint_reach` round them) and its water ground types are taken off near the kit river.
//!
//! On every other tile it does nothing: a tile with no kit river (a river mouth whose river is carved and painted, a big masked start
//! tile with meshes alone) is left as it is.
//!
//! The river's shore: a shore biome (`shore_biome`, weights by name), its reeds and stones (`reeds`, `stones`: weights by amount,
//! `shores::AMOUNTS`), a cliff bank on the outer side of its sharpest bend by `cliff_bank` (a chance), and, on a tile with no road link,
//! a ford near the middle (`ford_length` metres long).
//!
//! Settings (a range drawn by the seed, or one number): `meander` (a share of the river's length, 0 to 0.6), `width` (metres),
//! `width_variation` (a share), `cliff_bank` (0 to 1), `valley` (metres), `ford_length` (metres); `floor` (metres, 1), `bank` (metres,
//! 8), `fill_reach` (metres, 12), `paint` (blend channels), `paint_reach` (metres, 6).

use super::claims::{Claim, OldRiver, RiverLink};
use super::noise::{Rng, fbm};
use super::profile::Params;
use super::{Context, GenRiver, Knob, KnobKind, KnobUnit, Output, Stage};
use crate::river_tile_gen::{LineSettings, LinkEnd, ford_place, nearest_on_line, outer_bend, river_line};

pub struct Rivers;

/// How near a link a kit river's end is joined to it (metres: half a cell).
const LINK_REACH_M: f64 = 64.0;

/// How far an end runs straight before it may bend (metres): at a link (square to the edge, as the neighbour's river), and at an
/// end inside the tile (along the kit river's way there).
const STRAIGHT_AT_LINK_M: f64 = 50.0;
const STRAIGHT_INSIDE_M: f64 = 20.0;

/// How near another kit river's water an end inside the tile meets it (metres).
const MEET_REACH_M: f64 = 10.0;

/// How many times the line's corners are cut (Chaikin): a turn spread over its legs, so that the river's inner bank does not fold
/// where it turns hard (the straight run from a link on a corner tile meeting the run to the next edge).
const CORNER_CUTS: usize = 3;

/// The tightest bend, as a multiple of the river's half width there, and the most passes that ease the bends toward it.
const BEND_RADIUS_OF_HALF: f64 = 1.5;
const BEND_PASSES: usize = 60;

/// How far apart the river's points are along it (metres), and the samples of the dense line the valley, the bends and the ford are
/// measured on.
const POINT_STEP_M: f64 = 25.0;
const DENSE_STEP_M: f64 = 4.0;

/// How far from each end the width goes from the end's to the river's (metres).
const WIDTH_BLEND_M: f64 = 60.0;

/// The shortest ford (metres).
const MIN_FORD_M: f64 = 5.0;

/// The smallest width a point takes (metres).
const MIN_WIDTH_M: f64 = 4.0;

/// The cliff bank: how many of the dense line's samples it runs along, and how many it keeps off the ford.
const CLIFF_SAMPLES: usize = 18;
const FORD_CLEAR_OF_CLIFF: usize = 6;

/// Passes of smoothing over the filled bed.
const FILL_SMOOTHING: usize = 4;

/// The salts of the stage's noises.
const WIDTH_SALT: u64 = 0x5eed_0008_71de_0001;

impl Stage for Rivers {
    fn kind(&self) -> &'static str {
        "rivers"
    }

    fn knobs(&self) -> &'static [Knob] {
        &[
            Knob {
                key: "meander",
                label: "Meander",
                help: "How far the river swings to the sides, as a share of its length",
                kind: KnobKind::Number { min: 0.0, max: 0.6, whole: false, unit: KnobUnit::Share },
            },
            Knob {
                key: "width",
                label: "Width",
                help: "The river's full width away from its links (at a link it is the link's)",
                kind: KnobKind::Number { min: 8.0, max: 60.0, whole: false, unit: KnobUnit::Metres },
            },
            Knob {
                key: "width_variation",
                label: "Width variation",
                help: "How much the width changes along the river, as a share of it",
                kind: KnobKind::Number { min: 0.0, max: 0.6, whole: false, unit: KnobUnit::Share },
            },
            Knob { key: "shore_biome", label: "Shore", help: "The shore biome along the river's water", kind: KnobKind::Choice },
            Knob { key: "reeds", label: "Reeds", help: "How thick the reeds along the shore are", kind: KnobKind::Choice },
            Knob { key: "stones", label: "Stones", help: "How many stones lie along the shore", kind: KnobKind::Choice },
            Knob {
                key: "cliff_bank",
                label: "Cliff bank",
                help: "The chance of a cliff bank on the outer side of the river's sharpest bend",
                kind: KnobKind::Number { min: 0.0, max: 1.0, whole: false, unit: KnobUnit::Share },
            },
        ]
    }

    fn run(&self, cx: &Context, params: &Params, seed: u64) -> Result<Output, String> {
        let g = cx.grid;
        let cl = &cx.claims;
        let mut rng = Rng::new(seed);

        // Every draw is made whatever the tile has, so a setting changes its own draw alone.
        let meander = rng.range(params.range("meander", (0.15, 0.3))).clamp(0.0, 0.6);
        let width = rng.range(params.range("width", (26.0, 38.0))).max(MIN_WIDTH_M);
        let variation = rng.range(params.range("width_variation", (0.1, 0.25))).clamp(0.0, 0.6);
        let shores = params.weights("shore_biome", &[(crate::shores::RIVER_SHORE, 1.0)]);
        let shore_biome = super::features::pick(&mut rng, &shores).unwrap_or(crate::shores::RIVER_SHORE).to_owned();
        let reeds = params.weights("reeds", &[("few", 1.0), ("some", 2.0), ("thick", 1.0)]);
        let reeds = super::features::pick(&mut rng, &reeds).unwrap_or("some").to_owned();
        let stones = params.weights("stones", &[("few", 1.0), ("some", 2.0)]);
        let stones = super::features::pick(&mut rng, &stones).unwrap_or("some").to_owned();
        let cliff_chance = rng.range(params.range("cliff_bank", (0.3, 0.6))).clamp(0.0, 1.0);
        let cliff_roll = rng.unit();
        let valley = rng.range(params.range("valley", (45.0, 70.0))).max(10.0);
        let ford_length = rng.range(params.range("ford_length", (24.0, 40.0))).max(MIN_FORD_M);
        let (line_seed, width_seed, ford_seed) = (rng.next_u64(), rng.next_u64(), rng.next_u64());
        let floor_m = params.number("floor", 1.0);
        let bank = params.number("bank", 8.0).max(0.0);
        let fill_reach = params.number("fill_reach", 12.0).max(0.0);
        let unpaint = super::roads::paint_channels(params).map(|channels| super::roads::Unpaint {
            channels,
            reach: params.number("paint_reach", 6.0).max(0.0),
            ground: crate::ground_types::GROUND_TYPES.iter().filter(|(n, _)| n.ends_with("water")).map(|(_, c)| *c).collect(),
            near: cl.old_rivers.iter().map(|r| r.points.iter().map(|p| [p[0], p[1], p[2]]).collect()).collect(),
        });

        if cl.old_rivers.is_empty() {
            return Ok(Output { summary: "rivers: no kit river to replace, the tile's left as it is".to_owned(), ..Output::default() });
        }

        // The new rivers' lines, each between its kit river's ends. An end inside the tile on another kit river's water (where a Y
        // tile's rivers meet) goes onto that river's new line: those rivers are made first.
        let settings = |straight| LineSettings { straight, meander, ..LineSettings::default() };
        let olds = cl.old_rivers.iter().filter(|r| r.points.len() >= 2).collect::<Vec<_>>();
        let ends = olds.iter().map(|old| [end_of(old, false, &cl.river_links), end_of(old, true, &cl.river_links)]).collect::<Vec<_>>();
        let meets = |k: usize, e: &End| {
            (!e.joined).then(|| (0..olds.len()).find(|&o| o != k && olds[o].inside(e.end.at) > -MEET_REACH_M)).flatten()
        };
        let mut order = (0..olds.len()).collect::<Vec<_>>();
        order.sort_by_key(|&k| ends[k].iter().any(|e| meets(k, e).is_some()));
        let mut built: Vec<Option<NewRiver>> = (0..olds.len()).map(|_| None).collect();
        for &k in &order {
            let [mut a, mut b] = ends[k].clone();
            for e in [&mut a, &mut b] {
                if let Some(other) = meets(k, e).and_then(|o| built[o].as_ref()) {
                    let (_, at, _) = nearest_on_line(e.end.at, &other.dense);
                    let (i, u) = ((at.floor() as usize).min(other.dense.len() - 2), at.fract());
                    let (p, q) = (other.dense[i], other.dense[i + 1]);
                    e.end.at = [p[0] + (q[0] - p[0]) * u, p[1] + (q[1] - p[1]) * u];
                    e.water = other.floor_at(at / (other.dense.len() - 1) as f64) - other.floor;
                }
            }

            let straight = if a.joined && b.joined { STRAIGHT_AT_LINK_M } else { STRAIGHT_INSIDE_M };
            let line = river_line(a.end, b.end, g.extent, line_seed ^ k as u64, &settings(straight));
            built[k] = Some(NewRiver::new(line, a, b, width, variation, width_seed ^ k as u64, cx.grid.unit_scale * floor_m));
        }

        // Through rivers (link to link) first: the ford goes on the first.
        let mut rivers = built.into_iter().flatten().collect::<Vec<_>>();
        rivers.sort_by_key(|r| !r.through);

        // The ground: the old beds filled, then each new river's valley.
        let mut heights = cx.heights.clone();
        let edge_fade = |p: [f64; 2]| {
            let t = (cl.edge_distance(p[0], p[1], g.extent) / super::EDGE_BAND_M).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let old_bed = |p: [f64; 2]| cl.old_rivers.iter().any(|r| r.inside(p) > -fill_reach);
        let (w, h) = (g.w as usize, g.h as usize);
        let region = (0..w * h).map(|i| old_bed(g.place((i % w) as u32, (i / w) as u32))).collect::<Vec<_>>();
        let filled = fill_in(&heights, &region, w, h);
        for i in (0..w * h).filter(|&i| region[i]) {
            let f = edge_fade(g.place((i % w) as u32, (i / w) as u32));
            heights[i] += (filled[i] - heights[i]) * f as f32;
        }

        for r in &rivers {
            for (i, v) in heights.iter_mut().enumerate() {
                let p = g.place((i % w) as u32, (i / w) as u32);
                let f = edge_fade(p);
                if f <= 0.0 {
                    continue;
                }

                let (d, t) = r.distance(p);
                let core = r.half_at(t) + bank;
                if d >= valley.max(core) {
                    continue;
                }

                let floor = r.floor_at(t) as f32;
                let weight = if d < core {
                    1.0
                } else {
                    let s = ((d - core) / (valley - core).max(1e-6)).clamp(0.0, 1.0);
                    1.0 - s * s * (3.0 - 2.0 * s)
                };
                // Along the river the floor whatever the ground; beyond its banks only lowered.
                if d < core || *v > floor {
                    *v += (floor - *v) * (weight * f) as f32;
                }
            }
        }

        let height = heights.iter().zip(&cx.heights).map(|(a, b)| a - b).collect::<Vec<_>>();

        // The claims: the new rivers' water, the old's given back elsewhere.
        let mut claims = vec![];
        let mut unclaims = vec![];
        for j in 0..cl.nz {
            for i in 0..cl.nx {
                let c = cl.centre(i, j);
                let cell = j * cl.nx + i;
                let wet = rivers.iter().any(|r| {
                    let (d, t) = r.distance(c);
                    d < r.half_at(t) + bank
                });
                if wet {
                    claims.push((cell, Claim::Water));
                } else if cl.cell_has(cell, Claim::Water) && old_bed(c) {
                    unclaims.push((cell, Claim::Water));
                }
            }
        }

        // The shore: a cliff bank on the outer side of the sharpest bend (by the chance), a ford on a tile with no road link.
        let mut out_rivers = vec![];
        let mut said = vec![];
        for (k, r) in rivers.iter().enumerate() {
            let mut bend = (cliff_roll < cliff_chance).then(|| outer_bend(&r.dense, CLIFF_SAMPLES)).flatten();
            let ford = (k == 0 && cl.road_links.is_empty())
                .then(|| {
                    ford_place(&r.dense, g.extent, bend.map(|b| (b.from, b.to)), FORD_CLEAR_OF_CLIFF, ford_seed).or_else(|| {
                        bend = None;
                        ford_place(&r.dense, g.extent, None, 0, ford_seed)
                    })
                })
                .flatten()
                .map(|i| (r.dense[i], ford_length));
            let n = r.points.len();
            let cliffs = bend
                .map(|b| {
                    (2..n.saturating_sub(2))
                        .filter(|&i| {
                            let (_, at, _) = nearest_on_line(r.points[i], &r.dense);
                            at >= b.from as f64 && at <= b.to as f64
                        })
                        .map(|i| (i, b.side))
                        .collect::<Vec<_>>()
                })
                .filter(|c| c.len() >= 2)
                .unwrap_or_default();
            said.push(format!(
                "a river of {n} points, {:.0} m wide{}{}",
                r.widths.iter().sum::<f64>() / n.max(1) as f64,
                if cliffs.is_empty() { String::new() } else { format!(", a cliff bank of {} points", cliffs.len()) },
                ford.map(|(_, l)| format!(", a ford {l:.0} m long")).unwrap_or_default()
            ));
            out_rivers.push(GenRiver {
                points: r.points.clone(),
                widths: r.widths.clone(),
                water: r.water_at_points(),
                cliffs,
                ford,
                shore_biome: shore_biome.clone(),
                reeds: reeds.clone(),
                stones: stones.clone(),
            });
        }

        let summary = format!(
            "rivers: {} in place of the kit's (meander {:.0} %, {shore_biome}, reeds {reeds}, stones {stones})",
            said.join("; "),
            meander * 100.0
        );
        Ok(Output { height: Some(height), rivers: out_rivers, unpaint, claims, unclaims, summary, ..Output::default() })
    }
}

/// A kit river's end as the new river takes it: at a link, the link's place, water and width; inside the tile, the kit's.
#[derive(Clone)]
struct End {
    end: LinkEnd,
    water: f64,
    width: f64,
    joined: bool,
}

/// A kit river's first end (`last`: its last) joined to the nearest river link within [`LINK_REACH_M`], or kept where it is.
fn end_of(old: &OldRiver, last: bool, links: &[RiverLink]) -> End {
    let n = old.points.len();
    let (p, next) = if last { (old.points[n - 1], old.points[n - 2]) } else { (old.points[0], old.points[1]) };
    let link = links
        .iter()
        .map(|l| (l, (l.at[0] - p[0]).hypot(l.at[1] - p[1])))
        .filter(|(_, d)| *d < LINK_REACH_M)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(l, _)| l);
    match link {
        Some(l) => End { end: LinkEnd { at: l.at, inward: l.inward }, water: l.water, width: l.width, joined: true },
        None => {
            let (dx, dz) = (next[0] - p[0], next[1] - p[1]);
            let len = dx.hypot(dz).max(1e-9);
            End { end: LinkEnd { at: [p[0], p[1]], inward: [dx / len, dz / len] }, water: p[3], width: p[2] * 2.0, joined: false }
        }
    }
}

/// A new river: its points, its full width at each, its dense line, and its ends' water (the height map's units) with its floor over it.
struct NewRiver {
    points: Vec<[f64; 2]>,
    widths: Vec<f64>,
    dense: Vec<[f64; 2]>,
    water: (f64, f64),
    floor: f64,

    /// Both its ends at links.
    through: bool,
}

impl NewRiver {
    fn new(line: Vec<[f64; 2]>, a: End, b: End, width: f64, variation: f64, seed: u64, floor: f64) -> Self {
        let rounded = (0..CORNER_CUTS).fold(line, |l, _| cut_corners(&l));
        let mut points = resampled(&rounded, POINT_STEP_M);
        let along = |points: &[[f64; 2]]| {
            let mut along = vec![0.0];
            for w in points.windows(2) {
                along.push(along[along.len() - 1] + (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]));
            }

            along
        };

        let width_at = |along: &[f64]| -> Vec<f64> {
            let length = along[along.len() - 1].max(1e-6);
            along
                .iter()
                .map(|&s| {
                    let t = s / length;
                    let own = (width * (1.0 + variation * 2.0 * fbm(seed ^ WIDTH_SALT, t * 400.0, 0.0, 120.0))).max(MIN_WIDTH_M);
                    let end = a.width + (b.width - a.width) * t;
                    let k = (s.min(length - s) / WIDTH_BLEND_M).clamp(0.0, 1.0);
                    let k = k * k * (3.0 - 2.0 * k);
                    end + (own - end) * k
                })
                .collect()
        };

        let widths = width_at(&along(&points));
        ease_bends(&mut points, &widths);
        let widths = width_at(&along(&points));
        let dense = resampled(&points, DENSE_STEP_M);
        Self { points, widths, dense, water: (a.water, b.water), floor, through: a.joined && b.joined }
    }

    /// How far a place is from the river's line, and how far along it the nearest place is (0 to 1).
    fn distance(&self, p: [f64; 2]) -> (f64, f64) {
        let (d, at, _) = nearest_on_line(p, &self.dense);
        (d, at / (self.dense.len().max(2) - 1) as f64)
    }

    /// Half the river's width that far along it (0 to 1).
    fn half_at(&self, t: f64) -> f64 {
        let f = t.clamp(0.0, 1.0) * (self.widths.len().max(2) - 1) as f64;
        let i = (f.floor() as usize).min(self.widths.len().saturating_sub(2));
        let u = f - i as f64;
        let w = self.widths[i] + (self.widths[(i + 1).min(self.widths.len() - 1)] - self.widths[i]) * u;
        w * 0.5
    }

    /// Its water at each of its points (the height map's units), from one end's to the other's by the distance along it.
    fn water_at_points(&self) -> Vec<f64> {
        let mut along = vec![0.0];
        for w in self.points.windows(2) {
            along.push(along[along.len() - 1] + (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]));
        }

        let length = along[along.len() - 1].max(1e-6);
        along.iter().map(|s| self.water.0 + (self.water.1 - self.water.0) * (s / length)).collect()
    }

    /// The valley's floor that far along it (0 to 1): its water there, from one end's to the other's, and the floor over it.
    fn floor_at(&self, t: f64) -> f64 {
        self.water.0 + (self.water.1 - self.water.0) * t.clamp(0.0, 1.0) + self.floor
    }
}

/// The radius of the circle through three points (infinite on a straight line).
fn turn_radius(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let (ab, bc, ca) = ((b[0] - a[0]).hypot(b[1] - a[1]), (c[0] - b[0]).hypot(c[1] - b[1]), (a[0] - c[0]).hypot(a[1] - c[1]));
    let area2 = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs();
    if area2 < 1e-9 { f64::INFINITY } else { ab * bc * ca / (2.0 * area2) }
}

/// The river's bends eased until each turns on at least `BEND_RADIUS_OF_HALF` times its half width: a point that turns tighter
/// moves toward its neighbours (its ends stay), so that a wide river's inner bank does not fold where the corner cuts leave it
/// turning on its own half width.
fn ease_bends(points: &mut [[f64; 2]], widths: &[f64]) {
    for _ in 0..BEND_PASSES {
        let mut eased = false;
        for i in 1..points.len().saturating_sub(1) {
            let (a, b, c) = (points[i - 1], points[i], points[i + 1]);
            if turn_radius(a, b, c) < widths[i] * 0.5 * BEND_RADIUS_OF_HALF {
                points[i] = [b[0] * 0.5 + (a[0] + c[0]) * 0.25, b[1] * 0.5 + (a[1] + c[1]) * 0.25];
                eased = true;
            }
        }

        if !eased {
            break;
        }
    }
}

/// A line with its corners cut (Chaikin): each stretch's quarter points in place of its corners, its ends kept.
fn cut_corners(line: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if line.len() < 3 {
        return line.to_vec();
    }

    let mix = |a: [f64; 2], b: [f64; 2], t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let mut out = vec![line[0]];
    let n = line.len();
    for i in 0..n - 1 {
        let (a, b) = (line[i], line[i + 1]);
        if i > 0 {
            out.push(mix(a, b, 0.25));
        }

        if i < n - 2 {
            out.push(mix(a, b, 0.75));
        }
    }

    out.push(line[n - 1]);
    out
}

/// A line's points every `step` metres along it (the stretches evened out to its length), its ends kept.
fn resampled(line: &[[f64; 2]], step: f64) -> Vec<[f64; 2]> {
    let mut along = vec![0.0];
    for w in line.windows(2) {
        along.push(along[along.len() - 1] + (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]));
    }

    let length = along[along.len() - 1];
    let n = ((length / step).round() as usize).max(1);
    let mut out = Vec::with_capacity(n + 1);
    let mut seg = 0;
    for k in 0..=n {
        let s = length * k as f64 / n as f64;
        while seg + 2 < along.len() && along[seg + 1] < s {
            seg += 1;
        }

        let span = (along[seg + 1] - along[seg]).max(1e-12);
        let t = ((s - along[seg]) / span).clamp(0.0, 1.0);
        let (a, b) = (line[seg], line[(seg + 1).min(line.len() - 1)]);
        out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
    }

    out[0] = line[0];
    out[n] = line[line.len() - 1];
    out
}

/// The values of a region filled from the values round it: from the outside of the region inwards, each pixel the mean of its 8
/// neighbours outside it or filled already, then smoothed over the region; the others as they are.
fn fill_in(values: &[f32], region: &[bool], w: usize, h: usize) -> Vec<f32> {
    let mut out = values.to_vec();
    let mut known = region.iter().map(|r| !r).collect::<Vec<_>>();
    let neighbours = |i: usize| {
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)].into_iter().filter_map(move |(dx, dy)| {
            let (u, v) = (x + dx, y + dy);
            (u >= 0 && v >= 0 && u < w as i64 && v < h as i64).then(|| v as usize * w + u as usize)
        })
    };

    // Ring by ring from the outside: a pixel is filled once a neighbour is known.
    let mut front = (0..w * h).filter(|&i| region[i] && neighbours(i).any(|j| known[j])).collect::<Vec<_>>();
    while !front.is_empty() {
        let mut next = vec![];
        let mut ring = vec![];
        for &i in &front {
            if known[i] {
                continue;
            }

            let (sum, count) = neighbours(i).filter(|&j| known[j]).fold((0.0f64, 0.0f64), |(s, c), j| (s + f64::from(out[j]), c + 1.0));
            if count > 0.0 {
                ring.push((i, (sum / count) as f32));
            }
        }

        for &(i, v) in &ring {
            out[i] = v;
            known[i] = true;
        }

        for &(i, _) in &ring {
            next.extend(neighbours(i).filter(|&j| region[j] && !known[j]));
        }

        next.sort_unstable();
        next.dedup();
        front = next;
    }

    for _ in 0..FILL_SMOOTHING {
        let before = out.clone();
        for i in (0..w * h).filter(|&i| region[i]) {
            let (sum, count) = neighbours(i).fold((f64::from(before[i]), 1.0f64), |(s, c), j| (s + f64::from(before[j]), c + 1.0));
            out[i] = (sum / count) as f32;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::river_tile_gen::smooth_line;
    use crate::tile_gen::claims::Claims;
    use crate::tile_gen::tests::{claims_of, grid};
    use crate::tile_gen::{Context, Profile, profile};

    fn rivers_of(table: &str, claims: Claims, heights: Vec<f32>, seed: u64) -> Output {
        let g = grid(2);
        let p = Profile { name: "t".to_owned(), description: String::new(), tile_sets: vec![], relief: (0.0, 0.0), stages: vec![] };
        let params = toml::from_str::<toml::Table>(table).unwrap();
        let cx = Context { grid: &g, profile: &p, heights, claims, patches: vec![], known: &|_| false };
        Rivers.run(&cx, &profile::Params(&params), seed).unwrap()
    }

    /// A 2x2 tile with a kit river from its left edge to its right, straight along z = 128, its bed 6 units down and 20 m wide.
    fn river_tile() -> (Claims, Vec<f32>) {
        let g = grid(2);
        let mut claims = claims_of(&g);
        claims.river_links = vec![
            RiverLink { at: [-2.0, 128.0], inward: [1.0, 0.0], water: -6.0, width: 45.0 },
            RiverLink { at: [258.0, 128.0], inward: [-1.0, 0.0], water: -6.0, width: 45.0 },
        ];
        claims.old_rivers = vec![OldRiver { points: vec![[-2.0, 128.0, 10.0, -6.0], [258.0, 128.0, 10.0, -6.0]] }];
        claims.mark_where(Claim::Water, |p| (p[1] - 128.0).abs() < 10.0);
        let heights = (0..g.pixels())
            .map(|i| {
                let [_, z] = g.place((i % g.w as usize) as u32, (i / g.w as usize) as u32);
                if (z - 128.0).abs() < 12.0 { -8.0 } else { 0.0 }
            })
            .collect();
        (claims, heights)
    }

    #[test]
    fn a_kit_river_is_replaced_between_its_links_and_its_old_bed_filled() {
        let g = grid(2);
        let (claims, heights) = river_tile();
        for seed in 1..5 {
            let out = rivers_of("meander = 0.3\npaint = [0, 12]", claims.clone(), heights.clone(), seed);
            assert_eq!(out.rivers.len(), 1, "{}", out.summary);
            let r = &out.rivers[0];
            assert_eq!(r.points[0], [-2.0, 128.0]);
            assert_eq!(r.points[r.points.len() - 1], [258.0, 128.0]);
            assert_eq!(r.widths.len(), r.points.len());
            assert!((r.widths[0] - 45.0).abs() < 1e-9, "the link's width at the link: {}", r.widths[0]);
            assert!(r.ford.is_some(), "no road link: a ford");

            // The old bed, away from the new river and the edges, is filled to about its banks.
            let h = out.height.as_ref().unwrap();
            let new = smooth_line(&r.points, 4);
            let mut filled = 0;
            for (i, v) in h.iter().enumerate() {
                let p = g.place((i % g.w as usize) as u32, (i / g.w as usize) as u32);
                let far_from_new = crate::river_tile_gen::distance_to_line(p, &new) > 80.0;
                if (p[1] - 128.0).abs() < 4.0 && (96.0..160.0).contains(&p[0]) && far_from_new {
                    assert!(heights[i] + v > -2.0, "seed {seed}: the old bed at {p:?} is still {}", heights[i] + v);
                    filled += 1;
                }
            }

            // The meander leaves some of the old bed (seed by seed) away from the new river.
            if filled > 0 {
                assert!(!out.unclaims.is_empty(), "seed {seed}: the old water is given back");
            }

            assert!(!out.claims.is_empty());
            let u = out.unpaint.as_ref().unwrap();
            assert_eq!(u.channels, vec![0, 12]);
            assert!(u.takes([128.0, 128.0]) && !u.takes([128.0, 200.0]));
            assert!(u.ground.contains(&[0, 0, 255]));
        }

        assert_eq!(rivers_of("", claims.clone(), heights.clone(), 3), rivers_of("", claims, heights, 3), "deterministic");
    }

    #[test]
    fn a_river_start_keeps_its_spring_and_a_tile_with_no_kit_river_is_left() {
        let g = grid(2);
        let (mut claims, heights) = river_tile();
        // The kit river starts inside, at (150, 100).
        claims.river_links.truncate(1);
        claims.old_rivers = vec![OldRiver { points: vec![[-2.0, 128.0, 10.0, -6.0], [80.0, 120.0, 8.0, -5.0], [150.0, 100.0, 4.0, -4.0]] }];
        claims.road_links = vec![[128.0, 0.0]];
        let out = rivers_of("cliff_bank = 0", claims.clone(), heights.clone(), 2);
        let r = &out.rivers[0];
        assert_eq!(r.points[r.points.len() - 1], [150.0, 100.0]);
        assert!((r.widths[r.widths.len() - 1] - 8.0).abs() < 1e-9, "the spring's width: {:?}", r.widths.last());
        assert!(r.ford.is_none() && r.cliffs.is_empty());

        claims.old_rivers.clear();
        let none = rivers_of("", claims, heights, 2);
        assert!(none.rivers.is_empty() && none.height.is_none() && none.summary.contains("no kit river"), "{}", none.summary);
        let _ = g;
    }

    #[test]
    fn a_y_tiles_branch_meets_the_new_river() {
        let (mut claims, heights) = river_tile();
        // A branch from the top link down to the river's water at (128, 128).
        claims.river_links.push(RiverLink { at: [128.0, -2.0], inward: [0.0, 1.0], water: -6.0, width: 45.0 });
        claims.old_rivers.insert(0, OldRiver { points: vec![[128.0, -2.0, 10.0, -6.0], [128.0, 125.0, 10.0, -6.0]] });
        for seed in 1..5 {
            let out = rivers_of("meander = 0.4", claims.clone(), heights.clone(), seed);
            assert_eq!(out.rivers.len(), 2);
            let (main, branch) = (&out.rivers[0], &out.rivers[1]);
            assert_eq!(main.points[0], [-2.0, 128.0], "the through river first");
            let end = branch.points[branch.points.len() - 1];
            let d = crate::river_tile_gen::distance_to_line(end, &smooth_line(&main.points, 4));
            assert!(d < 3.0, "seed {seed}: the branch ends {d:.1} m off the river");
        }
    }

    #[test]
    fn a_river_round_a_corner_turns_wider_than_its_half_width() {
        // A corner tile: from the top edge at x = 192 to the right edge at z = 192, the kit river between.
        let (mut claims, heights) = river_tile();
        claims.river_links = vec![
            RiverLink { at: [192.0, -2.0], inward: [0.0, 1.0], water: -6.0, width: 45.0 },
            RiverLink { at: [258.0, 192.0], inward: [-1.0, 0.0], water: -6.0, width: 45.0 },
        ];
        claims.old_rivers =
            vec![OldRiver { points: vec![[192.0, -2.0, 22.5, -6.0], [200.0, 150.0, 22.5, -6.0], [258.0, 192.0, 22.5, -6.0]] }];
        for seed in 1..6 {
            for table in ["meander = 0.3", "meander = 0.3\nwidth = 55"] {
                let out = rivers_of(table, claims.clone(), heights.clone(), seed);
                let r = &out.rivers[0];
                for i in 1..r.points.len() - 1 {
                    let radius = turn_radius(r.points[i - 1], r.points[i], r.points[i + 1]);
                    let half = r.widths[i] * 0.5;
                    assert!(radius > half * 1.2, "{table:?}, seed {seed}: point {i} turns on {radius:.0} m, half its width {half:.0}");
                }
            }
        }
    }

    #[test]
    fn the_old_bed_fills_from_its_banks() {
        let (w, h) = (20, 10);
        let values = (0..w * h).map(|i| if (i / w) == 5 { -10.0 } else { 2.0 }).collect::<Vec<f32>>();
        let region = (0..w * h).map(|i| (i / w) == 5).collect::<Vec<_>>();
        let out = fill_in(&values, &region, w, h);
        for i in (0..w * h).filter(|&i| region[i]) {
            assert!((out[i] - 2.0).abs() < 1e-4, "{}", out[i]);
        }

        assert_eq!(out[0], 2.0);
    }
}
