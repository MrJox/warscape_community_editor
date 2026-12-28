//! The editor's round trip over the game's packs: each tile folder is opened as the editor opens an exported tile (decompiled into a
//! workspace, `attila::workflow::open_exported`), then saved as the editor saves it (`save_exported`), and the saved folder is compared
//! with the packs' file by file, and the saved tile database with the one in effect.
//!
//!   cargo run --release -p wce_tile_io --example tile_workflow_check -- <game folder> <scratch dir> <tile folder> [<tile folder> ...]
//!
//! `$WCE_GAME_KEY` chooses the game (`rome_2`; Attila by default). `WCE_WORKFLOW_EDIT=1` edits a tree and the heights before saving;
//! `WCE_WORKFLOW_RIVER=1` moves the first river 5 m and compares the saved meshes with the packs' but for their river block. Three
//! Kingdoms: `WCE_WORKFLOW_OBJECT=<edit>` edits an object or all (`edit_object`), `WCE_WORKFLOW_AGAIN=1` opens the saved tile again and
//! compares where its objects stand.
//!
//! A tile folder is the packs' path, `terrain/tiles/battle/farm_western/1x1/aa`. The scratch dir gets `workspace/` and `out/`.

use std::path::PathBuf;

use wce_tile_io::attila::TedProject;
use wce_tile_io::attila::workflow::{Game, open_exported_variant, read_database, save_exported};
use wce_tile_io::{TileFiles, TileFormat};
use wce_tile_model::{MapKind, Node, Samples, Value};
use wce_vfs::files::Files;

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

/// Three Kingdoms: an edit of the first object there is of its kind, as the editor would save it. `what`: `move`, `copy` or `delete` a
/// building of the tile's own BMD, `district` moves one of another file's; of a prefab instance with several objects `prefab` moves the
/// group, `lift` puts it 3 up, `prefab_delete` removes it, `part` moves one object. `all` moves everything that has a node of its own.
/// Returns the object's name and reference.
fn edit_object(dir: &std::path::Path, what: &str) -> Result<String, String> {
    fn reference(n: &Node) -> Option<&str> {
        use wce_tile::project_files::{BMD_REF_ATTR, DISTRICT_REF_ATTR};
        n.get(BMD_REF_ATTR).or(n.get(DISTRICT_REF_ATTR)).and_then(Value::as_str)
    }

    /// The first node `is` holds for: its parent and its place there.
    fn find<'a>(n: &'a mut Node, is: &dyn Fn(&Node) -> bool) -> Option<(&'a mut Node, usize)> {
        match n.children.iter().position(is) {
            Some(k) => Some((n, k)),
            None => n.children.iter_mut().find_map(|c| find(c, is)),
        }
    }

    fn shift(n: &mut Node, by: [f64; 3]) {
        if let Some(Value::Vec3(at)) = n.get("position").cloned() {
            n.set("position", Value::Vec3(std::array::from_fn(|i| at[i] + by[i])));
        }
    }

    /// Moves what has a node in the tile's files (not what fills a building slot): how many.
    fn shift_all(n: &mut Node) -> usize {
        match reference(n).map(|r| r.rsplit('#').next().unwrap_or(r).starts_with('S')) {
            Some(slot) => {
                shift(n, if slot { [0.0; 3] } else { [10.0, 0.0, 0.0] });
                usize::from(!slot)
            }
            None => n.children.iter_mut().map(shift_all).sum(),
        }
    }

    let files = TileFiles::from_kit_dir(dir).map_err(|e| e.to_string())?;
    let (mut p, _) = TedProject.read(&files).map_err(|e| e.to_string())?;
    let save = |p: &wce_tile_model::Tile| {
        let (written, _) = TedProject.write(p).map_err(|e| e.to_string())?;
        written.write_to(dir, None).map_err(|e| e.to_string())
    };
    let scene = p.scene.as_mut().ok_or("no scene")?;
    if what == "all" {
        let moved = shift_all(scene);
        save(&p)?;
        return Ok(format!("{moved} moved"));
    }

    let several = |n: &Node| n.children.first().is_some_and(|c| c.children.len() > 1);
    let wanted = |n: &Node| {
        reference(n).is_some_and(|r| match what {
            "district" => r.contains("#B"),
            "prefab" | "lift" | "prefab_delete" | "part" => r.starts_with('I') && several(n),
            _ => r.starts_with('B'),
        })
    };
    let (mut parent, mut k) = find(scene, &wanted).ok_or("no such object")?;
    if what == "part" {
        (parent, k) = (&mut parent.children[k].children[0], 0);
    }

    let objects = &mut parent.children;
    let said = format!("{:?} {}", objects[k].get("name"), reference(&objects[k]).unwrap_or_default());
    match what {
        "delete" | "prefab_delete" => drop(objects.remove(k)),
        "copy" => {
            let mut copy = objects[k].clone();
            shift(&mut copy, [20.0, 0.0, 0.0]);
            objects.push(copy);
        }
        "lift" => shift(&mut objects[k], [0.0, 3.0, 0.0]),
        "move" | "district" | "prefab" | "part" => shift(&mut objects[k], [10.0, 0.0, 0.0]),
        _ => return Err(format!("no edit \"{what}\"")),
    }

    save(&p)?;
    Ok(said)
}

