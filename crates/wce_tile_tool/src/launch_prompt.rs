//! Tile > Launch in game on the tool (`launch.rs` makes the battle, finds the packs the tile needs, writes the files and the command line):
//! the checks before the game starts, the question when stray movie-type packs are in `data\`, the work on a thread with its progress
//! window (the steps, what each is doing, the time taken and left from the last launch's steps), and the wait for the game to exit, after
//! which the launch's files are removed.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, theme};
use wce_editor_core::document::Document;
use wce_foundation::{activity, log};
use wce_tile_editor::tile_document::TileDocument;
use wce_tile_io::attila::workflow::Game;
use wce_vfs::{GameProfile, Vfs};

use crate::launch::{self, Battle, BattleMap, BattleWeather, Delivery, LAUNCH_PACK, Running};
use crate::settings::{LaunchDelivery, LaunchMap, LaunchSettings, SETTINGS_ID, TileSettings};
use crate::tool::{ExportInputs, TileTool, document_id};
use wce_launch::config::{BattleType, LaunchConfig, MapType};

/// The staging folder under the project's build folder (`Editor::build_dir`): a subfolder per launch (`d…` for a dry run) with the exported tile, the loose files the
/// game reads (`game/`) or the launch pack, and a copy of the battle's XML. A launch's folder is removed when its game exits; the others
/// only when no game runs (a running game reads its loose files there).
const STAGING: &str = "launch";

/// The key (folder name) of the custom battle map a siege or naval map is launched on alone (`Plan::custom_map`).
fn launch_map(map_type: MapType) -> &'static str {
    match map_type {
        MapType::Naval => "wce_launch_naval",
        _ => "wce_launch_siege",
    }
}

/// The working directory of the loose files, in a launch's folder.
const LOOSE: &str = "game";

/// The tables whose rows a building or an army needs: a mod pack holding one of their keys loads with loose files.
const KEY_TABLES: [&str; 4] = ["models_building_tables", "main_units_tables", "land_units_tables", "factions_tables"];

/// The steps of a launch: key (for the timings kept in the settings) and what the window says.
const STEPS: [(&str, &str); 5] = [
    ("game", "Reading the game's tile data"),
    ("compile", "Compiling the tile (stages A, B and C)"),
    ("deps", "Finding the mod packs the tile needs"),
    ("write", "Writing the launch files"),
    ("start", "Starting the game"),
];
const GAME: usize = 0;
const COMPILE: usize = 1;
const DEPS: usize = 2;
const WRITE: usize = 3;
const START: usize = 4;

/// What the work sends back.
enum Msg {
    Step(usize),
    Game(Arc<Game>),
    Done(Result<Prepared, String>),
}

/// A battle XML given by hand (`tile_launch_game --xml <file> [--xml-only]`): the in-game gates of
/// docs/plans/launch_in_game_rework.md, where a known XML is changed one thing at a time.
pub(crate) struct TestXml {
    /// The file, read when the launch starts.
    pub(crate) path: PathBuf,

    /// Only the XML goes into the launch pack: no tile is exported (the battle's map comes from the game or a chosen mod pack).
    pub(crate) only: bool,
}

/// Where the next launch's configuration comes from (`tile_launch_game --config <file>` / `--quick`).
#[derive(Clone, Debug)]
pub(crate) enum ConfigSource {
    /// A file: its type is the one launched and kept for the tile (decision 12).
    File(PathBuf),

    /// The variation's last configuration, which must exist (Launch in game (Quick)).
    Quick,
}

/// Reads a test XML: UTF-8, or UTF-16 with its byte order mark (the game's benchmark files are either).
fn read_test_xml(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
    let wide = |le: bool| {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16(&units).map_err(|err| format!("{}: {err}", path.display()))
    };
    match bytes.get(..2) {
        Some([0xFF, 0xFE]) => wide(true),
        Some([0xFE, 0xFF]) => wide(false),
        _ => {
            let text = String::from_utf8(bytes).map_err(|err| format!("{}: not UTF-8 or UTF-16 ({err})", path.display()))?;
            Ok(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text))
        }
    }
}

/// The tile's deployment zones in the battle's frame (from the tile's centre: docs/re/game_command_line.md, "The battle's frame"); a
/// combined project's, its variation's (`variation`).
///
/// # Errors
///
/// The variation can't be shown alone.
pub(crate) fn tile_zones(d: &mut TileDocument, variation: Option<&str>, cells: (u32, u32)) -> Result<Vec<launch::Zone>, String> {
    let centre = (f64::from(cells.0) * launch::CELL_UNITS / 2.0, f64::from(cells.1) * launch::CELL_UNITS / 2.0);
    let all = match variation {
        Some(v) => d.with_variation_alone(v, |t| t.deployment_zones())?,
        None => d.tile().deployment_zones(),
    };
    Ok(all
        .into_iter()
        .filter_map(|(alliance, z)| {
            Some(launch::Zone {
                alliance: alliance.parse().ok()?,
                polygons: z
                    .polygons
                    .into_iter()
                    .map(|(k, p)| (launch::Zone::boundary_type(k), p.into_iter().map(|q| [q[0] - centre.0, q[1] - centre.1]).collect()))
                    .collect(),
            })
        })
        .collect())
}

/// Zones in the tile's frame turned by `yaw` (degrees, `RenderScene::world_yaw`) into a map position's north-aligned battle frame, as
/// `BattleFrame::local` turns a scene point (x the scene's x, y its z).
pub(crate) fn turned_zones(mut zones: Vec<launch::Zone>, yaw: f32) -> Vec<launch::Zone> {
    if yaw.abs() < 1e-3 {
        return zones;
    }

    let (s, c) = f64::from(yaw).to_radians().sin_cos();
    for p in zones.iter_mut().flat_map(|z| z.polygons.iter_mut()).flat_map(|(_, pts)| pts.iter_mut()) {
        *p = [c * p[0] - s * p[1], s * p[0] + c * p[1]];
    }

    zones
}

