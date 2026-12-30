//! Export (docs/plans/terrain_editor.md, Phase 7): a kit map's built files (`wce_terrain_io::attila::build`: what BOB_Terrain's
//! `Tilemap` and `Heights & Normals` write, and `tile_map.png`) made from the map as it is in the editor, on a worker, written two ways:
//!
//! - loose, under the folder asked for (File > Export > Built files; Launch in game's own export: the project's build folder) as the packs
//!   hold them: `<folder>/terrain/battles/<map>/...` (the deployment files in `deployment/`), a campaign map's under `terrain/campaigns/<map>/`;
//! - a mod pack `<folder>/terrain_<map>.pack` with the same paths.
//!
//! LF normal chunks are made where an LF edit reaches them (`attila::normals`); the game's stay elsewhere.
//!
//! A built map (a pack map of a game without kit maps: Rome 2) exports the files of `wce_terrain_io::built::write` that differ from the
//! packs' (an LF edit: its DDS and CHMF).
//!
//! A campaign map with edited heights also gets its `lf_normal.dds`, tree list and camera heights (`attila::campaign_heights`), the last
//! two under `campaign_maps/<map>/`. One whose start is edited gets the startpos of its tables, `campaigns/<campaign>/startpos.esf`, and
//! the db tables and texts of the provinces and names they change (`attila::lands`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use wce_editor::editor::Editor;
use wce_foundation::log;
use wce_foundation::worker::{Poll, Worker};
use wce_scene::render_scene::DocumentId;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::build::{BuildInputs, build};
use wce_terrain_io::attila::start::CampaignSource;
use wce_tile::battle_map::tile_db::TileDatabase;

/// An export done.
#[derive(Clone, Debug)]
pub struct Exported {
    pub map: String,

    /// The map document's history version it was made from.
    pub revision: u64,
    pub folder: PathBuf,
    pub pack: PathBuf,

    /// The files under the map's folder (relative, `/`), with their bytes.
    pub files: Vec<(String, Vec<u8>)>,

    /// The files elsewhere, by their path in the game's data (a campaign map's forests and camera heights: `campaign_maps/<map>/...`).
    pub elsewhere: Vec<(String, Vec<u8>)>,
    pub messages: Vec<String>,
    pub secs: f64,
}

/// An export on its way.
pub struct ExportJob {
    pub map: String,
    pub started: Instant,
    worker: Worker<Result<Exported, String>>,
}

impl ExportJob {
    /// The export, once done.
    pub fn poll(&self) -> Option<Result<Exported, String>> {
        match self.worker.poll() {
            Poll::Running => None,
            Poll::Done(r) => Some(r),
            Poll::Failed => Some(Err("the export stopped (the log has why)".to_owned())),
        }
    }
}

/// The first of the kits' files (`raw_data` relative), in the data source order; empty, with a warning in the log, when none has it.
fn kit_file(roots: &[PathBuf], rel: &str) -> Vec<u8> {
    wce_tile::sources::first_file(roots, rel).and_then(|p| std::fs::read(p).ok()).unwrap_or_else(|| {
        log::warn(format!("terrain export: no kit has {rel}: the export goes on without it"));
        vec![]
    })
}

/// A map's folder in the packs (`terrain/battles/<map>`, a campaign map's `terrain/campaigns/<map>`) and its bare name.
pub fn game_folder(map: &str) -> (String, &str) {
    let map = map.strip_suffix(wce_map_view::maps::GAME_FILES).unwrap_or(map);
    match crate::tool::map_kind(map) {
        (wce_terrain::MapKind::Campaign, n) => (format!("terrain/campaigns/{n}"), n),
        (_, n) => (format!("terrain/battles/{n}"), n),
    }
}

/// The pack's paths: the map's files under its folder in the packs, and those elsewhere.
pub fn pack_files(map: &str, files: &[(String, Vec<u8>)], elsewhere: &[(String, Vec<u8>)]) -> Vec<(String, Vec<u8>)> {
    let (folder, _) = game_folder(map);
    files.iter().map(|(rel, b)| (format!("{folder}/{rel}"), b.clone())).chain(elsewhere.iter().cloned()).collect()
}

