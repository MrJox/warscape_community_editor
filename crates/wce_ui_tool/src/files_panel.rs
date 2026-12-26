//! The UI Files panel: the UI files of the packs the tool opens (layouts, `.twui.xml`, `.cml`, `.fc`), by folder, filtered; a
//! double-click opens one.

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_editor::icons;
use wce_editor::theme;

/// The folder combo's first entry: every folder.
const ALL: &str = "All folders";

/// Files right under `ui/`.
const TOP: &str = "(ui/ itself)";

#[derive(Default)]
pub struct FilesPanel {
    filter: String,
    /// The folder picked (an index into `folders`); 0 is every folder.
    folder: usize,
    /// `ALL`, then the folders under `ui/` that hold a UI file, sorted.
    folders: Vec<String>,
    /// Every UI file of the packs, and the listing shown (the ones in the folder that pass the filter).
    files: Vec<String>,
    listing: Vec<String>,
    /// What `files` and `listing` were built from: the number of mounted files, the folder, the filter.
    built_for: Option<(usize, usize, String)>,
    /// The open layout the list last scrolled to: a newly opened one is scrolled into view once.
    scrolled_to: Option<String>,
}

/// A file the UI tool opens, under `ui/`: a layout (no extension; `.twui.xml` in the later games), `.cml` or `.fc`.
fn is_ui_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.starts_with("ui/") && (!name.contains('.') || [".twui.xml", ".cml", ".fc"].iter().any(|x| name.ends_with(x)))
}

/// The folder right under `ui/` that holds a path, or `TOP`.
fn folder_of(path: &str) -> &str {
    let rest = path.strip_prefix("ui/").unwrap_or(path);
    rest.find('/').map_or(TOP, |cut| &rest[..cut])
}

impl FilesPanel {
    /// Draws the panel; the path to open, when one was double-clicked.
    pub fn draw(&mut self, e: &Editor, open_doc: Option<&str>) -> Option<String> {
        if !gui::begin("UI Files", None, 0) {
            gui::end();
            return None;
        }

        let Some(vfs) = e.vfs().cloned() else {
            gui::text_wrapped("The game packs are not mounted. Check the status line.");
            gui::end();
            return None;
        };

        let count = vfs.files().len();
        if self.built_for.as_ref().is_none_or(|b| b.0 != count) {
            self.files = vfs.list("ui/", "").into_iter().filter(|p| is_ui_file(p)).map(str::to_owned).collect();
            let mut folders: Vec<String> = self.files.iter().map(|p| folder_of(p).to_owned()).collect();
            folders.sort();
            folders.dedup();
            let picked = self.folders.get(self.folder).cloned();
            self.folders = std::iter::once(ALL.to_owned()).chain(folders).collect();
            self.folder = picked.and_then(|f| self.folders.iter().position(|g| *g == f)).unwrap_or(0);
            self.built_for = None;
        }

        gui::set_next_item_width(-1.0);
        if gui::begin_combo("##ui_folder", &self.folders[self.folder]) {
            for (i, f) in self.folders.iter().enumerate() {
                if gui::selectable(f, i == self.folder, 0) {
                    self.folder = i;
                }
            }

            gui::end_combo();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Lists only the files of this folder under ui/.");
        }

        gui::set_next_item_width(-1.0);
        gui::input_text("##ui_filter", Some(&format!("{}  Search…", icons::SEARCH)), &mut self.filter, 256, 0);
        if gui::is_item_hovered() {
            gui::set_tooltip("Lists only the files whose path contains all these words.");
        }

        let key = (count, self.folder, self.filter.clone());
        if self.built_for.as_ref() != Some(&key) {
            let words: Vec<String> = self.filter.split_whitespace().map(str::to_lowercase).collect();
            let folder = (self.folder != 0).then(|| self.folders[self.folder].as_str());
            self.listing = self
                .files
                .iter()
                .filter(|p| folder.is_none_or(|f| folder_of(p) == f) && wce_editor::pickers::matches(p, &words))
                .cloned()
                .collect();
            self.built_for = Some(key);
        }

        gui::text_colored(theme::dim(), &format!("{} files; double-click one to open it", self.listing.len()));
        let mut open = None;
        if gui::begin_child("##ui_files", gui::v2(0.0, 0.0), 0, 0) {
            // In one folder the names are shown from inside it; across folders, from inside ui/.
            let cut = if self.folder == 0 || self.folders[self.folder] == TOP {
                "ui/".len()
            } else {
                "ui/".len() + self.folders[self.folder].len() + 1
            };
            if open_doc != self.scrolled_to.as_deref() {
                self.scrolled_to = open_doc.map(str::to_owned);
                if let Some(k) = open_doc.and_then(|d| self.listing.iter().position(|p| p == d)) {
                    let row = gui::text_line_height_with_spacing();
                    let shown = k as f32 * row;
                    if shown < gui::scroll_y() || shown + row > gui::scroll_y() + gui::content_region_avail().y {
                        gui::set_scroll_y((shown - gui::content_region_avail().y * 0.3).max(0.0));
                    }
                }
            }

            let listing = &self.listing;
            gui::clipped(listing.len(), |i| {
                let p = &listing[i];
                let owners = vfs.owners(p);
                let is_mod = owners.first().is_some_and(|&o| vfs.packs()[o].is_mod);
                let ours = e.loose_copy(p).is_some();
                let tag = if ours {
                    "  (project)"
                } else if is_mod {
                    "  (mod)"
                } else {
                    ""
                };
                let label = format!("{}{tag}###{p}", &p[cut.min(p.len())..]);
                if gui::selectable(&label, open_doc == Some(p.as_str()), gui::SELECTABLE_ALLOW_DOUBLE_CLICK)
                    && gui::is_mouse_double_clicked(0)
                {
                    open = Some(p.clone());
                }

                if gui::is_item_hovered() {
                    let mut tip = vec![p.clone()];
                    if ours {
                        tip.push("Saved in the project: that copy opens.".to_owned());
                    }

                    tip.extend(
                        owners.iter().enumerate().map(|(k, &o)| format!("{}{}", vfs.packs()[o].name, if k == 0 { "  (wins)" } else { "" })),
                    );
                    tip.push("Double-click to open it.".to_owned());
                    gui::set_tooltip(&tip.join("\n"));
                }
            });
        }

        gui::end_child();
        gui::end();
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_files_and_folders() {
        assert!(is_ui_file("ui/frontend ui/custom_battle"));
        assert!(is_ui_file("ui/common ui/fonts.cml"));
        assert!(is_ui_file("ui/campaign ui/court_screen.twui.xml"));
        assert!(!is_ui_file("ui/fontcategories.xml"));
        assert!(!is_ui_file("ui/skins/default/button.png"));
        assert!(!is_ui_file("db/units_tables/data"));
        assert_eq!(folder_of("ui/frontend ui/custom_battle"), "frontend ui");
        assert_eq!(folder_of("ui/loading_screen"), TOP);
    }
}