/// The `alliance_id`s whose zone a launch deploys in (one with a standard additive polygon, as the battle XML takes it).
pub(crate) fn zone_alliances(zones: &[launch::Zone]) -> Vec<u32> {
    let mut ids: Vec<u32> =
        zones.iter().filter(|z| z.polygons.iter().any(|(k, p)| *k == "standard additive" && p.len() >= 3)).map(|z| z.alliance).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The open tile's map type as kept by To mod pack and the launches (`land`, `siege`, `naval`); None: not chosen.
pub(crate) fn kept_map_type(e: &Editor, id: wce_scene::render_scene::DocumentId) -> Option<&'static str> {
    let d = e.docs.find_as::<TileDocument>(id)?;
    let kept = e.tool_settings::<TileSettings>(SETTINGS_ID).pack_exports.get(&d.source_key()).cloned();
    kept.and_then(|x| crate::pack_export::map_type(&x.map_type))
}

/// The preset of a variation with no last launch: one unit a side (the settings' keys: Settings > Tile) led by its faction's general
/// (decision 9; from the mounted packs' lists, a tenth of a second), no type.
pub(crate) fn launch_preset(e: &Editor) -> LaunchConfig {
    let preset = LaunchConfig::preset(&e.tool_settings::<TileSettings>(SETTINGS_ID).launch_army.resolved(&e.game().launch));
    match e.files() {
        Some(files) => {
            let lists = wce_game_lists::GameLists::load(files.as_ref());
            preset.with_generals(|f| lists.general_of(f).map(str::to_owned))
        }
        None => preset,
    }
}

/// Where a variation's last launch configuration is kept (`<projects>/launch/<game>/<location>/<variation>.toml`; `location` the tile's,
/// lower case, with or without its `terrain/tiles/battle/`).
pub(crate) fn launch_config_path(e: &Editor, location: &str, variation: &str) -> PathBuf {
    let location = location.replace('\\', "/");
    let short = location.find("terrain/tiles/battle/").map_or(location.as_str(), |at| &location[at + "terrain/tiles/battle/".len()..]);
    wce_launch::config::config_path(&e.projects_dir(), e.game().key, short, variation)
}

/// The tile's first escalation among the launch's files (`<folder>/bmd_data_escalation<n>.xml`): the `tile_upgrade` that loads its gates and
/// towers (gate G3x). None: the tile has none.
fn first_escalation(files: &[(String, Vec<u8>)], folder: &str) -> Option<String> {
    let prefix = format!("{}/bmd_data_", folder.trim_end_matches('/').to_lowercase());
    files
        .iter()
        .filter_map(|(p, _)| p.replace('\\', "/").to_lowercase().strip_prefix(&prefix)?.strip_suffix(".xml").map(str::to_owned))
        .filter_map(|n| Some((n.strip_prefix("escalation")?.parse::<u32>().ok()?, n)))
        .min()
        .map(|(_, n)| n)
}

/// Everything the work needs, taken on the main thread.
struct Plan {
    /// The battle XML given by hand (`TestXml`), and whether the tile is exported at all.
    test_xml: Option<String>,
    export: bool,

    inputs: ExportInputs,
    staging: PathBuf,
    cells: (u32, u32),
    weather: BattleWeather,

    /// The sea surface of the tile's battle wind (`Battle::sea_surface`).
    sea_surface: String,
    settings: LaunchSettings,

    /// The game launched, and the battle's setup (checked: [`LaunchConfig::refusal`]).
    game: &'static GameProfile,
    config: LaunchConfig,

    /// The battle map when it is a position in a map; `None`: the tile alone (its folder is known after the export).
    position: Option<BattleMap>,

    /// The tile alone in another climate than `default` (`LaunchMap::Tile`).
    climate: Option<crate::launch_climate::AloneClimate>,

    /// The tile's deployment zones in the battle's frame (a tile alone).
    zones: Vec<launch::Zone>,

    /// A siege or naval map launched alone: its type, what its custom battle map is built from, the variations with 15 m walls and its
    /// name. The battle is fought on that map (`terrain/battles/<launch_map>/`, its `map_info.xml` of that type) instead of on the tile:
    /// a settlement map does not play as one without that type (user 2026-12-08; the tile alone made a fort battle and the AI attacker's
    /// deployment divided by zero).
    custom_map: Option<(MapType, crate::pack_export::MapInputs, std::collections::BTreeSet<String>, String)>,

    /// The editor's mounted files (the release, its mod packs, its loose folders), and its mod packs that are in `data\`.
    vfs: Option<Arc<Vfs>>,
    mods: Vec<String>,

    /// Where the launch pack goes for the game (`data\wce_launch.pack`; none in a dry run).
    copy_to: Option<PathBuf>,
}

/// What the work made.
struct Prepared {
    delivery: Delivery,

    /// The launch pack in the staging folder (pack delivery).
    pack: Option<PathBuf>,
    mods: Vec<String>,
    xml: PathBuf,
    folder: String,

    /// Why the delivery or the mods are what they are.
    notes: Vec<String>,
}

