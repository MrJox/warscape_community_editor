//! Opening an exported tile for editing and saving a project as an exported tile, over a game's folder: the exported tile (a folder on
//! disk, or the packs') is decompiled into a TEd project in a workspace (a kit-like `raw_data` tree with the tile's database entry), which
//! the editor opens like a kit tile; a project is compiled (stages A, B and C) into an exported tile folder, with the tile database in
//! effect plus the project's entry. docs/formats/tile_workflow.md.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use rpfm_lib::files::tile_database::TileDatabase;
use rpfm_lib::files::{Decodeable, Encodeable};
use wce_foundation::game::GameProfile;
use wce_tile::vegetation::{GenerationParams, grass::GrassParams};
use wce_tile_model::Blob;
use wce_vfs::{Config, Vfs};

use super::compile::{CompileContext, CompileNotes, compile};
use super::decompile::{Losses, decompile};
use super::game_data::GameData;
use super::stage_b::StageB;
use super::stage_c::StageC;
use super::{TedProject, TileBinary};
use crate::three_kingdoms::tile_database::ThreeKingdomsTileDatabase;
use crate::{TileFiles, TileFormat};

/// A game and what the round trip reads from it: the mounted packs (tile databases, buildings, models) and the Assembly Kit, if the game
/// has one with its tiles (`raw_data` for BOB's inputs, `working_data` for the vegetation parameters).
pub struct Game {
    pub profile: GameProfile,

    /// The game's packs, as the editor mounted them.
    pub files: Arc<Vfs>,

    /// The Assembly Kits' `raw_data` folders that have the tiles (`terrain/tiles`; not Rome 2's), in the settings' order: the first that
    /// has a file wins (`wce_tile::sources`).
    pub kits: Vec<PathBuf>,

    /// The `raw_data` folders it was made with (`from_vfs`), for its users' caches.
    roots: Vec<PathBuf>,
    pub data: GameData,
    vegetation: Option<(GenerationParams, Option<GrassParams>)>,

    /// What did not load (no schema, no vegetation parameters ...).
    pub warnings: Vec<String>,
}

impl Game {
    /// A game's folder as the checks see it (its own packs and every mod pack of its data folder) and the kit in it
    /// (`assembly_kit`).
    ///
    /// # Errors
    ///
    /// The packs can't be mounted.
    pub fn load(profile: &GameProfile, dir: &Path) -> Result<Self, String> {
        let mut config = Config::new(dir, profile.clone());
        config.use_mods = false;
        config.mod_packs = Some(profile.data_mod_packs(dir));
        let files = Arc::new(Vfs::mount(&config).map_err(|e| e.to_string())?);
        Self::from_vfs(files, &[dir.join("assembly_kit").join("raw_data")])
    }

    /// The game of mounted packs (their profile) and its kits (`raw_data` folders in the order they are looked in, `wce_tile::sources`;
    /// those without the tiles are left out): the packs' tile data and the vegetation parameters of the first kit that has them.
    ///
    /// # Errors
    ///
    /// None for now: what can't be read is a warning.
    pub fn from_vfs(files: Arc<Vfs>, roots: &[PathBuf]) -> Result<Self, String> {
        let profile = files.profile().clone();
        let data = GameData::from_vfs(&files, super::game_data::default_schema_path(&profile).as_deref())?;
        let mut warnings = data.warnings.clone();
        let kits = roots.iter().filter(|r| r.join("terrain/tiles").is_dir()).cloned().collect::<Vec<_>>();
        let mut vegetation = None;
        let mut why = vec![];
        for raw in roots {
            match super::stage_c::kit_params(raw) {
                Ok(v) => {
                    vegetation = Some(v);
                    break;
                }

                Err(e) => why.push(format!("{}: {e}", raw.display())),
            }
        }

        if kits.is_empty() {
            warnings.push(format!(
                "{}: no Assembly Kit with the tiles: BOB's inputs are the projects'{}",
                profile.display_name,
                if vegetation.is_none() { ", the vegetation is carried only" } else { "" }
            ));
        } else if vegetation.is_none() {
            warnings.push(format!("no vegetation parameters in the kits ({}): tree and grass lists are carried only", why.join("; ")));
        }

        Ok(Self { profile, files, kits, roots: roots.to_vec(), data, vegetation, warnings })
    }

    /// Whether it was made with these `raw_data` folders (a cached one stays right while the settings' kits are the same).
    pub fn made_for(&self, roots: &[PathBuf]) -> bool {
        self.roots == roots
    }

    /// Whether the game has an Assembly Kit with the tiles (not Rome 2): its tile database's files are the kit's.
    pub fn has_kit(&self) -> bool {
        !self.kits.is_empty()
    }

    /// The `raw_data` folders BOB's stages read for a project under `project_raw` (a workspace's or a kit's `raw_data`), the first that has
    /// a file winning: the project's own, then the kits'.
    pub fn bob_roots(&self, project_raw: &Path) -> Vec<PathBuf> {
        let mut roots = vec![project_raw.to_path_buf()];
        roots.extend(self.kits.iter().filter(|k| k.as_path() != project_raw).cloned());
        roots
    }

    /// An exported tile's files from the game's packs (`terrain/tiles/battle/.../aa`).
    ///
    /// # Errors
    ///
    /// No pack holds a file of the folder.
    pub fn exported_from_packs(&self, folder: &str) -> Result<TileFiles, String> {
        let prefix = format!("{}/", wce_vfs::normalize(folder).trim_end_matches('/'));
        let mut out = TileFiles::default();
        for path in self.files.list(&prefix, "").into_iter().filter(|p| self.own_file(&p[prefix.len()..])) {
            let bytes = self.files.read(path).map_err(|e| e.to_string())?;
            out.folder.insert(path[prefix.len()..].to_owned(), Blob::Bytes(bytes.into()));
        }

        if out.folder.is_empty() {
            return Err(format!("no pack holds {folder}"));
        }

        // A variation whose maps are the common ones (the sea tiles': `blend_common`, `index_common`, `normal_common`) ships none of them:
        // they come from the common textures, as the game takes them.
        for (name, path) in self.common_maps(folder) {
            if !out.folder.keys().any(|k| k.eq_ignore_ascii_case(name))
                && let Ok(bytes) = self.files.read(&wce_vfs::normalize(&path))
            {
                out.folder.insert(name.to_owned(), Blob::Bytes(bytes.into()));
            }
        }

        Ok(out)
    }

