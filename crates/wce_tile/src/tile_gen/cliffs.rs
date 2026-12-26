//! The cliffs stage (docs/plans/tile_generator.md, P3 and Phase 4): escarpments cut into the ground along its contours, dressed with a
//! cliff set's pieces.
//!
//! A cliff runs along a contour of the ground so far: from a free place it walks both ways along the line of its height (where the
//! ground is flat it keeps its way), until it has its drawn `length` or meets the tile's edge band (`keep`), its water, roads or
//! buildings (`clearance`) or another cliff (`apart`). Its high side is the side the ground climbs to along it. The ground is cut into
//! a step there: the drop (drawn from `drop`, the game's units; a short cliff's lower) dies away over `taper` of the cliff's length at
//! each end (no shorter than 1.1 m a unit of the drop); `low` of it is cut below the line (fading back to the ground over `front`
//! metres; a deep or short cut leaves a ditch in front of the face) and the rest raised above it (flat for `hold` metres behind the
//! rim, then back to the ground over `back`), where the pieces cover the face its ground stairs (a riser for each row of pieces,
//! hidden behind their rock, and a ledge `ledge` metres deep under the row's flat top), elsewhere (a low drop, the ends) a plain slope
//! `face` metres wide. The pieces have no collision (docs/plans/tile_generator.md, "Phase 0 findings"): the step's slope is what stops
//! units.
//!
//! The pieces are laid as Thrones of Britannia lays them: along the line (their local x) `spacing` metres apart, overlapping, their
//! faces (local -z) to the low side, turned up to `turn` degrees and tilted by `tilt` at random; at each place a row of pieces on each
//! riser, the lowest piece whose face reaches it, its flat top a little over the ledge behind it; now and then a low mound from the
//! set's `bases` at the foot (`bases`, a chance a place). Up to 4 rows, each standing for about 80 % of the tallest piece's face, like
//! broken bands of rock. Rock piles lie at the foot (`piles`, a chance a piece), rocks sunk into the ground on the top and at the foot
//! (`rocks`), a pillar stands in front of a cliff now and then (`pillars`, a chance a cliff). The set is the first of `sets` (all, in
//! the table's order, when none) the game's files have a face piece of, with the pieces they have (`cliff_sets`).
//!
//! Settings: `runs` (cliffs, from and to), `length` (metres, from and to), `drop` (the game's units, from and to), `face`, `hold`,
//! `back`, `front` (metres), `low` (0 to 1), `taper` (0 to 0.5), `ledge` (metres), `spacing` (metres, from and to), `turn` (degrees),
//! `tilt` (degrees, from and to; 2 to 6), `piles`, `rocks`, `pillars`, `bases` (chances), `keep`, `clearance`, `apart` (metres),
//! `sets` (names).

use wce_foundation::math::{Double3, Double3x3};

use super::claims::Claim;
use super::cliff_sets::{CliffSet, FacePiece};
use super::noise::{Rng, fbm};
use super::profile::Params;
use super::{Context, GenBuilding, Output, Stage};
use super::{Knob, KnobKind, KnobUnit};

pub struct Cliffs;

/// The step along a contour the walk takes (metres).
const STEP_M: f64 = 3.0;

/// How many walked points either side the walked line is averaged over, and how far a cliff may bend from its middle's heading
/// (degrees) before it is cut there.
const SMOOTH_POINTS: usize = 4;
const MAX_BEND_DEG: f64 = 75.0;

/// How much farther than the nearest a point of a cliff's line may be and still weigh in the drop at a place (metres, a Gaussian's
/// width).
const DROP_BLEND_M: f64 = 10.0;

/// How many points of no drop carry on past each end of a cliff's line (2 m apart) for that blend.
const PAST_POINTS: usize = 25;

/// How long a cliff's end ramps are at least, a unit of its drop (metres; the raised ground's ends slope at about 20 degrees).
const END_RAMP_M: f64 = 1.1;

/// The shortest cliff kept (metres).
const MIN_LENGTH_M: f64 = 40.0;

/// How many free places a cliff is tried from before the stage gives up on it.
const TRIES: usize = 60;

/// How many metres either side of a place its slope is measured over.
const SLOPE_STEP_M: f64 = 2.0;

/// A cliff's line once traced: its points (2 m apart), its normals to its high side, its length.
struct Line {
    points: Vec<[f64; 2]>,
    normals: Vec<[f64; 2]>,
    along: Vec<f64>,
    drop: f64,
    seed: u64,
}

/// The nearest place on a cliff's line to a point: how far along it is (metres), how far off it across its normal there (metres, on
/// its high side; negative on its low side), and how far from it at all.
struct Nearest {
    along: f64,
    side: f64,
    distance: f64,
}

/// The most rows of pieces a face is built of, and how much of its tallest piece's height a row stands for (the rest overlaps).
const MAX_ROWS: usize = 4;
const ROW_SHARE: f64 = 0.8;

/// How far a piece is sunk into the ground (the game's units), and half its length for how far its tilt lifts an end (the game's
/// units; the pieces are 35 to 55 long).
const PIECE_SINK: f64 = 0.3;
const PIECE_HALF_LONG: f64 = 15.0;

/// How much wider a riser of the step is than its pieces' faces are deep, so that the ground stays behind their faces; and at
/// least how wide (metres), so that the height map (a metre a pixel) holds the stairs.
const RISER_SHARE: f64 = 1.6;
const MIN_RISER_M: f64 = 2.0;

