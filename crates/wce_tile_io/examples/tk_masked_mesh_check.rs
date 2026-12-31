//! Gate of `three_kingdoms::terrain` on tiles with a mask: for every battle tile of the game (`$WCE_GAME`) whose entry's mask leaves cells
//! out, the meshes and the height map made from its `hf_height_map.compressed_map` against the game's own: the samples the ground
//! covers, the skirts' places, the samples no ground reaches in the height map, the size and row in the mesh's trailer, and our vertices'
//! heights against the map. The triangle counts and the no-go outlines are printed side by side: a map read back is the merged mesh's, so
//! the merger does not find the same vertices again.
//!
//!   WCE_GAME=<3K folder> cargo run --release -p wce_tile_io --example tk_masked_mesh_check -- [part of a location]
//!
//! Exit code 1 on any failure; without the game it does nothing.

use std::collections::BTreeSet;

use wce_formats::compressed_map::CompressedMap;
use wce_tile_io::attila::bob_tile::subtile_valid;
use wce_tile_io::three_kingdoms::mesh_file::{self, MeshFile};
use wce_tile_io::three_kingdoms::nogo;
use wce_tile_io::three_kingdoms::terrain::{Field, rasterise, terrain_files};
use wce_tile_io::three_kingdoms::tile_database::TileRecord;

/// The samples a mesh's ground covers, and the places (x, z; samples) of its skirts' vertices.
fn reach(m: &MeshFile, f: &Field, scale: f32) -> (Vec<bool>, BTreeSet<(i32, i32)>) {
    let at: Vec<[f32; 3]> = m.vertices.iter().map(|v| [v.x * scale, 0.0, v.z * scale]).collect();
    let (ground, skirts): (Vec<[u32; 3]>, Vec<[u32; 3]>) = m.triangles.iter().partition(|t| m.surface.contains(*t));
    let mut field = vec![1f32; f.w * f.h];
    rasterise(&mut field, f.w, f.h, &at, &ground, 1.0);
    let places = skirts.iter().flatten().map(|&i| (at[i as usize][0] as i32, at[i as usize][2] as i32)).collect();
    (field.iter().map(|&v| v == 0.0).collect(), places)
}

