//! The relief stage (docs/plans/tile_generator.md, Phase 1): rolling ground by the seed, flat at the tile's edges, added over the tile's
//! own heights so that the variation spans a height drawn from the profile's `relief` range.
//!
//! The ground is domain-warped fractal noise (hills that bend and run together, not a grid of bumps), shaped by `sharpness` (over 1: flat
//! low ground with hills rising from it; under 1: rounder, fuller ground), a share of it (`below`) under the edges' level so that the
//! tile has hollows as well as rises, faded to 0 over `edge_fade` from the edges and over `water_fade` from the tile's water (claimed
//! [`Claim::Water`]). Its height is then scaled until the tile's heights with
//! it span the drawn height (the tile's own small rises counted); a tile whose own ground spans that much already gets relief spanning
//! the profile's lowest height on its own. `share` (0 to 1) takes that share of the drawn height, leaving the rest to the features.

use rayon::prelude::*;

use super::claims::Claim;
use super::noise::{Rng, warped_fbm};
use super::profile::Params;
use super::{Context, Output, Stage, edge_weight, span_on_tile};

pub struct Relief;

/// How many times the scale is halved looking for the drawn span.
const SEARCH_STEPS: usize = 40;

impl Stage for Relief {
    fn kind(&self) -> &'static str {
        "relief"
    }

    fn run(&self, cx: &Context, params: &Params, seed: u64) -> Result<Output, String> {
        let g = cx.grid;
        let mut rng = Rng::new(seed);
        let size = rng.range(params.range("scale", (220.0, 360.0))).max(16.0);
        let warp = rng.range(params.range("warp", (0.25, 0.45))).max(0.0);
        let sharpness = rng.range(params.range("sharpness", (1.0, 1.3))).clamp(0.2, 5.0);
        let below = rng.range(params.range("below", (0.2, 0.3))).clamp(0.0, 1.0);
        let fade = params.number("edge_fade", super::EDGE_BAND_M).max(0.0);
        // Faded near the tile's water too, so that a river or a lake keeps its level banks.
        let water_fade = params.number("water_fade", 60.0).max(0.0);
        let water = cx.claims.distance_to(&[Claim::Water]);
        let near_water = |px: f64, pz: f64| match cx.claims.cell_at(px, pz) {
            Some(c) if water_fade > 0.0 && water[c].is_finite() => {
                let t = (f64::from(water[c]) / water_fade).min(1.0);
                t * t * (3.0 - 2.0 * t)
            }
            _ => 1.0,
        };
        let share = params.number("share", 1.0).clamp(0.0, 1.0);
        // The height map holds the game's units, the profile's.
        let target = rng.range(cx.profile.relief) * share;

        // The shape, 0 at the edges.
        let noise_seed = rng.next_u64();
        let shape = (0..g.h)
            .into_par_iter()
            .flat_map_iter(|y| {
                (0..g.w).map(move |x| {
                    let [px, pz] = g.place(x, y);
                    let w = edge_weight(px, pz, g.extent, fade) * near_water(px, pz);
                    if w <= 0.0 {
                        return 0.0;
                    }

                    let t = (warped_fbm(noise_seed, px, pz, size, warp) * 0.5 + 0.5).clamp(0.0, 1.0);
                    (t.powf(sharpness) - below) * w
                })
            })
            .collect::<Vec<f64>>();

        // Scaled until the tile's heights with it span the target: the span grows with the scale once past the tile's own, so halve
        // the step towards it.
        let span_with = |k: f64| span_on_tile(g, |i| f64::from(cx.heights[i]) + k * shape[i]);
        let own = span_on_tile(g, |i| shape[i]);
        if own <= 1e-9 {
            return Err("the tile is too small for relief inside its edges".to_owned());
        }

        let (mut lo, mut hi) = (0.0, 2.0 * (target + cx.span()) / own);
        for _ in 0..SEARCH_STEPS {
            let mid = 0.5 * (lo + hi);
            if span_with(mid) < target { lo = mid } else { hi = mid }
        }

        // A tile whose own ground already spans about as much still gets relief: its own span at least the profile's lowest.
        let least = cx.profile.relief.0 * share / own;
        let k = (0.5 * (lo + hi)).max(least);
        let height = shape.iter().map(|v| (v * k) as f32).collect::<Vec<_>>();
        let (lo_u, hi_u) = height.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        Ok(Output {
            height: Some(height),
            summary: format!(
                "relief: the tile spans {:.0} game units ({:.1} m; added {:.1} .. {:.1} m), hills {size:.0} m, warp {warp:.2}, \
                 sharpness {sharpness:.2}",
                span_with(k),
                span_with(k) / g.unit_scale,
                f64::from(lo_u) / g.unit_scale,
                f64::from(hi_u) / g.unit_scale
            ),
            ..Output::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::claims::Claims;
    use super::super::profile::PROFILES;
    use super::super::record::Record;
    use super::super::{Grid, run};

    fn grid() -> Grid {
        super::super::tests::grid(4)
    }

    #[test]
    fn the_relief_spans_the_profiles_range_and_is_flat_at_the_edges() {
        let g = grid();
        for name in ["plains", "rolling", "rugged"] {
            let mut profile = PROFILES.shipped().named(name).unwrap().clone();
            profile.stages =
                vec![super::super::profile::StageConfig { kind: "relief".to_owned(), id: String::new(), params: toml::Table::new() }];
            let profile = &profile;
            for seed in 0..4 {
                let base = vec![0.0f32; g.pixels()];
                let out = run(profile, &g, &base, crate::tile_gen::tests::claims_of(&g), &Record::new(seed, name), &|_| false).unwrap();
                let h = out[0].output.height.as_ref().unwrap();
                let span = super::span_on_tile(&g, |i| f64::from(h[i]));
                let share = super::super::profile::Params(&profile.stages[0].params).number("share", 1.0);
                let (lo, hi) = (profile.relief.0 * share, profile.relief.1 * share);
                assert!(span >= lo - 0.5 && span <= hi + 0.5, "{name} {seed}: {span} game units");
                for y in 0..g.h {
                    for x in 0..g.w {
                        let [px, pz] = g.place(x, y);
                        if px.min(pz) <= 0.0 || px.max(pz) >= g.extent.0 {
                            assert!(h[(y * g.w + x) as usize].abs() < 1e-4, "{name}: flat at the edge and past it");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_tiles_own_rises_count_in_the_span() {
        let g = grid();
        let profile = PROFILES.shipped().named("plains").unwrap();
        // The tile's own ground rises 5 game units across (its border included).
        let base = (0..g.pixels()).map(|i| (i % g.w as usize) as f32 / g.w as f32 * 5.0).collect::<Vec<_>>();
        let out = run(profile, &g, &base, crate::tile_gen::tests::claims_of(&g), &Record::new(3, "plains"), &|_| false).unwrap();
        let h = out[0].output.height.as_ref().unwrap();
        let span = super::span_on_tile(&g, |i| f64::from(base[i] + h[i]));
        let share = super::super::profile::Params(&profile.stages[0].params).number("share", 1.0);
        assert!(span >= profile.relief.0 * share - 0.5 && span <= profile.relief.1 * share + 0.5, "{span}");
        let cx =
            super::Context { grid: &g, profile, heights: base, claims: Claims::new(g.extent, 64.0), patches: vec![], known: &|_| false };
        assert!(cx.span() > 3.0, "the rise on the tile, its border left out");
    }

    #[test]
    fn the_relief_fades_out_by_the_water() {
        let g = grid();
        let profile = PROFILES.shipped().named("rolling").unwrap();
        let mut claims = Claims::new(g.extent, 64.0);
        // A river across the middle.
        claims.mark_where(super::Claim::Water, |p| (p[1] - 256.0).abs() < 10.0);
        let base = vec![0.0f32; g.pixels()];
        let out = run(profile, &g, &base, claims, &Record::new(5, "rolling"), &|_| false).unwrap();
        let h = out[0].output.height.as_ref().unwrap();
        for y in 0..g.h {
            for x in 0..g.w {
                let [px, pz] = g.place(x, y);
                if (0.0..=512.0).contains(&px) && (pz - 256.0).abs() < 10.0 {
                    assert!(h[(y * g.w + x) as usize].abs() < 1e-4, "flat on the water at {px}, {pz}");
                }
            }
        }
    }
}