/// Writes an export's files loose and as a pack (`profile`: the game's, for the pack format).
fn write(
    out: &Path,
    map: &str,
    files: &[(String, Vec<u8>)],
    elsewhere: &[(String, Vec<u8>)],
    profile: &wce_vfs::GameProfile,
    model: &wce_terrain::MapModel,
    normals: &std::sync::Mutex<std::collections::BTreeMap<String, Arc<[u8]>>>,
    changes: &std::sync::Mutex<wce_foundation::disk_changes::Changes>,
    attempt: wce_foundation::disk_changes::Attempt,
) -> Result<(PathBuf, PathBuf), String> {
    use wce_foundation::publication::{Output, Source, Staged};
    let (game, name) = game_folder(map);
    let folder = out.join(&game);
    let pack = out.join(format!("terrain_{name}.pack"));
    let mut outputs = vec![];
    for (rel, bytes) in files {
        let mut output = Output::new(wce_foundation::publication::resource_path(&folder, rel)?, Source::Bytes(Arc::from(bytes.as_slice())));
        output.priority = wce_terrain_io::publication_priority(rel);
        outputs.push(output);
    }
    for (path, bytes) in elsewhere {
        outputs.push(Output::new(wce_foundation::publication::resource_path(out, path)?, Source::Bytes(Arc::from(bytes.as_slice()))));
    }

    let staged = Staged::prepare_with_generated(outputs, pack.clone(), 5, |temp| {
        wce_vfs::mod_pack::write_new(profile, temp, &pack_files(map, files, elsewhere))
    })
    .map_err(|e| e.to_string())?;
    attempt.recheck()?;
    let mut inputs = normals.lock().map_err(|e| e.to_string())?;
    for (key, _) in files {
        if key.to_ascii_lowercase().starts_with("normals/")
            && !inputs.contains_key(key)
            && let Some(blob @ wce_tile_model::Blob::File(path)) = model.carried.get(key)
            && wce_foundation::save_path::key(path)? == wce_foundation::save_path::key(&folder.join(key))?
        {
            inputs.insert(key.clone(), blob.bytes().map_err(|e| e.to_string())?);
        }
    }
    drop(inputs);
    let lf_source = model.lf(wce_terrain::LfRole::Land).and_then(|i| match &i.origin {
        wce_tile_model::Blob::File(p) => wce_foundation::save_path::key(p).ok(),
        _ => None,
    });
    let attempt = std::cell::RefCell::new(attempt);
    staged
        .publish_checked(
            |p| attempt.borrow().check_target(p),
            |p| {
                attempt.borrow_mut().published(p)?;
                changes.lock().map_err(|e| e.to_string())?.note_owned(p)?;
                if lf_source.as_ref().is_some_and(|source| wce_foundation::save_path::key(p).as_ref() == Ok(source)) {
                    normals.lock().map_err(|e| e.to_string())?.clear();
                }
                Ok(())
            },
        )
        .map_err(|e| e.to_string())?;
    Ok((folder, pack))
}

