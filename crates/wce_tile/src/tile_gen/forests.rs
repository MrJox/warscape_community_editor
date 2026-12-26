//! The forests stage (docs/plans/tile_generator.md, "Natural tiles rework"): woods where the ground would grow them, as biome areas.
//!
//! A forest field over the tile's claims raster: how much a place suits a wood by its slope (`slopes`: steady sides, too steep to
//! plough), its height against the ground around it (`tops`: hilltops and crests; `hollows`: valley floors and hollows), and a warped
//! noise (`noise`, in patches about `patch` metres across) with a finer one that frays the edges. The field is cut at the level that
//! leaves the drawn `cover` of the tile wooded, off the tile's water, roads, buildings and cliffs (by `clearance`); pieces smaller
//! than `min_area` are dropped, and each wood traced into a ragged outline. A hole in a wood of `min_clearing` square metres or more
//! is a clearing (a plain vegetation exclusion polygon, which the wood's contents keep off), a smaller one is filled; `glades` opens
//! more of them in the bigger woods (a noise of patches about `glade_size` metres across lowers the field). One biome is drawn for the
//! tile's woods (`biomes`); `edge` and `edge_density` give a wood's edge band (sparser, smaller trees towards the boundary) when the
//! biome is taken into the tile.
//!
//! Settings: `cover` (the share of the tile wooded, a range), `slopes`, `tops`, `hollows`, `noise` (weights), `patch` (metres),
//! `around` (metres the ground around a place is averaged over for its height against it), `min_area` (square metres), `clearance`
//! (metres), `edge_keep` (metres in from the tile's edges over which woods thin out, 48; slopes and hollows count from twice as far
//! in), `min_clearing` (square metres, 300), `glades` (0 to 1, 0.4), `glade_size` (metres, 45), `biomes` (weights by name, or one name), `edge`
//! (metres), `edge_density` (0 to 1).

use std::collections::{BTreeMap, HashSet};

use super::claims::Claim;
use super::noise::{Rng, fbm};
use super::profile::Params;
use super::{Context, Output, Stage, WoodArea};
use super::{Knob, KnobKind, KnobUnit};

pub struct Forests;

