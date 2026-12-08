//! What units walk on in the kit's bridges: each piece's platforms by destruction level, and its pipes and docking.
//!
//!   cargo run --release -p wce_walls --example bridge_dump -- <game folder> <key>...

use std::io::Cursor;
use std::path::PathBuf;

use rpfm_lib::files::{Decodeable, cs2_parsed::Cs2Parsed};
use wce_vfs::{Config, GameProfile, Vfs};
use wce_walls::building::BuildingFiles;

fn main() {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    let vfs = Vfs::mount(&Config::new(PathBuf::from(&a[0]), GameProfile::ATTILA)).expect("the game's packs");
    for key in &a[1..] {
        let Ok(b) = BuildingFiles::read(&vfs, key) else {
            println!("{key}: no folder");
            continue;
        };

        let names = b.files.keys().map(|k| k.rsplit('/').next().unwrap_or(k).to_owned()).collect::<Vec<_>>();
        println!("== {key}: {names:?}");
        let Some((_, bytes)) = b.files.iter().find(|(k, _)| k.ends_with("_tech.cs2.parsed")) else { continue };
        let parsed = Cs2Parsed::decode(&mut Cursor::new(bytes), &None).expect("a logic file");
        // The file's top-level fields, in their names' order.
        println!("top: {:?}", Some(["bounding_box", "int_1", "pieces", "ui_flag", "version"]));
        for piece in parsed.pieces() {
            println!("piece {:?}", piece.name());
            for d in piece.destructs() {
                let platforms = d.platforms();
                println!(
                    " level {} {:?} platforms {} pipes {} docking {}",
                    d.index(),
                    d.name(),
                    platforms.len(),
                    d.pipes().len(),
                    d.docking_lines().len()
                );
                if *d.index() != 0 {
                    continue;
                }

                for p in platforms {
                    let text = p
                        .vertices()
                        .outline()
                        .iter()
                        .map(|q| format!("({:.2},{:.2},{:.2})", f64::from(*q.x()), f64::from(*q.y()), f64::from(*q.z())))
                        .collect::<Vec<_>>();
                    let flags = Some(
                        [("no_teleport", p.no_teleport()), ("is_ground", p.is_ground()), ("disabled", p.disabled())]
                            .map(|(k, x)| format!("{k}={x}")),
                    );
                    println!("  {} {flags:?}", text.join(" "));
                }
            }
        }
    }
}
