//! What a building's logic file (`<key>_tech.cs2.parsed`) holds, per destruction level: the platforms (their outline's bounds and heights,
//! flags), the collision outlines, the pipes (type, ends) and the formation lines; for reviewing what piece-to-piece snapping could use.
//!
//!   cargo run --release -p wce_tile_editor --example tech_dump -- <game folder> <key>...

use std::io::Cursor;
use std::path::PathBuf;

use rpfm_lib::files::bmd::common::Point3d;
use rpfm_lib::files::cs2_parsed::Cs2Parsed;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use wce_vfs::{Config, GameProfile, Vfs};

/// The bounds (x, y, z) of a list of points.
fn bounds(pts: &[Point3d]) -> String {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in pts {
        for (k, c) in [*p.x(), *p.y(), *p.z()].into_iter().enumerate() {
            lo[k] = lo[k].min(c);
            hi[k] = hi[k].max(c);
        }
    }

    format!("x {:.2}..{:.2} y {:.2}..{:.2} z {:.2}..{:.2}", lo[0], hi[0], lo[1], hi[1], lo[2], hi[2])
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(game) = args.first() else { return Err("usage: tech_dump <game folder> <key>...".to_owned()) };
    let vfs = Vfs::mount(&Config::new(PathBuf::from(game), GameProfile::from_env().clone())).map_err(|e| e.to_string())?;
    for key in &args[1..] {
        let path = format!("rigidmodels/buildings/{key}/{key}_tech.cs2.parsed");
        let Ok(bytes) = vfs.read(&path) else {
            println!("{key}: no logic file");
            continue;
        };

        let parsed = Cs2Parsed::decode(&mut Cursor::new(bytes), &Some(DecodeableExtraData::default())).map_err(|e| e.to_string())?;
        println!("== {key}");
        for piece in parsed.pieces() {
            println!(" piece {}", piece.name());
            for d in piece.destructs() {
                println!("  level {}", d.index());
                for p in d.platforms() {
                    let pts = p.vertices().outline();
                    println!(
                        "   platform {} points, {} flags {} {} {}",
                        pts.len(),
                        bounds(pts),
                        p.no_teleport(),
                        p.is_ground(),
                        p.disabled()
                    );
                    if std::env::var("TECH_DUMP_POINTS").is_ok() {
                        println!(
                            "     {}",
                            pts.iter().map(|q| format!("({:.2} {:.2} {:.2})", q.x(), q.y(), q.z())).collect::<Vec<_>>().join(" ")
                        );
                    }
                }

                for o in d.collision_outlines() {
                    let pts = o.vertices().outline();
                    println!("   outline {} points, {}", pts.len(), bounds(pts));
                }

                for p in d.pipes() {
                    let pts = p.line().outline();
                    println!("   pipe {:?} {} points, {}", p.line_type(), pts.len(), bounds(pts));
                }

                for l in d.ef_lines() {
                    let (a, b) = (l.start(), l.end());
                    println!(
                        "   formation {:?} from ({:.2} {:.2} {:.2}) to ({:.2} {:.2} {:.2})",
                        l.action(),
                        a.x(),
                        a.y(),
                        a.z(),
                        b.x(),
                        b.y(),
                        b.z()
                    );
                }
            }
        }
    }

    Ok(())
}