impl Stage for Forests {
    fn kind(&self) -> &'static str {
        "forests"
    }

    fn knobs(&self) -> &'static [Knob] {
        &[
            Knob {
                key: "cover",
                label: "Cover",
                help: "How much of the tile is wooded",
                kind: KnobKind::Number { min: 0.0, max: 0.6, whole: false, unit: KnobUnit::Share },
            },
            Knob { key: "biomes", label: "Wood", help: "The biome of the tile's woods", kind: KnobKind::Biome },
        ]
    }

    fn run(&self, cx: &Context, params: &Params, seed: u64) -> Result<Output, String> {
        let g = cx.grid;
        let mut rng = Rng::new(seed);
        let biomes = params.weights("biomes", &[("Broadleaf wood", 2.0), ("Pine forest", 1.0)]);
        let Some(biome) = super::features::pick(&mut rng, &biomes).map(str::to_owned) else {
            return Ok(Output { summary: "forests: no biome".to_owned(), ..Output::default() });
        };

        let cover = rng.range(params.range("cover", (0.05, 0.12))).clamp(0.0, 0.9);
        let (w_slope, w_top, w_hollow, w_noise) =
            (params.number("slopes", 1.0), params.number("tops", 0.6), params.number("hollows", 0.4), params.number("noise", 1.2));
        let patch = params.number("patch", 140.0).max(10.0);
        let around = params.number("around", 60.0).max(4.0);
        let min_area = params.number("min_area", 1500.0).max(0.0);
        let clearance = params.number("clearance", 12.0).max(0.0);
        let edge_keep = params.number("edge_keep", 48.0).max(0.0);
        let edge = (params.number("edge", 12.0) as f32, params.number("edge_density", 0.35) as f32);
        let min_clearing = params.number("min_clearing", 300.0).max(0.0);
        let glades = params.number("glades", 0.4).clamp(0.0, 1.0);
        let glade_size = params.number("glade_size", 45.0).max(4.0);
        let (noise_seed, fray_seed, glade_seed) = (rng.next_u64(), rng.next_u64(), rng.next_u64());

        let cl = &cx.claims;
        let (nx, nz, cell) = (cl.nx, cl.nz, cl.cell);
        // The ground at each cell's middle (metres), its slope (degrees), its height against the ground `around` it.
        let ground = (0..nx * nz)
            .map(|k| {
                let c = cl.centre(k % nx, k / nx);
                g.sample(&cx.heights, c[0], c[1]) / g.unit_scale
            })
            .collect::<Vec<_>>();
        let at = |i: isize, j: isize| ground[(j.clamp(0, nz as isize - 1) as usize) * nx + i.clamp(0, nx as isize - 1) as usize];
        let slope = (0..nx * nz)
            .map(|k| {
                let (i, j) = ((k % nx) as isize, (k / nx) as isize);
                let gx = (at(i + 1, j) - at(i - 1, j)) / (2.0 * cell);
                let gz = (at(i, j + 1) - at(i, j - 1)) / (2.0 * cell);
                gx.hypot(gz).atan().to_degrees()
            })
            .collect::<Vec<_>>();
        let mean = box_mean(&ground, nx, nz, (around / cell).round().max(1.0) as usize);
        let rel = ground.iter().zip(&mean).map(|(h, m)| h - m).collect::<Vec<_>>();
        let spread = (rel.iter().map(|r| r * r).sum::<f64>() / rel.len().max(1) as f64).sqrt().max(0.25);

        let taken = cl.distance_to(&[Claim::Water, Claim::Road, Claim::Building, Claim::Cliff]);
        let field = (0..nx * nz)
            .map(|k| {
                if f64::from(taken[k]) < clearance {
                    return f64::NEG_INFINITY;
                }

                let c = cl.centre(k % nx, k / nx);
                // Steady sides suit a wood most: rising from about 5 degrees, falling off past 35.
                let s = slope[k];
                let sides = smooth((s - 4.0) / 8.0) * (1.0 - smooth((s - 30.0) / 15.0));
                let r = rel[k] / spread;
                let warp = fbm(noise_seed ^ 0x31, c[0], c[1], patch) * patch * 0.4;
                let n = fbm(noise_seed, c[0] + warp, c[1] - warp, patch);
                let fray = fbm(fray_seed, c[0], c[1], 18.0) * 0.25;
                // Thinned out towards the tile's edges, so a wood is not cut off by them.
                let d = c[0].min(c[1]).min(g.extent.0 - c[0]).min(g.extent.1 - c[1]);
                let off_edge = if edge_keep > 0.0 { 2.0 * (1.0 - smooth(d / edge_keep)) } else { 0.0 };
                // The band the landform fades out over: its slopes and its lowness against the middle are the fade's, not the ground's;
                // counted there, the woods ring the tile.
                let inner = if edge_keep > 0.0 { smooth((d - edge_keep) / edge_keep) } else { 1.0 };
                // Glades: where their noise is high, the field dips, opening holes in the woods round them.
                let glade = if glades > 0.0 { 3.0 * glades * (fbm(glade_seed, c[0], c[1], glade_size) - 0.3).max(0.0) } else { 0.0 };
                w_slope * inner * sides + w_top * r.clamp(0.0, 2.0) + w_hollow * inner * (-r).clamp(0.0, 2.0) + w_noise * n + fray
                    - off_edge
                    - glade
            })
            .collect::<Vec<_>>();

        // Cut at the level that woods the drawn cover.
        let mut levels = field.iter().copied().filter(|v| v.is_finite()).collect::<Vec<_>>();
        if levels.is_empty() || cover <= 0.0 {
            return Ok(Output { summary: format!("forests: none ({biome})"), ..Output::default() });
        }

        levels.sort_by(f64::total_cmp);
        let cut = levels[((1.0 - cover) * (levels.len() - 1) as f64).round() as usize];
        let wooded = field.iter().map(|&v| v > cut).collect::<Vec<_>>();
        let min_cells = ((min_area / (cell * cell)).ceil() as usize).max(4);
        let clearing_cells = ((min_clearing / (cell * cell)).ceil() as usize).max(4);
        let mut woods = vec![];
        let mut claims = vec![];
        let mut hole = vec![false; nx * nz];
        for comp in components(&wooded, nx, nz) {
            if comp.len() < min_cells {
                continue;
            }

            let filled = fill_holes(&comp, nx);
            let Some(outline) = trace(&filled, nx, cell) else { continue };

            // Its holes: the big ones clearings, the small ones wood.
            let own = comp.iter().copied().collect::<HashSet<_>>();
            let holes = filled.iter().copied().filter(|k| !own.contains(k)).collect::<Vec<_>>();
            for &k in &holes {
                hole[k] = true;
            }

            let mut clearings = vec![];
            let mut open = HashSet::new();
            for h in components(&hole, nx, nz) {
                if h.len() >= clearing_cells
                    && let Some(o) = trace(&h, nx, cell)
                {
                    open.extend(h.iter().copied());
                    clearings.push(o);
                }
            }

            for &k in &holes {
                hole[k] = false;
            }

            claims.extend(filled.iter().filter(|k| !open.contains(k)).map(|&k| (k, Claim::Forest)));
            woods.push((outline, clearings));
        }

        let share = claims.len() as f64 / (nx * nz).max(1) as f64;
        let glade_count = woods.iter().map(|w| w.1.len()).sum::<usize>();
        let summary = format!(
            "forests: {} wood(s) of {biome} with {glade_count} clearing(s), {:.0} % of the tile (drawn {:.0} %)",
            woods.len(),
            100.0 * share,
            100.0 * cover
        );
        let areas = woods
            .into_iter()
            .map(|(outline, clearings)| WoodArea {
                outline,
                clearings,
                biome: biome.clone(),
                seed: rng.next_u64() % 10_000,
                edge: Some(edge),
            })
            .collect();
        Ok(Output { claims, areas, summary, ..Output::default() })
    }
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The mean of a grid's values within `r` cells across and down of each (a box, edges clamped), by running sums.
fn box_mean(v: &[f64], nx: usize, nz: usize, r: usize) -> Vec<f64> {
    let pass = |v: &[f64], len: usize, count: usize, idx: &dyn Fn(usize, usize) -> usize| -> Vec<f64> {
        let mut out = vec![0.0; v.len()];
        for line in 0..count {
            let get = |p: isize| v[idx(line, p.clamp(0, len as isize - 1) as usize)];
            let mut sum = (-(r as isize)..=r as isize).map(get).sum::<f64>();
            for p in 0..len {
                out[idx(line, p)] = sum / (2 * r + 1) as f64;
                sum += get(p as isize + r as isize + 1) - get(p as isize - r as isize);
            }
        }
        out
    };
    let across = pass(v, nx, nz, &|line, p| line * nx + p);
    pass(&across, nz, nx, &|line, p| p * nx + line)
}