/// How far in front of its riser's foot a piece's face stands (metres), and how far its top stands over its ledge (the game's
/// units), so that its rock covers the riser's foot and its top the ledge's edge.
const FACE_AHEAD_M: f64 = 0.3;
const TOP_LIFT: f64 = 0.3;

#[derive(Clone, Copy)]
struct Shape {
    face: f64,
    hold: f64,
    back: f64,
    front: f64,
    low: f64,
    taper: f64,

    /// How much of the drop each row of pieces stands for (the game's units): a share of the set's tallest piece.
    band: f64,

    /// How wide a riser of the step is (metres; wider than the pieces' faces are deep, so they hide it), and the ledge behind it.
    riser: f64,
    ledge: f64,

    /// The lowest drop a row of pieces covers (the game's units): below it the step is a plain slope `face` wide.
    covered: f64,
}

impl Shape {
    /// How many rows of pieces a face of a drop is built of.
    fn rows(&self, drop: f64) -> usize {
        ((drop / self.band).ceil() as usize).clamp(1, MAX_ROWS)
    }

    /// How wide the stairs of a drop are (metres): a riser and a ledge for each row, a part of them for the top row's part of a band.
    fn stairs(&self, drop: f64) -> f64 {
        drop / self.band * (self.riser + self.ledge)
    }

    /// How wide a face of a drop is (metres): its stairs, and at least `face`.
    fn face_at(&self, drop: f64) -> f64 {
        self.face.max(self.stairs(drop))
    }

    /// Where row `k` of a drop's stairs starts across the face (metres off the line), how high its riser is (the game's units) and
    /// how wide (metres).
    fn row(&self, drop: f64, k: usize) -> (f64, f64, f64) {
        let rise = (drop - k as f64 * self.band).clamp(0.0, self.band);
        (-self.stairs(drop) * 0.5 + k as f64 * (self.riser + self.ledge), rise, self.riser * rise / self.band)
    }

    /// How much of the face is stairs rather than a plain slope: none below the lowest drop the pieces cover, all a little above it.
    fn stepped(&self, drop: f64) -> f64 {
        smooth((drop - self.covered * 0.65) / (self.covered * 0.35))
    }

    /// The highest drop its pieces can face.
    fn highest(&self) -> f64 {
        self.band * MAX_ROWS as f64
    }
}

