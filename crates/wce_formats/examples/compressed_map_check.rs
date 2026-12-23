//! The `.compressed_map` gate (`wce_formats::compressed_map`): every `*.compressed_map` below the folders parses and writes back byte
//! for byte, and its pixels compressed again as BOB does give the same tiles (the encoder's choice rule against the game's files).
//!
//!   cargo run --release -p wce_formats --example compressed_map_check -- <folder>...
//!
//! Exit code 1 on any failure.

use std::path::{Path, PathBuf};

use wce_formats::compressed_map::CompressedMap;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "compressed_map") {
            out.push(p);
        }
    }
}

fn main() {
    let mut files = vec![];
    for a in std::env::args().skip(1) {
        walk(Path::new(&a), &mut files);
    }

    if files.is_empty() {
        eprintln!("no .compressed_map file in the folders given");
        std::process::exit(1);
    }

    let (mut parsed, mut identical, mut reencoded) = (0, 0, 0);
    let mut failures = vec![];
    for f in &files {
        let bytes = match std::fs::read(f) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{}: {e}", f.display()));
                continue;
            }
        };

        let m = match CompressedMap::parse(&bytes) {
            Ok(m) => m,
            Err(e) => {
                failures.push(format!("{}: {e}", f.display()));
                continue;
            }
        };

        parsed += 1;
        if m.write() == bytes {
            identical += 1;
        } else {
            failures.push(format!("{}: written back differently", f.display()));
        }

        match m.pixels() {
            Ok(px) => {
                let mut again = CompressedMap::from_pixels(m.width, m.height, (m.tile_width, m.tile_height), m.header, &px);
                again.version = m.version;
                if again.write() == bytes {
                    reencoded += 1;
                } else {
                    let first = m.tiles.iter().zip(&again.tiles).position(|(a, b)| a != b);
                    failures.push(format!("{}: compressed again differently (first tile {first:?})", f.display()));
                }
            }

            Err(e) => failures.push(format!("{}: {e}", f.display())),
        }
    }

    println!("{} files: {parsed} parsed, {identical} written back byte for byte, {reencoded} compressed again byte for byte", files.len());
    for f in failures.iter().take(20) {
        println!("FAIL {f}");
    }

    if !failures.is_empty() {
        std::process::exit(1);
    }
}