    /// An exported tile's files from its folder on disk.
    ///
    /// # Errors
    ///
    /// The folder can't be listed.
    pub fn exported_from_dir(&self, dir: &Path) -> Result<TileFiles, String> {
        let mut out = TileFiles::from_dir(dir).map_err(|e| e.to_string())?;
        out.folder.retain(|name, _| self.own_file(name));
        Ok(out)
    }

    /// Whether a file below a tile's folder (by its path from there) is the tile's: in a game with tiles in another tile's folder, a folder
    /// there is another tile.
    fn own_file(&self, name: &str) -> bool {
        self.profile.features.tile_variations || !name.contains('/')
    }

    /// The common textures a tile folder's variation uses in place of its own maps (`blend.dds`, `index.dds`, `normal.dds`; Three Kingdoms'
    /// `blend0.dds`, `blend1.dds`, `normal.dds`), from the tile database.
    pub fn common_maps(&self, folder: &str) -> Vec<(&'static str, String)> {
        let folder = wce_vfs::normalize(folder);
        let folder = folder.trim_end_matches('/');
        let Some((location, variation)) = folder.rsplit_once('/') else { return vec![] };
        let kind = location.strip_prefix("terrain/tiles/").and_then(|r| r.split('/').next()).unwrap_or_default();
        let Some(db) = self.data.database(kind) else { return vec![] };
        let norm = |l: &str| l.replace('\\', "/").trim_matches('/').to_lowercase();
        let Some(v) = db
            .tiles()
            .iter()
            .filter(|t| norm(t.location()) == location)
            .flat_map(|t| t.variations().iter())
            .find(|v| v.location().eq_ignore_ascii_case(variation))
        else {
            return vec![];
        };

        let [blend, index] = self.blend_maps(kind);
        [(blend, v.blend_common()), (index, v.index_common()), ("normal.dds", v.normal_common())]
            .into_iter()
            .filter(|(_, p)| !p.is_empty())
            .map(|(n, p)| (n, p.clone()))
            .collect()
    }

    /// The two maps of the ground's textures in an exported tile of a kind.
    fn blend_maps(&self, kind: &str) -> [&'static str; 2] {
        if self.data.tk_databases.contains_key(kind) { ["blend0.dds", "blend1.dds"] } else { ["blend.dds", "index.dds"] }
    }

    /// The tile database settings of a kind (`battle`, `campaign`) in the kit's format (`_settings.xml` of `_tile_database`): the kit's
    /// file, else (Rome 2; Three Kingdoms, whose kit has its tiles but not this file) the packs' database written so.
    ///
    /// # Errors
    ///
    /// Neither has it.
    pub fn kit_settings(&self, kind: &str) -> Result<Vec<u8>, String> {
        let rel = format!("terrain/tiles/{kind}/_tile_database/_settings.xml");
        if let Some(path) = wce_tile::sources::first_file(&self.kits, &rel) {
            return std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()));
        }

        if self.has_kit() && !self.data.tk_databases.contains_key(kind) {
            return Err(format!("no kit has {rel}"));
        }

        let db = self.data.database(kind).ok_or_else(|| format!("the game has no {kind} tile database"))?;
        Ok(crate::rome2::kit_settings::kit_settings_xml(db).into_bytes())
    }

    /// [`Self::kit_settings`] with the climates and tile sets only the packs have (a mod's), for what reads the packs' own tiles.
    ///
    /// # Errors
    ///
    /// Neither the kit nor the packs have settings.
    pub fn pack_settings(&self, kind: &str) -> Result<Vec<u8>, String> {
        let kit = self.kit_settings(kind)?;
        Ok(self.data.database(kind).map_or_else(|| kit.clone(), |db| crate::rome2::kit_settings::with_missing(&kit, db)))
    }
}

/// The tile folder of a path (`terrain/tiles/battle/.../aa`, `/` separated): the part from `terrain/tiles/` on, as the packs name it.
pub fn tile_folder(path: &Path) -> Option<String> {
    let g = path.to_string_lossy().replace('\\', "/");
    let at = g.to_lowercase().find("terrain/tiles/")?;
    Some(g[at..].trim_end_matches('/').to_owned())
}

/// The kind of a tile folder (`battle`, `campaign`).
fn kind_of(folder: &str) -> String {
    folder.split('/').nth(2).unwrap_or("battle").to_lowercase()
}

/// Decompiles an exported tile (its files and folder, `terrain/tiles/...`) into a TEd project under `workspace` (`<workspace>/raw_data`
/// gets the project at the same folder and its entry in `terrain/tiles/<kind>/_tile_database/TILES`, with the kit's `_settings.xml`).
/// Returns the project's folder and what the decompile lost or made up.
///
/// # Errors
///
/// The files don't read as an exported tile, the decompile fails or a file can't be written.
pub fn open_exported(game: &Game, files: &TileFiles, folder: &str, workspace: &Path) -> Result<(PathBuf, Losses), String> {
    open_exported_variant(game, files, folder, workspace, None)
}

/// [`open_exported`] with Three Kingdoms' objects in `variant` (tag values; none: `decompile::TK_DEFAULT_VARIANT`).
///
/// # Errors
///
/// As [`open_exported`].
pub fn open_exported_variant(
    game: &Game,
    files: &TileFiles,
    folder: &str,
    workspace: &Path,
    variant: Option<&[String]>,
) -> Result<(PathBuf, Losses), String> {
    let (binary, _) = TileBinary.read(files).map_err(|e| e.to_string())?;
    // The game's files, for what the tile references (Three Kingdoms' prefab instances).
    let read = |p: &str| game.files.read(p).ok();
    let mut ctx = game.data.context(None);
    ctx.read = Some(&read);
    ctx.variant = variant;
    let (project, losses) = decompile(&binary, folder, &ctx)?;
    let (written, _) = TedProject.write(&project).map_err(|e| e.to_string())?;
    let raw = workspace.join("raw_data");
    let dir = raw.join(folder);
    let database = raw.join("terrain/tiles").join(kind_of(folder)).join("_tile_database");
    written.write_to(&dir, None).map_err(|e| e.to_string())?;
    if let Some((name, blob)) = &written.entry {
        let fresh = blob.bytes().map_err(|e| e.to_string())?;
        write_entry(&database.join("TILES").join(name), &fresh, project.variation.as_deref())?;
    }

    // A kit's settings are copied once; without a kit (Rome 2) they are made from the packs' database, so a stale copy (an older
    // conversion) is made again.
    let settings = database.join("_settings.xml");
    if !settings.is_file() || !game.has_kit() {
        let bytes = game.kit_settings(&kind_of(folder))?;
        if std::fs::read(&settings).ok().as_deref() != Some(bytes.as_slice()) {
            wce_foundation::files::write_replacing(&settings, bytes).map_err(|e| format!("{}: {e}", settings.display()))?;
        }
    }

    // The editor resolves the tile through the workspace's index, which has a new entry now.
    wce_formats::tile_index::TileIndex::forget_shared();
    Ok((dir, losses))
}