impl Stage for Cliffs {
    fn kind(&self) -> &'static str {
        "cliffs"
    }

    fn knobs(&self) -> &'static [Knob] {
        &[
            Knob {
                key: "runs",
                label: "Cliffs",
                help: "How many cliffs (fewer when there is no room)",
                kind: KnobKind::Number { min: 0.0, max: 5.0, whole: true, unit: KnobUnit::Plain },
            },
            Knob {
                key: "length",
                label: "Length",
                help: "How long each cliff is",
                kind: KnobKind::Number { min: 40.0, max: 250.0, whole: false, unit: KnobUnit::Metres },
            },
            Knob {
                key: "drop",
                label: "Height",
                help: "How high a cliff's step is (at most 4 rows of the cliff set's pieces)",
                kind: KnobKind::Number { min: 8.0, max: 36.0, whole: false, unit: KnobUnit::Units },
            },
        ]
    }

    fn run(&self, cx: &Context, params: &Params, seed: u64) -> Result<Output, String> {
        let g = cx.grid;
        let mut rng = Rng::new(seed);
        let sets = super::cliff_sets::sets();
        let Some(set) = sets.pick(&params.names("sets"), cx.known) else {
            return Ok(Output { summary: "cliffs: no cliff set".to_owned(), ..Output::default() });
        };

        let runs = params.range("runs", (1.0, 2.0));
        let count = (runs.0 + ((runs.1 - runs.0 + 1.0) * rng.unit()).floor()).clamp(0.0, 16.0) as usize;
        let length = params.range("length", (70.0, 160.0));
        let drop = params.range("drop", (18.0, 34.0));
        let shape = Shape {
            face: params.number("face", 6.0).max(1.0),
            hold: params.number("hold", 8.0).max(0.0),
            back: params.number("back", 70.0).max(1.0),
            front: params.number("front", 60.0).max(1.0),
            low: params.number("low", 0.2).clamp(0.0, 1.0),
            taper: params.number("taper", 0.15).clamp(0.01, 0.5),
            band: set.highest().max(1.0) * ROW_SHARE,
            riser: (set.faces.iter().map(|f| f.face.1 - f.face.0).sum::<f64>() / set.faces.len().max(1) as f64 / g.unit_scale
                * RISER_SHARE)
                .max(MIN_RISER_M),
            ledge: params.number("ledge", 2.0).max(0.0),
            covered: set.faces.iter().map(FacePiece::height).fold(f64::INFINITY, f64::min).max(1.0) * 0.6,
        };
        let keep = params.number("keep", 40.0).max(0.0);
        let clearance = params.number("clearance", 20.0).max(0.0);
        let apart = params.number("apart", 60.0).max(0.0);

        // The ground so far (the height map's units) and its gradient (units a metre).
        let height = |x: f64, z: f64| g.sample(&cx.heights, x, z);
        let gradient = |x: f64, z: f64| {
            let s = SLOPE_STEP_M;
            [(height(x + s, z) - height(x - s, z)) / (2.0 * s), (height(x, z + s) - height(x, z - s)) / (2.0 * s)]
        };

        // Where a cliff may run: off the edge band, the water, roads and buildings, and the cliffs already traced.
        let mut claims = cx.claims.clone();
        let edge = claims.distance_to(&[Claim::Edge]);
        let taken = claims.distance_to(&[Claim::Water, Claim::Road, Claim::Building]);
        let mut lines: Vec<Line> = vec![];
        for _ in 0..count {
            let others = claims.distance_to(&[Claim::Cliff]);
            let free = |p: [f64; 2]| {
                claims
                    .cell_at(p[0], p[1])
                    .is_some_and(|c| f64::from(edge[c]) >= keep && f64::from(taken[c]) >= clearance && f64::from(others[c]) >= apart)
            };

            let want = rng.range(length);
            let mut traced = None;
            for _ in 0..TRIES {
                let start = [rng.range((0.0, g.extent.0)), rng.range((0.0, g.extent.1))];
                if !free(start) {
                    continue;
                }

                let level = height(start[0], start[1]);
                let first = rng.unit() * std::f64::consts::TAU;
                let way = [first.cos(), first.sin()];
                let points = walk(start, way, level, want, &free, &height, &gradient);
                if polyline_length(&points) >= MIN_LENGTH_M.min(want) {
                    traced = Some(points);
                    break;
                }
            }

            let Some(points) = traced else { break };
            let line_seed = rng.next_u64();
            let Some(mut line) = line_of(&points, &gradient, line_seed) else { continue };
            let total = line.along.last().copied().unwrap_or(0.0);
            line.drop = rng.range(drop).min(shape.highest()).min(total / (2.0 * END_RAMP_M)).max(1.0);

            // Claimed: the face and a little either side of it, where the step stands.
            claims.mark_where(Claim::Cliff, |p| {
                let n = nearest(&line, p);
                n.distance <= shape.face_at(line.drop) * 0.5 + 4.0 && drop_at(&line, n.along, shape.taper) > 0.0
            });
            lines.push(line);
        }

        if lines.is_empty() {
            return Ok(Output { summary: format!("cliffs: none (no room; the {} set)", set.name), ..Output::default() });
        }

        // The step, over the height map.
        let fade = super::EDGE_BAND_M + keep;
        let mut layer = vec![0.0f32; g.pixels()];
        for y in 0..g.h {
            for x in 0..g.w {
                let p = g.place(x, y);
                let weight = super::edge_weight(p[0], p[1], g.extent, fade);
                if weight <= 0.0 {
                    continue;
                }

                let v = lines.iter().map(|l| step_at(l, p, shape)).sum::<f64>() * weight;
                layer[(y * g.w + x) as usize] = v as f32;
            }
        }

        let ground = cx.heights.iter().zip(&layer).map(|(a, b)| a + b).collect::<Vec<_>>();
        let ground_at = |p: [f64; 2]| g.sample(&ground, p[0], p[1]);

        // The pieces, the piles, the rocks and the pillars.
        let spacing = params.range("spacing", (7.5, 8.5));
        let turn = params.number("turn", 8.0).abs();
        let tilt = params.range("tilt", (2.0, 6.0));
        let (pile_chance, rock_chance, pillar_chance, base_chance) =
            (params.number("piles", 0.5), params.number("rocks", 0.8), params.number("pillars", 0.3), params.number("bases", 0.4));
        let mut buildings = vec![];
        let to_m = 1.0 / g.unit_scale;
        for line in &lines {
            let mut r = Rng::new(line.seed);
            let total = *line.along.last().unwrap_or(&0.0);
            let mut a = r.range(spacing) * 0.5;
            while a < total {
                let d = drop_at(line, a, shape.taper);
                let (p, n) = point_at(line, a);
                let width = shape.face_at(d);
                if d >= shape.covered {
                    // A row of pieces on each riser of the stairs, each standing for its band of the drop.
                    let rows = shape.rows(d);
                    for row in 0..rows {
                        let (foot, rise, riser) = shape.row(d, row);
                        if rise < shape.band * 0.2 && row > 0 {
                            break;
                        }

                        // A little along from the row under it, so the seams do not line up.
                        let along = a + row as f64 * spacing.0 * 0.37;
                        if along >= total {
                            break;
                        }

                        let (p, n) = point_at(line, along);
                        let piece = pick_face(&set, rise.max(shape.band * 0.5), &mut r);
                        let yaw = r.range((-turn, turn)).to_radians();
                        let uphill = rotate(n, yaw);
                        // Its face's foot a little in front of its riser's foot (its face steeper than the riser, which so stays
                        // behind it), its top a little over the ledge behind the riser, sunk as far as its tilt lifts an end.
                        let top = foot + riser + shape.ledge.min(2.0) * 0.5;
                        let foot = foot - FACE_AHEAD_M;
                        let start = piece.face.0 * to_m;
                        let origin = [p[0] + n[0] * foot - uphill[0] * start, p[1] + n[1] * foot - uphill[1] * start];
                        let high = ground_at([p[0] + n[0] * top, p[1] + n[1] * top]);
                        let low = ground_at([p[0] + n[0] * foot, p[1] + n[1] * foot]);
                        let lean = r.range(tilt).to_radians();
                        let sink = PIECE_SINK + PIECE_HALF_LONG * lean.sin();
                        let y = ((high + TOP_LIFT - piece.top).min(low - piece.foot) - sink) * to_m;
                        let rotation = tilted(facing(uphill), r.unit() * std::f64::consts::TAU, lean);
                        buildings.push(GenBuilding { key: piece.key.clone(), position: [origin[0], y, origin[1]], rotation });
                    }
                } else if !set.piles.is_empty() && d > 0.5 && r.unit() < pile_chance {
                    // Where the step is too low for a piece: a pile on it.
                    let key = pick(&set.piles, &mut r);
                    buildings.push(loose(key, p, ground_at(p) * to_m, &mut r, 8.0));
                }

                // A low mound at its foot, half sunk, now and then.
                if d >= shape.covered && !set.bases.is_empty() && r.unit() < base_chance {
                    let piece = pick_face_of(&set.bases, d * 0.4, &mut r);
                    let uphill = rotate(n, r.range((-turn, turn)).to_radians());
                    let zm = (piece.face.0 + piece.face.1) * 0.5 * to_m;
                    let at = -width * 0.5 - (piece.face.1 - piece.face.0) * 0.25 * to_m;
                    let origin = [p[0] + n[0] * at - uphill[0] * zm, p[1] + n[1] * at - uphill[1] * zm];
                    let y = (ground_at([p[0] + n[0] * at, p[1] + n[1] * at]) - piece.foot - piece.height() * 0.4) * to_m;
                    let rotation = tilted(facing(uphill), r.unit() * std::f64::consts::TAU, r.range(tilt).to_radians());
                    buildings.push(GenBuilding { key: piece.key.clone(), position: [origin[0], y, origin[1]], rotation });
                }

                // At its foot and on its top.
                if d > 0.5 && !set.piles.is_empty() && r.unit() < pile_chance {
                    let off = width * 0.5 + r.range((1.0, 4.0));
                    let q = [p[0] - n[0] * off + r.range((-3.0, 3.0)), p[1] - n[1] * off + r.range((-3.0, 3.0))];
                    let key = pick(&set.piles, &mut r);
                    buildings.push(loose(key, q, ground_at(q) * to_m, &mut r, 8.0));
                }

                if d > 0.5 && !set.rocks.is_empty() && r.unit() < rock_chance {
                    let off = if r.unit() < 0.5 { width * 0.5 + r.range((1.0, 8.0)) } else { -(width * 0.5 + r.range((3.0, 10.0))) };
                    let q = [p[0] + n[0] * off + r.range((-3.0, 3.0)), p[1] + n[1] * off + r.range((-3.0, 3.0))];
                    let key = pick(&set.rocks, &mut r);
                    let y = (ground_at(q) - r.range((0.5, 1.5))) * to_m;
                    buildings.push(loose(key, q, y, &mut r, 20.0));
                }

                a += r.range(spacing);
            }

            if !set.pillars.is_empty() && r.unit() < pillar_chance {
                let (p, n) = point_at(line, total * r.range((0.3, 0.7)));
                let off = shape.face_at(line.drop) * 0.5 + r.range((6.0, 14.0));
                let q = [p[0] - n[0] * off, p[1] - n[1] * off];
                let key = pick(&set.pillars, &mut r);
                buildings.push(loose(key, q, (ground_at(q) - 2.0) * to_m, &mut r, 6.0));
            }
        }

        let cliff_claims = (0..claims.nx * claims.nz).filter(|&c| claims.cell_has(c, Claim::Cliff)).map(|c| (c, Claim::Cliff)).collect();
        let pieces = buildings.iter().filter(|b| set.faces.iter().any(|f| f.key == b.key)).count();
        let needs = if set.needs.trim().is_empty() { String::new() } else { format!(", needs {}", set.needs) };
        let summary = format!(
            "cliffs: {} cliff(s) (middles at {}), {:.0} m long in all, drops up to {:.0} units, {pieces} pieces of the {} set{needs} ({} with \
             the rocks)",
            lines.len(),
            lines
                .iter()
                .map(|l| {
                    let (p, _) = point_at(l, l.along.last().copied().unwrap_or(0.0) * 0.5);
                    format!("{:.0} {:.0}", p[0], p[1])
                })
                .collect::<Vec<_>>()
                .join(", "),
            lines.iter().map(|l| l.along.last().copied().unwrap_or(0.0)).sum::<f64>(),
            lines.iter().map(|l| l.drop).fold(0.0, f64::max),
            set.name,
            buildings.len()
        );
        Ok(Output { height: Some(layer), buildings, claims: cliff_claims, summary, ..Output::default() })
    }
}

