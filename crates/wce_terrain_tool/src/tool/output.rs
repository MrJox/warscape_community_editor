//! A map's built files.

use super::*;

/// The File > Export > Built files entry's key for its last destination (`Editor::export_dir`).
pub(super) const EXPORT_KEY: &str = "terrain";

pub(super) const EXPORT_TIP: &str = "What BOB_Terrain builds (tile map, battle field, LF heights, locations.blm and its masks, deployment files; an edited campaign map's normals, trees and camera heights too), made from the map as it is, loose under a folder you choose and as a mod pack there";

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

    /// The export, when it is done: its result for the status bar (and the launch waiting for it).
    pub(super) fn follow_export(&mut self, e: &mut Editor) -> Option<Result<String, String>> {
        let r = self.export.as_ref()?.poll()?;
        self.export = None;
        let r = r.map(|x| {
            let m = crate::export::summary(&x);
            self.exported = Some(x);
            m
        });

        if let Some(launch) = self.launching.after_export.take() {
            let r = r.and_then(|m| self.launch_now(e, &launch).map(|l| format!("{m}; {l}")));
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
        gui::begin_disabled(!can || self.export.is_some() || self.launching.running.is_some());
        if gui::button("Launch in game...") {
            self.launch_clicked(e, None);
        }

        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "Sets up a battle (armies, weather, walls) at the selected battle catchment area, else the first, and starts the game in it \
                 with this map's export",
            );
        }

        if !can {
            gui::text_disabled("Open a map to export it.");
        } else if let Some(x) = &self.exported {
            gui::text_disabled(&format!("last: {} files, {}", x.files.len(), x.pack.display()));
        }
    }
}