fn metres(map: &CompressedMap) -> Vec<f32> {
    let (lo, hi) = (map.header[1], map.header[4]);
    map.pixels().expect("pixels").iter().map(|&v| lo + f32::from(v) / 65535.0 * (hi - lo)).collect()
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
    let (mut meshes, mut same_places, mut maps, mut failures) = (0, 0, 0, vec![]);
    for name in vfs.list("terrain/tiles/battle/_tile_database/tiles/", ".bin") {
        let tile = TileRecord::parse(&vfs.read(name).expect("read")).expect("a tile of the database");
        if !tile.mask.contains('0') {
            continue;
        }

        let mask: Vec<bool> = tile.mask.chars().map(|c| c == '1').collect();
        for v in &tile.variations {
            let folder = v.location.replace('\\', "/").trim_matches('/').to_lowercase();
            let read = |file: &str| vfs.read(&format!("{folder}/{file}")).ok();
            let Some(theirs) = read("hf_height_map.compressed_map").filter(|_| folder.contains(&wanted) && seen.insert(folder.clone()))
            else {
                continue;
            };
            let map = CompressedMap::parse(&theirs).expect("a map");
            let heights = metres(&map);
            let field = Field {
                heights: &heights,
                w: map.width as usize,
                h: map.height as usize,
                density: v.raw_data_tri_density as usize,
                cells: (tile.width as usize, tile.height as usize),
                mask: &mask,
                normal_strength: v.normal_strength,
            };
            let scale = field.density as f32 / 128.0;
            let made = terrain_files(&field, true);
            let mut fail = |what: String| failures.push(format!("{folder}: {what}"));
            let mut line = format!("{:<60}", folder.trim_start_matches("terrain/tiles/battle/"));
            let ground = field.ground();
            for (file, step) in [("mesh.rigid_model_v2", 1), ("outfield_mesh.rigid_model_v2", 16)] {
                let Some(theirs) = read(file) else { continue };
                let theirs = match mesh_file::read(&theirs) {
                    Ok(m) => m,
                    Err(e) => {
                        fail(format!("{file} not read: {e}"));
                        continue;
                    }
                };
                let ours = &made.iter().find(|(n, _)| n == file).expect("made").1;
                let ours = mesh_file::read(ours).expect("ours is read");
                meshes += 1;
                let ((a, skirts_a), (b, skirts_b)) = (reach(&theirs, &field, scale), reach(&ours, &field, scale));
                let differ = a.iter().zip(&b).filter(|(a, b)| a != b).count();
                if differ > 0 {
                    fail(format!("{file}: {differ} samples covered by one of the two only"));
                }
                if step == 1 && b != ground {
                    fail(format!("{file}: its ground is not Field::ground"));
                }
                if skirts_a == skirts_b {
                    same_places += 1
                } else {
                    fail(format!("{file}: the skirts stand elsewhere"))
                }
                if (theirs.size, theirs.row) != (ours.size, ours.row) {
                    fail(format!("{file}: size {:?} row {}, the game's {:?} {}", ours.size, ours.row, theirs.size, theirs.row));
                }

                // our ground's vertices stand on the map, but for their halfs (over 32 m a step of 1/32 m)
                let on_map = |i: u32| {
                    let v = &ours.vertices[i as usize];
                    let m = heights[(v.z * scale) as usize * field.w + (v.x * scale) as usize];
                    (v.h - m).abs() <= 0.02f32.max(m.abs() / 2048.0)
                };
                let off = ours.surface.iter().flatten().filter(|&&i| !on_map(i)).count();
                if off > 0 {
                    fail(format!("{file}: {off} vertices off the map"));
                }
                line += &format!("  {} / {}", theirs.surface.len(), ours.surface.len());
            }

            // the height map: 0 where no ground is
            let ours = &made.iter().find(|(n, _)| n == "hf_height_map.compressed_map").expect("made").1;
            let ours = metres(&CompressedMap::parse(ours).expect("our map"));
            let step = (map.header[4] - map.header[1]) / 65535.0;
            maps += 1;
            let bare = |m: &[f32]| m.iter().zip(&ground).filter(|(m, g)| !**g && m.abs() > step * 2.0 + 1e-6).count();
            let (a, b) = (bare(&heights), bare(&ours));
            if a + b > 0 {
                fail(format!("hf_height_map: {a} samples of the game's and {b} of ours are not 0 where no ground is"));
            }

            if let Some(bmd) = read("bmd_nogo_data.bin")
                && let Ok(theirs) = nogo::terrain_outlines(&bmd)
            {
                let cell = 256.0 / field.density as f32;
                let ours = nogo::outlines(&heights, &ground, field.w, field.h, cell);
                // the outlines that go along the edge of the mask
                let edge = |o: &nogo::Outline| {
                    let cells = |v: f32, s: f32| ((v / cell - s) / field.density as f32).floor() as i32;
                    let whole = |x: f32, z: f32| {
                        [(-4.0, -4.0), (-4.0, 4.0), (4.0, -4.0), (4.0, 4.0)]
                            .iter()
                            .map(|&(dx, dz)| {
                                subtile_valid(&mask, field.cells.0, field.cells.1, cells(x, dx), field.cells.1 as i32 - 1 - cells(z, dz))
                            })
                            .collect::<BTreeSet<_>>()
                    };
                    o.iter().filter(|&&(x, z)| whole(x, z).len() == 2).count() * 2 > o.len()
                };
                let count = |l: &[nogo::Outline]| format!("{} ({} at the mask's edge)", l.len(), l.iter().filter(|o| edge(o)).count());
                line += &format!("  outlines {} / {}", count(&theirs), count(&ours));
            }
            println!("{line}");
        }
    }

    println!("{maps} tiles, {meshes} meshes; {same_places} with the skirts in the same places");
    for f in &failures {
        println!("FAIL {f}");
    }
    if maps == 0 || !failures.is_empty() {
        std::process::exit(1);
    }
}