/// Walks a contour (the ground's `level`) both ways from `start`, the first way `way`, until it has `want` metres or meets a place not
/// `free`; the points from one end to the other.
fn walk(
    start: [f64; 2],
    way: [f64; 2],
    level: f64,
    want: f64,
    free: &dyn Fn([f64; 2]) -> bool,
    height: &dyn Fn(f64, f64) -> f64,
    gradient: &dyn Fn(f64, f64) -> [f64; 2],
) -> Vec<[f64; 2]> {
    let half = (want * 0.5 / STEP_M).ceil() as usize;
    let mut sides = vec![];
    for sign in [1.0, -1.0] {
        let mut p = start;
        let mut dir = [way[0] * sign, way[1] * sign];
        let mut pts = vec![];
        for _ in 0..half {
            let gr = gradient(p[0], p[1]);
            let len = gr[0].hypot(gr[1]);
            // Along the contour where the ground slopes (the way it was going), on as before where it is flat.
            if len > 1e-3 {
                let mut t = [-gr[1] / len, gr[0] / len];
                if t[0] * dir[0] + t[1] * dir[1] < 0.0 {
                    t = [-t[0], -t[1]];
                }

                let mix = [dir[0] * 0.6 + t[0] * 0.4, dir[1] * 0.6 + t[1] * 0.4];
                let ml = mix[0].hypot(mix[1]).max(1e-9);
                dir = [mix[0] / ml, mix[1] / ml];
            }

            let mut q = [p[0] + dir[0] * STEP_M, p[1] + dir[1] * STEP_M];
            // Back onto the level, a little at a time.
            if len > 1e-3 {
                let off = ((height(q[0], q[1]) - level) / len).clamp(-1.0, 1.0);
                q = [q[0] - gr[0] / len * off, q[1] - gr[1] / len * off];
            }

            if !free(q) {
                break;
            }

            pts.push(q);
            p = q;
        }

        sides.push(pts);
    }

    let mut out = sides[1].iter().rev().copied().collect::<Vec<_>>();
    out.push(start);
    out.extend(sides[0].iter().copied());
    out
}