/// The 4-connected pieces of the cells marked, each its cells.
fn components(marked: &[bool], nx: usize, nz: usize) -> Vec<Vec<usize>> {
    let mut seen = vec![false; marked.len()];
    let mut out = vec![];
    for start in 0..marked.len() {
        if !marked[start] || seen[start] {
            continue;
        }

        let mut comp = vec![];
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(k) = stack.pop() {
            comp.push(k);
            let (i, j) = (k % nx, k / nx);
            let near = [(i > 0).then(|| k - 1), (i + 1 < nx).then(|| k + 1), (j > 0).then(|| k - nx), (j + 1 < nz).then(|| k + nx)];
            for o in near.into_iter().flatten() {
                if marked[o] && !seen[o] {
                    seen[o] = true;
                    stack.push(o);
                }
            }
        }

        out.push(comp);
    }

    out
}

/// A piece with its holes filled: every cell of its bounds the outside (4-connected from past the bounds) does not reach.
fn fill_holes(comp: &[usize], nx: usize) -> Vec<usize> {
    let (mut i0, mut i1, mut j0, mut j1) = (usize::MAX, 0, usize::MAX, 0);
    for &k in comp {
        let (i, j) = (k % nx, k / nx);
        (i0, i1, j0, j1) = (i0.min(i), i1.max(i), j0.min(j), j1.max(j));
    }

    // A box one cell wider than the bounds each side, the piece in it.
    let (bw, bh) = (i1 - i0 + 3, j1 - j0 + 3);
    let mut inside = vec![false; bw * bh];
    for &k in comp {
        inside[(k / nx - j0 + 1) * bw + (k % nx - i0 + 1)] = true;
    }

    let mut outside = vec![false; bw * bh];
    let mut stack = vec![0usize];
    outside[0] = true;
    while let Some(b) = stack.pop() {
        let (i, j) = (b % bw, b / bw);
        let near = [(i > 0).then(|| b - 1), (i + 1 < bw).then(|| b + 1), (j > 0).then(|| b - bw), (j + 1 < bh).then(|| b + bw)];
        for o in near.into_iter().flatten() {
            if !inside[o] && !outside[o] {
                outside[o] = true;
                stack.push(o);
            }
        }
    }

    (0..bw * bh).filter(|&b| !outside[b]).map(|b| (b / bw + j0 - 1) * nx + (b % bw + i0 - 1)).collect()
}

