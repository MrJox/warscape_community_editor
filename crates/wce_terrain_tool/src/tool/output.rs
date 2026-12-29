//! A map's built files, and Launch in game with them.

use super::*;

/// The File > Export > Built files entry's key for its last destination (`Editor::export_dir`).
pub(super) const EXPORT_KEY: &str = "terrain";

pub(super) const EXPORT_TIP: &str = "What BOB_Terrain builds (tile map, battle field, LF heights, locations.blm and its masks, deployment files; an edited campaign map's normals, trees and camera heights too), made from the map as it is, loose under a folder you choose and as a mod pack there";

/// The title of the question about stray movie-type packs.
const LAUNCH_QUESTION: &str = "Launch in game";

impl TerrainTool {
    /// Export starts a build of the shown map on a worker (one at a time), written under `out`.
    pub(crate) fn start_export(&mut self, e: &mut Editor, out: PathBuf) -> Result<String, String> {
        if self.export.is_some() {
            return Err("an export is on its way".to_owned());
        }

        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        let db = d.db.clone();
        let job = crate::export::start(e, self.shown, db, &kit_roots(e), out)?;
        let m = format!("exporting {}...", job.map);
        self.export = Some(job);
        Ok(m)
    }

    /// Launch in game at a BCA (`id`, else the selected one, else the first): with the shown map's last export when it is of this map and
    /// the map has not changed since, else after an export.
    pub(crate) fn launch(&mut self, e: &mut Editor, id: Option<u64>, dry_run: bool, ignore_movie_packs: bool) -> Result<String, String> {
        if self.launched.is_some() && !dry_run {
            return Err("the game launched before is still running".to_owned());
        }

        let name = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?.name.clone();
        if map_kind(&name).0 == MapKind::Campaign {
            return Err("Launch in game starts a battle: a campaign map's export is a mod pack to load in the launcher".to_owned());
        }

        let spot = crate::launch::spot(e, self.shown, id)?;
        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        let fresh = self
            .exported
            .as_ref()
            .is_some_and(|x| x.map == d.name && x.revision == wce_editor_core::document::Document::history(d).version());
        if !fresh {
            let m = self.start_export(e, e.build_dir().join("terrain_export"))?;
            self.launch_after_export = Some((spot, dry_run, ignore_movie_packs));
            return Ok(format!("{m} (then the launch)"));
        }

        self.launch_now(e, &spot, dry_run, ignore_movie_packs)
    }

    pub(super) fn launch_now(
        &mut self,
        e: &mut Editor,
        spot: &crate::launch::Spot,
        dry_run: bool,
        ignore_movie_packs: bool,
    ) -> Result<String, String> {
        let x = self.exported.clone().ok_or("no export")?;
        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        let (w, h) = (d.placed.width, d.placed.height);
        let p = crate::launch::prepare(e, &x, w, h, spot, dry_run, ignore_movie_packs)?;
        let at = format!("{} ({}) at cell {:.0}, {:.0}", spot.name, spot.kind, spot.cell.0, spot.cell.1);
        if dry_run {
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
        self.launched = Some(running);
        Ok(format!("launched {started} into a battle on {} at {at}; the launch pack is removed when the game exits", x.map))
    }

    /// The export, when it is done: its result for the status bar (and the launch waiting for it).
    pub(super) fn follow_export(&mut self, e: &mut Editor) -> Option<Result<String, String>> {
        let r = self.export.as_ref()?.poll()?;
        self.export = None;
        let r = r.map(|x| {
            let m = crate::export::summary(&x);
            self.exported = Some(x);
            m
        });

        if let Some((spot, dry, ignore)) = self.launch_after_export.take() {
            let r = r.and_then(|m| self.launch_now(e, &spot, dry, ignore).map(|l| format!("{m}; {l}")));
            match &r {
                Ok(m) => e.status(m, false),
                Err(err) => e.status(&format!("launch in game: {err}"), true),
            }

            return Some(r);
        }

        match &r {
            Ok(m) => e.status(m, false),
            Err(err) => e.status(&format!("export: {err}"), true),
        }

        Some(r)
    }

    /// File > Export > Built files: asks for the folder, then starts the export.
    pub(super) fn export_asked(&mut self, e: &mut Editor) {
        // The picker answers in a later frame (`wce_editor::file_dialogs`).
        e.pick_export_folder(EXPORT_KEY, "Folder for the map's built files (loose, and a mod pack)", |e, out| {
            e.with_tool::<TerrainTool, _>(|t, e| match t.start_export(e, out) {
                Ok(m) => e.status(&m, false),
                Err(err) => e.status(&err, true),
            });
        });
    }

    /// Launch in game from the panel: its result in the status bar.
    fn launch_clicked(&mut self, e: &mut Editor, ignore_movie_packs: bool) {
        match self.launch(e, None, false, ignore_movie_packs) {
            Ok(m) => e.status(&m, false),
            Err(err) => e.status(&format!("launch in game: {err}"), true),
        }
    }

    /// The question when stray movie-type packs are in `data\`: launch anyway, or not. Asked before the export, which takes a while.
    fn draw_launch_question(&mut self, e: &mut Editor) {
        if !gui::begin_popup_modal(LAUNCH_QUESTION, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        gui::text_colored(
            theme::warning(),
            &format!(
                "{}  These movie-type packs in data\\ load whatever the mod list says and can shadow the mods' files:",
                icons::TRIANGLE_ALERT
            ),
        );
        for p in self.launch_question.iter().flatten() {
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
        if launch || cancel || self.launch_question.is_none() {
            self.launch_question = None;
            gui::close_current_popup();
        }

        gui::end_popup();
        if launch {
            self.launch_clicked(e, true);
        }
    }

    pub(super) fn draw_export(&mut self, e: &mut Editor) {
        gui::separator_text("Build");

        let can = e.docs.find_as::<MapDocument>(self.shown).is_some_and(|d| d.model().is_some());
        gui::begin_disabled(!can || self.export.is_some());
        if gui::button("Export built files...") {
            self.export_asked(e);
        }

        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(EXPORT_TIP);
        }

        gui::same_line();
        gui::begin_disabled(!can || self.export.is_some() || self.launched.is_some());
        if gui::button("Launch in game") {
            let stray = crate::launch::stray_packs(e);
            if stray.is_empty() {
                self.launch_clicked(e, false);
            } else {
                self.launch_question = Some(stray);
                gui::open_popup(LAUNCH_QUESTION);
            }
        }

        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "The export in the launch pack, a battle at the selected battle catchment area (else the first): one unit a side",
            );
        }

        self.draw_launch_question(e);
        if !can {
            gui::text_disabled("Open a map to export it.");
        } else if let Some(x) = &self.exported {
            gui::text_disabled(&format!("last: {} files, {}", x.files.len(), x.pack.display()));
        }
    }
}
