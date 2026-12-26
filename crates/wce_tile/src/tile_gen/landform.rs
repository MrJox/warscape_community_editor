//! The landform stage (docs/plans/tile_generator.md, "Natural tiles rework"): the tile's ground as one landscape, not bumps on a plain.
//!
//! 1. A field of domain-warped fractal noise mixed with ridged noise (`ridges`: crests and the valleys between them), shaped by
//!    `sharpness` (over 1: open low ground, the high ground gathered into hills), the edges' level put so that a share of the
//!    ground inside the band (`below`) lies under it: the middle neither rises from the edges all round nor sinks from them.
//! 2. Faded to the tile's own ground over a wide edge band whose width a noise bends (`edge_band`, `edge_warp`), so the land edges
//!    still meet the neighbours but no straight rim shows; and over `water_fade` from the tile's water.
//! 3. Scaled until the tile spans a height drawn from the profile's `relief` (as the relief stage).
//! 4. Eroded (`erosion`): water droplets cut gullies and lay soft feet and floors (`droplets` a cell), then a talus pass keeps slopes
//!    under `talus` degrees. Both fade out over the edge band and by the water, as the field does.
//!
//! Settings (a range drawn by the seed, or one number): `scale` (the largest landforms, metres), `warp`, `ridges` (0 to 1), `sharpness`,
//! `below`, `edge_band` (metres; default 0.15 of the tile, at least 64), `edge_warp` (0 to 1), `water_fade` (metres, 60),
//! `droplets` (a cell; 0: no water erosion), `talus` (degrees; 90: none), `share` (of the drawn relief, 1).

use rayon::prelude::*;

use super::claims::Claim;
use super::erosion::{Hydraulic, hydraulic, thermal};
use super::noise::{Rng, fbm, fbm_octaves, ridged};
use super::profile::Params;
use super::{Context, Output, Stage, span_on_tile};
use super::{Knob, KnobKind, KnobUnit};

pub struct Landform;

/// How many times the scale is halved looking for the drawn span.
const SEARCH_STEPS: usize = 40;

/// The noise's octaves: the finest about the grid's few metres on the largest landforms of a few hundred.
const OCTAVES: u32 = 6;

