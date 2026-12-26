//! What of the project uses each import: the panel's "Used by", and the question before something in use is deleted.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::thread::JoinHandle;

use wce_import::pack::used_by;
use wce_import::{Level, Project};

use super::notice::marked_text;
use super::plural;
use crate::editor::Editor;
use crate::tool::ProjectUses;
use crate::{gui, icons, styled};

const TITLE: &str = "Delete what is in use";

/// How old what the panel shows gets, in seconds: a tile may have been saved.
const AGE: f64 = 20.0;

/// What uses an import, by the import's name.
type Found = BTreeMap<String, BTreeSet<String>>;

#[derive(Default)]
pub(super) struct Users {
    found: Found,
    worker: Option<JoinHandle<Found>>,
    at: Option<f64>,

    /// To delete once it is known what uses them.
    delete: Option<(Vec<PathBuf>, JoinHandle<Found>)>,

    /// Used, so the user is asked: with what uses them.
    ask: Option<(Vec<PathBuf>, Vec<(String, String)>)>,
}

impl Users {
    pub fn of(&self, name: &str) -> Option<&BTreeSet<String>> {
        self.found.get(name)
    }

    pub fn changed(&mut self) {
        self.at = None;
    }
}

fn find(project: &Project, tools: Vec<ProjectUses>) -> Found {
    let named: Vec<(String, String)> = tools.into_iter().flat_map(|uses| uses()).collect();
    used_by(project, &named)
}

/// What uses imports besides one another: an import's name, and its users in a line.
fn others(project: &Project, found: &Found, these: &[PathBuf]) -> Vec<(String, String)> {
    let names: BTreeSet<String> = these.iter().map(|s| project.asset_name(s)).collect();
    let short = |n: &str| n.rsplit('/').next().unwrap_or_default().to_owned();
    let going: BTreeSet<String> = names.iter().map(|n| short(n)).collect();
    let used = |n: &String| {
        let by: Vec<String> = found.get(n)?.iter().filter(|u| !going.contains(*u)).cloned().collect();
        (!by.is_empty()).then(|| (short(n), by.join(", ")))
    };
    names.iter().filter_map(used).collect()
}

impl Editor {
    fn uses_of_tools(&mut self) -> Vec<ProjectUses> {
        let supported: Vec<usize> = (0..self.tool_count()).filter(|&t| self.tool_supported(t)).collect();
        supported.into_iter().filter_map(|tool| self.with_tool_at(tool, |t, e| t.project_uses(e)).flatten()).collect()
    }

    /// What uses these imports besides one another, found at once (a command's).
    pub(super) fn users_of(&mut self, these: &[PathBuf]) -> Vec<(String, String)> {
        let project = self.import_project();
        let found = find(&project, self.uses_of_tools());
        others(&project, &found, these)
    }

    /// Looks again, for the panel, when what it shows is old.
    pub(super) fn look_for_users(&mut self) {
        if self.imports.users.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            self.imports.users.found = self.imports.users.worker.take().and_then(|w| w.join().ok()).unwrap_or_default();
        }

        let now = gui::time();
        if self.imports.users.worker.is_none() && self.imports.users.at.is_none_or(|t| now - t > AGE) && !self.imports.watch.busy() {
            let (project, tools) = (self.import_project(), self.uses_of_tools());
            self.imports.users.at = Some(now);
            self.imports.users.worker = Some(std::thread::spawn(move || find(&project, tools)));
        }
    }

    /// Deletes imports; what something uses only once the user says so.
    pub(super) fn ask_delete(&mut self, these: Vec<PathBuf>) {
        let (project, tools) = (self.import_project(), self.uses_of_tools());
        self.imports.users.delete = Some((these, std::thread::spawn(move || find(&project, tools))));
    }

    pub(super) fn poll_delete(&mut self) {
        if self.imports.users.delete.as_ref().is_some_and(|(_, worker)| worker.is_finished())
            && let Some((these, worker)) = self.imports.users.delete.take()
        {
            let used = others(&self.import_project(), &worker.join().unwrap_or_default(), &these);
            if used.is_empty() {
                self.delete_imports(&these);
            } else {
                self.imports.users.ask = Some((these, used));
            }
        }
    }

    pub(super) fn draw_delete_question(&mut self) {
        let Some((these, used)) = self.imports.users.ask.take() else { return };
        if !gui::is_popup_open(TITLE) && !gui::is_any_popup_open() {
            gui::open_popup(TITLE);
        }

        let vp = gui::main_viewport();
        gui::set_next_window_pos(gui::v2(vp.Pos.x + vp.Size.x * 0.5, vp.Pos.y + vp.Size.y * 0.5), gui::COND_APPEARING, gui::v2(0.5, 0.5));
        gui::set_next_window_size(gui::v2(460.0, 0.0), gui::COND_ALWAYS);
        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_NO_SAVED_SETTINGS) {
            self.imports.users.ask = Some((these, used));
            return;
        }

        for (name, by) in used.iter().take(8) {
            marked_text(Level::Warning, &format!("{name} is used by {by}"));
        }

        if used.len() > 8 {
            gui::text_disabled(&format!("and {} more", used.len() - 8));
        }

        gui::spacing();
        let label = match these.len() {
            1 => format!("{}  Delete it", icons::TRASH_2),
            n => format!("{}  Delete {}", icons::TRASH_2, plural(n, "asset")),
        };
        let go = styled::primary_button(&label, gui::button_width(&label), true, "What uses it stays, without it. The notice has an Undo.");
        gui::same_line();
        let cancel = gui::button("Cancel##delete_used") || gui::is_key_pressed(gui::KEY_ESCAPE, false);
        if go || cancel {
            gui::close_current_popup();
        }

        gui::end_popup();
        if go {
            self.delete_imports(&these);
        } else if !cancel {
            self.imports.users.ask = Some((these, used));
        }
    }
}