/// Writes a decompiled tile's entry into the workspace's database. A location's variations share the entry, and the decompile gives only
/// its own variation the binary's numbers (`min_height`, `scale`, `raw_data_tri_density`; the database's can differ: Thrones'
/// `sea_coast/2x2_tt_straight/2x2_ab` says -8 / 16, its heights run from -20 to 6.8). So the other variations keep what an entry already
/// there has for them (their own decompiles' numbers); written whole, the last variation decompiled put the database's numbers back on
/// the others, which then read their heights in the wrong range (sea bed raised above the sea). One writer at a time: the map context
/// decompiles on several threads.
fn write_entry(path: &Path, fresh: &[u8], variation: Option<&str>) -> Result<(), String> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let merged = std::fs::read(path).ok().zip(variation).and_then(|(old, v)| merge_entry(&old, fresh, v));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }

    wce_foundation::files::write_replacing(path, merged.as_deref().unwrap_or(fresh)).map_err(|e| format!("{}: {e}", path.display()))
}

/// `fresh` (an entry) with its VARIATIONs other than `variation` taken from `old` where it has them; none when either does not read.
fn merge_entry(old: &[u8], fresh: &[u8], variation: &str) -> Option<Vec<u8>> {
    use crate::xml;

    let schema = super::schema::EntrySchema;
    let (old, _, _) = xml::read(old, &schema).ok()?;
    let (mut root, style, _) = xml::read(fresh, &schema).ok()?;
    let location = |n: &wce_tile_model::Node| n.get("location").and_then(|l| l.as_str()).map(str::to_lowercase);
    for slot in root.wrapped_mut("VARIATIONS").iter_mut() {
        let Some(at) = location(slot).filter(|l| !l.eq_ignore_ascii_case(variation)) else { continue };
        if let Some(kept) = old.wrapped("VARIATIONS").iter().find(|n| location(n).as_deref() == Some(at.as_str())) {
            *slot = kept.clone();
        }
    }

    Some(xml::write(&root, &style, &schema))
}

/// The tile database `base` with the entries of `entries` (TILES XML files, read with the kit's `_settings.xml`) in place of the tiles
/// of the same location, or added where BOB's order puts them (larger tiles first, then by location); a tile set they name that `base`
/// lacks is added.
///
/// # Errors
///
/// An entry or the settings don't read.
pub fn merge_entries(base: &TileDatabase, settings: &str, entries: &[&str]) -> Result<TileDatabase, String> {
    // Only the tiles and tile sets are taken (the campaign kits' settings are older versions, which rpfm_lib reads since d22c360b9).
    let built = TileDatabase::from_assembly_kit(settings, entries, None, false).map_err(|e| e.to_string())?;
    let mut out = base.clone();
    for set in built.tile_sets() {
        if !out.tile_sets().iter().any(|s| s.name().eq_ignore_ascii_case(set.name())) {
            out.tile_sets_mut().push(set.clone());
        }
    }

    built.tiles().iter().for_each(|tile| put_tile(&mut out, tile));

    Ok(out)
}

/// The folder of a pack where the game finds entries to add to the tile database of a kind (`battle`), one XML file each.
pub fn pack_entries_folder(kind: &str) -> String {
    format!("terrain/tiles/{kind}/_ak_bf_tile_database/tiles")
}

/// Whether a tile database in a pack has entries of its own: tiles that `base` (the game's) lacks or has otherwise, but `location`'s.
pub fn has_other_entries(base: &TileDatabase, pack: &TileDatabase, location: &str) -> bool {
    pack.tiles().iter().any(|t| !same_location(t.location(), location) && !base.tiles().contains(t))
}

fn same_location(a: &str, b: &str) -> bool {
    wce_vfs::normalize(a).trim_matches('/') == wce_vfs::normalize(b).trim_matches('/')
}

/// The tile database among `files` (an export's, to go into `pack`) gets the entries of the tiles the pack has already: a pack's database
/// takes the place of the game's whole, so the tiles exported into it before would be lost with their entries. Those of the pack's
/// database that the game's lacks, and those it has as XML ([`pack_entries_folder`]); not `folder`'s, the tile exported.
///
/// # Errors
///
/// The pack or an entry in it does not read.
pub fn keep_pack_entries(game: &Game, pack: &Path, folder: &str, files: &mut [(String, Vec<u8>)]) -> Result<(), String> {
    let kind = kind_of(folder);
    let name = format!("terrain/tiles/{kind}/tile_database.bin");
    let Some((_, bytes)) = files.iter_mut().find(|(p, _)| *p == name) else { return Ok(()) };
    let Some(base) = game.data.database(&kind) else { return Ok(()) };
    let entries = format!("{}/", pack_entries_folder(&kind));
    let before = wce_vfs::mod_pack::read_files(&game.profile, pack, &|p| p == name || p.starts_with(&entries) && p.ends_with(".xml"))?;
    if before.is_empty() {
        return Ok(());
    }

    let (location, _) = super::decompile::split_location(folder);
    let mut out = read_database(bytes)?;
    let mut kept = base.clone();
    let xml: Vec<String> = before
        .iter()
        .filter(|(p, _)| *p != name)
        .map(|(_, b)| String::from_utf8_lossy(b).trim_start_matches('\u{feff}').to_owned())
        .collect();
    if !xml.is_empty() {
        let settings = game.kit_settings(&kind)?;
        kept = merge_entries(&kept, &String::from_utf8_lossy(&settings), &xml.iter().map(String::as_str).collect::<Vec<_>>())?;
    }

    // The database's own come last: they have what the compile put in them.
    let mut found: Vec<TileDatabase> = vec![kept];
    if let Some((_, b)) = before.iter().find(|(p, _)| *p == name) {
        found.push(read_database(b)?);
    }

    found.iter().for_each(|db| keep_entries(&mut out, base, db, &location));
    bytes.clear();
    out.encode(bytes, &None).map_err(|e| e.to_string())
}

/// Puts the entries that `db` has and `base` lacks, or has otherwise, into `out`, with `db`'s tile sets; not `location`'s.
fn keep_entries(out: &mut TileDatabase, base: &TileDatabase, db: &TileDatabase, location: &str) {
    for set in db.tile_sets() {
        if !out.tile_sets().iter().any(|s| s.name().eq_ignore_ascii_case(set.name())) {
            out.tile_sets_mut().push(set.clone());
        }
    }

    for tile in db.tiles().iter().filter(|t| !same_location(t.location(), location) && !base.tiles().contains(t)) {
        put_tile(out, tile);
    }
}