impl Stage for Landform {
    fn kind(&self) -> &'static str {
        "landform"
    }

    fn knobs(&self) -> &'static [Knob] {
        &[
            Knob {
                key: "scale",
                label: "Hill size",
                help: "How far apart the hills and valleys are",
                kind: KnobKind::Number { min: 100.0, max: 600.0, whole: false, unit: KnobUnit::Metres },
            },
            Knob {
                key: "ridges",
                label: "Ridges",
                help: "How much of the ground runs in sharp ridges rather than rounded hills",
                kind: KnobKind::Number { min: 0.0, max: 1.0, whole: false, unit: KnobUnit::Share },
            },
            Knob {
                key: "droplets",
                label: "Erosion",
                help: "How much water erosion carves gullies and valleys (droplets a cell)",
                kind: KnobKind::Number { min: 0.0, max: 3.0, whole: false, unit: KnobUnit::Plain },
            },
        ]
    }

    fn run(&self, cx: &Context, params: &Params, seed: u64) -> Result<Output, String> {
        let g = cx.grid;
        let mut rng = Rng::new(seed);
        let size = rng.range(params.range("scale", (250.0, 450.0))).max(16.0);
        let warp = rng.range(params.range("warp", (0.3, 0.5))).max(0.0);
        let ridges = rng.range(params.range("ridges", (0.2, 0.4))).clamp(0.0, 1.0);
        let sharpness = rng.range(params.range("sharpness", (1.0, 1.3))).clamp(0.2, 5.0);
        let below = rng.range(params.range("below", (0.4, 0.5))).clamp(0.0, 1.0);
        let band = params.number("edge_band", (g.extent.0.min(g.extent.1) * 0.15).max(super::EDGE_BAND_M)).max(1.0);
        let edge_warp = params.number("edge_warp", 0.4).clamp(0.0, 1.0);
        let water_fade = params.number("water_fade", 60.0).max(0.0);
        let droplets = rng.range(params.range("droplets", (1.0, 1.0))).max(0.0);
        let talus = rng.range(params.range("talus", (35.0, 35.0))).clamp(1.0, 90.0);
        let share = params.number("share", 1.0).clamp(0.0, 1.0);
        let target = rng.range(cx.profile.relief) * share;
        let (field_seed, edge_seed, erosion_seed) = (rng.next_u64(), rng.next_u64(), rng.next_u64());

        // How much of the landform stands at a place: 0 at the edges and on the water, 1 inside the band, its width bent by a noise.
        let water = cx.claims.distance_to(&[Claim::Water]);
        let weight_at = |px: f64, pz: f64| -> f64 {
            let d = cx.claims.edge_distance(px, pz, g.extent);
            if d <= 0.0 {
                return 0.0;
            }

            let bent = d * (1.0 + edge_warp * fbm(edge_seed, px, pz, band * 1.5));
            let t = (bent / band).clamp(0.0, 1.0);
            let edge = t * t * (3.0 - 2.0 * t);
            let wet = match cx.claims.cell_at(px, pz) {
                Some(c) if water_fade > 0.0 && water[c].is_finite() => {
                    let t = (f64::from(water[c]) / water_fade).min(1.0);
                    t * t * (3.0 - 2.0 * t)
                }
                _ => 1.0,
            };
            edge * wet
        };

        let (w, d) = (g.w as usize, g.h as usize);
        let fields = (0..d)
            .into_par_iter()
            .flat_map_iter(|y| {
                (0..w).map(move |x| {
                    let [px, pz] = g.place(x as u32, y as u32);
                    let wt = weight_at(px, pz);
                    if wt <= 0.0 {
                        return (0.0, 0.0);
                    }

                    // Warped: the landforms bend and run together.
                    let qx = fbm(field_seed ^ 0x11, px, pz, size * 0.8) * warp * size;
                    let qz = fbm(field_seed ^ 0x12, px, pz, size * 0.8) * warp * size;
                    let (wx, wz) = (px + qx, pz + qz);
                    let rolling = (fbm_octaves(field_seed, wx, wz, size, OCTAVES, 0.5) * 0.5 + 0.5).clamp(0.0, 1.0);
                    let crests = ridged(field_seed ^ 0x21, wx, wz, size * 1.2, OCTAVES);
                    let t = rolling * (1.0 - ridges) + crests * ridges;
                    (t.powf(sharpness), wt)
                })
            })
            .collect::<Vec<(f64, f64)>>();
        // The edges' level: `below` of the ground inside the band under it.
        let mut inside = fields.iter().filter(|f| f.1 >= 0.999).map(|f| f.0).collect::<Vec<_>>();
        if inside.is_empty() {
            inside = fields.iter().filter(|f| f.1 > 0.0).map(|f| f.0).collect();
        }
        inside.sort_by(f64::total_cmp);
        let level = inside.get(((inside.len().max(1) - 1) as f64 * below).round() as usize).copied().unwrap_or(0.0);
        let shape = fields.iter().map(|f| (f.0 - level) * f.1).collect::<Vec<_>>();
        let weight = fields.iter().map(|f| f.1).collect::<Vec<_>>();

        let span_with = |k: f64| span_on_tile(g, |i| f64::from(cx.heights[i]) + k * shape[i]);
        let own = span_on_tile(g, |i| shape[i]);
        if own <= 1e-9 {
            return Err("the tile is too small for a landform inside its edges".to_owned());
        }

        let (mut lo, mut hi) = (0.0, 2.0 * (target + cx.span()) / own);
        for _ in 0..SEARCH_STEPS {
            let mid = 0.5 * (lo + hi);
            if span_with(mid) < target { lo = mid } else { hi = mid }
        }
        let k = (0.5 * (lo + hi)).max(cx.profile.relief.0 * share / own);

        // Eroded with the tile's own ground. The droplets' settings are for ground spanning about 1 over a map of a few hundred cells
        // (in cells, a hollow's drop grew its capacity and the droplets dug it deeper without end), so they see the heights over the
        // span; the talus pass sees them in cells (a cell's height over its width: its slope).
        let cell = g.mpp.0.max(1e-6);
        let to_cells = 1.0 / (g.unit_scale.max(1e-6) * cell);
        let to_unit = 1.0 / span_with(k).max(1e-6);
        let ground = (0..w * d).map(|i| f64::from(cx.heights[i]) + k * shape[i]).collect::<Vec<_>>();
        let mut after = ground.iter().map(|v| v * to_unit).collect::<Vec<_>>();
        if droplets > 0.0 {
            // Fewer droplets on a fine grid would leave it unworn; the counts are per cell of a 2 m grid's.
            let per_cell = droplets * (cell / 2.0).powi(2).clamp(0.25, 4.0);
            // Faded faster than the landform: where runoff leaves the worn ground for the band, the droplets could cut but no longer
            // lay down there.
            let wear = weight.iter().map(|w| w * w).collect::<Vec<_>>();
            hydraulic(&mut after, w, d, &wear, &Hydraulic { droplets: per_cell, ..Hydraulic::default() }, erosion_seed);
        }

        let mut after = after.iter().map(|v| v / to_unit * to_cells).collect::<Vec<_>>();
        if talus < 90.0 {
            thermal(&mut after, w, d, &weight, talus.to_radians().tan(), 30);
        }

        // What the erosion changed, faded once more over the band; then scaled again so the tile spans the drawn height (erosion wears
        // the crests down), or the profile's lowest at least.
        let worn = (0..w * d).map(|i| k * shape[i] + (after[i] / to_cells - ground[i]) * weight[i]).collect::<Vec<_>>();
        let span_by = |m: f64| span_on_tile(g, |i| f64::from(cx.heights[i]) + m * worn[i]);
        let goal = target.max(cx.profile.relief.0 * share);
        let (mut lo, mut hi) = (0.0, 4.0);
        for _ in 0..SEARCH_STEPS {
            let mid = 0.5 * (lo + hi);
            if span_by(mid) < goal { lo = mid } else { hi = mid }
        }

        // A tile whose own ground spans that much already still gets a landform spanning the profile's lowest on its own.
        let own_worn = span_on_tile(g, |i| worn[i]).max(1e-9);
        let m = (0.5 * (lo + hi)).max(cx.profile.relief.0 * share / own_worn);

        // No slope steeper than the talus, as laid: the scale after the erosion steepens what the talus pass left, and on a small
        // tile, whose landform barely varies across it, scaled up to the drawn span, the fine octaves' wiggles became trenches with
        // rock faces and no cliff pieces. The span gives way.
        let steepest = steep_slope(g, &worn, &weight);
        let most = if talus < 90.0 && steepest > 1e-12 { talus.to_radians().tan() / steepest } else { f64::INFINITY };
        let capped = m > most;
        let m = m.min(most);
        let height = worn.iter().map(|v| (v * m) as f32).collect::<Vec<_>>();
        let span = span_on_tile(g, |i| f64::from(cx.heights[i] + height[i]));
        Ok(Output {
            height: Some(height),
            summary: format!(
                "landform: the tile spans {span:.0} game units ({:.1} m){}, landforms {size:.0} m, ridges {ridges:.2}, warp {warp:.2}, \
                 edge band {band:.0} m, erosion {droplets:.1} droplets a cell, talus {talus:.0} deg",
                span / g.unit_scale,
                if capped { " (lower, to keep its slopes under the talus)" } else { "" }
            ),
            ..Output::default()
        })
    }
}

