//! Gate of `three_kingdoms::terrain_edit`: on every battle tile of the game (`$WCE_GAME`) with a height map a hill of 6 m and 24 samples
//! radius is put on its ground, and its meshes, height map and no-go outlines are edited for it. Checked: the triangles without a changed
//! sample are all there, the ground covers the same area and has no open edge it did not have, no triangle is turned over, the heights
//! farther off are the game's to the bit, the hill stands, and a `normal.dds` made here has the game's header and length (an edit puts its
//! blocks into the game's file). Printed: the triangles before and after, how far the hill is from the one wanted, and the no-go outlines
//! before and after.
//!
//!   WCE_GAME=<3K folder> cargo run --release -p wce_tile_io --example tk_height_edit_check -- [part of a location]
//!
//! Exit code 1 on any failure; without the game it does nothing.

use std::collections::{BTreeSet, HashSet};

use wce_tile_io::three_kingdoms::mesh_file::{self, MeshFile};
use wce_tile_io::three_kingdoms::terrain::{Field, Mode, normal_texture};
use wce_tile_io::three_kingdoms::terrain_edit::HeightMap;
use wce_tile_io::three_kingdoms::tile_database::TileRecord;
use wce_tile_io::three_kingdoms::{nogo, terrain_edit};

const RADIUS: f32 = 24.0;
const HEIGHT: f32 = 6.0;

/// A ground triangle as its corners' places and heights, the lowest place first.
type Corners = [[u32; 3]; 3];

fn corners(m: &MeshFile) -> Vec<Corners> {
    let of = |t: &[u32; 3]| {
        let c = t.map(|i| [m.vertices[i as usize].x, m.vertices[i as usize].z, m.vertices[i as usize].h].map(f32::to_bits));
        let first = (0..3).min_by_key(|&k| c[k]).unwrap_or(0);
        [c[first], c[(first + 1) % 3], c[(first + 2) % 3]]
    };
    m.triangles.iter().filter(|t| m.surface.contains(*t)).map(of).collect()
}

/// Twice the area over the ground, over 0 for BOB's winding.
fn area(t: &Corners) -> f64 {
    let [a, b, c] = t.map(|p| [p[0], p[1]].map(|v| f64::from(f32::from_bits(v))));
    (b[1] - a[1]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[1] - a[1])
}

/// The edges with ground on one side only.
fn open_edges(ground: &[Corners]) -> BTreeSet<[[u32; 2]; 2]> {
    let place = |p: [u32; 3]| [p[0], p[1]];
    let edges: HashSet<[[u32; 2]; 2]> = ground.iter().flat_map(|t| [0, 1, 2].map(|k| [place(t[k]), place(t[(k + 1) % 3])])).collect();
    edges.iter().filter(|[a, b]| !edges.contains(&[*b, *a])).copied().collect()
}