/// The outline of a piece without holes (x, z metres, cells `cell` across): its cells' outer sides followed round, smoothed (Chaikin)
/// and simplified to points under a metre off it.
fn trace(cells: &[usize], nx: usize, cell: f64) -> Option<Vec<[f64; 2]>> {
    let set = cells.iter().copied().collect::<HashSet<_>>();
    let inside = |i: isize, j: isize| i >= 0 && j >= 0 && (i as usize) < nx && set.contains(&(j as usize * nx + i as usize));
    // Each outer side of a cell, from corner to corner, keeping the piece on the same hand all the way round.
    let mut from: BTreeMap<(isize, isize), Vec<(isize, isize)>> = BTreeMap::new();
    for &k in cells {
        let (i, j) = ((k % nx) as isize, (k / nx) as isize);
        if !inside(i, j - 1) {
            from.entry((i + 1, j)).or_default().push((i, j));
        }
        if !inside(i, j + 1) {
            from.entry((i, j + 1)).or_default().push((i + 1, j + 1));
        }
        if !inside(i - 1, j) {
            from.entry((i, j)).or_default().push((i, j + 1));
        }
        if !inside(i + 1, j) {
            from.entry((i + 1, j + 1)).or_default().push((i + 1, j));
        }
    }

    // The longest loop: one, its holes filled, unless two of its cells only touch at a corner. Started from the first corner in order,
    // so the same cells give the same outline.
    let mut best: Vec<(isize, isize)> = vec![];
    while let Some(start) = from.iter().find(|(_, v)| !v.is_empty()).map(|(k, _)| *k) {
        let mut ring = vec![start];
        let mut at = start;
        let mut came = (0isize, 0isize);
        while let Some(v) = from.get_mut(&at).filter(|v| !v.is_empty()) {
            // Where two sides leave a corner, take the one turning the same way each time.
            let k = v.iter().position(|&n| (n.0 - at.0) * came.1 - (n.1 - at.1) * came.0 < 0).unwrap_or(0);
            let next = v.swap_remove(k);
            came = (next.0 - at.0, next.1 - at.1);
            at = next;
            if at == start {
                break;
            }

            ring.push(at);
        }

        if ring.len() > best.len() {
            best = ring;
        }
    }

    if best.len() < 4 {
        return None;
    }

    let mut pts = best.iter().map(|&(i, j)| [i as f64 * cell, j as f64 * cell]).collect::<Vec<_>>();
    for _ in 0..3 {
        pts = chaikin(&pts);
    }

    let pts = simplify(&pts, 0.8);
    (pts.len() >= 3).then_some(pts)
}

/// A closed outline cut at a quarter and three quarters of each side.
fn chaikin(p: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let n = p.len();
    let mut out = Vec::with_capacity(n * 2);
    for k in 0..n {
        let (a, b) = (p[k], p[(k + 1) % n]);
        out.push([a[0] * 0.75 + b[0] * 0.25, a[1] * 0.75 + b[1] * 0.25]);
        out.push([a[0] * 0.25 + b[0] * 0.75, a[1] * 0.25 + b[1] * 0.75]);
    }

    out
}

/// A closed outline's points kept where it strays more than `tol` metres from a straight line between the kept ones (Douglas-Peucker,
/// split at the point farthest from the first).
fn simplify(p: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    if p.len() < 4 {
        return p.to_vec();
    }

    let far = (1..p.len()).max_by(|&a, &b| dist2(p[0], p[a]).total_cmp(&dist2(p[0], p[b]))).unwrap_or(1);
    let closed = p.iter().copied().chain(std::iter::once(p[0])).collect::<Vec<_>>();
    let mut keep = vec![false; closed.len()];
    keep[0] = true;
    keep[far] = true;
    let mut stack = vec![(0, far), (far, p.len())];
    while let Some((a, b)) = stack.pop() {
        let (mut most, mut at) = (0.0, a);
        for k in a + 1..b {
            let d = off_line(closed[k], closed[a], closed[b]);
            if d > most {
                (most, at) = (d, k);
            }
        }

        if most > tol {
            keep[at] = true;
            stack.push((a, at));
            stack.push((at, b));
        }
    }

    (0..p.len()).filter(|&k| keep[k]).map(|k| p[k]).collect()
}

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