/// The share of the landform's ground whose slope [`steep_slope`] reads: the steepest few cells are left out (a crest's crease).
const SLOPE_QUANTILE: f64 = 0.99;

/// How steep a landform layer (the game's units) is on the ground it stands on (its weight over 0), as the tangent of its slope at
/// [`SLOPE_QUANTILE`] of the cells.
fn steep_slope(g: &super::Grid, layer: &[f64], weight: &[f64]) -> f64 {
    let (w, d) = (g.w as usize, g.h as usize);
    let (sx, sz) = (g.unit_scale.max(1e-6) * g.mpp.0.max(1e-6), g.unit_scale.max(1e-6) * g.mpp.1.max(1e-6));
    let mut slopes = Vec::with_capacity(w * d);
    for z in 0..d.saturating_sub(1) {
        for x in 0..w.saturating_sub(1) {
            let i = z * w + x;
            if weight[i] > 0.0 {
                slopes.push(((layer[i + 1] - layer[i]) / sx).hypot((layer[i + w] - layer[i]) / sz));
            }
        }
    }

    if slopes.is_empty() {
        return 0.0;
    }

    let at = (((slopes.len() - 1) as f64) * SLOPE_QUANTILE).round() as usize;
    *slopes.select_nth_unstable_by(at, f64::total_cmp).1
}

