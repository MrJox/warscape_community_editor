//! The features stage (docs/plans/tile_generator.md, Phase 2): height patches (`height_patch`) placed by the seed: hills, ridges,
//! plateaus, escarpments and basins, off the edge band and apart from each other. They are made as `WceHeightPatch` elements (each
//! owning its height layer), so the user can move and reshape them after; the stages after this one see their heights.
//!
//! Settings (each range drawn by the seed, or one number): `count` (how many), `radius` (metres on an 8x8 tile, a smaller tile's in
//! proportion; a ridge is longer and narrower), `height` (game units, as the profile's `relief`), `rim_width` (metres, a smaller tile's
//! a little narrower), `roughness` (0 to 1), `gap` (metres kept between patches' reaches; below 0 they may meet), `shapes` and
//! `rims` (weights by name: `{ dome = 3, ridge = 2 }`; domes and ridges are always smooth, plateaus, escarpments and basins draw their
//! sides from `rims`), `clearance` (metres kept past a patch's reach from the tile's water, roads and buildings).

use super::claims::Claim;
use super::noise::Rng;
use super::profile::Params;
use super::{Context, Output, Stage};
use crate::height_patch::{HeightPatch, Rim, Settings, Shape, ellipse_outline};

pub struct Features;

/// Tries at placing a patch before giving up on it.
const TRIES: usize = 60;

/// The tile size the sizes are for (metres: an 8x8 tile), and the smallest share of them a small tile takes.
const FULL_SIZE_M: f64 = 1024.0;
const MIN_SIZE: f64 = 0.35;

/// An outline's points.
const POINTS: usize = 18;

impl Stage for Features {
    fn kind(&self) -> &'static str {
        "features"
    }

    fn run(&self, cx: &Context, params: &Params, seed: u64) -> Result<Output, String> {
        let g = cx.grid;
        let mut rng = Rng::new(seed);
        let count = rng.range(params.range("count", (1.0, 3.0))).round().max(0.0) as usize;
        let shapes = params.weights("shapes", &[("dome", 3.0), ("ridge", 2.0), ("plateau", 1.0), ("escarpment", 1.0)]);
        let rims = params.weights("rims", &[("steep", 2.0), ("terraced", 1.0), ("smooth", 1.0)]);
        let gap = params.number("gap", 10.0);
        // The sizes are an 8x8 tile's: a smaller tile's are smaller (a 4x4's half), so that as many fit.
        let size = (g.extent.0.min(g.extent.1) / FULL_SIZE_M).clamp(MIN_SIZE, 1.0);
        let edge = super::EDGE_BAND_M;
        // Clear of what the tile has (its water, roads, buildings) by `clearance` past a patch's reach.
        let clearance = params.number("clearance", 25.0).max(0.0);
        let taken = cx.claims.distance_to(&[Claim::Water, Claim::Road, Claim::Building]);
        let clear = |c: [f64; 2], reach: f64| cx.claims.cell_at(c[0], c[1]).is_none_or(|i| f64::from(taken[i]) >= reach + clearance);
        let mut placed: Vec<([f64; 2], f64)> = vec![];
        let mut patches = vec![];
        for k in 0..count {
            let shape = pick(&mut rng, &shapes).and_then(Shape::named).unwrap_or_default();
            let radius = (rng.range(params.range("radius", (60.0, 140.0))) * size).max(10.0);
            let radii = match shape {
                Shape::Ridge => [radius * 1.8, radius * 0.5],
                Shape::Escarpment => [radius * 1.2, radius * 0.8],
                _ => [radius, radius * rng.range((0.7, 1.0))],
            };
            let reach = radii[0].max(radii[1]) * 1.1;
            let (lo_x, hi_x, lo_z, hi_z) = (edge + reach, g.extent.0 - edge - reach, edge + reach, g.extent.1 - edge - reach);
            if lo_x > hi_x || lo_z > hi_z {
                continue;
            }

            let Some(centre) = (0..TRIES)
                .map(|_| [rng.range((lo_x, hi_x)), rng.range((lo_z, hi_z))])
                .find(|c| clear(*c, reach) && placed.iter().all(|(o, r)| (o[0] - c[0]).hypot(o[1] - c[1]) >= r + reach + gap))
            else {
                continue;
            };

            let rim = match shape {
                Shape::Dome | Shape::Ridge => Rim::Smooth,
                _ => pick(&mut rng, &rims).and_then(Rim::named).unwrap_or_default(),
            };
            let settings = Settings {
                shape,
                height: rng.range(params.range("height", (8.0, 24.0))) / g.unit_scale.max(1e-6),
                rim,
                rim_width: (rng.range(params.range("rim_width", (15.0, 35.0))) * size.sqrt()).max(1.0),
                facing: rng.range((0.0, 360.0)),
                roughness: rng.range(params.range("roughness", (0.2, 0.5))).clamp(0.0, 1.0),
                seed: rng.next_u64() % 10_000,
            };
            let outline = ellipse_outline(centre, radii, rng.range((0.0, 180.0)), 0.18, POINTS, seed.wrapping_add(k as u64));
            placed.push((centre, reach));
            patches.push(HeightPatch { outline, settings });
        }

        // Their places claimed.
        let mut claims = vec![];
        for p in &patches {
            for j in 0..cx.claims.nz {
                for i in 0..cx.claims.nx {
                    let c = cx.claims.centre(i, j);
                    if crate::height_patch::inside_distance(c, &p.outline, &|_| 1.0) > 0.0 {
                        claims.push((j * cx.claims.nx + i, Claim::Feature));
                    }
                }
            }
        }

        let names = patches.iter().map(|p| p.settings.shape.name()).collect::<Vec<_>>().join(", ");
        Ok(Output { claims, summary: format!("features: {} of {count} ({names})", patches.len()), patches, ..Output::default() })
    }
}

