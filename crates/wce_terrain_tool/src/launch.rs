//! Launch in game (docs/plans/terrain_editor.md, Phase 7): the shown kit map's export (`crate::export`) in the launch pack, with a battle
//! at a battle catchment area the user picks: the Tile tool's launch (`wce_launch::launch`: the battle XML, the launch pack, the
//! command line, the start, the clean-up when the game exits) with the battle map `terrain/battles/<map>/` and the BCA's centre as the
//! tile map position. The battle's setup is the dialog's (`tool/launching.rs`), or [`fixed`], a script's.

use std::path::PathBuf;

use wce_editor::editor::Editor;
use wce_launch::LaunchArmy;
use wce_launch::config::{BattleType, LaunchConfig};
use wce_launch::launch::{self, Battle, BattleMap, BattleWeather, Delivery, LAUNCH_PACK, Running};
use wce_scene::render_scene::DocumentId;
use wce_terrain::terry::EntityKind;
use wce_terrain_editor::MapDocument;

/// Where a launch's battle is: a BCA's centre cell, its type and its size in cells. Its own rectangle's, not its `Catchment Region`'s: that
/// is the part of the campaign map that fights there. The game loads 2048 units (8 cells) of ground for a battle XML, and a playable area
/// beyond them gives the minimap broken edges (docs/re/battle_xml.md).
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub cell: (f64, f64),
    pub kind: String,
    pub cells: (u32, u32),
    pub name: String,

    /// The climate of the tile at its centre (empty: none the database knows).
    pub climate: String,

    /// The tiles there (location, variation).
    pub tiles: Vec<(String, String)>,

    /// The minimap pictures the launch carries, turned as their tiles are.
    pub radars: Vec<(String, Vec<u8>)>,

    /// A settlement's battle as the campaign makes it: the groups of `tile_upgrades.xml` it asks for, in their order, and whose it is, told.
    pub groups: Vec<String>,
    pub case: Option<String>,
}

/// A case of the settlements' battle tiles (`town_upgrades`): the painted tile's cells, the groups, the tile they make, and the case, told.
pub struct Case {
    pub rect: [i32; 4],
    pub groups: Vec<String>,
    pub tile: String,
    pub told: String,
}

/// The settlement battle area on a tile: a siege's before the others.
///
/// # Errors
///
/// None is there.
pub fn area_on(e: &Editor, doc: DocumentId, rect: [i32; 4]) -> Result<u64, String> {
    const KINDS: [&str; 4] = ["settlement_standard", "port_assault", "settlement_unfortified", "unfortified_port"];
    let d = e.docs.find_as::<MapDocument>(doc).ok_or("no map shown")?;
    let p = d.project().ok_or("this map has no .terry project")?;
    let (w, h) = (f64::from(d.placed.width / 2), f64::from(d.placed.height / 2));
    let on = |id: u64| {
        let pos = p.world_position(id);
        let (x, y) = ((pos[0] / 256.0 + w).floor() as i32, (h - pos[2] / 256.0).floor() as i32);
        rect[0] <= x && x < rect[2] && rect[1] <= y && y < rect[3]
    };
    let found = p.entities.iter().filter_map(|x| {
        let EntityKind::Bca(kind) = p.kind(x) else { return None };
        let at = KINDS.iter().position(|k| *k == kind)?;
        on(x.id).then_some((at, x.id))
    });
    found.min().map(|f| f.1).ok_or_else(|| "no settlement battle area is on its tile: generate the areas, or make one there".to_owned())
}

/// The spot of a case, at its settlement's battle area.
///
/// # Errors
///
/// As [`area_on`].
pub fn case_spot(e: &Editor, doc: DocumentId, case: Case) -> Result<Spot, String> {
    let mut s = spot(e, doc, Some(area_on(e, doc, case.rect)?))?;
    let d = e.docs.find_as::<MapDocument>(doc).ok_or("no map shown")?;
    let tile = case.tile.replace('\\', "/");
    s.tiles = tile.rsplit_once('/').map(|(l, v)| (l.to_owned(), v.to_owned())).into_iter().collect();
    s.radars = radars(e, d, (s.cell.0.floor() as i32, s.cell.1.floor() as i32), Some(&(case.rect, tile)));
    s.groups = case.groups;
    s.case = Some(case.told);
    Ok(s)
}

fn radars(e: &Editor, d: &MapDocument, cell: (i32, i32), upgraded: Option<&([i32; 4], String)>) -> Vec<(String, Vec<u8>)> {
    let (radars, bad) = e.files().map(|f| crate::launch_radar::turned(f.as_ref(), &d.placed, cell, upgraded)).unwrap_or_default();
    for m in bad {
        wce_foundation::log::warn(format!("launch in game: the minimap: {m}"));
    }
    radars
}

