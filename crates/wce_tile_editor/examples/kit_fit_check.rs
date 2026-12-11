//! How well kit walls follow their lines (docs/plans/kit_walls.md): every wall of the tiles given laid with its culture's pieces
//! (*Procedural* off), as the editor lays it; per wall its id, how far it strays from its line at most (`KitLayout::stray`: its joints
//! and its pieces between them), its pieces and its procedural stretches, and the sum of the strays per tile.
//!
//!   cargo run --release -p wce_tile_editor --example kit_fit_check -- <game folder> <tile folder>... [--mods a.pack;b.pack]
//!
//! A tile folder is a variation's (holding tile.wce or tile.ted). `$WCE_GAME_KEY` picks the game (Attila by default). The wall tables are
//! read as the editor reads them with these mods (TDD's cultures need its packs). `$KIT_WALL=<wall_id>` also prints that wall's points,
//! ends, pieces (joints and ways) and stretches.

use std::path::PathBuf;
use std::sync::Arc;

use wce_tile::new_instances::{WALL_ID, WALL_PROCEDURAL};
use wce_tile::tile_project::TileProject;
use wce_tile_editor::tile_document::TileDocument;
use wce_vfs::files::Files;
use wce_vfs::{Config, GameProfile, Vfs};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mods = args.iter().position(|a| a == "--mods").and_then(|i| args.get(i + 1)).cloned();
    let positional: Vec<&String> =
        args.iter().enumerate().filter(|(i, a)| *a != "--mods" && (*i == 0 || args[i - 1] != "--mods")).map(|(_, a)| a).collect();
    let [game, dirs @ ..] = positional.as_slice() else {
        return Err("usage: kit_fit_check <game folder> <tile folder>... [--mods a.pack;b.pack]".to_owned());
    };

    let mut config = Config::new(PathBuf::from(game), GameProfile::from_env().clone());
    config.mod_packs = mods.map(|m| m.split(';').filter(|s| !s.is_empty()).map(str::to_owned).collect());
    // The wall bases as the editor has them with these mods (TDD's in walls_tdd.toml).
    wce_walls::profile::load(&wce_tile::user_files::tables_dir(), config.profile.key, config.mod_packs.as_deref().unwrap_or(&[]));
    let files: Arc<dyn Files> = Arc::new(Vfs::mount(&config).map_err(|e| e.to_string())?);
    for dir in dirs {
        let mut project = TileProject::open(std::path::Path::new(dir.as_str()))?;
        let walls = wce_walls::scene::all_walls(&project.scene);
        for &e in &walls {
            project.scene.set_attr(e, WALL_PROCEDURAL, "false");
        }

        let mut doc = TileDocument::new(project, Some(files.clone()));
        let u = doc.tile().unit();
        let mut sum = 0.0;
        println!("{dir}");
        for &e in &walls {
            let id = doc.tile().tscene().get(e, WALL_ID).unwrap_or_default();
            let Some(l) = doc.tile_mut().kit_layout(e) else {
                println!("  wall {id:>3}: not laid");
                continue;
            };
            sum += l.stray / u;
            let keys = l.placed.iter().map(|p| p.key.rsplit("_fort_").next().unwrap_or(&p.key).to_owned()).collect::<Vec<_>>().join(" ");
            println!("  wall {id:>3}: stray {:6.2} m, {:2} pieces, {} stretch(es): {keys}", l.stray / u, l.placed.len(), l.stretches.len());
            if std::env::var("KIT_WALL").is_ok_and(|w| w == id) {
                let (pts, _) = wce_walls::scene::wall_points(doc.tile().tscene(), e);
                let pts = pts.iter().map(|p| format!("({:.1},{:.1})", p[0] / u, p[1] / u)).collect::<Vec<_>>().join(" ");
                println!("    points (m): {pts}");
                println!("    attached {:?}, notes {:?}", l.attached, l.notes);
                for pc in &l.placed {
                    let [a, b] = pc.joints;
                    let way = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
                    println!(
                        "    {:40} ({:.2},{:.2}) -> ({:.2},{:.2}) chord {way:7.2} deg yaw {:7.2}",
                        pc.key.rsplit("_fort_").next().unwrap_or(&pc.key),
                        a[0] / u,
                        a[1] / u,
                        b[0] / u,
                        b[1] / u,
                        pc.yaw.to_degrees()
                    );
                }
                for st in &l.stretches {
                    let deg = |w: [f64; 2]| w[1].atan2(w[0]).to_degrees();
                    println!(
                        "    stretch ({:.2},{:.2}) {:.1} deg -> ({:.2},{:.2}) {:.1} deg",
                        st.from[0] / u,
                        st.from[1] / u,
                        deg(st.from_way),
                        st.to[0] / u,
                        st.to[1] / u,
                        deg(st.to_way)
                    );
                }
            }
        }

        println!("  sum of strays {sum:.2} m over {} walls", walls.len());
    }

    Ok(())
}