/// Starts the export of a map document (a kit map: its model) on a worker.
///
/// # Errors
///
/// No such document, a map of the packs (no model to build from).
pub fn start(e: &Editor, doc: DocumentId, db: Arc<TileDatabase>, kit_roots: &[PathBuf], out: PathBuf) -> Result<ExportJob, String> {
    let d = e.docs.find_as::<MapDocument>(doc).ok_or("no map shown")?;
    let lease = d.begin_io()?;
    let model = d.publication_model()?;
    let changes = d.io_changes.clone();
    let normals = d.normal_inputs();
    let map = d.name.clone();
    let revision = wce_editor_core::document::Document::history(d).version();
    let env = kit_file(kit_roots, "warscape_asset_variation_db/environment_map.xml");
    let of_packs = wce_terrain_io::attila::from_packs::is_from_packs(&model);
    let own_upgrades = crate::tool::own_upgrades_file(e).filter(|_| model.kind != wce_terrain::MapKind::Campaign);
    let upgrades = own_upgrades.clone().unwrap_or_else(|| crate::tool::battle_upgrades(kit_roots, e.files().as_deref(), of_packs));
    let profile = e.game();
    let packs = e.files();
    let kits = e.settings_ref().assembly_kit_raw_dirs();
    // A campaign map that was edited moves its towns in the startpos too.
    let land = d.game_map().cloned().zip(d.own_hexes().cloned());
    let start = d.own_start().or(d.start_tables().filter(|_| land.is_some())).cloned();
    let forest = d.own_forest();
    let (install, layouts) = (e.settings_ref().game_dir(), crate::tool::layouts_dir(e));
    let (metres, cells_wide) = (d.placed.lf_height, d.placed.width);
    let name = map.clone();
    let worker = Worker::spawn("terrain export", move || {
        let _lease = lease;
        let t0 = Instant::now();
        let (folder, bare) = game_folder(&name);
        let pack = format!("terrain_{bare}.pack");
        let campaign = model.kind == wce_terrain::MapKind::Campaign;
        let display = format!("campaign_maps/{bare}");
        let startpos = start.as_ref().map(|t| format!("campaigns/{}/startpos.esf", t.campaign));
        let lands = start.as_ref().map(wce_terrain_io::attila::lands::pack_places).unwrap_or_default();
        let mut scope = vec![folder.as_str(), pack.as_str()];
        scope.extend(startpos.as_deref());
        scope.extend(lands.iter().map(String::as_str));
        if campaign {
            scope.push(&display);
        }
        if own_upgrades.is_some() {
            scope.push(wce_game_lists::tile_upgrades::FILE);
        }

        let attempt = changes.lock().map_err(|e| e.to_string()).and_then(|changes| changes.begin_export_scoped(&out, &scope));
        attempt.and_then(|attempt| {
            let built = if model.built { Some(built_changes(&model, &db, &name, packs.as_deref())) } else { None };
            built
                .unwrap_or_else(|| {
                    let shipped = packs.as_deref().filter(|_| of_packs).map(|p| (p, folder.as_str()));
                    let (original, lost) = match shipped.and_then(|(p, f)| shipped_lf(p, f)) {
                        Some(samples) => (Some(samples), None),
                        None => original_lf(&model, &kits, &name),
                    };
                    let inputs = BuildInputs { db: &db, environment_map: &env, tile_upgrades: &upgrades, original_lf: original.as_deref() };
                    let mut b = build(&model, &inputs).map_err(|err| err.to_string())?;
                    b.messages.extend(lost);
                    if let Some(((p, f), original)) = shipped.zip(original.as_deref()) {
                        shipped_normals(&mut b, &model, original, p, f);
                    }
                    Ok(b)
                })
                .and_then(|mut b| {
                    let mut elsewhere =
                        if campaign { campaign_heights(&mut b, &model, bare, metres, cells_wide, packs.as_deref()) } else { vec![] };
                    // The project's own settlement tiles by owner and level: every battle map's, so they go with each.
                    elsewhere.extend(own_upgrades.map(|b| (wce_game_lists::tile_upgrades::FILE.to_owned(), b)));
                    if let Some(forest) = &forest {
                        let path = wce_terrain_io::attila::campaign_heights::tree_list(bare);
                        elsewhere.retain(|(p, _)| *p != path);
                        elsewhere.push((path, forest.bytes(&model)));
                    }
                    if let Some((tables, path)) = start.as_ref().zip(startpos.clone()) {
                        let source = CampaignSource::open(packs.clone().ok_or("no game files")?, profile, install)?;
                        let files = land.as_ref().map_or(Ok(vec![]), |(game, hexes)| game.files(hexes))?;
                        let made = crate::tool::make_start(&source, &source.start(bare)?, tables, files.clone(), &layouts)?;
                        elsewhere.push((path, made.startpos));
                        elsewhere.extend(files);
                        elsewhere.extend(wce_terrain_io::attila::lands::pack_files(&source, tables)?);
                    }

                    let (folder, pack) = write(&out, &name, &b.files, &elsewhere, profile, &model, &normals, &changes, attempt)?;
                    Ok(Exported {
                        map: name.clone(),
                        revision,
                        folder,
                        pack,
                        files: b.files,
                        elsewhere,
                        messages: b.messages,
                        secs: t0.elapsed().as_secs_f64(),
                    })
                })
        })
    });

    Ok(ExportJob { map, started: Instant::now(), worker })
}