fn polyline_length(points: &[[f64; 2]]) -> f64 {
    points.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum()
}

/// A walked line smoothed and laid out 2 m apart, its normals to the side the ground climbs to (a random side where it is flat).
fn line_of(points: &[[f64; 2]], gradient: &dyn Fn(f64, f64) -> [f64; 2], seed: u64) -> Option<Line> {
    // The walk zig-zags where it pulls back onto the level on rough ground: a moving mean over about 25 m first.
    let r = SMOOTH_POINTS.min(points.len().saturating_sub(1) / 2);
    let mut pts = (0..points.len())
        .map(|k| {
            let (a, b) = (k.saturating_sub(r), (k + r).min(points.len() - 1));
            let n = (b - a + 1) as f64;
            let sum = points[a..=b].iter().fold([0.0, 0.0], |s, q| [s[0] + q[0], s[1] + q[1]]);
            [sum[0] / n, sum[1] / n]
        })
        .collect::<Vec<_>>();
    for _ in 0..3 {
        if pts.len() < 3 {
            break;
        }

        let mut next = vec![pts[0]];
        for w in pts.windows(2) {
            next.push([0.75 * w[0][0] + 0.25 * w[1][0], 0.75 * w[0][1] + 0.25 * w[1][1]]);
            next.push([0.25 * w[0][0] + 0.75 * w[1][0], 0.25 * w[0][1] + 0.75 * w[1][1]]);
        }

        next.push(pts[pts.len() - 1]);
        pts = next;
    }

    let total = polyline_length(&pts);
    if total < 1.0 {
        return None;
    }

    // Every 2 m along it.
    let n = (total / 2.0).ceil() as usize;
    let mut out = vec![];
    let (mut seg, mut seg_start) = (0usize, 0.0);
    for k in 0..=n {
        let a = total * k as f64 / n as f64;
        while seg + 2 < pts.len() && seg_start + dist(pts[seg], pts[seg + 1]) < a {
            seg_start += dist(pts[seg], pts[seg + 1]);
            seg += 1;
        }

        let l = dist(pts[seg], pts[seg + 1]).max(1e-9);
        let t = ((a - seg_start) / l).clamp(0.0, 1.0);
        out.push([pts[seg][0] + (pts[seg + 1][0] - pts[seg][0]) * t, pts[seg][1] + (pts[seg + 1][1] - pts[seg][1]) * t]);
    }

    // Cut where it turns more than MAX_BEND from its middle's heading (a contour round a hilltop curls back on itself).
    let heading = |k: usize| {
        let (a, b) = (out[k.saturating_sub(1)], out[(k + 1).min(out.len() - 1)]);
        (b[1] - a[1]).atan2(b[0] - a[0])
    };
    let mid = out.len() / 2;
    let h0 = heading(mid);
    let off = |k: usize| {
        let d = (heading(k) - h0).rem_euclid(std::f64::consts::TAU);
        d.min(std::f64::consts::TAU - d).to_degrees()
    };
    let first = (0..=mid).rev().find(|&k| off(k) > MAX_BEND_DEG).map_or(0, |k| k + 1);
    let last = (mid..out.len()).find(|&k| off(k) > MAX_BEND_DEG).map_or(out.len() - 1, |k| k - 1);
    let out = out[first..=last].to_vec();
    if out.len() < 3 || 2.0 * (out.len() - 1) as f64 / n as f64 * total < MIN_LENGTH_M.min(total) {
        return None;
    }

    let step = total / n as f64;
    let along = (0..out.len()).map(|k| step * k as f64).collect::<Vec<_>>();
    let left = (0..out.len())
        .map(|k| {
            let (a, b) = (out[k.saturating_sub(1)], out[(k + 1).min(out.len() - 1)]);
            let l = dist(a, b).max(1e-9);
            [-(b[1] - a[1]) / l, (b[0] - a[0]) / l]
        })
        .collect::<Vec<_>>();
    let climb = out.iter().zip(&left).map(|(p, n)| {
        let gr = gradient(p[0], p[1]);
        gr[0] * n[0] + gr[1] * n[1]
    });
    let climb = climb.sum::<f64>();
    let side = if climb.abs() > 1e-6 {
        climb.signum()
    } else if Rng::new(seed).unit() < 0.5 {
        1.0
    } else {
        -1.0
    };
    let normals = left.into_iter().map(|n| [n[0] * side, n[1] * side]).collect();
    Some(Line { points: out, normals, along, drop: 0.0, seed })
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// How high a cliff's step is `along` metres along it (the game's units): its drop, dying away over `taper` of its length at each end
/// and wavering a little along it.
fn drop_at(line: &Line, along: f64, taper: f64) -> f64 {
    let total = line.along.last().copied().unwrap_or(0.0);
    if total <= 0.0 || along <= 0.0 || along >= total {
        return 0.0;
    }

    // Each end's ramp: `taper` of the length, and no shorter than END_RAMP_M a unit of the drop (the raised ground's ends are slopes,
    // not walls).
    let ramp = (taper * total).max(END_RAMP_M * line.drop).min(total * 0.5).max(1e-6);
    let ends = smooth(along / ramp) * smooth((total - along) / ramp);
    let waver = 0.85 + 0.15 * fbm(line.seed ^ 0xd409, along, 0.0, 50.0).clamp(-1.0, 1.0);
    line.drop * ends * waver
}

/// The nearest place on a cliff's line to a point.
fn nearest(line: &Line, p: [f64; 2]) -> Nearest {
    let mut best = Nearest { along: 0.0, side: 0.0, distance: f64::INFINITY };
    for k in 0..line.points.len().saturating_sub(1) {
        let (a, b) = (line.points[k], line.points[k + 1]);
        let ab = [b[0] - a[0], b[1] - a[1]];
        let l2 = (ab[0] * ab[0] + ab[1] * ab[1]).max(1e-12);
        let t = (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0);
        let q = [a[0] + ab[0] * t, a[1] + ab[1] * t];
        let d = dist(p, q);
        if d < best.distance {
            let (n0, n1) = (line.normals[k], line.normals[k + 1]);
            let nn = [n0[0] + (n1[0] - n0[0]) * t, n0[1] + (n1[1] - n0[1]) * t];
            // Across the normal there (not the distance with its sign: past the line's ends and outside its bends that flips).
            let l = nn[0].hypot(nn[1]).max(1e-9);
            let side = ((p[0] - q[0]) * nn[0] + (p[1] - q[1]) * nn[1]) / l;
            best = Nearest { along: line.along[k] + (line.along[k + 1] - line.along[k]) * t, side, distance: d };
        }
    }

    best
}

/// How much a cliff's step raises (or cuts) the ground at a point (the game's units).
fn step_at(line: &Line, p: [f64; 2], s: Shape) -> f64 {
    let reach = s.face_at(line.drop) * 0.5 + (s.hold + s.back).max(s.front);
    // Off the line's box by more than its reach: nothing.
    let (lo, hi) = line.points.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), q| {
        ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])])
    });
    if p[0] < lo[0] - reach || p[1] < lo[1] - reach || p[0] > hi[0] + reach || p[1] > hi[1] + reach {
        return 0.0;
    }

    // How far off the line (continuous: a distance), on the side of its nearest part, and the drop there: the line's drops, each
    // weighed by how much farther its point is than the nearest (smooth, where the nearest place jumps from one part of a bending line
    // to another; by the drop there alone, the ground would get a wall).
    let n = nearest(line, p);
    if n.distance > reach {
        return 0.0;
    }

    // Points of no drop carry on past its ends, so that past an end the drop dies away rather than running on along its line.
    let pts = &line.points;
    let last = pts.len() - 1;
    let ends = [(pts[0], pts[1.min(last)]), (pts[last], pts[last.saturating_sub(1)])].map(|(e, inner)| {
        let l = dist(e, inner).max(1e-9);
        (e, [(e[0] - inner[0]) / l, (e[1] - inner[1]) / l])
    });
    let past = (1..=PAST_POINTS).flat_map(|j| ends.map(|(e, t)| [e[0] + t[0] * 2.0 * j as f64, e[1] + t[1] * 2.0 * j as f64]));
    let samples = pts.iter().enumerate().map(|(k, &q)| (q, drop_at(line, line.along[k], s.taper))).chain(past.map(|q| (q, 0.0)));
    let samples = samples.map(|(q, d)| (dist(p, q), d)).collect::<Vec<_>>();
    let closest = samples.iter().map(|&(r, _)| r).fold(f64::INFINITY, f64::min);
    let (mut sum, mut weights) = (0.0, 0.0);
    for &(r, d) in &samples {
        let extra = r - closest;
        if extra > 4.0 * DROP_BLEND_M {
            continue;
        }

        let w = (-(extra * extra) / (2.0 * DROP_BLEND_M * DROP_BLEND_M)).exp();
        sum += w * d;
        weights += w;
    }

    let d = if weights > 0.0 { sum / weights } else { 0.0 };
    across(d, n.side, s)
}