fn off_line(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let len = dx.hypot(dz);
    if len < 1e-9 {
        return dist2(p, a).sqrt();
    }

    ((p[0] - a[0]) * dz - (p[1] - a[1]) * dx).abs() / len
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
            relief: (30.0, 40.0),
            stages: stages
                .iter()
                .map(|(kind, params)| StageConfig { kind: (*kind).to_owned(), id: String::new(), params: toml::from_str(params).unwrap() })
                .collect(),
        }
    }

    fn area(o: &[[f64; 2]]) -> f64 {
        (0..o.len())
            .map(|k| {
                let (a, b) = (o[k], o[(k + 1) % o.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            .abs()
            * 0.5
    }

    #[test]
    fn woods_cover_about_the_drawn_share_in_traced_pieces_off_the_roads() {
        let g = grid(4);
        let mut claims = claims_of(&g);
        claims.mark_where(Claim::Road, |q| (q[0] - 256.0).abs() < 4.0);
        let p = profile(&[("landform", "droplets = 0\ntalus = 90"), ("forests", "cover = 0.2\nclearance = 10")]);
        for seed in 1..4 {
            let outs = run(&p, &g, &vec![0.0; g.pixels()], claims.clone(), &Record { seed, ..Record::default() }, &|_| false).unwrap();
            let f = &outs[1].output;
            let share = f.claims.len() as f64 / (claims.nx * claims.nz) as f64;
            assert!((0.12..0.3).contains(&share), "seed {seed}: {}", f.summary);
            assert!(!f.areas.is_empty());
            let drawn = f.areas.iter().map(|a| area(&a.outline)).sum::<f64>();
            let cells = f.claims.len() as f64 * claims.cell * claims.cell;
            assert!((drawn - cells).abs() < cells * 0.15, "seed {seed}: outlines {drawn} m² for {cells} m² of cells");
            for a in &f.areas {
                assert!(a.outline.len() >= 8, "seed {seed}: a wood of {} points", a.outline.len());
                assert!(a.outline.iter().all(|q| (q[0] - 256.0).abs() >= 10.0 - 2.5), "seed {seed}: a wood on the road");
            }
        }
    }

    #[test]
    fn big_woods_get_clearings_inside_them_that_are_not_claimed_wood() {
        let g = grid(4);
        let claims = claims_of(&g);
        let p = profile(&[("landform", "droplets = 0\ntalus = 90"), ("forests", "cover = 0.45\nglades = 1\nmin_clearing = 200")]);
        let mut seen = 0;
        for seed in 1..5 {
            let outs = run(&p, &g, &vec![0.0; g.pixels()], claims.clone(), &Record { seed, ..Record::default() }, &|_| false).unwrap();
            let f = &outs[1].output;
            let wood = f.claims.iter().map(|c| c.0).collect::<HashSet<_>>();
            for a in &f.areas {
                for c in &a.clearings {
                    seen += 1;
                    assert!(area(c) >= 150.0, "seed {seed}: a clearing of {} m²", area(c));
                    // Inside its wood, and its middle not claimed wood.
                    assert!(c.iter().all(|q| crate::height_patch::inside_distance(*q, &a.outline, &|_| 1.0) > -2.5), "seed {seed}");
                    let n = c.len() as f64;
                    let mid = c.iter().fold([0.0, 0.0], |m, q| [m[0] + q[0] / n, m[1] + q[1] / n]);
                    if crate::height_patch::inside_distance(mid, c, &|_| 1.0) > 2.0 {
                        let cell = claims.cell_at(mid[0], mid[1]).unwrap();
                        assert!(!wood.contains(&cell), "seed {seed}: a clearing's middle claimed wood");
                    }
                }
            }
        }

        assert!(seen > 0, "no clearings");
    }

    #[test]
    fn a_traced_piece_follows_its_cells() {
        // An L of cells, 2 m each, and a piece with a hole filled.
        let nx = 20;
        let cells = (0..nx * 20).filter(|k| (k % nx < 10 && k / nx < 4) || (k % nx < 4 && k / nx < 12)).collect::<Vec<_>>();
        let o = trace(&cells, nx, 2.0).unwrap();
        let cells_area = cells.len() as f64 * 4.0;
        assert!((area(&o) - cells_area).abs() < cells_area * 0.15, "{} vs {cells_area}", area(&o));

        let ring =
            (0..nx * 20).filter(|k| (2..12).contains(&(k % nx)) && (2..12).contains(&(k / nx))).filter(|k| k % nx != 6 || k / nx != 6);
        let filled = fill_holes(&ring.collect::<Vec<_>>(), nx);
        assert_eq!(filled.len(), 100);
    }
}