fn main() {
    let Ok(game) = std::env::var("WCE_GAME") else {
        println!("WCE_GAME is not set: nothing checked");
        return;
    };
    let wanted = std::env::args().nth(1).unwrap_or_default();
    let profile = wce_vfs::GameProfile::by_key("three_kingdoms").expect("the profile").clone();
    let vfs = wce_vfs::Vfs::mount(&wce_vfs::Config::new(&game, profile)).expect("mount");
    let mut seen = BTreeSet::new();
    let (mut tiles, mut meshes, mut rewritten, mut worst, mut failures) = (0, 0, 0, 0f32, vec![]);
    for name in vfs.list("terrain/tiles/battle/_tile_database/tiles/", ".bin") {
        let tile = TileRecord::parse(&vfs.read(name).expect("read")).expect("a tile of the database");
        let mask: Vec<bool> = if tile.mask.contains('0') { tile.mask.chars().map(|c| c == '1').collect() } else { vec![] };
        for v in &tile.variations {
            let folder = v.location.replace('\\', "/").trim_matches('/').to_lowercase();
            let read = |file: &str| vfs.read(&format!("{folder}/{file}")).ok();
            let has = ["hf_height_map.compressed_map", "hf_height_map.data"].iter().any(|f| read(f).is_some());
            if !has || !folder.contains(&wanted) || !seen.insert(folder.clone()) {
                continue;
            }
            let mut fail = |what: String| failures.push(format!("{folder}: {what}"));
            let map = match HeightMap::of(read) {
                Ok(map) => map,
                Err(e) => {
                    fail(e);
                    continue;
                }
            };
            let (carried, (w, h), (lo, hi)) = (map.metres(), map.size, map.range);
            let mut field = Field {
                heights: &[],
                w,
                h,
                density: v.raw_data_tri_density as usize,
                cells: (tile.width as usize, tile.height as usize),
                mask: &mask,
                normal_strength: v.normal_strength,
            };
            if (w, h) != (field.cells.0 * field.density + 1, field.cells.1 * field.density + 1) {
                fail(format!("a map of {w} x {h} for {:?} cells of {}", field.cells, field.density));
                continue;
            }

            // the hill, on the ground's sample nearest to the middle that has ground all round
            let ground = field.ground();
            let r = RADIUS as usize;
            let inside = |x: usize, z: usize| {
                x >= r
                    && z >= r
                    && x + r < w
                    && z + r < h
                    && [(x - r, z), (x + r, z), (x, z - r), (x, z + r)].iter().all(|&(x, z)| ground[z * w + x])
            };
            let middle = |&(x, z): &(usize, usize)| x.abs_diff(w / 2).pow(2) + z.abs_diff(h / 2).pow(2);
            let Some((hx, hz)) =
                (0..h).step_by(4).flat_map(|z| (0..w).step_by(4).map(move |x| (x, z))).filter(|&(x, z)| inside(x, z)).min_by_key(middle)
            else {
                fail("no place for the hill".to_owned());
                continue;
            };
            let from_hill = |i: usize| ((i % w) as f32 - hx as f32).hypot((i / w) as f32 - hz as f32);
            let hill = |i: usize| HEIGHT * 0.5 * (1.0 + (from_hill(i).min(RADIUS) / RADIUS * std::f32::consts::PI).cos());
            let moved: Vec<f32> = (0..w * h).map(|i| if ground[i] && hill(i) >= terrain_edit::SAME { hill(i) } else { 0.0 }).collect();
            let heights: Vec<f32> = carried.iter().zip(&moved).map(|(c, m)| c + m).collect();
            field.heights = &heights;
            tiles += 1;
            let mut line = format!("{:<62}", folder.trim_start_matches("terrain/tiles/battle/"));
            let mut infield = None;
            for (file, mode) in [("mesh.rigid_model_v2", Mode::Mesh), ("outfield_mesh.rigid_model_v2", Mode::Outfield)] {
                let Some(bytes) = read(file) else { continue };
                let made = mesh_file::read(&bytes).and_then(|old| Ok((terrain_edit::mesh(&old, &field, &moved, mode)?, old)));
                let (new, old) = match made {
                    Ok((Some(new), old)) => (new, old),
                    Ok((None, _)) => {
                        fail(format!("{file}: the hill is not in it"));
                        continue;
                    }
                    Err(e) => {
                        fail(format!("{file}: {e}"));
                        continue;
                    }
                };
                meshes += 1;
                let written = mesh_file::read(&new.write()).expect("ours is read");
                let (a, b) = (corners(&old), corners(&written));
                line += &format!("  {} -> {}", a.len(), b.len());
                let turned = b.iter().filter(|t| area(t) <= 0.0).count();
                if turned > 0 {
                    fail(format!("{file}: {turned} triangles turned over"));
                }
                let whole = |g: &[Corners]| g.iter().map(area).sum::<f64>();
                if whole(&a) != whole(&b) {
                    fail(format!("{file}: covers {} of {}", whole(&b), whole(&a)));
                }
                let (open_a, open_b) = (open_edges(&a), open_edges(&b));
                if open_a != open_b {
                    fail(format!("{file}: {} open edges, {} before", open_b.len(), open_a.len()));
                }

                // the triangles whose bounds the hill does not reach
                let reach = RADIUS * 128.0 / field.density as f32;
                let apart = |t: &&Corners| {
                    let bounds = |k: usize, at: usize| {
                        let v = t.map(|p| f32::from_bits(p[k]));
                        let at = at as f32 * 128.0 / field.density as f32;
                        v.iter().all(|v| *v <= at - reach) || v.iter().all(|v| *v >= at + reach)
                    };
                    bounds(0, hx) || bounds(1, hz)
                };
                let there: HashSet<&Corners> = b.iter().collect();
                let lost = a.iter().filter(apart).filter(|t| !there.contains(t)).count();
                if lost > 0 {
                    fail(format!("{file}: {lost} triangles away from the hill are not the game's"));
                }
                if written.triangles.len() - b.len() != old.triangles.len() - a.len() {
                    fail(format!("{file}: other skirts"));
                }
                if mode == Mode::Mesh {
                    infield = Some((old, new));
                }
            }

            // the heights the game stands on
            let edited = terrain_edit::heights(&field, &moved, &carried, infield.as_ref().map(|(a, b)| (a, b)));
            let (samples, range) = terrain_edit::samples_of(&map.px, (lo, hi), &carried, &edited);
            let written = map.with(&samples, range);
            let back = HeightMap::of(|name| (name == map.name).then(|| written.clone())).expect("ours is read").px;
            if map.with(&map.px, map.range) != read(map.name).expect("read") {
                rewritten += 1;
                println!("{folder}: {} not the same bytes written without an edit", map.name);
            }
            let step = (range.1 - range.0) / 65535.0;
            let stands = |i: usize| range.0 + f32::from(back[i]) * step;
            let off = (0..w * h).filter(|&i| ground[i]).map(|i| (stands(i) - heights[i]).abs()).fold(0f32, f32::max);
            worst = worst.max(off);
            // beside the hill the ground of its triangles is merged anew; elsewhere every sample keeps its bits
            let beside: Vec<usize> = (0..w * h).filter(|&i| moved[i] == 0.0 && edited[i] != carried[i]).collect();
            let by = beside.iter().map(|&i| (edited[i] - carried[i]).abs()).fold(0f32, f32::max);
            line += &format!("  off {off:.2} m at most, {} samples beside the hill changed by {by:.2} m at most", beside.len());
            if range == (lo, hi) && (0..w * h).any(|i| edited[i] == carried[i] && back[i] != map.px[i]) {
                fail("the height map: a sample that did not change has another value".to_owned());
            }
            if by > 0.06 {
                fail(format!("the height map: {by} m off beside the hill"));
            }
            // a triangle the hill reaches goes to the lattice's next vertices
            let beyond = (0..w * h).filter(|&i| edited[i] != carried[i] && from_hill(i) > RADIUS + 64.0).count();
            if beyond > 0 {
                fail(format!("the height map: {beyond} samples far from the hill changed"));
            }

            if let Some(theirs) = read("normal.dds") {
                let [nw, nh] = [field.cells.0, field.cells.1].map(|c| (c + 2) * field.density);
                let ours = normal_texture(&vec![0.0; nw * nh], nw, nh, field.normal_strength);
                if (ours.len(), ours.get(..128)) != (theirs.len(), theirs.get(..128)) {
                    fail(format!("normal.dds: {} bytes, the game's {}, or another header", ours.len(), theirs.len()));
                }
            }

            if let Some(bmd) = read("bmd_nogo_data.bin")
                && let Ok(theirs) = nogo::terrain_outlines(&bmd)
            {
                if nogo::with_terrain_outlines(&bmd, &theirs).as_deref() != Ok(&bmd[..]) {
                    fail("bmd_nogo_data.bin: not the same bytes with its own outlines".to_owned());
                }
                let cell = 256.0 / field.density as f32;
                let after = nogo::edited(&theirs, [&carried, &heights], &ground, (w, h), cell);
                line += &format!("  outlines {} -> {}", theirs.len(), after.len());
                let kept = theirs.iter().filter(|o| after.contains(o)).count();
                line += &format!(" ({kept} the game's)");
            }
            println!("{line}");
        }
    }

    println!("{tiles} tiles, {meshes} meshes edited; the heights {worst:.2} m off the wanted ones at most");
    println!("{rewritten} height maps not the same bytes written without an edit");
    for f in failures.iter().take(60) {
        println!("FAIL {f}");
    }
    println!("{} failures", failures.len());
    std::process::exit(i32::from(!failures.is_empty()));
}
