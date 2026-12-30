//! Launch in game at a battle catchment area: the battle setup dialog (`wce_tool_ui::launch_dialog`, the Tile tool's too) with what the
//! map has there, the question about stray packs, then the launch with the map's last export, or after one (`crate::launch`).

use wce_launch::config::{self, BattleType, LaunchConfig};
use wce_launch::launch::Running;
use wce_tile::ted_scene::TedScene;
use wce_tool_ui::launch_dialog::{self as dialog, Bastions, LaunchUi, Outcome, Setup, Words};

use super::*;
use crate::launch::{Launch, Spot};

/// The title of the question about stray movie-type packs.
const QUESTION: &str = "Launch in game##stray_packs";

const WORDS: Words = Words {
    map_type: "The kind of map the battle is fought on. The area's own type is chosen first.",
    placement: "",
    automatic: "Automatic",
    environment: "The battle's .environment file; automatic: the weather chosen for the view, else a dry summer day of the climate there.",
    environment_reset: "Back to the automatic weather.",
    time_of_day: "Day or night; automatic: the weather file's own.",
    precipitation: "The precipitation; automatic: the weather file's own.",
    season: "The season; automatic: the weather file's own.",
    launch: "Keeps this setup as this area's last, exports the map when it changed, and starts the game in the battle.",
};

/// Launch in game's state.
#[derive(Default)]
pub(super) struct Launching {
    ui: LaunchUi,

    /// Where the open dialog launches.
    spot: Option<Spot>,

    /// The launch waiting for its export.
    pub after_export: Option<Launch>,
    pub running: Option<Running>,

    /// The stray movie-type packs asked about, and the launch that waits for the answer; whether the question is to be opened.
    question: Option<(Vec<String>, Launch)>,
    question_opens: bool,
}

/// An area's name as a file's.
fn file_of(name: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' }).collect();
    if s.is_empty() { "area".to_owned() } else { s }
}

/// The escalations and the bastions of the tiles at a spot: the first source's project of each, and the packs' escalations. The bastions
/// are not known when no project of them is there.
fn walls(e: &Editor, s: &Spot) -> (Vec<String>, Option<Bastions>) {
    let roots = kit_roots(e);
    let files = e.files();
    let (mut escalations, mut bastions) = (vec![], None::<Bastions>);
    for (location, variation) in &s.tiles {
        let project = wce_tile::sources::find_tile(&roots, location, variation).and_then(|dir| {
            let file = ["tile.wce", "tile.ted"].iter().find_map(|f| wce_tile::sources::file_any_case(&dir, f))?;
            TedScene::parse(std::fs::read(file).ok()?).ok()
        });
        if let Some(sc) = project {
            escalations.extend(dialog::layer_escalations(&sc));
            let found = dialog::bastions(&sc);
            let all = bastions.get_or_insert_with(Bastions::default);
            all.always += found.always;
            for (k, n) in found.by_escalation {
                *all.by_escalation.entry(k).or_default() += n;
            }
        }

        if let Some(f) = &files {
            escalations.extend(wce_game_lists::tile_upgrades::escalations(f.as_ref(), &format!("{location}/{variation}")));
        }
    }

    dialog::sort_escalations(&mut escalations);
    (escalations, bastions)
}

impl TerrainTool {
    /// Where Launch in game would start a battle: at a BCA (`id`, else the selected one, else the first).
    fn launch_spot(&self, e: &Editor, id: Option<u64>) -> Result<Spot, String> {
        if self.launching.running.is_some() {
            return Err("the game launched before is still running".to_owned());
        }

        let name = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?.name.clone();
        if map_kind(&name).0 == MapKind::Campaign {
            return Err("Launch in game starts a battle: a campaign map's export is a mod pack to load in the launcher".to_owned());
        }

        crate::launch::spot(e, self.shown, id)
    }

    /// The battle weather chosen for the view.
    fn battle_weather(&self, e: &Editor) -> Option<String> {
        self.weather.clone().filter(|w| !e.scene.campaign && w.ends_with(".environment"))
    }

    /// Opens Launch in game...: the area's last setup, else the preset with the area's own type.
    pub(crate) fn open_launch_dialog(&mut self, e: &mut Editor, id: Option<u64>) -> Result<String, String> {
        let spot = self.launch_spot(e, id)?;
        self.open_launch_dialog_at(e, spot)
    }

    /// The same for a case of the settlements' battle tiles.
    pub(crate) fn open_launch_case(&mut self, e: &mut Editor, case: crate::launch::Case) -> Result<String, String> {
        let area = crate::launch::area_on(e, self.shown, case.rect)?;
        self.launch_spot(e, Some(area))?;
        let spot = crate::launch::case_spot(e, self.shown, case)?;
        self.open_launch_dialog_at(e, spot)
    }

