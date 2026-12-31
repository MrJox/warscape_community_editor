//! Tile > Launch in game...: the battle setup dialog (`wce_tool_ui::launch_dialog`) of the open variation: its last launch's
//! configuration, else the preset, with what the tile has (its variations, bastions, escalations, deployment zones) and where it can be
//! fought. Launch saves the configuration as the variation's last one and launches it (`launch_prompt.rs`). Every action is also the
//! `launch_dialog` command's.

use wce_editor::editor::Editor;
use wce_launch::config::{BattleType, MapType};
use wce_tool_ui::launch_dialog::{self as dialog, Outcome, Place, Setup, Words};

use crate::launch_prompt::ConfigSource;
use crate::settings::{LaunchMap, SETTINGS_ID, TileSettings};
use crate::tool::{TileTool, document};

/// Where a tile can be fought at, in [`LaunchMap`]'s order.
const PLACES: [Place; 2] = [
    Place { key: "tile", label: "Tile alone", tip: "The tile as its own custom battle map, in the editor's climate." },
    Place {
        key: "context",
        label: "Map context placement",
        tip: "The tile at the Map context's placement in its campaign map (its neighbours, the map's climate); alone without one.",
    },
];

const WORDS: Words = Words {
    map_type: "The tile's custom battle map type. Export to mod pack uses it too.",
    placement: " Fought at the tile's Map context placement, where the sea has its level.",
    automatic: "Editor's",
    environment: "The battle's .environment file; the editor's: the one the tile is lit with.",
    environment_reset: "Back to the editor's weather.",
    time_of_day: "Day or night; the editor's: its weather list's filter.",
    precipitation: "The precipitation; the editor's: its weather list's filter.",
    season: "The season; the editor's: its terrain look's.",
    launch: "Keeps this setup as the variation's last (Launch in game (Quick) launches it again) and starts the game in the battle.",
};

fn place_of(map: LaunchMap) -> usize {
    usize::from(map == LaunchMap::MapContext)
}

fn map_of(place: usize) -> LaunchMap {
    if place == 1 { LaunchMap::MapContext } else { LaunchMap::Tile }
}

impl TileTool {
    /// Opens Tile > Launch in game...: the variation's (`variation`, else the tile's) last configuration, else the preset.
    ///
    /// # Errors
    ///
    /// A game whose battles the editor can't start yet, no tile open, or the kept configuration can't be read.
    pub(crate) fn open_launch_dialog(&mut self, e: &mut Editor, variation: Option<&str>) -> Result<(), String> {
        crate::tool::can_start_battles(e)?;
        let (path, config, _) = self.launch_config(e, variation)?;
        let d = document(e).ok_or("no tile is open")?;
        let info = d.project().info.clone();
        let variations = d.tile().variations().to_vec();
        let variation = variation.filter(|v| variations.iter().any(|x| x == v)).map(str::to_owned);
        let bastions = Some(dialog::bastions(d.tile().tscene()));
        let zones = crate::launch_prompt::tile_zones(d, variation.as_deref(), (info.cells_x, info.cells_y))
            .map(|z| crate::launch_prompt::zone_alliances(&z))
            .unwrap_or_default();
        let title = {
            let tile = info.location.replace('\\', "/");
            let tile = tile.rsplit('/').next().unwrap_or_default().to_owned();
            format!("{tile} / {}", variation.clone().unwrap_or_else(|| info.variation.clone()))
        };
        let mut escalations = dialog::layer_escalations(d.tile().tscene());
        let location = info.location.replace('\\', "/").to_lowercase();
        if let Some(files) = e.files() {
            let shown = variation.clone().unwrap_or_else(|| info.variation.clone());
            escalations.extend(wce_game_lists::tile_upgrades::escalations(files.as_ref(), &format!("{location}/{shown}")));
        }

        dialog::sort_escalations(&mut escalations);
        let environments = self.weather.environments();
        let environment = self.weather.choice().file.clone();
        let winds = dialog::winds(e);
        let map = e.tool_settings::<TileSettings>(SETTINGS_ID).launch.map;
        let map_type = config.battle.map(BattleType::map_type).or_else(|| {
            let id = crate::tool::document_id(e)?;
            crate::launch_prompt::kept_map_type(e, id).and_then(MapType::of_key)
        });
        let setup = Setup {
            title,
            path,
            config,
            battle: None,
            variation,
            variations,
            places: &PLACES,
            place: place_of(map),
            placed: false,
            bastions,
            zones,
            map_type,
            escalations,
            escalation_needed: true,
            environments,
            environment,
            winds,
            words: &WORDS,
        };
        self.launch.setup.open(e, setup);
        self.update_launch_place(e);
        Ok(())
    }

    /// Where the dialog's battle is: at the Map context's placement or alone.
    fn update_launch_place(&mut self, e: &mut Editor) {
        let Some(place) = self.launch.setup.dialog.as_ref().map(|d| d.setup.place) else { return };
        let Some(info) = document(e).map(|t| t.project().info.clone()) else { return };
        let location = info.location.replace('\\', "/").to_lowercase();
        let (position, _) = self.launch_position(e.game(), &location, (info.cells_x, info.cells_y), map_of(place));
        if let Some(d) = self.launch.setup.dialog.as_mut() {
            d.setup.placed = position.is_some();
        }
    }