/// A name drawn by its weight.
pub(crate) fn pick<'a>(rng: &mut Rng, weights: &'a [(String, f64)]) -> Option<&'a str> {
    let total = weights.iter().map(|(_, w)| w.max(0.0)).sum::<f64>();
    if total <= 0.0 {
        return None;
    }

    let mut at = rng.unit() * total;
    for (name, w) in weights {
        at -= w.max(0.0);
        if at < 0.0 {
            return Some(name);
        }
    }

    weights.last().map(|(n, _)| n.as_str())
}

#[cfg(test)]
mod tests {
    use super::super::profile::{Profile, StageConfig};
    use super::super::record::Record;
    use super::super::{EDGE_BAND_M, run};

    fn profile(features: &str) -> Profile {
        let stage =
            |kind: &str, params: &str| StageConfig { kind: kind.to_owned(), id: String::new(), params: toml::from_str(params).unwrap() };
        Profile {
            name: "test".to_owned(),
            description: String::new(),
            tile_sets: vec![],
            relief: (10.0, 20.0),
            stages: vec![stage("relief", ""), stage("features", features)],
        }
    }

    #[test]
    fn features_stay_off_the_edges_and_apart_and_their_heights_reach_later_stages() {
        let g = super::super::tests::grid(8);
        let base = vec![0.0f32; g.pixels()];
        let mut shapes = std::collections::HashSet::new();
        for seed in 0..12 {
            let out = run(
                &profile("count = [2, 4]\ngap = 20"),
                &g,
                &base,
                crate::tile_gen::tests::claims_of(&g),
                &Record::new(seed, "test"),
                &|_| false,
            )
            .unwrap();
            let f = &out[1].output;
            assert!(f.height.is_none(), "their heights are their elements' layers");
            assert!(!f.patches.is_empty(), "seed {seed}: {}", f.summary);
            for p in &f.patches {
                shapes.insert(p.settings.shape);
                assert!(
                    p.outline.iter().all(|q| q[0].min(q[1]) > EDGE_BAND_M && q[0].max(q[1]) < g.extent.0 - EDGE_BAND_M),
                    "off the edge band"
                );
                assert!(p.settings.height * g.unit_scale >= 8.0 && p.settings.height * g.unit_scale <= 24.0);
            }

            for (i, a) in f.patches.iter().enumerate() {
                for b in &f.patches[i + 1..] {
                    let inside = b.outline.iter().any(|q| crate::height_patch::inside_distance(*q, &a.outline, &|_| 1.0) > 0.0);
                    assert!(!inside, "seed {seed}: apart");
                }
            }
        }

        assert!(shapes.len() >= 3, "{shapes:?}");
        let one = run(
            &profile("count = 1\nshapes = { plateau = 1 }\nrims = { steep = 1 }"),
            &g,
            &base,
            crate::tile_gen::tests::claims_of(&g),
            &Record::new(1, "test"),
            &|_| false,
        )
        .unwrap();
        let p = &one[1].output.patches[0];
        assert_eq!((p.settings.shape, p.settings.rim), (crate::height_patch::Shape::Plateau, crate::height_patch::Rim::Steep));
    }

    #[test]
    fn features_keep_clear_of_the_tiles_roads() {
        let g = super::super::tests::grid(8);
        let base = vec![0.0f32; g.pixels()];
        for seed in 0..6 {
            let mut claims = super::super::tests::claims_of(&g);
            claims.mark_where(super::Claim::Road, |p| (p[0] - 512.0).abs() < 4.0);
            let out = run(&profile("count = [2, 4]\nclearance = 20"), &g, &base, claims, &Record::new(seed, "test"), &|_| false).unwrap();
            for p in &out[1].output.patches {
                assert!(p.outline.iter().all(|q| (q[0] - 512.0).abs() > 4.0 + 20.0), "seed {seed}: clear of the road");
            }
        }
    }
}