    /// The dialog, or the question after it, is open.
    pub(crate) fn launch_asks(&self) -> bool {
        self.launching.ui.dialog.is_some() || self.launching.question.is_some()
    }

    fn open_launch_dialog_at(&mut self, e: &mut Editor, spot: Spot) -> Result<String, String> {
        let map = map_kind(&e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?.name).1.to_owned();
        let files = e.files().ok_or("the game's packs are not mounted (setup <game folder>)")?;
        // (The settlements' cases share one: they are tried one after another.)
        let kept = if spot.case.is_some() { "settlement tiles".to_owned() } else { file_of(&spot.name) };
        let path = config::config_path(&e.projects_dir(), e.game().key, &format!("battles/{map}"), &kept);
        let battle = BattleType::of_xml_type(&spot.kind);
        let config = LaunchConfig::load(&path)?.unwrap_or_else(|| LaunchConfig { battle, ..dialog::preset(e) });
        let (escalations, bastions) = walls(e, &spot);
        let environment = self.battle_weather(e).or_else(|| crate::launch_weather::weather(&*files, &spot.climate)).unwrap_or_default();
        let setup = Setup {
            title: spot.case.clone().unwrap_or_else(|| format!("{map} / {} ({})", spot.name, spot.kind)),
            path,
            map_type: config.battle.or(battle).map(BattleType::map_type),
            config,
            battle,
            variation: None,
            variations: vec![],
            places: &[],
            place: 0,
            placed: true,
            bastions,
            zones: vec![],
            escalations,
            escalation_needed: false,
            environments: Self::battle_weathers(e),
            environment,
            winds: dialog::winds(e),
            words: &WORDS,
        };
        let title = setup.title.clone();
        self.launching.ui.open(e, setup);
        self.launching.spot = Some(spot);
        Ok(format!("Launch in game's dialog is open: {title}"))
    }

    /// Launch in game... from a panel or a menu: opens the dialog, or says why not.
    pub(crate) fn launch_clicked(&mut self, e: &mut Editor, id: Option<u64>) {
        if let Err(err) = self.open_launch_dialog(e, id) {
            e.status(&format!("launch in game: {err}"), true);
        }
    }

    /// The dialog's launch, its setup kept as the area's last. `ask`: stray packs open the question instead of failing.
    fn launch_from_dialog(&mut self, e: &mut Editor, dry_run: bool, ignore_movie_packs: bool, ask: bool) -> Result<String, String> {
        let setup = self.launching.ui.take_checked(e)?;
        let spot = self.launching.spot.take().ok_or("the Launch in game dialog is not open")?;
        let launch = Launch { spot, config: setup.config, weather: self.battle_weather(e), dry_run, ignore_movie_packs };
        let stray = if ask { crate::launch::stray_packs(e) } else { vec![] };
        if !stray.is_empty() {
            self.launching.question = Some((stray, launch));
            self.launching.question_opens = true;
            return Ok("movie-type packs in data\\: the question is open".to_owned());
        }

        self.launch(e, launch)
    }

    /// The `terrain_launch` command: a battle at a BCA (`id`, else the selected one, else the first) with the fixed setup.
    pub(crate) fn launch_fixed(&mut self, e: &mut Editor, id: Option<u64>, dry_run: bool, ignore: bool) -> Result<String, String> {
        let spot = self.launch_spot(e, id)?;
        let config = crate::launch::fixed(e, &spot);
        let weather = self.battle_weather(e);
        self.launch(e, Launch { spot, config, weather, dry_run, ignore_movie_packs: ignore })
    }

    /// Launches with the shown map's last export when it is of this map and the map has not changed since, else after an export.
    fn launch(&mut self, e: &mut Editor, launch: Launch) -> Result<String, String> {
        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        // The project's own tile_upgrades.xml goes with the map, and is no edit of it.
        let own = own_upgrades_file(e);
        let same = |x: &crate::export::Exported| {
            x.elsewhere.iter().find(|f| f.0 == wce_game_lists::tile_upgrades::FILE).map(|f| &f.1) == own.as_ref()
        };
        let fresh = self
            .exported
            .as_ref()
            .is_some_and(|x| x.map == d.name && x.revision == wce_editor_core::document::Document::history(d).version() && same(x));
        if !fresh {
            let m = self.start_export(e, e.build_dir().join("terrain_export"))?;
            self.launching.after_export = Some(launch);
            return Ok(format!("{m} (then the launch)"));
        }

        self.launch_now(e, &launch)
    }

