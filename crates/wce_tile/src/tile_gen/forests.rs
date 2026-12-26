//! The forests stage (docs/plans/tile_generator.md, Phase 3): woods as biome areas, most on the hills the stages before made (the area is
//! the patch's outline, a little spilled past it, so the wood starts at the hill's foot and its edge band lies there), and a few free
//! woods on open ground (`river_tile_gen::forest_areas`), all within a cap of the tile's area. They are made as biome area elements,
//! so the user can move, reshape and rebiome them after.
//!
//! Settings: `hills` (the chance a hill gets a wood, 0 to 1), `spill` (metres a hill's wood reaches past its foot, a range), `free`
//! (how many free woods, a range), `radius` (a free wood's radius in metres on an 8x8 tile, a smaller tile's in proportion), `cap` (the
//! share of the tile woods may cover at most, 0 to 1), `clearance` (metres a free wood keeps from the tile's water, roads and
//! buildings), `biomes` (weights by biome name: one is drawn for the tile's woods).

use super::claims::{Claim, Claims};
use super::noise::Rng;
use super::profile::Params;
use super::{Context, Output, Stage, WoodArea};
use crate::height_patch::inside_distance;
use crate::river_tile_gen::{ForestSettings, forest_areas};

pub struct Forests;

/// The tile size the sizes are for (metres: an 8x8 tile), and the smallest share of them a small tile takes.
const FULL_SIZE_M: f64 = 1024.0;
const MIN_SIZE: f64 = 0.35;

impl Stage for Forests {
    fn kind(&self) -> &'static str {
        "forests"
    }

    fn run(&self, cx: &Context, params: &Params, seed: u64) -> Result<Output, String> {
        let g = cx.grid;
        let mut rng = Rng::new(seed);
        let biomes = params.weights("biomes", &[("Broadleaf wood", 2.0), ("Pine forest", 1.0)]);
        let Some(biome) = super::features::pick(&mut rng, &biomes).map(str::to_owned) else {
            return Ok(Output { summary: "forests: no biome".to_owned(), ..Output::default() });
        };

        let cap = params.number("cap", 0.25).clamp(0.0, 1.0);
        let total = (cx.claims.nx * cx.claims.nz).max(1) as f64;
        let mut claims = cx.claims.clone();
        let mut woods = Vec::<Vec<[f64; 2]>>::new();
        let mut covered = 0usize;
        // Takes a wood when it stays within the cap and off the woods taken; marks its cells.
        let mut take = |outline: Vec<[f64; 2]>, claims: &mut Claims, woods: &mut Vec<Vec<[f64; 2]>>| -> bool {
            let cells = cells_inside(claims, &outline);
            if cells.is_empty() || cells.iter().any(|&c| claims.cell_has(c, Claim::Forest)) {
                return false;
            }

            if (covered + cells.len()) as f64 > cap * total {
                return false;
            }

            covered += cells.len();
            for &c in &cells {
                claims.mark(c, Claim::Forest);
            }

            woods.push(outline);
            true
        };

        // The hills' woods first: a hill's outline is its foot.
        let hills = params.number("hills", 0.7).clamp(0.0, 1.0);
        let spill = params.range("spill", (0.0, 10.0));
        let mut on_hills = 0;
        for p in &cx.patches {
            if p.settings.shape == crate::height_patch::Shape::Basin || rng.unit() >= hills {
                continue;
            }

            let outline = spilled(&p.outline, rng.range(spill));
            if take(outline, &mut claims, &mut woods) {
                on_hills += 1;
            }
        }

        // Then the free woods, clear of the water, roads, buildings and the hills.
        let size = (g.extent.0.min(g.extent.1) / FULL_SIZE_M).clamp(MIN_SIZE, 1.0);
        let free = rng.range(params.range("free", (0.0, 2.0))).round().max(0.0) as usize;
        let radius = params.range("radius", (50.0, 110.0));
        let clearance = params.number("clearance", 12.0).max(0.0);
        let taken = cx.claims.distance_to(&[Claim::Water, Claim::Road, Claim::Building]);
        let clear = |q: &[f64; 2]| claims.cell_at(q[0], q[1]).is_none_or(|i| f64::from(taken[i]) >= clearance);
        let settings =
            ForestSettings { spacing: 60.0 * size.max(0.5), threshold: -0.15, radius: (radius.0 * size, radius.1 * size), margin: 6.0 };
        let mut candidates = forest_areas(rng.next_u64(), g.extent, &[], &settings)
            .into_iter()
            .filter(|o| o.iter().all(clear) && o.iter().all(|q| !claims.has(q[0], q[1], Claim::Feature)))
            .collect::<Vec<_>>();
        let mut made_free = 0;
        while made_free < free && !candidates.is_empty() {
            let k = (rng.unit() * candidates.len() as f64) as usize;
            let outline = candidates.swap_remove(k.min(candidates.len() - 1));
            if take(outline, &mut claims, &mut woods) {
                made_free += 1;
            }
        }

        let claims = woods.iter().flat_map(|o| cells_inside(&claims, o)).map(|c| (c, Claim::Forest)).collect::<Vec<_>>();
        let summary = format!(
            "forests: {on_hills} on hills, {made_free} of {free} free, of {biome} ({:.0} % of the tile)",
            100.0 * covered as f64 / total
        );
        let areas = woods.into_iter().map(|outline| WoodArea { outline, biome: biome.clone(), seed: rng.next_u64() % 10_000 }).collect();
        Ok(Output { claims, areas, summary, ..Output::default() })
    }
}

