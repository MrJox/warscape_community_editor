//! The editor's round trip over the game's packs: each tile folder is opened as the editor opens an exported tile (decompiled into a
//! workspace, `attila::workflow::open_exported`), then saved as the editor saves it (`save_exported`), and the saved folder is compared
//! with the packs' file by file, and the saved tile database with the one in effect.
//!
//!   cargo run --release -p wce_tile_io --example tile_workflow_check -- <game folder> <scratch dir> <tile folder> [<tile folder> ...]
//!
//! `$WCE_GAME_KEY` chooses the game (`rome_2`; Attila by default). `WCE_WORKFLOW_EDIT=1` edits a tree and the heights before saving;
//! `WCE_WORKFLOW_RIVER=1` moves the first river 5 m and compares the saved meshes with the packs' but for their river block.
//!
//! A tile folder is the packs' path, `terrain/tiles/battle/farm_western/1x1/aa`. The scratch dir gets `workspace/` and `out/`.

use std::path::PathBuf;

use wce_tile_io::attila::TedProject;
use wce_tile_io::attila::workflow::{Game, open_exported, read_database, save_exported};
use wce_tile_io::{TileFiles, TileFormat};
use wce_tile_model::{MapKind, Node, Samples, Value};

/// Moves the first VEGETATION_INSTANCE 10 scene units in x and raises a 20 x 20 patch at the centre of height_map_0 by 1000 steps, then
/// writes the project back.
fn edit(dir: &std::path::Path) -> Result<(), String> {
    fn first_tree(n: &mut Node) -> Option<&mut Node> {
        if n.class == "VEGETATION_INSTANCE" {
            return Some(n);
        }

        n.children.iter_mut().find_map(first_tree)
    }

    let files = TileFiles::from_kit_dir(dir).map_err(|e| e.to_string())?;
    let (mut p, _) = TedProject.read(&files).map_err(|e| e.to_string())?;
    if let Some(t) = p.scene.as_mut().and_then(first_tree)
        && let Some(Value::Vec3(v)) = t.get("position").cloned()
    {
        t.set("position", Value::Vec3([v[0] + 10.0, v[1], v[2]]));
    }

    if let Some(m) = p.maps.iter_mut().find(|m| m.kind == MapKind::Height)
        && let Samples::U16(h) = &mut m.raster.samples
    {
        // at the map's centre (a 3K tile's border subtile, 128 samples, is not exported)
        let (w, hh) = (m.raster.width as usize, m.raster.height as usize);
        // WCE_WORKFLOW_AT: another place, "<x> <row>" in the height map's pixels
        let at = std::env::var("WCE_WORKFLOW_AT").unwrap_or_default();
        let at: Vec<usize> = at.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        let (cx, cy) = if let [x, y] = at[..] { (x.clamp(10, w - 10), y.clamp(10, hh - 10)) } else { (w / 2, hh / 2) };
        // WCE_WORKFLOW_RAISE: the steps (1000 by default; a cliff, 30000, makes new no-go outlines)
        let raise: u16 = std::env::var("WCE_WORKFLOW_RAISE").ok().and_then(|v| v.parse().ok()).unwrap_or(1000);
        for y in cy - 10..cy + 10 {
            for x in cx - 10..cx + 10 {
                h[y * w + x] = h[y * w + x].saturating_add(raise);
            }
        }
    }

    let (written, _) = TedProject.write(&p).map_err(|e| e.to_string())?;
    written.write_to(dir, None).map_err(|e| e.to_string())
}

/// A river edit as the editor would save it: every point of the first river file moved 5 m along x.
fn edit_river(dir: &std::path::Path) -> Result<(), String> {
    let files = TileFiles::from_kit_dir(dir).map_err(|e| e.to_string())?;
    let (mut p, _) = TedProject.read(&files).map_err(|e| e.to_string())?;
    let river = p.rivers.first_mut().ok_or("the project has no river")?;
    for spline in &mut river.root.children {
        for point in &mut spline.children {
            if let Some(Value::Float(x)) = point.get("x").cloned() {
                point.set("x", Value::Float(x + 5.0));
            }
        }
    }

    let (written, _) = TedProject.write(&p).map_err(|e| e.to_string())?;
    written.write_to(dir, None).map_err(|e| e.to_string())
}

