//! The question before a map is opened from an Assembly Kit or the game's packs while the projects have their own copy of it (saved, or made
//! from the packs, before): open the project, or the other one. As the Tile tool asks of its tiles (`kit_copy_prompt.rs`,
//! `extract_prompt.rs`). A script is not asked: it gets the project's, unless it says `fresh`.

use super::*;

const TITLE: &str = "Open map";

/// What is asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Question {
    /// The other copy opens as it is; saving it replaces the project's.
    Replaces,

    /// The packs' map is made into a project at once, over the one there is.
    Overwrites,

    /// The projects don't have it, but an Assembly Kit has the sources the packs' was built of.
    KitHasIt,
}

#[derive(Clone, Debug)]
struct Asked {
    name: String,
    origin: MapOrigin,
    what: Question,

    /// The copy there is: the project's folder, or the kit's.
    copy: PathBuf,

    /// That copy as the tool opens it.
    copy_name: String,
    copy_origin: MapOrigin,
}

#[derive(Default)]
pub(super) struct OpenPrompt {
    asked: Option<Asked>,
    opens: bool,
}

/// When a folder's files were last written (the newest of them).
fn changed(dir: &Path) -> String {
    let newest = std::fs::read_dir(dir).ok().into_iter().flatten().flatten().filter_map(|f| f.metadata().ok()?.modified().ok()).max();
    match newest.and_then(|t| t.elapsed().ok()) {
        Some(d) if d.as_secs() < 3600 => format!("changed {} min ago", d.as_secs() / 60),
        Some(d) if d.as_secs() < 86_400 => format!("changed {} h ago", d.as_secs() / 3600),
        Some(d) => format!("changed {} days ago", d.as_secs() / 86_400),
        None => String::new(),
    }
}

impl TerrainTool {
    /// The project's copy of a map, by the map's name: its folder and the name it opens with.
    pub(super) fn project_copy(&self, e: &Editor, name: &str) -> Option<(PathBuf, String)> {
        if self.opens_built(e, name) {
            let dir = built_dir(e, name);
            return dir.join(BUILT_LF).is_file().then(|| (dir, name.to_owned()));
        }

        let kit_name = map_shown(name, e.game().campaign_battle_map);
        let dir = kit_map_dir(&e.settings_ref().kit_projects_dir().join("raw_data"), &kit_name);
        dir.join("tile_map.png").is_file().then_some((dir, kit_name))
    }

    /// The Open button: opens the map, or asks first (see the module's notes).
    pub(super) fn open_or_ask(&mut self, e: &mut Editor, name: &str, origin: &MapOrigin) {
        let asked = |what, copy: PathBuf, copy_name: String, copy_origin| Asked {
            name: name.to_owned(),
            origin: origin.clone(),
            what,
            copy,
            copy_name,
            copy_origin,
        };
        let makes = *origin == MapOrigin::Game && self.makes_project(e, name);
        let ask = match self.project_copy(e, name).filter(|_| *origin != MapOrigin::Project) {
            Some((dir, own)) => Some(asked(if makes { Question::Overwrites } else { Question::Replaces }, dir, own, MapOrigin::Project)),

            None if makes => {
                let kit_name = map_shown(name, e.game().campaign_battle_map);
                let kit = self.maps.kit_with(&kit_name);
                kit.map(|raw| asked(Question::KitHasIt, kit_map_dir(&raw, &kit_name), kit_name, MapOrigin::Kit(raw)))
            }

            None => None,
        };

        match ask {
            Some(a) => {
                self.open_prompt = OpenPrompt { asked: Some(a), opens: true };
            }

            None => self.start_open(e, name, origin, HowOpened::Fresh),
        }
    }

    pub(super) fn draw_open_prompt(&mut self, e: &mut Editor) {
        if std::mem::take(&mut self.open_prompt.opens) {
            gui::open_popup(TITLE);
        }

        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let Some(p) = self.open_prompt.asked.clone() else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        let campaign = map_kind(&p.name).0 == MapKind::Campaign;
        let other = if matches!(p.origin, MapOrigin::Kit(_)) { "Assembly Kit's" } else { "game's" };
        let (first, first_tip, second, second_tip) = match p.what {
            Question::Replaces => {
                gui::text("The projects folder has this map too, with its own edits:");
                gui::text_disabled(&format!("{}  ({})", p.copy.display(), changed(&p.copy)));
                gui::text_colored(theme::warning(), &format!("Saving the {other} copy replaces the project's: its edits are lost."));
                if campaign {
                    gui::text_disabled("The campaign's start, its trees and its borders are the project's in both.");
                }
                (
                    "Open the project's",
                    "Opens the project, with the edits saved in it.",
                    format!("{}  Open the {other}", icons::FOLDER_OPEN),
                    "Opens the map as it is there. The project stays on disk until this one is saved: saving writes over it.",
                )
            }

            Question::Overwrites => {
                gui::text("The projects folder has this map already:");
                gui::text_disabled(&format!("{}  ({})", p.copy.display(), changed(&p.copy)));
                gui::text_colored(theme::warning(), "Extracting it from the packs again replaces that project: its edits are lost.");
                (
                    "Open the project",
                    "Opens the project as it is, with its edits; nothing is extracted.",
                    format!("{}  Overwrite", icons::PACKAGE),
                    "Makes the project again from the packs' files and opens it; the project's edits are lost.",
                )
            }

            Question::KitHasIt => {
                gui::text("An Assembly Kit has this map's own sources:");
                gui::text_disabled(&p.copy.display().to_string());
                gui::text("The packs have only what was built of them. A project made from the packs has the same tiles, heights and");
                gui::text("battle areas, without the areas' names; it is then the map the projects have.");
                (
                    "Open the Assembly Kit's",
                    "Opens the sources; its tiles are the game's, as the packs have them.",
                    format!("{}  Extract the game's", icons::PACKAGE),
                    "Makes a project from the packs' files and opens it.",
                )
            }
        };

        gui::separator();
        let mut done = false;
        if gui::button(&format!("{}  {first}", icons::FOLDER_OPEN)) {
            self.start_open(e, &p.copy_name, &p.copy_origin, HowOpened::Fresh);
            done = true;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(first_tip);
        }

        gui::same_line();
        if gui::button(&second) {
            self.start_open(e, &p.name, &p.origin, HowOpened::Fresh);
            done = true;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(second_tip);
        }

        gui::same_line();
        if gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, true) {
            e.status("open cancelled", false);
            done = true;
        }

        if done {
            self.open_prompt.asked = None;
            gui::close_current_popup();
        }

        gui::end_popup();
    }
}