    pub(super) fn launch_now(&mut self, e: &mut Editor, launch: &Launch) -> Result<String, String> {
        let x = self.exported.clone().ok_or("no export")?;
        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        let (w, h) = (d.placed.width, d.placed.height);
        let p = crate::launch::prepare(e, &x, w, h, launch)?;
        let spot = &launch.spot;
        let mut at = format!("{} ({}) at cell {:.0}, {:.0}", spot.name, spot.kind, spot.cell.0, spot.cell.1);
        if let Some(case) = &spot.case {
            at += &format!(" [{case}]");
        }

        if launch.dry_run {
            let xml = e.build_dir().join("dry_wce_launch.xml");
            let _ = std::fs::write(&xml, &p.xml);
            return Ok(format!(
                "dry run: {} at {at}: the pack {}, the battle {}; command line: {}",
                x.map,
                p.pack.display(),
                xml.display(),
                p.command
            ));
        }

        let (running, started) = crate::launch::start(e, &p)?;
        self.launching.running = Some(running);
        Ok(format!("launched {started} into a battle on {} at {at}; the launch pack is removed when the game exits", x.map))
    }

    /// The game launched, when it exits: its pack removed.
    pub(super) fn follow_launch(&mut self, e: &mut Editor) {
        if let Some(m) = self.launching.running.as_mut().and_then(Running::poll) {
            self.launching.running = None;
            e.status(&format!("Launch in game: {m}"), false);
        }
    }

    /// The dialog, and the question about stray packs.
    pub(super) fn draw_launch_dialog(&mut self, e: &mut Editor) {
        if self.shown == 0 {
            self.launching.ui.dialog = None;
        }

        let can_launch = self.export.is_none() && self.launching.running.is_none();
        if self.launching.ui.draw(e, can_launch) == Outcome::Launch {
            let said = self.launch_from_dialog(e, false, false, true);
            Self::say_launch(e, said);
        }

        self.draw_launch_question(e);
    }

    fn say_launch(e: &mut Editor, said: Result<String, String>) {
        match said {
            Ok(m) => e.status(&m, false),
            Err(err) => e.status(&format!("launch in game: {err}"), true),
        }
    }

    /// The question when stray movie-type packs are in `data\`: launch anyway, or not. Asked before the export, which takes a while.
    fn draw_launch_question(&mut self, e: &mut Editor) {
        if std::mem::take(&mut self.launching.question_opens) {
            gui::open_popup(QUESTION);
        }

        if !gui::begin_popup_modal(QUESTION, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        gui::text_colored(
            theme::warning(),
            &format!(
                "{}  These movie-type packs in data\\ load whatever the mod list says and can shadow the mods' files:",
                icons::TRIANGLE_ALERT
            ),
        );
        for p in self.launching.question.iter().flat_map(|q| &q.0) {
            gui::text_disabled(&format!("  {p}"));
        }

        gui::text("Move them out of data\\ to test the map as the mods have it.");
        gui::separator();
        let launch = gui::button(&format!("{}  Launch anyway", icons::PLAY));
        if gui::is_item_hovered() {
            gui::set_tooltip("Launches the battle with those packs left in data\\.");
        }

        gui::same_line();
        let cancel = gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, false);
        let mut asked = None;
        if launch || cancel || self.launching.question.is_none() {
            asked = self.launching.question.take().filter(|_| launch);
            gui::close_current_popup();
        }

        gui::end_popup();
        if let Some((_, l)) = asked {
            let said = self.launch(e, Launch { ignore_movie_packs: true, ..l });
            Self::say_launch(e, said);
        }
    }

    /// The `terrain_launch_dialog` command: opens the dialog at a BCA, does what its clicks do, or launches it.
    pub(crate) fn launch_dialog_command(&mut self, e: &mut Editor, a: &[String]) -> Result<String, String> {
        match a.first().map(String::as_str) {
            Some("open") => self.open_launch_dialog(e, a.get(1).and_then(|v| u64::from_str_radix(v, 16).ok())),
            Some("launch") => {
                self.launching.ui.poll_lists(e, true);
                let has = |w: &str| a.iter().any(|x| x == w);
                self.launch_from_dialog(e, has("--dry-run"), has("--ignore-movie-packs"), false)
            }
            _ => self.launching.ui.command(e, a),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_areas_name_is_a_files() {
        assert_eq!(super::file_of("BCA 01102"), "BCA 01102");
        assert_eq!(super::file_of("a/b:c"), "a_b_c");
        assert_eq!(super::file_of(" "), "area");
    }
}