    /// Launch: the configuration kept as the variation's last one, its type as the tile's (decision 12), then Launch in game with it.
    /// `dry_run`: everything but the game. The message, or why not.
    fn launch_from_dialog(&mut self, e: &mut Editor, dry_run: bool, ask: bool) -> Result<String, String> {
        let battle = self.launch.setup.dialog.as_ref().ok_or("the Launch in game dialog is not open")?.setup.config.battle;
        if let Some(t) = battle {
            Self::remember_map_type(e, t.map_type().key());
        }

        let s = self.launch.setup.take_checked(e)?;
        let map = map_of(s.place);
        self.launch.config = Some(ConfigSource::File(s.path));
        self.launch.variation = s.variation;
        self.launch.map = Some(map);
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.launch.map = map);
        if ask && self.terrain_blocked(e, crate::terrain_prompt::Then::Launch) {
            return Ok("the terrain can't be compiled: the question is open".to_owned());
        }

        self.launch_in_game(e, dry_run, false, ask)
    }

    /// Launch in game (Quick, decision 5): the variation's (`variation`, else the tile's) last configuration launched again. Without one,
    /// or with an error in it now (a mod not loaded, a unit gone), the dialog opens instead, its checks showing why. `dry_run`: everything
    /// but the game. The message, or why not.
    pub(crate) fn launch_quick(&mut self, e: &mut Editor, variation: Option<&str>, dry_run: bool, ask: bool) -> Result<String, String> {
        let (_, _, kept) = self.launch_config(e, variation)?;
        self.open_launch_dialog(e, variation)?;
        if !kept {
            return Ok("this variation has no last launch yet: set the battle up in the dialog".to_owned());
        }

        if let Some(p) = self.launch.setup.first_error(e) {
            return Ok(format!("the last launch can't start now ({p}): the dialog is open"));
        }

        self.launch_from_dialog(e, dry_run, ask)
    }

    /// Whether a launch can start: a game whose battles the editor starts, a tile open, no launch being prepared or running, the dialog
    /// not open.
    pub(crate) fn can_launch(&self, e: &mut Editor) -> bool {
        crate::tool::can_start_battles(e).is_ok()
            && document(e).is_some()
            && self.launch.launched.is_none()
            && self.launch.job.is_none()
            && self.launch.setup.dialog.is_none()
    }

    /// Launch in game (Quick) from the menu or its key (`variation`: a combined project's), the outcome in the status bar.
    pub(crate) fn quick_launch(&mut self, e: &mut Editor, variation: Option<&str>) {
        self.launch.variation = variation.map(str::to_owned);
        match self.launch_quick(e, variation, false, true) {
            Ok(m) => e.status(&m, false),
            Err(m) => e.status(&format!("launch failed: {m}"), true),
        }
    }

    /// Launch in game (Quick)'s tooltip: what the variation's last launch was, and when. None: it has none. The factions' names once the
    /// game's lists are read (asked for here; a script waits for them).
    pub(crate) fn quick_summary(&mut self, e: &mut Editor, variation: Option<&str>) -> Option<String> {
        let (path, c, kept) = self.launch_config(e, variation).ok()?;
        if !kept {
            return None;
        }

        Some(self.launch.setup.summary(e, &path, &c))
    }

    pub(crate) fn draw_launch_dialog(&mut self, e: &mut Editor) {
        if document(e).is_none() {
            self.launch.setup.dialog = None;
        }

        self.update_launch_place(e);
        let can_launch = self.launch.job.is_none() && self.launch.launched.is_none();
        match self.launch.setup.draw(e, can_launch) {
            Outcome::None => {}
            Outcome::Launch => {
                let msg = self.launch_from_dialog(e, false, true).unwrap_or_else(|m| format!("launch failed: {m}"));
                e.status(&msg, false);
            }
            Outcome::Variation(v) => {
                if let Err(m) = self.open_launch_dialog(e, Some(&v)) {
                    e.status(&format!("launch dialog: {m}"), true);
                }
            }
        }
    }

    /// The `launch_dialog` command: opens, edits, shows, checks, launches or closes the dialog, as its clicks do.
    pub(crate) fn launch_dialog_command(&mut self, e: &mut Editor, a: &[String]) -> Result<String, String> {
        let variation = a.iter().position(|x| x == "--variation").and_then(|i| a.get(i + 1)).cloned();
        let dry = a.iter().any(|x| x == "--dry-run");
        match a.first().map(String::as_str) {
            Some("open") => {
                self.open_launch_dialog(e, variation.as_deref())?;
                Ok("Launch in game's dialog is open".to_owned())
            }
            Some("quick") => self.launch_quick(e, variation.as_deref(), dry, false),
            Some("summary") => Ok(self.quick_summary(e, variation.as_deref()).unwrap_or_else(|| "no last launch".to_owned())),
            Some("launch") => {
                self.launch.setup.poll_lists(e, true);
                self.update_launch_place(e);
                self.launch_from_dialog(e, dry, false)
            }
            _ => {
                self.update_launch_place(e);
                self.launch.setup.command(e, a)
            }
        }
    }
}