/// A cliff's cross-section: how much a step of drop `d` raises (or cuts) the ground `side` metres off its line (on its high side;
/// negative on its low side; the game's units). Where the pieces cover the face its ground is stairs: a riser for each row of them,
/// steep but less than their faces, so it stays behind them, and a ledge at its top; elsewhere (a low drop, the ends) a plain slope.
fn across(d: f64, side: f64, s: Shape) -> f64 {
    if d <= 0.0 {
        return 0.0;
    }

    let stepped = s.stepped(d);
    let slope = slope_across(d, side, s.face_at(d), s);
    if stepped <= 0.0 {
        return slope;
    }

    let stairs = stairs_across(d, side, s);
    slope + (stairs - slope) * stepped
}

fn slope_across(d: f64, side: f64, face: f64, s: Shape) -> f64 {
    let half = face * 0.5;
    let (below, above) = (-s.low * d, (1.0 - s.low) * d);
    if side <= -half {
        below * (1.0 - smooth((-side - half) / s.front))
    } else if side >= half {
        above * (1.0 - smooth((side - half - s.hold) / s.back))
    } else {
        below + (above - below) * smooth((side + half) / face)
    }
}

fn stairs_across(d: f64, side: f64, s: Shape) -> f64 {
    let half = s.stairs(d) * 0.5;
    if side <= -half || side >= half {
        return slope_across(d, side, half * 2.0, s);
    }

    let pitch = s.riser + s.ledge;
    let k = (((side + half) / pitch).floor().max(0.0) as usize).min(d.div_euclid(s.band) as usize);
    let (start, rise, riser) = s.row(d, k);
    let base = -s.low * d + k as f64 * s.band;
    base + rise * smooth((side - start) / riser.max(1e-6))
}