/// A battle map's land LF before any edit, saved ones too: the first Assembly Kit's that has the map (`kits`: their `raw_data` folders, not
/// the projects'). None when the map was opened from that file itself, or no kit has it; then the second is a message where the normals of
/// edits saved earlier are not known.
fn original_lf(model: &wce_terrain::MapModel, kits: &[PathBuf], name: &str) -> (Option<Vec<u16>>, Option<String>) {
    let Some(item) = model.lf(wce_terrain::LfRole::Land).filter(|_| model.kind != wce_terrain::MapKind::Campaign) else {
        return (None, None);
    };
    let key = |p: &Path| wce_foundation::save_path::key(p).ok();
    let opened = match &item.origin {
        wce_tile_model::Blob::File(p) => key(p),
        _ => None,
    };
    let Some(file) = kits.iter().find_map(|raw| wce_tile::sources::file_any_case(&crate::tool::kit_map_dir(raw, name), &item.path)) else {
        let text = "no Assembly Kit has this map: the normals follow the heights edited since the last save only";
        return (None, Some(text.to_owned()));
    };
    if key(&file) == opened {
        return (None, None);
    }

    let samples = std::fs::read(&file).ok().and_then(|b| wce_terrain_io::attila::normals::tiff_samples(&b));
    let lost =
        samples.is_none().then(|| format!("{}: not read, the normals follow the heights edited since the last save only", file.display()));
    (samples, lost)
}

/// The land LF of a map made from the packs before any edit: the packs', as its sources have it.
fn shipped_lf(packs: &dyn wce_vfs::files::Files, folder: &str) -> Option<Vec<u16>> {
    let dds = packs.read(&format!("{folder}/lf_height_map.dds")).ok()?;
    wce_terrain_io::attila::from_packs::lf_source(&dds).map(|s| s.2)
}

/// The normal chunks of a map made from the packs: the shipped ones changed where the heights are (there is no `normal.dds` to make them
/// from), and none on a map that ships without any (TDD's): what the game does with only some of a map's chunks is not known.
fn shipped_normals(
    b: &mut wce_terrain_io::attila::build::Built,
    model: &wce_terrain::MapModel,
    original: &[u16],
    packs: &dyn wce_vfs::files::Files,
    folder: &str,
) {
    let made = b.files.iter().filter(|(k, _)| k.starts_with("normals/")).count();
    let (Some(land), Some(cells)) = (model.lf(wce_terrain::LfRole::Land), model.cells()) else { return };
    if made == 0 {
        return;
    }

    b.files.retain(|(k, _)| !k.starts_with("normals/"));
    let count = packs.list(&format!("{folder}/normals/"), ".dds").len();
    if count == 0 {
        b.messages.push("the map ships without normal maps of its heights: none are made for the edited ones".to_owned());
        return;
    }

    let shipped = |n: i64| packs.read(&format!("{folder}/normals/normal_{n}.dds")).ok();
    b.files.extend(wce_terrain_io::attila::normals::edited_shipped_chunks(land.get(), original, cells, count, &shipped));
}

/// A built map's files that differ from the packs' (or the packs lack), as a build's.
fn built_changes(
    model: &wce_terrain::MapModel,
    db: &TileDatabase,
    name: &str,
    packs: Option<&dyn wce_vfs::files::Files>,
) -> Result<wce_terrain_io::attila::build::Built, String> {
    let written = wce_terrain_io::built::write(model, Some(db)).map_err(|err| err.to_string())?;
    let (folder, _) = game_folder(name);
    let mut files = vec![];
    for (rel, blob) in &written.folder {
        let bytes = blob.bytes().map_err(|err| format!("{rel}: {err}"))?;
        let shipped = packs.and_then(|p| p.read(&format!("{folder}/{rel}")).ok());
        if shipped.as_deref() != Some(&bytes[..]) {
            files.push((rel.clone(), bytes.to_vec()));
        }
    }

    Ok(wce_terrain_io::attila::build::Built { files, messages: vec![] })
}