/// The BCA to launch at: the selected one (or the BCA of a selected region or zone), else the one given by id, else the first.
///
/// # Errors
///
/// No map, no `.terry`, no BCA.
pub fn spot(e: &Editor, doc: DocumentId, id: Option<u64>) -> Result<Spot, String> {
    let d = e.docs.find_as::<MapDocument>(doc).ok_or("no map shown")?;
    let p = d.project().ok_or("this map has no .terry project")?;
    let is_bca = |i: u64| p.entity(i).is_some_and(|x| matches!(p.kind(x), EntityKind::Bca(_)));
    let up = |mut i: u64| {
        for _ in 0..4 {
            if is_bca(i) {
                return Some(i);
            }

            i = p.parent_of(i)?;
        }

        None
    };

    let selected = e.selection.items().iter().filter(|s| s.doc == doc).find_map(|s| up(s.item));
    let first = p.entities.iter().find(|x| matches!(p.kind(x), EntityKind::Bca(_))).map(|x| x.id);
    let bca = id.and_then(up).or(selected).or(first).ok_or("the map has no battle catchment area to launch at")?;
    let x = p.entity(bca).ok_or("no such entity")?;
    let EntityKind::Bca(kind) = p.kind(x) else { return Err("not a battle catchment area".to_owned()) };
    let pos = p.world_position(bca);
    let (w, h) = (f64::from(d.placed.width / 2), f64::from(d.placed.height / 2));
    let size = p.rectangle(x).unwrap_or([2048.0, 2048.0]);
    let cell = (pos[0] / 256.0 + w, h - pos[2] / 256.0);
    let (cx, cy) = (cell.0.floor() as i32, cell.1.floor() as i32);
    let on = |r: [i32; 4]| r[0] <= cx && cx < r[2] && r[1] <= cy && cy < r[3];
    let here: Vec<_> = d.placed.placements.iter().filter(|p| on(p.rect())).collect();
    let climate = here.first().and_then(|p| d.placed.climate_of(p));
    let tiles = here.iter().map(|p| (p.location.replace('\\', "/").to_lowercase(), p.variation.to_string())).collect();
    let radars = radars(e, d, (cx, cy), None);

    Ok(Spot {
        cell,
        kind,
        cells: ((size[0] / 256.0).round().max(1.0) as u32, (size[1] / 256.0).round().max(1.0) as u32),
        name: x.name.clone(),
        climate: climate.unwrap_or_default().to_owned(),
        tiles,
        radars,
        groups: vec![],
        case: None,
    })
}

/// A script's setup: the preset's armies straight into battle, a settlement's area as a siege.
pub fn fixed(e: &Editor, s: &Spot) -> LaunchConfig {
    let army = LaunchArmy::default().resolved(&e.game().launch);
    LaunchConfig {
        battle: Some(if s.kind.starts_with("settlement") { BattleType::SettlementStandard } else { BattleType::LandNormal }),
        skip_deployment: true,
        ..LaunchConfig::preset(&army)
    }
}

/// A launch asked for: where, its setup, and the weather when the setup names none (the view's; none: the climate's summer day).
#[derive(Clone, Debug)]
pub struct Launch {
    pub spot: Spot,
    pub config: LaunchConfig,
    pub weather: Option<String>,
    pub dry_run: bool,
    pub ignore_movie_packs: bool,
}

/// The battle's XML at a spot of a map `w` x `h` cells.
///
/// # Errors
///
/// No weather file for it in the packs: the game would crash.
pub fn battle_xml(e: &mut Editor, map: &str, w: u32, h: u32, l: &Launch) -> Result<String, String> {
    let (s, config) = (&l.spot, &l.config);
    if !s.groups.is_empty() && !config.battle.is_some_and(BattleType::settlement) {
        return Err("a settlement's tile is tried in a settlement's battle: choose one of those types".to_owned());
    }

    // The settlement's groups before the escalation, as the campaign asks for them.
    let config = &LaunchConfig { tile_upgrades: s.groups.iter().chain(&config.tile_upgrades).cloned().collect(), ..config.clone() };
    let files = e.files().ok_or("the game's packs are not mounted")?;
    let chosen = Some(config.weather.environment.clone()).filter(|f| !f.is_empty()).or_else(|| l.weather.clone());
    let environment = chosen
        .or_else(|| crate::launch_weather::weather(&*files, &s.climate))
        .ok_or_else(|| format!("no weather file in the packs for a battle in the climate '{}': the game would crash", s.climate))?;
    let profile = e.game();
    let sea_surface = e.renderer().and_then(|r| {
        let wind = r.settings.sea_state.clone();
        r.sea_surface_of(&wind)
    });
    let described = crate::launch_weather::described(&*files, &environment);
    let weather = BattleWeather { climate: s.climate.clone(), ..BattleWeather::from_tile(&described) };
    Ok(launch::battle_xml(&Battle {
        map: BattleMap::Position {
            map: format!("terrain/battles/{map}/"),
            x: s.cell.0 / f64::from(w.max(1)),
            y: s.cell.1 / f64::from(h.max(1)),
        },
        cells: s.cells,
        weather,
        sea_surface: sea_surface.unwrap_or_default(),
        config,
        facts: &profile.launch,
        zones: &[],
    }))
}