/// The work: the game's data, the export, the packs the tile needs, the launch's files; all in the staging folder (nothing in the game's
/// folder).
fn prepare(mut plan: Plan, progress: &dyn Fn(Msg)) -> Result<Prepared, String> {
    if plan.export && plan.inputs.game.is_none() {
        progress(Msg::Step(GAME));
        wce_foundation::wce_prof!("launch.game_data");
        let _a = activity::start("Reading the packs' tile databases, buildings and models, and the kit's vegetation parameters");
        progress(Msg::Game(plan.inputs.game()?));
    }

    let mut notes = vec![];
    let (mut files, folder, walls) = if plan.export {
        progress(Msg::Step(COMPILE));
        let walls = plan.inputs.has_walls();
        let (exported, _) = plan.inputs.run(&plan.staging)?;
        let exported = exported.into_iter().next().ok_or("nothing was exported")?;
        let folder = wce_tile_io::attila::workflow::tile_folder(&exported.dir)
            .ok_or_else(|| format!("{} is not under terrain/tiles/", exported.dir.display()))?;
        let files = match &exported.pack {
            Some(p) => wce_vfs::mod_pack::read_pack_files(p, plan.game.key)?,
            None => wce_walls::export::exported_pack_files(&plan.staging, &folder)?,
        };
        (files, folder, walls)
    } else {
        notes.push("the test XML alone: no tile exported".to_owned());
        (vec![], String::new(), false)
    };

    // The tile alone in the editor's climate: the launch's files give the default climate its look.
    if let (true, Some(c), None, Some(vfs)) = (plan.export, &plan.climate, &plan.position, plan.vfs.as_ref()) {
        let _a = activity::start(format!("The {} climate's ground, grass and trees as the default climate's", c.climate));
        let did = c.apply(&mut files, vfs, &folder)?;
        log::info(format!("launch in game: {did}"));
        notes.push(did);
    }

    let mut map = plan.position.take().unwrap_or_else(|| BattleMap::Tile(folder.clone()));
    if let Some((map_type, inputs, walls_15m, name)) = plan.custom_map.take() {
        let variation = folder.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
        let row = crate::pack_export::MapRow {
            key: launch_map(map_type).to_owned(),
            map_type: map_type.key(),
            folder: folder.clone(),
            name,
            walls_15m: walls_15m.contains(&variation),
        };
        // The map's folder, without the tile's XML entry (`map_files`' first file): the launch ships the tile's database itself.
        let built = crate::pack_export::map_files(std::slice::from_ref(&row), &inputs)?;
        files.extend(built.into_iter().skip(1));
        let folder_of_map = crate::pack_export::map_folder(launch_map(map_type));
        notes.push(format!("the {} map {folder_of_map} (map_info.xml type {})", map_type.key(), map_type.key()));
        // Its gates and towers are buildings of an escalation, loaded only when the battle names one (gate G3x): the first, unless chosen.
        if map_type == MapType::Siege
            && !plan.config.tile_upgrades.iter().any(|u| u.starts_with("escalation"))
            && let Some(first) = first_escalation(&files, &folder)
        {
            notes.push(format!("the walls: {first}, the tile's first escalation (its gates and towers)"));
            plan.config.tile_upgrades.push(first);
        }
        map = BattleMap::Tile(format!("{folder_of_map}/"));
    }

    let xml = match plan.test_xml.take() {
        Some(x) => {
            notes.push("the battle XML given by hand (--xml)".to_owned());
            x
        }
        None => launch::battle_xml(&Battle {
            map,
            cells: plan.cells,
            weather: plan.weather.clone(),
            sea_surface: plan.sea_surface.clone(),
            config: &plan.config,
            facts: &plan.game.launch,
            zones: &plan.zones,
        }),
    };
    files.push((launch::BATTLE_XML.to_owned(), xml.as_bytes().to_vec()));

    let agf = std::fs::read_to_string(plan.staging.join(&folder).join("tile.agf")).unwrap_or_default();
    let buildings: Vec<String> = agf.lines().filter_map(|l| l.trim().strip_prefix("battle/buildings/")).map(str::to_owned).collect();

    // Loose files, with the mod packs their assets need; the pack when loose files would lose to one of them.
    let mut loose = plan.settings.delivery == LaunchDelivery::Loose;
    let mut mods = plan.mods.clone();
    let mut overlay = vec![];
    if loose && !plan.export {
        notes.push("the test XML alone: the launch pack".to_owned());
        loose = false;
    }

    if loose && walls {
        notes.push("the tile's procedural walls carry database rows, which only a pack gives the game: the launch pack".to_owned());
        loose = false;
    }

    if loose && plan.vfs.is_none() {
        notes.push("no game files are mounted to find the packs the tile needs: the launch pack".to_owned());
        loose = false;
    }

    // A pack of the release always loads, and its file wins over a loose one (tiles.pack has the tile database): checked first, it needs
    // no scan of the dependencies.
    if loose
        && let Some(vfs) = plan.vfs.as_ref()
        && let Some((pack, path)) = launch::release_shadowing(vfs, &files)
    {
        notes.push(format!("{pack} also has {path} (a pack's file wins over a loose one): the launch pack"));
        loose = false;
    }

    // The launch pack takes every mod pack chosen in the editor: of the dependencies, the weather file and the imported buildings are in the
    // editor's loose folders, carried along.
    if !loose
        && let Some(vfs) = plan.vfs.as_ref()
        && !plan.weather.environment.is_empty()
        && vfs.owner(&plan.weather.environment).is_some_and(|i| vfs.packs()[i].loose)
    {
        overlay.push(wce_vfs::normalize(&plan.weather.environment));
    }

    if loose && let Some(vfs) = plan.vfs.as_ref() {
        progress(Msg::Step(DEPS));
        wce_foundation::wce_prof!("launch.needs");
        let mut prefixes = vec!["terrain/textures/battle/default/".to_owned()];
        if !plan.weather.climate.is_empty() {
            let c = plan.weather.climate.to_lowercase();
            prefixes.push(format!("terrain/textures/battle/{c}/"));
            prefixes.push(format!("terrain/vegetation/battle/grass/{c}/"));
        }

        if !plan.weather.environment.is_empty() {
            prefixes.push(plan.weather.environment.clone());
        }

        let mut keys = buildings.clone();
        for a in plan.config.defenders.iter().chain(&plan.config.attackers) {
            keys.push(a.faction.trim().to_owned());
            keys.extend(a.units.iter().chain(&a.wall_artillery).map(|u| u.key.trim().to_owned()));
        }
        let needs = launch::needs(vfs, &files, &buildings, &prefixes, &KEY_TABLES, &keys);
        log::info(format!(
            "launch in game: {} building(s), {} file(s) followed; mod packs the tile needs: {}",
            buildings.len(),
            needs.followed,
            if needs.mods.is_empty() {
                "none".to_owned()
            } else {
                needs.mods.iter().map(|(m, why)| format!("{m} ({why})")).collect::<Vec<_>>().join(", ")
            }
        ));

        overlay = needs.overlay.clone();
        if loose {
            if let Some((pack, path)) = needs.shadowing.first() {
                notes.push(format!("{pack} also has {path} (a pack's file wins over a loose one): the launch pack"));
                loose = false;
            } else {
                mods = needs.mods.iter().map(|(m, _)| m.clone()).filter(|m| plan.mods.iter().any(|x| x.eq_ignore_ascii_case(m))).collect();
                notes.push(format!("loose files with {} of the {} mod pack(s) chosen in the editor", mods.len(), plan.mods.len()));
            }
        }
    }

    // The editor's own files the tile uses (a weather file saved into the project's loose folder, imported buildings): carried along.
    if let Some(vfs) = plan.vfs.as_ref() {
        overlay.extend(launch::loose_buildings(vfs, &buildings));
        overlay.sort();
        overlay.dedup();
        for path in &overlay {
            if let Ok(bytes) = vfs.read(path) {
                files.push((path.clone(), bytes));
            }
        }

        if !overlay.is_empty() {
            notes.push(format!("{} file(s) of the editor's loose folders carried along", overlay.len()));
        }
    }

    progress(Msg::Step(WRITE));
    wce_foundation::wce_prof!("launch.write");
    let xml_copy = plan.staging.join("wce_launch.xml");
    std::fs::write(&xml_copy, &xml).map_err(|err| format!("{}: {err}", xml_copy.display()))?;
    if loose {
        let _a = activity::start(format!("Writing {} loose file(s)", files.len()));
        let dir = plan.staging.join(LOOSE);
        for (path, bytes) in &files {
            let target = dir.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
            }

            std::fs::write(&target, bytes).map_err(|err| format!("{}: {err}", target.display()))?;
        }

        return Ok(Prepared { delivery: Delivery::Loose(dir), pack: None, mods, xml: xml_copy, folder, notes });
    }

    let _a = activity::start(format!("Writing the launch pack ({} file(s))", files.len()));
    let pack = plan.staging.join(LAUNCH_PACK);
    launch::write_launch_pack(&pack, plan.game.key, files, &xml)?;
    if let Some(target) = &plan.copy_to {
        let _a = activity::start("Copying the launch pack into the game's data folder");
        std::fs::copy(&pack, target).map_err(|err| format!("{}: {err}", target.display()))?;
    }

    Ok(Prepared { delivery: Delivery::Pack, pack: Some(pack), mods: plan.mods, xml: xml_copy, folder, notes })
}