/// An edited campaign map's files that lie on its heights (`attila::campaign_heights`): its normals into the build, those outside the
/// map's folder returned.
fn campaign_heights(
    b: &mut wce_terrain_io::attila::build::Built,
    model: &wce_terrain::MapModel,
    bare: &str,
    metres: f64,
    cells_wide: u32,
    packs: Option<&dyn wce_vfs::files::Files>,
) -> Vec<(String, Vec<u8>)> {
    let Some(land) = model.lf(wce_terrain::LfRole::Land) else { return vec![] };
    let read = |path: &str| packs.and_then(|p| p.read(path).ok());
    let (made, messages) = wce_terrain_io::attila::campaign_heights::derived(bare, land.get(), model.built, metres, cells_wide, &read);
    b.messages.extend(messages);
    let own = format!("terrain/campaigns/{bare}/");
    let (inside, elsewhere): (Vec<_>, Vec<_>) = made.into_iter().partition(|(p, _)| p.starts_with(&own));
    for (path, bytes) in inside {
        let rel = path[own.len()..].to_owned();
        b.files.retain(|(p, _)| !p.eq_ignore_ascii_case(&rel));
        b.files.push((rel, bytes));
    }

    elsewhere
}

/// A line for the status bar.
pub fn summary(x: &Exported) -> String {
    let bytes: usize = x.files.iter().chain(&x.elsewhere).map(|f| f.1.len()).sum();
    let mut m = format!(
        "exported {}: {} files, {:.1} MB in {:.1} s, to {} and {}",
        x.map,
        x.files.len() + x.elsewhere.len(),
        bytes as f64 / 1e6,
        x.secs,
        x.folder.display(),
        x.pack.display()
    );

    if !x.messages.is_empty() {
        m += &format!(" ({} fill messages: {})", x.messages.len(), x.messages.iter().take(3).cloned().collect::<Vec<_>>().join("; "));
    }

    m
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn step_c_export_stages_pack_and_loose_files_and_retains_exact_content() {
        let root = std::env::temp_dir().join(format!(
            "wce-terrain-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let changes = std::sync::Mutex::new(wce_foundation::disk_changes::Changes::default());
        let normals = std::sync::Mutex::new(Default::default());
        let model = wce_terrain::MapModel::default();
        let files = vec![("opaque.bin".into(), b"native bytes".to_vec()), ("lf_height_map.dds".into(), b"LF baseline".to_vec())];
        let run = |files: &[(String, Vec<u8>)]| {
            let attempt = changes.lock().unwrap().begin_export(&root).unwrap();
            write(&root, "map", files, &[], &wce_vfs::GameProfile::ROME_2, &model, &normals, &changes, attempt)
        };
        let (folder, pack) = run(&files).unwrap();
        let old = std::fs::read(folder.join("opaque.bin")).unwrap();
        let modified = std::fs::metadata(folder.join("opaque.bin")).unwrap().modified().unwrap();
        run(&files).unwrap();
        assert_eq!(std::fs::metadata(folder.join("opaque.bin")).unwrap().modified().unwrap(), modified);
        let original = std::fs::metadata(&pack).unwrap().permissions();
        let mut p = original.clone();
        p.set_readonly(true);
        std::fs::set_permissions(&pack, p).unwrap();
        let changed = vec![("opaque.bin".into(), b"changed bytes".to_vec())];
        assert!(run(&changed).is_err());
        assert_eq!(std::fs::read(folder.join("opaque.bin")).unwrap(), old);
        std::fs::set_permissions(&pack, original).unwrap();
        let canonical = root.canonicalize().unwrap();
        assert!(
            canonical.starts_with(std::env::temp_dir().canonicalize().unwrap())
                && canonical.file_name().unwrap().to_string_lossy().starts_with("wce-terrain-export-")
        );
        std::fs::remove_dir_all(canonical).unwrap();
    }
}

#[cfg(test)]
#[path = "publication_bench.rs"]
mod benchmarks;