/// A place `along` metres along a cliff's line and the normal there to its high side.
fn point_at(line: &Line, along: f64) -> ([f64; 2], [f64; 2]) {
    let k = line.along.partition_point(|&a| a < along).clamp(1, line.points.len() - 1);
    let (a0, a1) = (line.along[k - 1], line.along[k]);
    let t = if a1 > a0 { ((along - a0) / (a1 - a0)).clamp(0.0, 1.0) } else { 0.0 };
    let (p, q) = (line.points[k - 1], line.points[k]);
    let (n, m) = (line.normals[k - 1], line.normals[k]);
    let nn = [n[0] + (m[0] - n[0]) * t, n[1] + (m[1] - n[1]) * t];
    let l = nn[0].hypot(nn[1]).max(1e-9);
    ([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t], [nn[0] / l, nn[1] / l])
}

/// The lowest face piece whose top reaches `drop` (the highest when none does), one of those within 3 units of it at random.
fn pick_face<'a>(set: &'a CliffSet, drop: f64, r: &mut Rng) -> &'a FacePiece {
    pick_face_of(&set.faces, drop, r)
}

/// [`pick_face`] of a list of pieces (not empty).
fn pick_face_of<'a>(pieces: &'a [FacePiece], drop: f64, r: &mut Rng) -> &'a FacePiece {
    let reach = pieces.iter().map(FacePiece::height).filter(|&h| h >= drop).fold(f64::INFINITY, f64::min);
    let at = if reach.is_finite() { reach } else { pieces.iter().map(FacePiece::height).fold(0.0, f64::max) };
    let near = pieces.iter().filter(|f| f.height() >= at - 1e-9 && f.height() <= at + 3.0).collect::<Vec<_>>();
    near[((r.unit() * near.len() as f64) as usize).min(near.len() - 1)]
}

fn pick<'a>(keys: &'a [String], r: &mut Rng) -> &'a str {
    &keys[((r.unit() * keys.len() as f64) as usize).min(keys.len() - 1)]
}

/// A loose rock or pile at a place (y in metres), turned at random and tilted up to `lean` degrees.
fn loose(key: &str, at: [f64; 2], y: f64, r: &mut Rng, lean: f64) -> GenBuilding {
    let yaw = r.unit() * std::f64::consts::TAU;
    let rotation = tilted(facing([yaw.cos(), yaw.sin()]), r.unit() * std::f64::consts::TAU, r.range((0.0, lean)).to_radians());
    GenBuilding { key: key.to_owned(), position: [at[0], y, at[1]], rotation }
}