/// A launch being prepared on a thread, and its window.
pub(crate) struct LaunchJob {
    rx: Receiver<Msg>,

    /// The game it launches (the editor may be on another one by the time it starts).
    game: &'static GameProfile,
    tile: String,
    dry_run: bool,
    loose: bool,
    game_dir: PathBuf,
    staging: PathBuf,
    note: String,

    /// Outside Windows: the Proton folder of the settings (none: Steam's for the game).
    proton: Option<PathBuf>,

    /// When it started; the step going on and when it started; how long the steps took (`None`: not run, or skipped).
    started: Instant,
    step: usize,
    step_started: Instant,
    took: [Option<f32>; 5],

    /// The last launch's steps (seconds), for the time left.
    before: [Option<f32>; 5],
}

impl LaunchJob {
    /// Whether a step is part of this launch (reading the game's data only the first time; no game in a dry run).
    fn runs(&self, step: usize) -> bool {
        match step {
            GAME => self.took[GAME].is_some() || self.step == GAME,
            START => !self.dry_run,
            _ => true,
        }
    }

    /// The time left, from the last launch's steps (`None` without them).
    fn left(&self) -> Option<f32> {
        let current = self.step_started.elapsed().as_secs_f32();
        let mut left = 0.0;
        for i in (self.step..STEPS.len()).filter(|&i| self.runs(i)) {
            let before = self.before[i]?;
            left += if i == self.step { (before - current).max(0.0) } else { before };
        }

        Some(left)
    }
}

/// A launch's own folder name: `d` for a dry run, then the time in base 36 (short: the game reads the loose files below it).
fn launch_folder_name(dry_run: bool) -> String {
    let mut n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()) % 36u128.pow(7);
    let mut s = String::new();
    while n > 0 || s.is_empty() {
        s.insert(0, char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
    }

    if dry_run { format!("d{s}") } else { s }
}

/// Removes the launch folders under `root`, all of them or only the dry runs'.
fn clear_staging(root: &Path, dry_runs_only: bool) {
    let Ok(dir) = std::fs::read_dir(root) else { return };
    for entry in dir.flatten() {
        if dry_runs_only && !entry.file_name().to_string_lossy().starts_with('d') {
            continue;
        }

        let _ = if entry.path().is_dir() { std::fs::remove_dir_all(entry.path()) } else { std::fs::remove_file(entry.path()) };
    }
}

impl TileTool {
    /// The open tile's launch configuration and where it is kept: the variation's (`variation`, else the tile's) last one, else the preset;
    /// with the tile's kept type (To mod pack's). The bool: it was kept.
    pub(crate) fn launch_config(&self, e: &mut Editor, variation: Option<&str>) -> Result<(PathBuf, LaunchConfig, bool), String> {
        let id = document_id(e).ok_or("no tile is open")?;
        let d = e.docs.find_as::<TileDocument>(id).ok_or("no tile is open")?;
        let info = d.project().info.clone();
        let launched = variation.filter(|v| d.tile().variations().iter().any(|x| x == v)).map_or(info.variation.clone(), str::to_owned);
        let path = launch_config_path(e, &info.location.replace('\\', "/").to_lowercase(), &launched);
        let kept = LaunchConfig::load(&path)?;
        let was_kept = kept.is_some();
        let mut config = kept.unwrap_or_else(|| launch_preset(e));
        config.take_map_type(kept_map_type(e, id));
        Ok((path, config, was_kept))
    }

    /// Launch in game: the checks, then the export and the launch's files on a thread with a progress window (`ask`: the menu; stray
    /// movie-type packs open the question instead of failing), then the game started into a battle on the tile (docs/plans/launch_in_game.md).
    /// A script's call (`!ask`) does the work at once and returns when the game is started. `dry_run`: everything but the game.
    ///
    /// # Errors
    ///
    /// No tile or game folder, a campaign tile, the game already running or Steam not running, stray movie-type packs (unless
    /// `ignore_movie_packs`), a launch pack the editor did not write, a cancelled launch still finishing, or the work or the start fails.
    pub fn launch_in_game(&mut self, e: &mut Editor, dry_run: bool, ignore_movie_packs: bool, ask: bool) -> Result<String, String> {
        // This launch's alone, whatever happens below (a refused launch leaves nothing for the next one).
        let test = self.launch.test_xml.take();
        if self.launch.job.is_some() {
            return Err("a launch is being prepared".to_owned());
        }

        if self.launch.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            return Err("the cancelled launch is still finishing its work: try again in a moment".to_owned());
        }