/// Puts a tile in place of the one of its location (Three Kingdoms': of its variation there too), or where BOB's order has it (larger
/// tiles first, then by location).
fn put_tile(db: &mut TileDatabase, tile: &rpfm_lib::files::tile_database::tile::Tile) {
    let variation = tile.variations().first().map_or("", |v| v.location());
    let there = super::decompile::find_tile_variation(std::slice::from_ref(db), tile.location(), variation);
    let tiles = db.tiles_mut();
    if let Some((_, i)) = there {
        tiles[i] = tile.clone();
        return;
    }

    let size = tile.width() * tile.height();
    let at = tiles.iter().position(|t| (t.width() * t.height(), tile.location()) < (size, t.location())).unwrap_or(tiles.len());
    tiles.insert(at, tile.clone());
}

/// Compiles a project (a variation folder under a `raw_data` tree with its entry, the workspace's or a kit's) into an exported tile under
/// `out` (`<out>/terrain/tiles/...`), stages A, B and C, and writes the tile database in effect with the project's entry
/// (`<out>/terrain/tiles/<kind>/tile_database.bin`). Returns the exported folder and the compile's notes; files already in the folder that
/// the compile did not write are noted, not removed.
///
/// # Errors
///
/// The project doesn't read or compile, or a file can't be written.
pub fn save_exported(game: &Game, project_dir: &Path, out: &Path) -> Result<(PathBuf, CompileNotes), String> {
    save_exported_scene(game, project_dir, None, out)
}

/// [`save_exported`] with the scene given as tile.ted's text (the editor's, prefab references baked: `project_files::to_ted`) instead of the
/// folder's.
///
/// # Errors
///
/// As `save_exported`.
pub fn save_exported_scene(game: &Game, project_dir: &Path, scene: Option<Vec<u8>>, out: &Path) -> Result<(PathBuf, CompileNotes), String> {
    save_exported_with(game, project_dir, scene, out, &|_| None)
}

