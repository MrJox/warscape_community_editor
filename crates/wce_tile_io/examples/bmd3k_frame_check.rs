//! Which frame a Three Kingdoms tile's `bmd_data.bin` places its objects in: for every building, prefab instance and prop, its height
//! against the terrain's (`hf_height_map.compressed_map`, 1 m samples) under it, in four candidate frames (z as is or mirrored; the
//! origin at the tile's corner or centre). The frame whose median difference is near 0 is the one.
//!
//!   cargo run --release -p wce_tile_io --example bmd3k_frame_check -- <folder with tile folders>...

use std::path::{Path, PathBuf};

use rpfm_lib::files::bmd::table::BmdNode;
use wce_formats::compressed_map::CompressedMap;
use wce_tile_io::bmd3k::{bmd_tree, transform_matrix};
use wce_tile_io::three_kingdoms::tile_database::TileRecord;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.file_name().is_some_and(|n| n == "bmd_data.bin") {
            out.push(p);
        }
    }
}

fn main() {
    let mut files = vec![];
    for a in std::env::args().skip(1) {
        walk(Path::new(&a), &mut files);
    }

    // the tiles' sizes (cells of 128 m) by folder, from the extracted database next to the tiles
    let mut sizes = std::collections::HashMap::new();
    for a in std::env::args().skip(1) {
        let Ok(rd) = std::fs::read_dir(Path::new(&a).join("_tile_database/tiles")) else { continue };
        for e in rd.flatten() {
            let Some(t) = std::fs::read(e.path()).ok().and_then(|b| TileRecord::parse(&b).ok()) else { continue };
            for v in &t.variations {
                sizes.insert(v.location.trim_end_matches('\\').replace('\\', "/").to_lowercase(), (t.width, t.height));
            }
        }
    }

    let names = ["x/2, z/2, y", "x/2, z/2 mirrored, y", "x/2, z/2, y/2", "x/2, z/2 mirrored, y/2"];
    let mut diffs: [Vec<f32>; 4] = Default::default();
    let mut objects = 0;
    for f in &files {
        let dir = f.parent().unwrap_or(Path::new("."));
        let (Ok(bmd), Ok(hm)) = (std::fs::read(f), std::fs::read(dir.join("hf_height_map.compressed_map"))) else { continue };
        let (Some(tree), Ok(map)) = (bmd_tree(&bmd), CompressedMap::parse(&hm)) else { continue };
        let Ok(px) = map.pixels() else { continue };
        let (w, h) = (map.width as i64, map.height as i64);
        let (lo, hi) = (map.header[1], map.header[4]);
        let folder = dir.to_string_lossy().replace('\\', "/").to_lowercase();
        let key = folder.find("terrain/tiles").map(|i| folder[i..].to_owned()).unwrap_or_default();
        let Some(&(cw_cells, _)) = sizes.get(&key) else { continue };
        let spacing = (cw_cells * 128) as f32 / (w - 1) as f32;
        let height = |x: f32, z: f32| -> Option<f32> {
            let (ix, iz) = ((x / spacing).round() as i64, (z / spacing).round() as i64);
            (0..w).contains(&ix).then_some(())?;
            (0..h).contains(&iz).then_some(())?;
            Some(lo + f32::from(px[(iz * w + ix) as usize]) / 65535.0 * (hi - lo))
        };

        let mut placed: Vec<&BmdNode> = vec![];
        for tag in ["BUILDING", "PREFAB_INSTANCE", "PROP"] {
            let mut v = vec![];
            tree.descendants(tag, &mut v);
            placed.extend(v);
        }

        for n in placed {
            let Some(t) = n.child("transform") else { continue };
            let m = transform_matrix(t);
            let (x, y, z) = (m[0][3], m[1][3], m[2][3]);
            objects += 1;
            let ch = (h - 1) as f32 * spacing / 2.0;
            let (hx, hz) = (x / 2.0, z / 2.0);
            let cands = [(hx, hz), (hx, 2.0 * ch - hz), (hx, hz), (hx, 2.0 * ch - hz)];
            let grounds: Vec<Option<f32>> = cands.iter().map(|&(cx, cz)| height(cx, cz)).collect();

            // only the objects the frames tell apart (grounds more than 1 m apart)
            let known: Vec<f32> = grounds.iter().flatten().copied().collect();
            let spread = known.iter().copied().fold(f32::MIN, f32::max) - known.iter().copied().fold(f32::MAX, f32::min);
            if known.len() < 2 || spread < 1.0 {
                continue;
            }

            for (k, g) in grounds.into_iter().enumerate() {
                if let Some(g) = g {
                    diffs[k].push(((if k >= 2 { y / 2.0 } else { y }) - g).abs());
                }
            }
        }
    }

    println!("{} BMDs, {objects} objects", files.len());
    for (k, d) in diffs.iter_mut().enumerate() {
        d.sort_by(f32::total_cmp);
        let q = |f: f64| d.get((d.len() as f64 * f) as usize).copied().unwrap_or(f32::NAN);
        println!("{:<20} {} on the map, |y - ground| median {:.3} m, p25 {:.3}, p75 {:.3}", names[k], d.len(), q(0.5), q(0.25), q(0.75));
    }
}