        let profile = e.game();
        let game_dir = e.settings_ref().game_dir().ok_or("no game folder (setup <game folder>)")?;
        let data = game_dir.join(profile.data_dir);
        let id = document_id(e).ok_or("no tile is open")?;
        let d = e.docs.find_as::<TileDocument>(id).ok_or("no tile is open")?;
        let info = d.project().info.clone();
        // A combined project's variation launched (Tile > Launch in game's choice), else the tile's.
        let launched =
            self.launch.variation.clone().filter(|v| d.tile().variations().contains(v)).unwrap_or_else(|| info.variation.clone());
        let look = d.tile().terrain_look().clone();
        let climate = look.climate.clone();
        let groups = d.project().entry.as_ref().map(|en| {
            let g = en.texture_group();
            let mut v = vec![g.red, g.green, g.blue, g.alpha];
            v.retain(|s| !s.is_empty());
            v.dedup();
            v
        });
        if self.weather.tile() != d.source_key() {
            // A tile opened this frame (a script): its weather is taken up now, not on the next update.
            self.weather.tile_changed(e, id);
        }

        let location = info.location.replace('\\', "/").to_lowercase();
        const BATTLE: &str = "terrain/tiles/battle/";
        let Some(at) = location.find(BATTLE) else { return Err("only a battle tile can be launched in a battle".to_owned()) };
        let tile = format!("{}/{}", &location[at + BATTLE.len()..], launched);

        if !dry_run {
            if self.launch.launched.is_some() {
                return Err("the game launched before is still running".to_owned());
            }

            if !cfg!(windows) && crate::proton::build_of(&game_dir, profile.exe) == crate::proton::Build::Linux {
                return Err(format!(
                    "{} has no {}: a native Linux build, which Launch in game does not start (it starts the Windows build through Proton)",
                    game_dir.display(),
                    profile.exe
                ));
            }

            let running = launch::processes_running(&[profile.exe, "steam.exe"]);
            if running.as_ref().is_some_and(|r| r[0]) {
                return Err(format!("{} is running already: close it first (the game refuses a second instance)", profile.exe));
            }

            if running.as_ref().is_some_and(|r| !r[1]) {
                return Err("Steam is not running: start it first".to_owned());
            }

            let stray = launch::stray_movie_packs(&data, &profile.release_pack_names(&game_dir));
            if !stray.is_empty() && !ignore_movie_packs {
                if ask {
                    self.launch.prompt = Some(stray.clone());
                    self.launch.prompt_open = true;
                }

                return Err(format!(
                    "movie-type packs in data\\ load whatever the mod list says and may shadow the mods' files: {}; move them out, or launch anyway \
                     (tile_launch_game --ignore-movie-packs)",
                    stray.join(", ")
                ));
            }

            // A pack left by a launch the editor did not see end.
            if let Some(m) = launch::remove_launch_pack(&data, profile.key)? {
                log::info(format!("launch in game: {m} (left by an earlier launch)"));
            }
        }

        // The battle's setup: a file given (its type then kept for the tile, To mod pack's too: decision 12), else the variation's last
        // one (Quick: it must exist), else the preset of one unit a side.
        let config_path = launch_config_path(e, &location, &launched);
        let mut config = match self.launch.config.take() {
            Some(ConfigSource::File(p)) => {
                let c = LaunchConfig::load(&p)?.ok_or_else(|| format!("{}: no such file", p.display()))?;
                if let Some(t) = c.battle {
                    crate::tool::TileTool::remember_map_type(e, t.map_type().key());
                }

                c
            }
            Some(ConfigSource::Quick) => {
                LaunchConfig::load(&config_path)?.ok_or("this variation has no last launch configuration yet: Launch in game... first")?
            }
            None => LaunchConfig::load(&config_path)?.unwrap_or_else(|| launch_preset(e)),
        };

        // The map's type, chosen by the user (To mod pack, a configuration file, or tile_launch_game --type): never guessed. A battle XML
        // given by hand says its own.
        let map_type = kept_map_type(e, id);
        config.take_map_type(map_type);
        if test.is_none() {
            if config.battle.is_none() {
                return Err(match map_type {
                    None => crate::pack_export::TYPE_NOT_CHOSEN.to_owned(),
                    Some(m) => format!(
                        "the battle type is not chosen for this {m} map: choose it in Tile > Launch in game... (or tile_launch_game --config \
                         <file>; the editor never chooses it)"
                    ),
                });
            }

            if let Some(why) = config.refusal(&profile.launch) {
                return Err(why);
            }
        }

        // A battle XML given by hand: read before anything is written or cleared.
        let (test_xml, export) = match &test {
            Some(t) => (Some(read_test_xml(&t.path)?), !t.only),
            None => (None, true),
        };

        // A folder of its own. The other launches' folders go when no game can be reading them (a real launch: the game is not running).
        let root = e.build_dir().join(STAGING);
        clear_staging(&root, dry_run);
        let staging = root.join(launch_folder_name(dry_run));
        std::fs::create_dir_all(&staging).map_err(|err| format!("{}: {err}", staging.display()))?;

        let tile_settings = e.tool_settings::<TileSettings>(SETTINGS_ID);
        let proton = tile_settings.launch.proton.clone();
        let mut settings = tile_settings.launch;
        if let Some(map) = self.launch.map.take() {
            settings.map = map;
        }

        let (position, note) = self.launch_position(profile, &location, (info.cells_x, info.cells_y), settings.map);

        // A combined project's variation launched: the one chosen, else the first shown.
        let variation = {
            let d = e.docs.find_as::<TileDocument>(id).ok_or("no tile is open")?;
            let all = d.tile().variations().to_vec();
            self.launch
                .variation
                .clone()
                .filter(|v| all.contains(v))
                .or_else(|| d.tile().viewed_variation().map(str::to_owned))
                .filter(|_| !all.is_empty())
        };

        // The tile's deployment zones: a tile alone's; at a map position only where the battle XML has no alliance indices (Rome 2: the
        // game then deploys each army in the XML's own area, not the map's zones, and its defenders stood outside the walls), turned into
        // the position's north-aligned frame as the editor's battle frame is (`BattleFrame::local`).
        let zones = if position.is_some() && profile.launch.alliance_indices {
            vec![]
        } else {
            let yaw = if position.is_some() { e.scene.world_yaw } else { 0.0 };
            if position.is_some() {
                log::info(format!("launch: the tile's deployment zones, turned {yaw:.1} degrees into the placement's frame"));
            }

            let d = e.docs.find_as_mut::<TileDocument>(id).ok_or("no tile is open")?;
            turned_zones(tile_zones(d, variation.as_deref(), (info.cells_x, info.cells_y))?, yaw)
        };