/// The cells whose middles are inside an outline.
fn cells_inside(claims: &Claims, outline: &[[f64; 2]]) -> Vec<usize> {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for q in outline {
        lo = [lo[0].min(q[0]), lo[1].min(q[1])];
        hi = [hi[0].max(q[0]), hi[1].max(q[1])];
    }

    let mut out = vec![];
    if lo[0] > hi[0] {
        return out;
    }

    let range = |a: f64, b: f64, n: usize| {
        let i0 = ((a / claims.cell).floor().max(0.0) as usize).min(n);
        let i1 = ((b / claims.cell).ceil().max(0.0) as usize).min(n);
        i0..i1
    };
    for j in range(lo[1], hi[1], claims.nz) {
        for i in range(lo[0], hi[0], claims.nx) {
            if inside_distance(claims.centre(i, j), outline, &|_| 1.0) > 0.0 {
                out.push(j * claims.nx + i);
            }
        }
    }

    out
}

/// An outline pushed out from its middle by `by` metres.
fn spilled(outline: &[[f64; 2]], by: f64) -> Vec<[f64; 2]> {
    let n = outline.len().max(1) as f64;
    let c = outline.iter().fold([0.0, 0.0], |a, q| [a[0] + q[0] / n, a[1] + q[1] / n]);
    outline
        .iter()
        .map(|q| {
            let (dx, dz) = (q[0] - c[0], q[1] - c[1]);
            let d = dx.hypot(dz);
            if d < 1e-6 { *q } else { [q[0] + dx / d * by, q[1] + dz / d * by] }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::profile::{Profile, StageConfig};
    use super::super::record::Record;
    use super::super::run;
    use super::super::tests::{claims_of, grid};
    use super::*;

    fn profile(stages: &[(&str, &str)]) -> Profile {
        Profile {
            name: "test".to_owned(),
            description: String::new(),
            tile_sets: vec![],
            relief: (10.0, 20.0),
            stages: stages
                .iter()
                .map(|(kind, params)| StageConfig { kind: (*kind).to_owned(), id: String::new(), params: toml::from_str(params).unwrap() })
                .collect(),
        }
    }

    fn cells(g: &super::super::Grid) -> f64 {
        let c = claims_of(g);
        (c.nx * c.nz) as f64
    }

    #[test]
    fn woods_cover_the_hills_from_their_foot_and_keep_within_the_cap() {
        let g = grid(8);
        let hills = profile(&[("features", "count = 3\nshapes = { dome = 1 }"), ("forests", "hills = 1.0\nfree = 0\ncap = 1.0")]);
        let capped = profile(&[("features", "count = 3\nshapes = { dome = 1 }"), ("forests", "hills = 1.0\nfree = 4\ncap = 0.03")]);
        for seed in 1..6 {
            let record = Record { seed, ..Record::default() };
            let outs = run(&hills, &g, &vec![0.0; g.pixels()], claims_of(&g), &record).unwrap();
            let (features, forests) = (&outs[0].output, &outs[1].output);
            assert_eq!(forests.areas.len(), features.patches.len(), "seed {seed}: {}", forests.summary);
            for patch in &features.patches {
                let wood = forests.areas.iter().any(|a| patch.outline.iter().all(|q| inside_distance(*q, &a.outline, &|_| 1.0) >= -0.01));
                assert!(wood, "seed {seed}: a hill's foot outside its wood");
            }

            assert!(forests.areas.iter().all(|a| a.biome == forests.areas[0].biome));
            let outs = run(&capped, &g, &vec![0.0; g.pixels()], claims_of(&g), &record).unwrap();
            let share = outs[1].output.claims.len() as f64 / cells(&g);
            assert!(share <= 0.03 + 1e-9, "seed {seed}: {share}");
        }
    }

    #[test]
    fn free_woods_keep_clear_of_the_tiles_roads() {
        let g = grid(8);
        let mut claims = claims_of(&g);
        claims.mark_where(Claim::Road, |q| (q[0] - 512.0).abs() < 6.0);
        let p = profile(&[("forests", "free = 6\ncap = 0.5\nclearance = 12")]);
        let mut made = 0;
        for seed in 1..6 {
            let outs = run(&p, &g, &vec![0.0; g.pixels()], claims.clone(), &Record { seed, ..Record::default() }).unwrap();
            for a in &outs[0].output.areas {
                made += 1;
                assert!(a.outline.iter().all(|q| (q[0] - 512.0).abs() >= 12.0), "seed {seed}: a wood on the road");
            }
        }

        assert!(made > 0);
    }
}