/// Three Kingdoms: whether the objects of a project stand where the saved tile, opened again as the project `again`, has them. Says how
/// many do, and the first that do not; one on the ground has no height of its own.
fn compare_objects(project: &std::path::Path, again: &std::path::Path) -> Result<(), String> {
    let placed = |dir: &std::path::Path| -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
        let files = TileFiles::from_kit_dir(dir).map_err(|e| e.to_string())?;
        let (mut p, _) = TedProject.read(&files).map_err(|e| e.to_string())?;
        // the list the decompile carries, made of the scene as it is now
        p.files.clear();
        wce_tile_io::three_kingdoms::objects::carry(&mut p, None, &[]);
        let list = p.files.iter().find(|f| f.path.ends_with("objects.txt")).ok_or("no objects")?;
        let text = String::from_utf8_lossy(&list.data.bytes().map_err(|e| e.to_string())?).into_owned();
        let line = |l: &str| l.split_once('\t').map(|(r, at)| (r.to_owned(), at.split('\t').map(str::to_owned).collect()));
        Ok(text.lines().filter_map(line).collect())
    };
    let numbers = |s: &str| s.split(' ').filter_map(|v| v.parse::<f64>().ok()).collect::<Vec<_>>();
    let (ours, theirs) = (placed(project)?, placed(again)?);
    let there = |r: &String, a: &Vec<String>| {
        let Some(b) = theirs.get(r) else { return false };
        let (mut p, mut q) = (numbers(&a[1]), numbers(&b[1]));
        if a[4] == "ground" {
            (p[1], q[1]) = (0.0, 0.0);
        }

        a[0] == b[0] && a[4] == b[4] && p.iter().zip(&q).all(|(x, y)| (x - y).abs() < 0.02)
    };
    let off: Vec<_> = ours.iter().filter(|(r, a)| !there(r, a)).collect();
    println!("  opened again: {} objects, {} not where the project has them", ours.len(), off.len());
    for (r, a) in off.iter().take(5) {
        println!("    {r}: {a:?}, again {:?}", theirs.get(*r));
    }

    Ok(())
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
        // `WCE_TK_VARIANT`: Three Kingdoms' variant, tag values separated by spaces (the decompile's default otherwise).
        let variant: Option<Vec<String>> = std::env::var("WCE_TK_VARIANT").ok().map(|v| v.split_whitespace().map(str::to_owned).collect());
        let (project, losses) = open_exported_variant(&game, &files, folder, &scratch.join("workspace"), variant.as_deref())?;
        println!("{folder}: opened as {} ({} notes)", project.display(), losses.notes.len());
        // WCE_WORKFLOW_EDIT=1: an edit as the editor would save it: the first tree moved 5 m and a patch of the height map raised.
        if std::env::var_os("WCE_WORKFLOW_EDIT").is_some() {
            edit(&project)?;
        }

        // WCE_WORKFLOW_OBJECT=<edit> (Three Kingdoms): an object edited (`edit_object`).
        if let Ok(what) = std::env::var("WCE_WORKFLOW_OBJECT") {
            println!("  {what}: {}", edit_object(&project, &what)?);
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
            // A tile below this one, exported before it.
            .filter(|e| game.profile.features.tile_variations || !e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
            .collect();
        let (mut same, mut differ, mut missing) = (vec![], vec![], vec![]);
        // Not the common maps the entry names, which the project has and the packs' folder has not.
        let shipped = |name: &str| game.files.exists(&wce_vfs::normalize(&format!("{folder}/{name}")));
        for (name, blob) in files.folder.iter().filter(|(name, _)| shipped(name)) {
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

        // WCE_WORKFLOW_AGAIN=1 (Three Kingdoms): the saved tile opened again, its objects against the project's.
        if std::env::var_os("WCE_WORKFLOW_AGAIN").is_some() {
            let files = game.exported_from_dir(&dir)?;
            let again = scratch.join("again");
            let (again, _) = open_exported_variant(&game, &files, folder, &again, variant.as_deref())?;
            compare_objects(&project, &again)?;
        }

        let extra = saved.keys().filter(|n| !shipped(n)).cloned().collect::<Vec<_>>();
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