        if test.is_none() {
            // More than two sides: the non-vanilla features, the tile alone, a zone each (user, 2026-12-12).
            let ids = zone_alliances(&zones);
            let sides = config.sides_problems(
                e.settings().non_vanilla_features(),
                profile.launch.alliance_indices,
                position.is_none().then_some(&ids[..]),
            );
            if let Some(p) = sides.first() {
                return Err(p.text.clone());
            }

            // What a type needs of the map (gates G8, G2): a coast's sea level only at a placement; a siege there, its walls chosen.
            if let Some(t) = config.battle.filter(|t| t.needs_placement() && position.is_none()) {
                return Err(format!("a {} is fought at the tile's placement{note}", t.label().to_lowercase()));
            }

            // Only where the battle XML takes a `tile_upgrade` (Rome 2's has none: its settlement tiles hold their walls).
            if config.battle.is_some_and(BattleType::settlement)
                && position.is_some()
                && profile.launch.tile_upgrades
                && config.tile_upgrades.is_empty()
            {
                return Err("a settlement battle at a placement needs its escalation level chosen (the tile's escalation layer)".to_owned());
            }

            // The last configuration of the variation, for Quick (decision 7).
            config.save(&config_path)?;
        }

        // The tile alone (also a placement that can't be used): in the editor's climate.
        let alone_climate = (position.is_none() && !climate.is_empty()).then(|| crate::launch_climate::AloneClimate {
            climate: climate.clone(),
            season: look.season.clone(),
            groups: groups.clone().unwrap_or_default(),
        });

        let sea_surface = e.renderer().and_then(|r| {
            let wind = if tile_settings.sea_state.is_empty() { r.settings.sea_state.clone() } else { tile_settings.sea_state.clone() };
            r.sea_surface_of(&wind)
        });
        let mods: Vec<String> = e.selected_mod_packs().into_iter().filter(|m| data.join(m).is_file()).collect();
        let before = STEPS.map(|(k, _)| settings.step_seconds.get(k).copied());

        let viewed = variation.map(|v| vec![v]);
        let loose = settings.delivery == LaunchDelivery::Loose;
        // A siege map: the type the user chose for the tile (To mod pack's and this launch's; checked above).
        let custom = match config.battle {
            Some(b) if test.is_none() => Some(b.map_type()),
            _ => map_type.and_then(MapType::of_key),
        }
        .filter(|m| *m != MapType::Land);
        let custom_map = if let Some(custom) = custom.filter(|_| position.is_none()) {
            // No custom battle map without kit tiles (Rome 2 reads its custom maps only from the user's `maps\` folder on disk, not from
            // packs): such a tile is launched at its placement.
            if !profile.features.kit_tiles {
                return Err(format!(
                    "{} takes no custom battle map for a {} tile: launch it at its placement (Settings > Tile, The Map context's placement)",
                    profile.display_name,
                    custom.key()
                ));
            }

            let kept = {
                let d = e.docs.find_as::<TileDocument>(id).ok_or("no tile is open")?;
                tile_settings.pack_exports.get(&d.source_key()).cloned().unwrap_or_default()
            };
            let name = if kept.name.trim().is_empty() { info.variation.clone() } else { kept.name.trim().to_owned() };
            Some((custom, self.map_inputs(e)?, kept.walls_15m.clone(), name))
        } else {
            None
        };
        let custom_map = custom_map.filter(|_| export);
        let plan = Plan {
            test_xml,
            export,
            // A combined project: the variation launched.
            inputs: self.export_inputs(e, viewed.as_deref())?,
            staging: staging.clone(),
            cells: (info.cells_x, info.cells_y),
            weather: BattleWeather::from_tile(self.weather.choice()),
            sea_surface: sea_surface.unwrap_or_default(),
            settings,
            game: profile,
            config,
            position,
            climate: alone_climate,
            zones,
            custom_map,
            vfs: e.vfs().cloned(),
            mods,
            copy_to: (!dry_run).then(|| data.join(LAUNCH_PACK)),
        };

        activity::clear();
        let now = Instant::now();
        let first = if !export {
            WRITE
        } else if plan.inputs.game.is_none() {
            GAME
        } else {
            COMPILE
        };
        let mut job = LaunchJob {
            rx: channel().1,
            game: profile,
            tile: tile.clone(),
            dry_run,
            loose,
            game_dir,
            staging,
            note,
            proton,
            started: now,
            step: first,
            step_started: now,
            took: [None; 5],
            before,
        };

        if !ask {
            // A script: at once, on this thread.
            let game = std::cell::RefCell::new(None);
            let prepared = prepare(plan, &|m| {
                if let Msg::Game(g) = m {
                    *game.borrow_mut() = Some(g);
                }
            });
            if let Some(g) = game.into_inner() {
                self.exported_game = Some(g);
            }

            return self.finish_launch(&mut job, prepared);
        }

        let (tx, rx) = channel();
        job.rx = rx;
        self.launch.worker = Some(std::thread::spawn(move || {
            let r = prepare(plan, &|m| {
                let _ = tx.send(m);
            });
            let _ = tx.send(Msg::Done(r));
        }));