/// A terrain mesh saved against the packs': the same but the river block (`WCE_WORKFLOW_RIVER`), and the saved river's block.
fn compare_meshes(name: &str, ours: &[u8], theirs: &[u8]) {
    use wce_tile_io::attila::river::{RiverMesh, read_river_block, with_river_block};
    let bare = |b: &[u8]| with_river_block(b, &RiverMesh::default());
    let river = read_river_block(ours);
    println!(
        "  {name}: the same but the river block: {}; the saved river: {:?}, {} vertices (the packs': {})",
        bare(ours).is_some() && bare(ours) == bare(theirs),
        river.as_ref().map(|r| r.format),
        river.as_ref().map_or(0, |r| r.vertices.len()),
        read_river_block(theirs).map_or(0, |r| r.vertices.len())
    );
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        return Err("usage: tile_workflow_check <game folder> <scratch dir> <tile folder> ...".to_owned());
    }

    let game = Game::load(wce_foundation::game::GameProfile::from_env(), &PathBuf::from(&args[0]))?;
    for w in &game.warnings {
        println!("warning: {w}");
    }

    let scratch = PathBuf::from(&args[1]);
    for folder in &args[2..] {
        let files = game.exported_from_packs(folder)?;
        let (project, losses) = open_exported(&game, &files, folder, &scratch.join("workspace"))?;
        println!("{folder}: opened as {} ({} notes)", project.display(), losses.notes.len());
        // WCE_WORKFLOW_EDIT=1: an edit as the editor would save it: the first tree moved 5 m and a patch of the height map raised.
        if std::env::var_os("WCE_WORKFLOW_EDIT").is_some() {
            edit(&project)?;
        }

        // WCE_WORKFLOW_RIVER=1: the first river moved 5 m along x; the meshes are compared but for their river block.
        let river_edit = std::env::var_os("WCE_WORKFLOW_RIVER").is_some();
        if river_edit {
            edit_river(&project)?;
        }

        let out = scratch.join("out");
        let (dir, notes) = save_exported(&game, &project, &out)?;
        for n in &notes.notes {
            println!("  note: {n}");
        }

        // The packs' names are lower case; BOB's keep the categories' case.
        let saved: std::collections::BTreeMap<String, PathBuf> = std::fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
            .collect();
        let (mut same, mut differ, mut missing) = (vec![], vec![], vec![]);
        for (name, blob) in &files.folder {
            let theirs = blob.bytes().map_err(|e| e.to_string())?;
            match saved.get(&name.to_lowercase()).map(std::fs::read).unwrap_or_else(|| Err(std::io::ErrorKind::NotFound.into())) {
                Ok(ours) if ours == theirs[..] => same.push(name.clone()),
                Ok(ours) if river_edit && name.ends_with("mesh.rigid_model_v2") => {
                    compare_meshes(name, &ours, &theirs);
                    differ.push(name.clone());
                }
                Ok(_) => differ.push(name.clone()),
                Err(_) => missing.push(name.clone()),
            }
        }

        let extra = saved.keys().filter(|n| !files.folder.keys().any(|k| k.to_lowercase() == **n)).cloned().collect::<Vec<_>>();
        println!(
            "  files: {} the same, {} differ {:?}, {} missing {:?}, {} extra {:?}",
            same.len(),
            differ.len(),
            differ,
            missing.len(),
            missing,
            extra.len(),
            extra
        );

        let kind = folder.split('/').nth(2).unwrap_or("battle");
        // Rome 2: the tile's set file, against the packs'.
        if let Some(xml) = game.data.xml_databases.get(kind) {
            let location = folder
                .trim_start_matches("terrain/tiles/")
                .rsplit_once('/')
                .map(|(l, _)| format!("terrain\\tiles\\{}", l.replace('/', "\\")))
                .unwrap_or_default();
            let tile =
                xml.database.tiles().iter().find(|t| t.location().eq_ignore_ascii_case(&location)).ok_or("the tile is in no set file")?;
            let file = xml.set_file(tile.tile_set()).ok_or("no set file")?;
            let saved = std::fs::read(out.join(wce_tile_io::rome2::tile_database::Rome2TileDatabase::folder(kind)).join(file))
                .map_err(|e| e.to_string())?;
            println!("  tile set file {file}: {}", if saved == xml.files[file] { "the same" } else { "differs" });
            continue;
        }

        // Three Kingdoms: the tile's own file of the database folder, against the packs'.
        if let Some(tk) = game.data.tk_databases.get(kind) {
            let want = folder.replace('/', "\\").to_lowercase();
            let (file, record) = tk
                .tiles
                .iter()
                .find(|(_, t)| t.variations.iter().any(|v| v.location.trim_end_matches('\\').to_lowercase() == want))
                .ok_or("the tile is in no tile file")?;
            let dir = wce_tile_io::three_kingdoms::tile_database::ThreeKingdomsTileDatabase::folder(kind);
            let saved = std::fs::read(out.join(&dir).join(wce_tile_io::three_kingdoms::tile_database::TILES_FOLDER).join(file))
                .map_err(|e| format!("{file}: {e}"))?;
            println!("  tile file {file}: {}", if saved == record.write() { "the same" } else { "differs" });
            continue;
        }

        let saved = std::fs::read(out.join("terrain/tiles").join(kind).join("tile_database.bin")).map_err(|e| e.to_string())?;
        let saved = read_database(&saved)?;
        let base = game.data.database(kind).ok_or("no database")?;
        let location = folder.trim_start_matches("terrain/tiles/").rsplit_once('/').map(|(l, _)| l.replace('/', "\\")).unwrap_or_default();
        let find = |db: &rpfm_lib::files::tile_database::TileDatabase| {
            db.tiles().iter().position(|t| t.location().to_lowercase().ends_with(&location.to_lowercase()))
        };
        let (a, b) = (find(base), find(&saved));
        println!(
            "  tile database: {} tiles (in effect {}), the entry at {:?} (in effect {:?}), {}",
            saved.tiles().len(),
            base.tiles().len(),
            b,
            a,
            if saved == *base { "the same database" } else { "differs" }
        );
        if saved != *base
            && let (Some(a), Some(b)) = (a, b)
        {
            println!("    entry the same: {}", base.tiles()[a] == saved.tiles()[b]);
            if base.tiles()[a] != saved.tiles()[b] {
                println!("    in effect {:?}\n    saved     {:?}", base.tiles()[a], saved.tiles()[b]);
            }
        }
    }

    Ok(())
}