#[cfg(test)]
mod tests {
    use super::super::profile::{Profile, StageConfig};
    use super::super::record::Record;
    use super::super::run;
    use super::super::tests::{claims_of, grid};

    fn profile(params: &str) -> Profile {
        Profile {
            name: "test".to_owned(),
            description: String::new(),
            tile_sets: vec![],
            relief: (40.0, 60.0),
            stages: vec![StageConfig { kind: "landform".to_owned(), id: String::new(), params: toml::from_str(params).unwrap() }],
        }
    }

    #[test]
    fn a_landform_spans_the_relief_keeps_the_edges_and_erosion_wears_it() {
        let g = grid(4);
        let base = vec![0.0; g.pixels()];
        let rough = profile("droplets = 0\ntalus = 90");
        let worn = profile("droplets = 1\ntalus = 35");
        let record = Record { seed: 5, ..Record::default() };
        let a = run(&rough, &g, &base, claims_of(&g), &record, &|_| false).unwrap();
        let b = run(&worn, &g, &base, claims_of(&g), &record, &|_| false).unwrap();
        let (ha, hb) = (a[0].output.height.as_ref().unwrap(), b[0].output.height.as_ref().unwrap());
        let span = super::span_on_tile(&g, |i| f64::from(ha[i]));
        assert!((40.0 - 1e-6..=60.0 + 1e-6).contains(&span), "{span}");
        for y in 0..g.h {
            for x in 0..g.w {
                let [px, pz] = g.place(x, y);
                if px <= 0.0 || pz <= 0.0 || px >= g.extent.0 || pz >= g.extent.1 {
                    let i = (y * g.w + x) as usize;
                    assert!(ha[i].abs() < 1e-6 && hb[i].abs() < 1e-6, "the edge at {px}, {pz}");
                }
            }
        }

        // Worn: changed, and no slope steeper than the talus by much (2 game units a metre: 4 m cells).
        assert!(ha.iter().zip(hb).any(|(a, b)| (a - b).abs() > 0.1));
        let w = g.w as usize;
        let slope =
            |h: &[f32]| (1..h.len()).filter(|i| i % w != 0).map(|i| f64::from((h[i] - h[i - 1]).abs()) / 2.0 / g.mpp.0).fold(0.0, f64::max);
        assert!(slope(hb) <= slope(ha).max(35f64.to_radians().tan()) + 0.05, "{} vs {}", slope(hb), slope(ha));
    }

    #[test]
    fn a_small_tiles_landform_keeps_its_slopes_under_the_talus() {
        // A 2x2 tile under landforms wider than it: scaled up to the relief, the noise's fine wiggles became rock faces.
        let g = grid(2);
        let base = vec![0.0; g.pixels()];
        let p = profile("scale = 420\nridges = 0.3\ndroplets = 1\ntalus = 28");
        let mut capped = 0;
        for seed in 1..9 {
            let out = run(&p, &g, &base, claims_of(&g), &Record { seed, ..Record::default() }, &|_| false).unwrap();
            let h = out[0].output.height.as_ref().unwrap().iter().map(|&v| f64::from(v)).collect::<Vec<_>>();
            let steep = super::steep_slope(&g, &h, &vec![1.0; h.len()]).atan().to_degrees();
            assert!(steep <= 28.0 + 0.1, "seed {seed}: slopes of {steep:.1} deg");
            capped += usize::from(out[0].output.summary.contains("under the talus"));
        }

        assert!(capped > 0, "no seed needed the cap: the test no longer shows the case");
    }
}