        self.launch.job = Some(job);
        self.launch.progress_open = true;
        Ok(format!("preparing the launch of {tile}..."))
    }

    /// The prepared launch: a dry run's report, else (the pack copied into `data\`) the game started.
    fn finish_launch(&mut self, job: &mut LaunchJob, prepared: Result<Prepared, String>) -> Result<String, String> {
        let prepared = prepared?;
        let profile = job.game;
        let command = launch::command_line(&prepared.delivery, &prepared.mods);
        log::info(format!("launch in game: {} {command}", profile.exe));
        let mut notes = prepared.notes.join("; ");
        notes.push_str(&job.note);
        if !notes.is_empty() {
            log::info(format!("launch in game: {notes}"));
        }

        let how = match &prepared.delivery {
            Delivery::Loose(dir) => format!("loose files in {}", dir.display()),
            Delivery::Pack => format!("the launch pack {}", prepared.pack.as_ref().map_or(String::new(), |p| p.display().to_string())),
        };

        if job.dry_run {
            return Ok(format!(
                "dry run: {how}, {} mod pack(s), {}; the command line is in the log",
                prepared.mods.len(),
                prepared.xml.display()
            ));
        }

        // The launch pack is in data\ already (the work copied it).
        let data = job.game_dir.join(profile.data_dir);
        let (child, started) = match launch::start(&job.game_dir, profile, &command, job.proton.as_deref(), &job.staging) {
            Ok(c) => c,
            Err(err) => {
                let _ = launch::remove_launch_pack(&data, profile.key);
                return Err(err);
            }
        };

        log::info(format!("launch in game: started {started}"));
        self.launch.launched = Some(Running { child, game: profile.key, data, staging: job.staging.clone() });
        Ok(format!(
            "launched {} into a battle on {} ({how}, {} mod pack(s)) in {:.0} s; its files are removed when the game exits",
            profile.exe,
            prepared.folder,
            prepared.mods.len(),
            job.started.elapsed().as_secs_f32()
        ))
    }

    /// The battle's map when it is a position (`LaunchMap::MapContext`: the Map context's placement in the game's campaign map), `None` for
    /// the tile alone; with a note when the placement can't be used (the kit's maps are not in the game's packs).
    pub(crate) fn launch_position(
        &self,
        game: &GameProfile,
        location: &str,
        cells: (u32, u32),
        mode: LaunchMap,
    ) -> (Option<BattleMap>, String) {
        let (map, mut note) = self.launch_map_position(game, cells, mode);
        if map.is_none() && game.key == GameProfile::ROME_2.key {
            note.push_str(launch::ROME_2_ALONE_NOTE);
        } else if map.is_none() && launch::coastal_set(location.split('/').nth(3).unwrap_or_default()) {
            note.push_str(launch::COAST_ALONE_NOTE);
        }

        (map, note)
    }

    fn launch_map_position(&self, game: &GameProfile, cells: (u32, u32), mode: LaunchMap) -> (Option<BattleMap>, String) {
        if mode != LaunchMap::MapContext {
            return (None, String::new());
        }

        let Some((name, map, _)) = &self.context.loaded else { return (None, " (no map in the Map context: the tile alone)".to_owned()) };
        let Some(folder) = crate::context_panel::game_map_folder(name, game.campaign_battle_map) else {
            return (None, format!(" ({name} is a kit map, not in the game's packs: the tile alone)"));
        };

        let Some(spot) = self.context.spot() else { return (None, " (no placement in the Map context: the tile alone)".to_owned()) };
        let (w, h) = if matches!(spot.rotation, 0x20 | 0x80) { (cells.1, cells.0) } else { cells };
        let x = (f64::from(spot.x) + f64::from(w) / 2.0) / f64::from(map.width.max(1));
        let y = (f64::from(spot.y) + f64::from(h) / 2.0) / f64::from(map.height.max(1));
        (Some(BattleMap::Position { map: format!("{folder}/"), x, y }), String::new())
    }

    /// Each frame: once, what an editor closed while its game ran left (the launch pack, the launch folders) is removed when the game is
    /// not running; the launch being prepared moves on; a launched game that exited has its files removed.
    pub(crate) fn update_launch(&mut self, e: &mut Editor) {
        if !self.launch.swept {
            self.launch.swept = true;
            if let Some(dir) = e.settings_ref().game_dir() {
                let game = e.game();
                let data = dir.join(game.data_dir);
                let root = e.build_dir().join(STAGING);
                let left = data.join(LAUNCH_PACK).is_file() || std::fs::read_dir(&root).is_ok_and(|mut d| d.next().is_some());
                if left && launch::process_running(game.exe) != Some(true) {
                    clear_staging(&root, false);
                    match launch::remove_launch_pack(&data, game.key) {
                        Ok(Some(m)) => log::info(format!("launch in game: {m} (left by an earlier launch)")),
                        Ok(None) => {}
                        Err(err) => log::warn(format!("launch in game: {err}")),
                    }
                }
            }
        }

        self.preload_game(e);
        self.poll_launch_job(e);
        if let Some(msg) = self.launch.launched.as_mut().and_then(Running::poll) {
            self.launch.launched = None;
            log::info(format!("launch in game: {msg}"));
            e.status(&format!("Launch in game: {msg}"), false);
        }
    }

    /// Once a tile is open, reads the game's tile data on a thread (once a session: about 0.6 s), so that the first export or launch finds it
    /// read; takes it when it is.
    fn preload_game(&mut self, e: &mut Editor) {
        if !self.game_preload_tried
            && self.exported_game.is_none()
            && self.game_preload.is_none()
            && document_id(e).is_some()
            && let Some(files) = e.vfs().cloned()
        {
            self.game_preload_tried = true;
            let kits = crate::tool::kit_raws(e);
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let r = Game::from_vfs(files, &kits).map(|g| {
                    for w in &g.warnings {
                        log::warn(format!("exported tiles: {w}"));
                    }

                    Arc::new(g)
                });
                let _ = tx.send(r);
            });
            self.game_preload = Some(rx);
        }

        let Some(rx) = &self.game_preload else { return };
        match rx.try_recv() {
            Ok(Ok(g)) => {
                self.exported_game = Some(g);
                self.game_preload = None;
            }

            Ok(Err(err)) => {
                log::warn(format!("the game's tile data (for exports): {err}"));
                self.game_preload = None;
            }

            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.game_preload = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Takes the work's messages: the steps (their times), the game's data (kept), the end (the game started, the times kept).
    fn poll_launch_job(&mut self, e: &mut Editor) {
        let Some(mut job) = self.launch.job.take() else { return };
        let mut done = None;
        while let Ok(m) = job.rx.try_recv() {
            match m {
                Msg::Step(i) if i != job.step => {
                    job.took[job.step] = Some(job.step_started.elapsed().as_secs_f32());
                    job.step = i;
                    job.step_started = Instant::now();
                }

                Msg::Step(_) => {}
                Msg::Game(g) => self.exported_game = Some(g),
                Msg::Done(r) => done = Some(r),
            }
        }

        let Some(r) = done else {
            self.launch.job = Some(job);
            return;
        };

        job.took[job.step] = Some(job.step_started.elapsed().as_secs_f32());
        let ok = r.is_ok();
        job.step = START;
        job.step_started = Instant::now();
        let msg = self.finish_launch(&mut job, r);
        if !job.dry_run {
            job.took[START] = Some(job.step_started.elapsed().as_secs_f32());
        }

        if ok && msg.is_ok() {
            let took = job.took;
            e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| {
                for (i, (k, _)) in STEPS.iter().enumerate() {
                    if let Some(t) = took[i] {
                        s.launch.step_seconds.insert((*k).to_owned(), t);
                    }
                }
            });
        }

        let steps = STEPS.iter().zip(job.took).filter_map(|((k, _), t)| t.map(|t| format!("{k} {t:.1} s"))).collect::<Vec<_>>();
        log::info(format!("launch in game: steps: {}", steps.join(", ")));
        let msg = msg.unwrap_or_else(|m| format!("launch failed: {m}"));
        log::info(format!("launch in game: {msg}"));
        e.status(&msg, false);
    }

    /// The window while a launch is prepared: each step (done with its time, going on, to come), what the step going on is doing (the pieces
    /// going on, the last ones done), the time taken and left, Cancel.
    pub(crate) fn draw_launch_progress(&mut self, _e: &mut Editor) {
        const TITLE: &str = "Launching in game";
        if std::mem::take(&mut self.launch.progress_open) {
            gui::open_popup(TITLE);
        }

        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let Some(job) = &self.launch.job else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        gui::text_disabled(&format!("{} in a battle", job.tile));
        let how = if job.loose { "loose files" } else { "the launch pack" };
        gui::text_disabled(&if job.dry_run {
            format!("dry run ({how}): the game is not started")
        } else {
            format!("{how}; the game starts when they are ready")
        });
        gui::separator();
        let line = gui::text_line_height();
        for (i, (_, label)) in STEPS.iter().enumerate().filter(|&(i, _)| job.runs(i)) {
            if i == DEPS && !job.loose && job.took[DEPS].is_none() && job.step != DEPS {
                continue;
            }

            if i < job.step {
                let t = job.took[i].map_or(String::new(), |t| format!("  {t:.1} s"));
                gui::text_colored(theme::success(), &format!("{}  {label}{t}", icons::CIRCLE_CHECK));
            } else if i == job.step {
                gui::spinner(line * 0.5, 2.0, theme::text());
                gui::same_line();
                let before = job.before[i].map_or(String::new(), |b| format!(" (about {b:.0} s last time)"));
                gui::text(&format!("{label}...  {:.1} s{before}", job.step_started.elapsed().as_secs_f32()));
                draw_activity(line);
            } else {
                gui::text_disabled(&format!("      {label}"));
            }
        }

        gui::spacing();
        let elapsed = job.started.elapsed().as_secs_f32();
        let (fraction, overlay) = match job.left() {
            Some(left) => (
                elapsed / (elapsed + left).max(0.001),
                if left > 0.5 { format!("{elapsed:.0} s, about {left:.0} s left") } else { format!("{elapsed:.0} s, almost done") },
            ),
            None => {
                // No times yet: the steps done, and the current one creeping on (never quite full) so that the bar moves.
                let runs: Vec<usize> = (0..STEPS.len()).filter(|&i| job.runs(i)).collect();
                let done = runs.iter().filter(|&&i| i < job.step).count() as f32;
                let within = 1.0 - 1.0 / (1.0 + job.step_started.elapsed().as_secs_f32() / 4.0);
                (
                    (done + within * 0.9) / runs.len() as f32,
                    format!("{elapsed:.0} s (the first launch: the time is learned for the next ones)"),
                )
            }
        };

        gui::progress_bar(fraction, crate::open_progress::PROGRESS_WIDTH, &overlay);
        gui::separator();
        if gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, false) {
            // The window closes; the worker runs on to its end in the background (and may still copy the launch pack into data\),
            // but its result is dropped: the game is not started.
            log::info("launch in game: cancelled");
            self.launch.job = None;
            gui::close_current_popup();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "Closes this window; work under way finishes in the background and may still copy the launch pack, but the game is \
                 not started.",
            );
        }

        gui::end_popup();
    }

    /// The question when stray movie-type packs are in `data\`: launch anyway, or not.
    pub(crate) fn draw_launch_prompt(&mut self, e: &mut Editor) {
        const TITLE: &str = "Launch in game";
        if std::mem::take(&mut self.launch.prompt_open) {
            gui::open_popup(TITLE);
        }

        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let Some(packs) = self.launch.prompt.clone() else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        gui::text_colored(
            theme::warning(),
            &format!(
                "{}  These movie-type packs in data\\ load whatever the mod list says and can shadow the mods' files:",
                icons::TRIANGLE_ALERT
            ),
        );
        for p in &packs {
            gui::text_disabled(&format!("  {p}"));
        }

        gui::text("Move them out of data\\ to test the tile as the mods have it.");
        gui::separator();
        let mut close = false;
        let mut launch = false;
        if gui::button(&format!("{}  Launch anyway", icons::PLAY)) {
            launch = true;
            close = true;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Launches the tile with those packs left in data\\.");
        }

        gui::same_line();
        if gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, false) {
            close = true;
        }

        if close {
            self.launch.prompt = None;
            gui::close_current_popup();
        }

        gui::end_popup();
        if launch {
            let msg = self.launch_in_game(e, false, true, true).unwrap_or_else(|m| format!("launch failed: {m}"));
            e.status(&msg, false);
        }
    }
}

/// What the step going on is doing: the pieces going on (several at once on the thread pool), then the last ones done with their times.
pub(crate) fn draw_activity(line: f32) {
    const RECENT: usize = 6;
    let s = activity::snapshot();
    let indent = line * 1.6;
    for (label, t) in &s.active {
        gui::set_cursor_pos_x(indent);
        gui::spinner(line * 0.35, 1.5, theme::dim());
        gui::same_line();
        gui::text_colored(theme::dim(), &format!("{label}  {t:.1} s"));
    }

    for (label, t) in s.done.iter().rev().take(RECENT) {
        gui::set_cursor_pos_x(indent);
        gui::text_disabled(&format!("{}  {label}  {t:.1} s", icons::CHECK));
    }

    if s.done.len() > RECENT {
        gui::set_cursor_pos_x(indent);
        gui::text_disabled(&format!("    and {} more done", s.done.len() - RECENT));
    }
}