/// A launch made ready: the pack in `data\` and the command line; a dry run stops here (the pack written into the project's build folder).
pub struct Prepared {
    pub command: String,
    pub pack: PathBuf,
    pub xml: String,
}

/// The movie-type packs in `data\` that are neither the game's nor the editor's: they load whatever the mod list says.
pub fn stray_packs(e: &Editor) -> Vec<String> {
    let profile = e.game();
    let Some(game_dir) = e.settings_ref().game_dir() else { return vec![] };
    launch::stray_movie_packs(&game_dir.join(profile.data_dir), &profile.release_pack_names(&game_dir))
}

/// Writes the launch pack (the export's files under `terrain/battles/<map>/`, the battle XML) and the command line.
///
/// # Errors
///
/// No game folder, the game running, Steam not running, stray movie-type packs (unless `ignore_movie_packs`), a launch pack the editor
/// did not write, no weather file for the place, the pack not written.
pub fn prepare(e: &mut Editor, x: &crate::export::Exported, w: u32, h: u32, l: &Launch) -> Result<Prepared, String> {
    let &Launch { ref spot, dry_run, ignore_movie_packs, .. } = l;
    let profile = e.game();
    let game_dir = e.settings_ref().game_dir().ok_or("no game folder (setup <game folder>)")?;
    let data = game_dir.join(profile.data_dir);
    if !dry_run {
        launch::preflight(&game_dir, profile)?;
        let stray = stray_packs(e);
        if !stray.is_empty() && !ignore_movie_packs {
            return Err(format!(
                "movie-type packs in data\\ may shadow the mods' files: {}; move them out, or launch anyway (--ignore-movie-packs)",
                stray.join(", ")
            ));
        }

        if let Some(m) = launch::remove_launch_pack(&data, profile.key)? {
            wce_foundation::log::info(format!("launch in game: {m} (left by an earlier launch)"));
        }
    }

    let xml = battle_xml(e, &x.map, w, h, l)?;
    let pack = if dry_run { e.build_dir().join(format!("dry_{LAUNCH_PACK}")) } else { data.join(LAUNCH_PACK) };
    if let Some(p) = pack.parent() {
        std::fs::create_dir_all(p).map_err(|err| format!("{}: {err}", p.display()))?;
    }

    let mut files = crate::export::pack_files(&x.map, &x.files, &x.elsewhere);
    files.extend(spot.radars.iter().cloned());
    launch::write_launch_pack(&pack, profile.key, files, &xml)?;
    Ok(Prepared { command: launch::command_line(&Delivery::Pack, &e.found_mod_packs()), pack, xml })
}

/// Starts the game with a prepared launch.
///
/// # Errors
///
/// The game could not be started (the launch pack is removed then).
pub fn start(e: &Editor, p: &Prepared) -> Result<(Running, String), String> {
    let profile = e.game();
    let game_dir = e.settings_ref().game_dir().ok_or("no game folder")?;
    let data = game_dir.join(profile.data_dir);
    let staging = e.build_dir().join("launch").join("terrain");
    let _ = std::fs::create_dir_all(&staging);
    wce_foundation::log::info(format!("launch in game: {} {}", profile.exe, p.command));
    let proton = e.tool_settings::<launch::ProtonChoice>(launch::PROTON_SETTINGS).launch.proton;
    match launch::start(&game_dir, profile, &p.command, proton.as_deref(), &staging) {
        Ok((child, started)) => Ok((Running { child, game: profile.key, data, staging }, started)),
        Err(err) => {
            let _ = launch::remove_launch_pack(&data, profile.key);
            Err(err)
        }
    }
}