/// [`save_exported_scene`] for a project with buildings the game's packs don't have yet (generated walls, docs/plans/procedural_walls.md):
/// `base_of` names the building a key was made from, whose destruction levels and thresholds it has.
///
/// # Errors
///
/// As `save_exported`.
pub fn save_exported_with(
    game: &Game,
    project_dir: &Path,
    scene: Option<Vec<u8>>,
    out: &Path,
    base_of: &(dyn Fn(&str) -> Option<String> + Sync),
) -> Result<(PathBuf, CompileNotes), String> {
    use wce_tile::project_files::{TED_FILE, WCE_FILE};

    wce_foundation::wce_prof!("export");
    let folder = tile_folder(project_dir).ok_or_else(|| format!("{} is not under terrain/tiles/", project_dir.display()))?;
    let mut files = TileFiles::from_kit_dir(project_dir).map_err(|e| e.to_string())?;
    if let Some(scene) = scene {
        files.folder.remove(WCE_FILE);
        files.folder.insert(TED_FILE.to_owned(), Blob::Bytes(scene.into()));
    }

    // The terrain layers that depend on a scene layer not exported are left out (wce_tile::terrain_layers): the maps as such an export has them.
    if project_dir.join(wce_tile::terrain_layers::FILE).exists() {
        let mut project = wce_tile::tile_project::TileProject::open(project_dir).map_err(|e| e.to_string())?;
        for (name, bytes) in project.export_maps().map_err(|e| e.to_string())? {
            files.folder.insert(name, Blob::Bytes(bytes.into()));
        }
    }

    let entry_xml = files
        .entry
        .as_ref()
        .map(|(_, b)| b.bytes().map(|b| String::from_utf8_lossy(&b).into_owned()))
        .transpose()
        .map_err(|e| e.to_string())?;
    let (raw, _) = {
        wce_foundation::wce_prof!("export.read_project");
        let _a = wce_foundation::activity::start("Reading the project (tile.ted, maps, entry)");
        TedProject.read(&files).map_err(|e| e.to_string())?
    };
    let raw = entry_as_carried(game, raw, &folder);

    let project_raw =
        project_dir.ancestors().find(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("raw_data"))).unwrap_or(project_dir);
    let roots = game.bob_roots(project_raw);
    let mut early_notes = vec![];
    if !game.has_kit()
        && let Err(e) = provide_linking_tiles(game, &raw, project_raw)
    {
        early_notes.push(format!("the linking tiles for stage B: {e}"));
    }

    let models = |k: &str| game.files.read(k).ok();
    let exists = |k: &str| game.files.owner(k).is_some();
    let battle_settings = "terrain/tiles/battle/_tile_database/_settings.xml";
    let settings = wce_tile::sources::first_file(&roots, battle_settings).unwrap_or_else(|| project_raw.join(battle_settings));
    let mut ctx: CompileContext = game.data.compile_context();
    let (levels, thresholds) = (ctx.building_levels, ctx.building_thresholds);
    let levels_or_base = |k: &str| levels.and_then(|f| f(k).or_else(|| base_of(k).and_then(|b| f(&b))));
    let thresholds_or_base = |k: &str| thresholds.and_then(|f| f(k).or_else(|| base_of(k).and_then(|b| f(&b))));
    ctx.building_levels = Some(&levels_or_base);
    ctx.building_thresholds = Some(&thresholds_or_base);
    ctx.stage_b = Some(StageB { roots: &roots, models: &models, height_meshes: Some(game.data.height_meshes()) });
    ctx.stage_c = game.vegetation.as_ref().map(|(params, grass)| StageC {
        params,
        grass: grass.as_ref(),
        settings: Some(&settings),
        model_exists: &exists,
    });
    ctx.model_exists = Some(&exists);
    let (compiled, mut notes) = {
        wce_foundation::wce_prof!("export.compile");
        compile(&raw, &ctx)?
    };
    notes.notes.splice(0..0, early_notes);
    let (mut written, _) = {
        wce_foundation::wce_prof!("export.write_binary");
        let _a = wce_foundation::activity::start("Writing the tile's files");
        TileBinary.write(&compiled).map_err(|e| e.to_string())?
    };
    for name in game.data.conventions.not_shipped {
        written.folder.remove(*name);
    }

    // The maps that are still the common textures the variation names (a sea tile's, a flat tile's normal) are not written: the game
    // takes the common ones. A map edited away from its common texture is written and the entry stops naming the common one (else the
    // game draws the common texture over the edit). The blend and index maps go together: the entry names both or neither.
    let (kind, commons) = (kind_of(&folder), game.common_maps(&folder));
    let still_common = |name: &str| {
        commons.iter().filter(|(n, _)| *n == name).all(|(_, path)| {
            let common = game.files.read(&wce_vfs::normalize(path)).ok();
            written.folder.get(name).and_then(|b| b.bytes().ok()).is_some_and(|b| common.as_deref() == Some(&b[..]))
        })
    };
    // An entry can name common maps besides the tile's own ones (77 of Three Kingdoms'): it does so still while they are the packs'.
    let as_shipped = |name: &str| {
        let ours = written.folder.get(name).and_then(|b| b.bytes().ok());
        let theirs = game.files.read(&wce_vfs::normalize(&format!("{folder}/{name}"))).ok();
        ours.as_deref() == theirs.as_deref()
    };
    let blend_maps = game.blend_maps(&kind);
    let pairs = [&blend_maps[..], &["normal.dds"][..]]
        .into_iter()
        .filter(|pair| commons.iter().any(|(n, _)| pair.contains(n)) && !pair.iter().all(|n| as_shipped(n)))
        .map(|pair| (pair, pair.iter().all(|n| still_common(n))))
        .collect::<Vec<_>>();
    let mut own_maps = vec![];
    for (pair, common) in pairs {
        if common {
            for n in pair {
                written.folder.remove(*n);
            }
        } else {
            own_maps.extend_from_slice(pair);
        }
    }

    let dir = out.join(&folder);
    let stale = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !written.folder.contains_key(n))
        .collect::<Vec<_>>();
    if !stale.is_empty() {
        notes.notes.push(format!(
            "{} files already in {} were not written now (left as they are): {}",
            stale.len(),
            dir.display(),
            stale.join(", ")
        ));
    }

    written.write_to(&dir, None).map_err(|e| e.to_string())?;

    // The tile database in effect, with the project's entry.
    match (entry_xml, game.data.database(&kind)) {
        (Some(entry), Some(base)) => {
            // The project's own settings, when it has them: a tile set made for it is only there.
            let own = project_raw.join(format!("terrain/tiles/{kind}/_tile_database/_settings.xml"));
            let settings = match std::fs::read(&own) {
                Ok(bytes) => bytes,
                Err(_) => game.kit_settings(&kind)?,
            };
            let mut db = merge_entries(base, &String::from_utf8_lossy(&settings), &[&entry])?;
            // A decompiled project's entry has the height range of its height map (and its density); while the terrain is as decompiled
            // (but maybe its rivers), the row keeps the database's.
            // Three Kingdoms: a tile's record is not its heights' range (all 789 battle tiles have 0 and 150); that is in the header of
            // its `hf_height_map.compressed_map`.
            if super::stage_b::ground_unchanged(&raw) || game.data.tk_databases.contains_key(&kind) {
                keep_height_range(&mut db, base, &folder);
            }

            drop_common_maps(&mut db, &folder, &own_maps);

            let (location, variation) = super::decompile::split_location(&folder);
            let written = if let Some(tk) = game.data.tk_databases.get(&kind) {
                // Three Kingdoms: the tile's own file of the database folder.
                let (_, i) = super::decompile::find_tile_variation(std::slice::from_ref(&db), &location, &variation)
                    .ok_or("the merged database lacks the tile")?;
                let (name, bytes) = tk.with_tile(&folder, &db.tiles()[i])?;
                vec![(
                    format!("{}{}{name}", ThreeKingdomsTileDatabase::folder(&kind), crate::three_kingdoms::tile_database::TILES_FOLDER),
                    bytes,
                )]
            } else {
                match game.data.xml_databases.get(&kind) {
                    // Rome 2: the tile's set file (and the settings, for a new texture group).
                    Some(xml) => {
                        let tile = db
                            .tiles()
                            .iter()
                            .find(|t| t.location().eq_ignore_ascii_case(&location))
                            .ok_or("the merged database lacks the tile")?;
                        xml.with_tile(tile)?
                            .into_iter()
                            .map(|(name, bytes)| {
                                (format!("{}{name}", crate::rome2::tile_database::Rome2TileDatabase::folder(&kind)), bytes)
                            })
                            .collect()
                    }

                    None => {
                        let mut bytes = vec![];
                        db.encode(&mut bytes, &None).map_err(|e| e.to_string())?;
                        vec![(format!("terrain/tiles/{kind}/tile_database.bin"), bytes)]
                    }
                }
            };

            for (name, bytes) in written {
                let path = out.join(&name);
                std::fs::create_dir_all(path.parent().unwrap_or(out)).map_err(|e| e.to_string())?;
                wce_foundation::files::write_replacing(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }

        (None, _) => notes.notes.push("the project has no tile database entry: no tile database written".to_owned()),
        (_, None) => notes.notes.push(format!("the game's packs have no {kind} tile database: no tile database written")),
    }

    Ok((dir, notes))
}

/// How many of a decompiled project's carried groups (stage B's and stage C's) still have the fingerprints they were stored with.
fn carried_matches(raw: &wce_tile_model::Tile) -> usize {
    let (_, b) = super::carry::carried(raw, super::stage_b::CARRIED_DIR);
    let in_b = if b.is_empty() {
        0
    } else {
        let now = super::stage_b::fingerprints(raw);
        b.iter().filter(|(k, v)| now.get(k.as_str()) == Some(v)).count()
    };

    let (_, c) = super::carry::carried(raw, super::stage_c::CARRIED_DIR);
    let in_c = match (c.is_empty(), super::stage_c::Fingerprints::of(raw)) {
        (false, Ok(now)) => [("trees", now.trees), ("procedural", now.procedural), ("grass", now.grass)]
            .iter()
            .filter(|(k, v)| c.get(*k) == Some(v))
            .count(),
        _ => 0,
    };

    in_b + in_c
}

/// A decompiled project's entry as its carried files were fingerprinted with (`stage_b::fingerprints`, `stage_c::Fingerprints` hash the
/// whole entry): when they do not hold with the entry as it is, the other variations' rows as the game's tile database has them (the
/// first variation extracted saw those; extracting another then changed its row, and every other variation lost its carried terrain and
/// vegetation, made again from the kit's rules: a mod's grass drawn as triangles). Only the variation's own row and the tile's settings
/// make its compiled files: the other rows change nothing of them (the tile database written is the entry file's, not this one).
fn entry_as_carried(game: &Game, raw: wce_tile_model::Tile, folder: &str) -> wce_tile_model::Tile {
    use wce_tile_model::Value;
    let carries =
        raw.files.iter().any(|f| f.path.starts_with(super::stage_b::CARRIED_DIR) || f.path.starts_with(super::stage_c::CARRIED_DIR));
    let (Some(own), true) = (raw.variation.clone(), carries) else { return raw };
    let now = carried_matches(&raw);
    let (Some((location, _)), Some(db)) = (folder.rsplit_once('/'), game.data.database(&kind_of(folder))) else { return raw };
    let location = location.replace('/', "\\").to_lowercase();
    let Some(tile) = db.tiles().iter().find(|t| t.location().to_lowercase() == location) else { return raw };
    let mut alt = raw.clone();
    let Some(entry) = alt.entry.as_mut() else { return raw };
    let mut changed = false;
    for node in entry.root.wrapped_mut("VARIATIONS") {
        let name = node.get("location").and_then(|v| v.as_str()).unwrap_or_default().to_owned();
        if name.eq_ignore_ascii_case(&own) {
            continue;
        }

        let Some(theirs) = tile.variations().iter().find(|v| v.location().eq_ignore_ascii_case(&name)) else { continue };
        let mut put = |key: &str, x: f64| {
            let value = match node.get(key) {
                Some(Value::Int(_)) => Value::Int(x as i64),
                _ => Value::Float(x),
            };
            if node.get(key) != Some(&value) {
                node.set(key, value);
                changed = true;
            }
        };
        put("min_height", f64::from(*theirs.min_height()));
        put("scale", f64::from(*theirs.scale()));
        put("raw_data_tri_density", f64::from(*theirs.raw_data_tri_density()));
    }

    if changed && carried_matches(&alt) > now { alt } else { raw }
}

/// For a game without a kit (Rome 2; BOB's inputs are the workspace's `raw_data`), the linking tiles the project's links blend with: each
/// one the workspace lacks is decompiled from the packs into it (unmarked: where BOB finds a kit's) with its `final_heights.dds` (its
/// height map without links, as BOB converts a linking tile first). Once per linking tile.
///
/// # Errors
///
/// A linking tile is in no pack, or does not decompile.
fn provide_linking_tiles(game: &Game, raw: &wce_tile_model::Tile, raw_data: &Path) -> Result<(), String> {
    use super::bob_tile::{HeightNumbers, InfluenceLinks, dds_r32f, final_heights};
    let Some(entry) = raw.entry.as_ref() else { return Ok(()) };
    let linking = super::terrain_mesh::linking_tiles(&[raw_data.to_path_buf()]);
    let own = entry.root.get("tile_set").and_then(|v| v.as_str()).unwrap_or_default().to_owned();
    let mut wanted = std::collections::BTreeSet::new();
    let sets = entry
        .root
        .wrapped("TILE_LINKS")
        .iter()
        .filter_map(|l| l.get("link_set").and_then(|v| v.as_str()).map(str::to_owned))
        .chain([own, "sea".to_owned()]);
    for set in sets {
        if let Some(tile) = linking.get(&set).filter(|t| !t.is_empty()) {
            wanted.insert(tile.replace('\\', "/").to_lowercase());
        }
    }

    let workspace = raw_data.parent().unwrap_or(raw_data);
    for folder in wanted {
        let dir = raw_data.join(&folder);
        if dir.join("final_heights.dds").is_file() {
            continue;
        }

        let files = game.exported_from_packs(&folder)?;
        let (dir, _) = open_exported(game, &files, &folder, workspace)?;
        let tile = TileFiles::from_kit_dir(&dir).map_err(|e| e.to_string())?;
        let (link, _) = TedProject.read(&tile).map_err(|e| e.to_string())?;
        let hm = link.map(wce_tile_model::MapKind::Height, 0).ok_or_else(|| format!("{folder}: no height map"))?;
        let wce_tile_model::Samples::U16(hs) = &hm.raster.samples else { return Err(format!("{folder}: the height map is not 16 bit")) };
        let (f, w, h) =
            final_heights(hs, hm.raster.width as usize, hm.raster.height as usize, &HeightNumbers::of(&link), &InfluenceLinks::default())?;
        wce_foundation::files::write_replacing(dir.join("final_heights.dds"), dds_r32f(&f, w, h))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }

    Ok(())
}

/// A tile tree for the map context's neighbours of a game without kit tiles (Rome 2): `<root>/raw_data` with each kind's database
/// settings and every tile's entry in the kit's format, written once; the tiles' folders are decompiled into it when the context first
/// needs them ([`neighbour_tile`]). Returns the `raw_data` folder.
///
/// # Errors
///
/// A file can't be written.
pub fn neighbour_root(game: &Game, root: &Path) -> Result<PathBuf, String> {
    let raw = root.join("raw_data");
    for kind in ["battle", "campaign"] {
        let Some(db) = game.data.database(kind) else { continue };
        let dir = raw.join("terrain/tiles").join(kind).join("_tile_database");
        let settings = dir.join("_settings.xml");
        let bytes = game.pack_settings(kind)?;
        if let Ok(there) = std::fs::read(&settings) {
            // One written before the mods' own sets were added to the kit's.
            if there != bytes {
                wce_foundation::files::write_replacing(&settings, bytes).map_err(|e| format!("{}: {e}", settings.display()))?;
            }

            continue;
        }

        let tiles = dir.join("TILES");
        std::fs::create_dir_all(&tiles).map_err(|e| format!("{}: {e}", tiles.display()))?;
        for (i, t) in db.tiles().iter().enumerate() {
            let path = tiles.join(super::decompile::row_file_name(t.location(), t, &game.data.conventions));
            wce_foundation::files::write_replacing(&path, super::decompile::entry_xml(db, i))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }

        // Last: the folder is complete once the settings are there.
        wce_foundation::files::write_replacing(&settings, bytes).map_err(|e| format!("{}: {e}", settings.display()))?;
    }

    Ok(raw)
}

/// A tile's folder under a [`neighbour_root`] (`location` as the map names it, `terrain\tiles\...\<tile>`, and the variation), decompiled
/// from the packs the first time.
///
/// # Errors
///
/// No pack has the tile, or it does not decompile.
pub fn neighbour_tile(game: &Game, raw: &Path, location: &str, variation: &str) -> Result<PathBuf, String> {
    let folder = format!("{}/{variation}", location.replace('\\', "/").trim_end_matches('/')).to_lowercase();
    let dir = raw.join(&folder);
    // The variations of a tile share its entry.
    let _making = Making::wait(dir.parent().unwrap_or(&dir));
    // A tile decompiled before the common maps were read (a sea tile without its blend map) is decompiled again.
    let mut stale = game.common_maps(&folder).iter().any(|(name, _)| *name == "blend.dds") && !dir.join("blend_map.tif").is_file();
    // A custom-mesh tile (the cliffs: BOB's `custom_mesh.rigid_model_v2` and no scene; Rome 2's campaign ones ship nothing else) opens
    // from its model; one decompiled before as a scene tile is decompiled again.
    let model_path = format!("{}/{}", wce_vfs::normalize(&folder).trim_end_matches('/'), wce_tile::sources::CUSTOM_MESH_MODEL);
    let custom = wce_vfs::files::Files::exists(game.files.as_ref(), &model_path);
    if custom && wce_tile::sources::custom_mesh(&dir).is_none() && wce_tile::tile_project::has_tile(&dir) {
        stale = true;
    }
    // One decompiled by an older decompile (no stamp, or another's) is decompiled again.
    if dir.is_dir() && std::fs::read_to_string(dir.join(DECOMPILE_STAMP)).ok().as_deref() != Some(DECOMPILE_VERSION) {
        stale = true;
    }

    if (wce_tile::tile_project::has_tile(&dir) || (custom && wce_tile::sources::custom_mesh(&dir).is_some())) && !stale {
        return Ok(dir);
    }

    if stale && dir.is_dir() {
        wce_tile::tile_project::remove_project(&dir)?;
    }

    let files = game.exported_from_packs(&folder)?;
    let (dir, _) = open_exported(game, &files, &folder, raw.parent().unwrap_or(raw))?;
    if custom {
        // The model, and the blend map the decompile made (its ground); not the scene, which would make it a scene tile.
        let model = game.files.read(&model_path).map_err(|e| format!("{model_path}: {e}"))?;
        wce_foundation::files::write_replacing(dir.join(wce_tile::sources::CUSTOM_MESH_MODEL), &model[..])
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        for scene in [wce_tile::project_files::TED_FILE, wce_tile::project_files::WCE_FILE] {
            let p = dir.join(scene);
            if p.is_file() {
                std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            }
        }
    }

    wce_foundation::files::write_replacing(dir.join(DECOMPILE_STAMP), DECOMPILE_VERSION.as_bytes())
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// The tiles' folders being decompiled into ([`neighbour_tile`]).
static MAKING: (Mutex<BTreeSet<PathBuf>>, Condvar) = (Mutex::new(BTreeSet::new()), Condvar::new());

/// A tile's folder that one thread makes while the others that want it wait. A map wants a tile once for each climate it lies in, side by
/// side: without this the second found the first's folder without its stamp, took it for an old one and removed it, and the first's tile
/// opened with what was left (white ground).
struct Making(PathBuf);

impl Making {
    fn wait(dir: &Path) -> Self {
        let (making, done) = &MAKING;
        let mut making = making.lock().unwrap_or_else(PoisonError::into_inner);
        while !making.insert(dir.to_path_buf()) {
            making = done.wait(making).unwrap_or_else(PoisonError::into_inner);
        }

        Self(dir.to_path_buf())
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        let (making, done) = &MAKING;
        making.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.0);
        done.notify_all();
    }
}

/// The file in a tile decompiled for a map's neighbours that says which decompile made it ([`DECOMPILE_VERSION`]).
const DECOMPILE_STAMP: &str = ".wce_decompile";

/// Moves on when the decompile makes a tile's folder differently: the folders of older ones are made again. 2: a height map off its
/// mesh takes the mesh's heights (Rome 2's campaign mountains), a mesh over half the height map's grid at half its spacing. 3: only a
/// height map left at 0 under its mesh takes the mesh's heights (Rome 2's big battle tiles keep theirs), from all its terrain blocks, the
/// vertices unscaled by their alpha (as rpfm_lib reads them since its commit d92f64b03).
const DECOMPILE_VERSION: &str = "3";

/// [`save_exported_scene`] into a mod pack ([`write_to_pack`]). Returns the tile's folder in the pack and the compile's notes.
///
/// # Errors
///
/// As `save_exported`, or the pack can't be read or written.
pub fn save_exported_to_pack(
    game: &Game,
    project_dir: &Path,
    scene: Option<Vec<u8>>,
    pack: &Path,
) -> Result<(String, CompileNotes), String> {
    let (folder, files, notes) = exported_pack_files(game, project_dir, scene, &|_| None)?;
    write_to_pack(game, pack, &folder, &files)?;
    Ok((folder, notes))
}

/// Puts an exported tile's files ([`exported_pack_files`]) into a mod pack, created if missing: the tile's folder replaced, another tile's in
/// it left there.
///
/// # Errors
///
/// The pack can't be read or written.
pub fn write_to_pack(game: &Game, pack: &Path, folder: &str, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    let prefix = format!("{}/", wce_vfs::normalize(folder).trim_end_matches('/'));
    let replaced = |path: &str| path.strip_prefix(&prefix).is_some_and(|name| game.own_file(name));
    wce_vfs::mod_pack::write_files_removing(&game.profile, pack, &[], &replaced, files)
}

/// What the packs never ship of a compile's output: BOB's list of the tile's buildings and files, TEd's XML twin of the building list.
pub const NOT_IN_PACKS: [&str; 2] = ["tile.agf", "building_list.xml"];

/// The files a mod pack gets for a project ([`save_exported_with`] into a scratch folder): the tile's folder (but [`NOT_IN_PACKS`]) and
/// the tile database's files, sorted by path. Returns the tile's folder, the files and the compile's notes.
///
/// # Errors
///
/// As `save_exported`.
pub fn exported_pack_files(
    game: &Game,
    project_dir: &Path,
    scene: Option<Vec<u8>>,
    base_of: &(dyn Fn(&str) -> Option<String> + Sync),
) -> Result<(String, Vec<(String, Vec<u8>)>, CompileNotes), String> {
    let scratch = std::env::temp_dir().join(format!(
        "wce_pack_{}_{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
    ));
    let result = (|| {
        let (dir, notes) = save_exported_with(game, project_dir, scene, &scratch, base_of)?;
        let folder = dir.strip_prefix(&scratch).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        let mut files = vec![];
        let mut pending = vec![scratch.clone()];
        while let Some(d) = pending.pop() {
            for entry in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let inside = path.strip_prefix(&scratch).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
                    let name = inside.rsplit('/').next().unwrap_or_default();
                    if inside.starts_with(&format!("{folder}/")) && NOT_IN_PACKS.iter().any(|n| name.eq_ignore_ascii_case(n)) {
                        continue;
                    }

                    files.push((inside, std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?));
                }
            }
        }

        files.sort();
        Ok((folder, files, notes))
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

/// The variation of `folder` (`terrain/tiles/<kind>/<location...>/<variation>`) in `db` gets `base`'s `min_height`, `scale` and
/// `raw_data_tri_density`.
fn keep_height_range(db: &mut TileDatabase, base: &TileDatabase, folder: &str) {
    let Some((location, variation)) = folder.rsplit_once('/') else { return };
    let location = location.replace('/', "\\").to_lowercase();
    // the row with the variation (Three Kingdoms has a row per variation at one location)
    let find = |d: &TileDatabase| super::decompile::find_tile_variation(std::slice::from_ref(d), &location, variation).map(|(_, i)| i);
    let (Some(a), Some(b)) = (find(base), find(db)) else { return };
    let Some(old) = base.tiles()[a].variations().iter().find(|v| v.location().eq_ignore_ascii_case(variation)).cloned() else { return };
    if let Some(v) = db.tiles_mut()[b].variations_mut().iter_mut().find(|v| v.location().eq_ignore_ascii_case(variation)) {
        v.set_min_height(*old.min_height());
        v.set_scale(*old.scale());
        v.set_raw_data_tri_density(*old.raw_data_tri_density());
    }
}

/// The folder's variation in `db` stops naming the common textures of the maps it now ships (the two blend maps, `normal.dds`).
fn drop_common_maps(db: &mut TileDatabase, folder: &str, own_maps: &[&str]) {
    if own_maps.is_empty() {
        return;
    }

    let (location, variation) = super::decompile::split_location(folder);
    let Some((_, t)) = super::decompile::find_tile_variation(std::slice::from_ref(db), &location, &variation) else { return };
    let Some(v) = db.tiles_mut()[t].variations_mut().iter_mut().find(|v| v.location().eq_ignore_ascii_case(&variation)) else { return };
    if own_maps.iter().any(|n| n.starts_with("blend")) {
        v.set_blend_common(String::new());
        v.set_index_common(String::new());
    }

    if own_maps.contains(&"normal.dds") {
        v.set_normal_common(String::new());
    }
}

/// A tile database read back (for checks).
///
/// # Errors
///
/// The bytes don't decode.
pub fn read_database(bytes: &[u8]) -> Result<TileDatabase, String> {
    TileDatabase::decode(&mut Cursor::new(bytes), &None).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(aa: (&str, &str), ab: (&str, &str), links: &str) -> String {
        format!(
            "<TILE serialise_version='3' location='terrain\\tiles\\battle\\sea_coast\\2x2_tt_straight' width='2' height='2'>\r\n\t<VARIATIONS>\r\n\t\t<VARIATION serialise_version='2' location='2x2_aa' min_height='{}' scale='{}'/>\r\n\t\t<VARIATION serialise_version='2' location='2x2_ab' min_height='{}' scale='{}'/>\r\n\t</VARIATIONS>\r\n\t<TILE_LINKS{links}/>\r\n</TILE>\r\n",
            aa.0, aa.1, ab.0, ab.1
        )
    }

    #[test]
    fn decompiling_a_variation_keeps_the_others_numbers() {
        // aa decompiled first: its heights' range; ab still the database's.
        let old = entry(("-20.000000", "25.958466"), ("-8.000000", "16.000000"), "");
        // ab decompiled now: its range, and the database's for aa again; the tile's own part as the packs have it now.
        let fresh = entry(("-20.000000", "26.000000"), ("-20.000000", "26.798322"), " x='1'");
        let merged = merge_entry(old.as_bytes(), fresh.as_bytes(), "2x2_AB").expect("merged");
        assert_eq!(String::from_utf8(merged).unwrap(), entry(("-20.000000", "25.958466"), ("-20.000000", "26.798322"), " x='1'"));
    }

    #[test]
    fn a_pack_keeps_the_entries_of_its_other_tiles() {
        let database = |tiles: &[(&str, u32)]| {
            let mut db = TileDatabase::default();
            for (location, size) in tiles {
                let mut tile = rpfm_lib::files::tile_database::tile::Tile::default();
                tile.set_location(format!("terrain/tiles/battle/{location}/"));
                tile.set_width(*size);
                tile.set_height(*size);
                db.tiles_mut().push(tile);
            }

            db
        };
        let game = database(&[("game/big", 8), ("game/small", 2)]);

        // The pack has another tile, an older state of the one exported now, and one of the game's changed.
        let pack = database(&[("game/big", 8), ("mine/first", 4), ("mine/now", 4), ("game/small", 3)]);
        let mut out = database(&[("game/big", 8), ("mine/now", 6), ("game/small", 2)]);
        keep_entries(&mut out, &game, &pack, "terrain/tiles/battle/mine/now");
        let found: Vec<(&str, u32)> = out.tiles().iter().map(|t| (t.location().as_str(), *t.width())).collect();
        let at = |l: &str| found.iter().find(|(p, _)| p.contains(l)).map(|(_, w)| *w);
        assert_eq!(found.len(), 4, "{found:?}");
        assert_eq!((at("mine/first"), at("mine/now"), at("game/small"), at("game/big")), (Some(4), Some(6), Some(3), Some(8)));
        assert!(has_other_entries(&game, &pack, "terrain/tiles/battle/mine/now"));
        assert!(!has_other_entries(&game, &database(&[("game/big", 8), ("mine/now", 4)]), "terrain/tiles/battle/mine/now"));
    }

    #[test]
    fn a_tile_is_decompiled_by_one_thread_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (inside, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    let _making = Making::wait(Path::new("/same/tile"));
                    most.fetch_max(inside.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    inside.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        assert_eq!(most.into_inner(), 1);

        // Another tile doesn't wait.
        let _one = Making::wait(Path::new("/one/tile"));
        let _other = Making::wait(Path::new("/other/tile"));
    }

    #[test]
    fn tile_folders_from_paths() {
        assert_eq!(tile_folder(Path::new("/x/working_data/terrain/tiles/battle/a/b/aa/")).as_deref(), Some("terrain/tiles/battle/a/b/aa"));
        assert_eq!(tile_folder(Path::new("C:\\k\\Terrain\\Tiles\\battle\\a")).as_deref(), Some("Terrain/Tiles/battle/a"));
        assert_eq!(tile_folder(Path::new("/x/y")), None);
        assert_eq!(kind_of("terrain/tiles/Campaign/x"), "campaign");
    }
}