/// A turn by `angle` (radians) about the up axis of a direction on the ground.
fn rotate(v: [f64; 2], angle: f64) -> [f64; 2] {
    let (s, c) = angle.sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

/// The rotation that faces a piece's local -z away from `uphill` (its local z to it, its local y up, its local x along the line).
fn facing(uphill: [f64; 2]) -> Double3x3 {
    let z = Double3::new(uphill[0], 0.0, uphill[1]);
    let x = Double3::new(uphill[1], 0.0, -uphill[0]);
    Double3x3::from_cols(x, Double3::new(0.0, 1.0, 0.0), z)
}

/// A rotation tilted by `angle` (radians) about a level axis `heading` radians round.
fn tilted(base: Double3x3, heading: f64, angle: f64) -> Double3x3 {
    let (ax, az) = (heading.cos(), heading.sin());
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    // Rodrigues about (ax, 0, az).
    let m = [[t * ax * ax + c, -s * az, t * ax * az], [s * az, c, -s * ax], [t * ax * az, s * ax, t * az * az + c]];
    let tilt = Double3x3 { m };
    tilt * base
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile_gen::profile::Profiles;
    use crate::tile_gen::record::Record;
    use crate::tile_gen::run;
    use crate::tile_gen::tests::{claims_of, grid};

    fn profile(params: &str) -> Profiles {
        toml::from_str(&format!("[[profile]]\nname = \"test\"\nrelief = [0, 200]\n[[profile.stage]]\nkind = \"cliffs\"\n{params}\n"))
            .unwrap()
    }

    #[test]
    fn a_cliff_is_a_step_with_pieces_facing_down_it() {
        let g = grid(4);
        // A plane rising to +z, 0.05 units a metre: the contours run along x, the high side is +z.
        let base =
            (0..g.h).flat_map(|y| (0..g.w).map(move |x| (y, x))).map(|(y, _)| (f64::from(y) * g.mpp.1 * 0.05) as f32).collect::<Vec<_>>();
        let p = profile("runs = 1\nlength = 150\ndrop = 30\npiles = 0\nrocks = 0\npillars = 0");
        let known = |k: &str| k.starts_with("vik_");
        let outs = run(&p.profiles[0], &g, &base, claims_of(&g), &Record::new(5, "test"), &known).unwrap();
        let out = &outs[0].output;
        assert!(out.summary.contains("1 cliff(s)") && out.summary.contains("vik set"), "{}", out.summary);
        let layer = out.height.as_ref().unwrap();
        assert_eq!(layer.iter().map(|v| v.abs()).fold(0.0, f32::max) > 10.0, true);
        assert!(!out.buildings.is_empty() && out.buildings.iter().all(|b| b.key.starts_with("vik_cliff_")));
        assert!(!out.claims.is_empty());

        // Each piece's face (local -z) looks down the slope (to -z), more or less.
        for b in &out.buildings {
            let face = b.rotation * Double3::new(0.0, 0.0, -1.0);
            assert!(face.z < -0.5, "{} faces {face:?}", b.key);
        }

        // The step: across the cliff's middle the ground climbs by about the drop over the face.
        let mid = out.buildings[out.buildings.len() / 2].position;
        let ground = base.iter().zip(layer).map(|(a, b)| a + b).collect::<Vec<_>>();
        let (x, z) = (mid[0], mid[2]);
        let rise = (0..80).map(|k| g.sample(&ground, x, z - 40.0 + f64::from(k))).collect::<Vec<_>>();
        let steepest = rise.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max);
        assert!(steepest > 2.0, "{steepest} units a metre at most");

        // The same seed, the same cliffs; no kit: the vanilla set.
        assert_eq!(outs, run(&p.profiles[0], &g, &base, claims_of(&g), &Record::new(5, "test"), &known).unwrap());
        let plain = run(&p.profiles[0], &g, &base, claims_of(&g), &Record::new(5, "test"), &|_| false).unwrap();
        assert!(plain[0].output.summary.contains("vanilla set"), "{}", plain[0].output.summary);
        assert!(plain[0].output.buildings.iter().all(|b| b.key.starts_with("attila_cliff_")));
    }

    #[test]
    fn a_cliff_higher_than_the_pieces_is_built_of_rows_of_them() {
        let g = grid(4);
        let base =
            (0..g.h).flat_map(|y| (0..g.w).map(move |x| (y, x))).map(|(y, _)| (f64::from(y) * g.mpp.1 * 0.05) as f32).collect::<Vec<_>>();
        let p = profile("runs = 1\nlength = 150\ndrop = 30\ntaper = 0.1\npiles = 0\nrocks = 0\npillars = 0");
        let one = run(&p.profiles[0], &g, &base, claims_of(&g), &Record::new(5, "test"), &|k| k.starts_with("vik_")).unwrap();
        let rows = run(&p.profiles[0], &g, &base, claims_of(&g), &Record::new(5, "test"), &|_| false).unwrap();
        let (one, rows) = (&one[0].output.buildings, &rows[0].output.buildings);
        assert!(rows.iter().all(|b| b.key.starts_with("attila_cliff_")));
        assert!(rows.len() as f64 > one.len() as f64 * 2.5, "{} pieces in rows, {} tall ones", rows.len(), one.len());

        // The rows stand at different heights, the top ones higher.
        let ys = rows.iter().map(|b| b.position[1]).collect::<Vec<_>>();
        let (lo, hi) = ys.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &y| (a.min(y), b.max(y)));
        assert!(hi - lo > 8.0, "the rows span {} m", hi - lo);
    }

    #[test]
    fn the_step_leaves_no_wall_in_the_ground_off_its_face() {
        // The rugged profile's landform, then its cliffs: on bending contours, the ground they move changes smoothly off the faces.
        let g = grid(4);
        let profile = crate::tile_gen::profile::PROFILES.shipped().named("rugged").unwrap().clone();
        let base = vec![0.0f32; g.pixels()];
        for seed in [3, 9, 11, 20] {
            let outs = run(&profile, &g, &base, claims_of(&g), &Record::new(seed, "rugged"), &|_| false).unwrap();
            let cliffs = outs.iter().find(|o| o.id == "cliffs").unwrap();
            let Some(layer) = &cliffs.output.height else { continue };
            let mut claims = claims_of(&g);
            for &(c, k) in &cliffs.output.claims {
                claims.mark(c, k);
            }

            let face = claims.distance_to(&[Claim::Cliff]);
            for y in 0..g.h - 1 {
                for x in 0..g.w - 1 {
                    let i = (y * g.w + x) as usize;
                    let p = g.place(x, y);
                    let off = claims.cell_at(p[0], p[1]).is_none_or(|c| face[c] > 12.0);
                    let jump = (layer[i + 1] - layer[i]).abs().max((layer[i + g.w as usize] - layer[i]).abs());
                    assert!(!off || jump < 6.0, "seed {seed}: a jump of {jump} units at {p:?}, off the faces");
                }
            }
        }
    }

    #[test]
    fn cliffs_keep_off_the_edges_and_each_other() {
        let g = grid(4);
        let base = vec![0.0f32; g.pixels()];
        let p = profile("runs = 3\nlength = 120\ndrop = 20\napart = 60\nkeep = 40");
        for seed in 0..6 {
            let outs = run(&p.profiles[0], &g, &base, claims_of(&g), &Record::new(seed, "test"), &|_| false).unwrap();
            let out = &outs[0].output;
            let claims = claims_of(&g);
            let edge = claims.distance_to(&[Claim::Edge]);
            for &(c, _) in &out.claims {
                assert!(f64::from(edge[c]) >= 40.0 - 8.0, "seed {seed}: a cliff {} m from the edge band", edge[c]);
            }

            // Nothing past the edge band's inner fade.
            let layer = out.height.as_ref().unwrap();
            for y in 0..g.h {
                for x in 0..g.w {
                    let q = g.place(x, y);
                    if q[0].min(q[1]).min(g.extent.0 - q[0]).min(g.extent.1 - q[1]) < 1.0 {
                        assert_eq!(layer[(y * g.w + x) as usize], 0.0, "seed {seed}: the edge moved");
                    }
                }
            }
        }
    }
}
