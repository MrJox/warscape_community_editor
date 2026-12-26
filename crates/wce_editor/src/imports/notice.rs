//! Cards at the bottom right of the window: an import under way, how it ended, and files that changed on disk, each with what can be done.

use std::path::PathBuf;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use wce_import::{Level, Outcome, Wanted};

use super::{Ask, By};
use crate::editor::Editor;
use crate::tool::ImportedAsset;
use crate::{gui, icons, theme};

const WIDTH: f32 = 420.0;

/// The lines a card has under its first; the others are in its tooltip and the log.
const LINES: usize = 3;

/// The characters a line has; the whole of it is in its tooltip and the log.
const LONGEST: usize = 170;

/// Seconds a new card's buttons do nothing: it may come where another card's button was about to be clicked.
const SETTLES: f64 = 0.7;

/// The cards kept: the oldest goes first.
const MOST: usize = 4;

/// An import that can be taken back.
pub(crate) struct Taken {
    pub outcomes: Vec<Outcome>,

    /// Where its model was placed.
    pub placed: Option<super::Placed>,
}

pub(crate) enum Action {
    /// The active tool uses it (places it).
    Use(ImportedAsset),
    Reimport(Vec<PathBuf>),
    Settings(Vec<PathBuf>),
    Undo(Box<Taken>),

    /// Imports these files in the place of the game's textures.
    Mine(Vec<Wanted>),

    /// Deletes the game files of these assets, which are gone themselves.
    Remove(Vec<String>),

    /// A file to show in its folder.
    Folder(PathBuf),

    /// Another tool is the one for this.
    Tool(&'static str),

    /// Installs the add-on that exports CS2 from Blender; not shown when a Blender has it, or there is none.
    Blender,
}

impl Action {
    /// Its name in scripts.
    pub fn word(&self) -> &'static str {
        match self {
            Self::Use(_) => "use",
            Self::Reimport(_) => "reimport",
            Self::Settings(_) => "settings",
            Self::Undo(_) => "undo",
            Self::Mine(_) => "mine",
            Self::Remove(_) => "remove",
            Self::Folder(_) => "folder",
            Self::Tool(_) => "tool",
            Self::Blender => "blender",
        }
    }
}

pub(crate) struct Notice {
    text: String,
    said: Vec<(Level, String)>,
    pub actions: Vec<Action>,

    /// Seconds it still shows; the mouse over it stops them.
    left: f64,

    /// Seconds it has shown.
    age: f64,
}

impl Notice {
    pub fn new(text: impl Into<String>, said: Vec<(Level, String)>, actions: Vec<Action>) -> Self {
        // Time to read it, and longer to decide.
        let left = 6.0 + 3.0 * said.len().min(LINES) as f64 + if actions.is_empty() { 0.0 } else { 6.0 };
        Self { text: text.into(), said, actions, left, age: 0.0 }
    }

    pub fn error(text: &str) -> Self {
        Self::new(text, vec![], vec![]).lasting(15.0)
    }

    #[must_use]
    pub fn lasting(mut self, seconds: f64) -> Self {
        self.left = seconds;
        self
    }

    pub fn describe(&self) -> String {
        let mut out = vec![self.text.clone()];
        out.extend(self.said.iter().map(|(_, s)| s.clone()));
        out.push(format!("[{}]", self.actions.iter().map(Action::word).collect::<Vec<_>>().join(" | ")));
        out.join("\n")
    }
}

/// The icon and colour of a line.
pub(super) fn mark(level: Level) -> (&'static str, [f32; 4]) {
    match level {
        Level::Note => (icons::INFO, theme::dim()),
        Level::Warning => (icons::TRIANGLE_ALERT, theme::warning()),
        Level::Question => (icons::CIRCLE_HELP, theme::warning()),
        Level::Error => (icons::CIRCLE_X, theme::error()),
    }
}

/// Text with a coloured icon before it, wrapped in what is left of the line.
pub(crate) fn marked_text(level: Level, text: &str) {
    let (icon, colour) = mark(level);
    gui::text_colored(colour, icon);
    gui::same_line();
    gui::push_text_wrap_pos(0.0);
    gui::text(text);
    gui::pop_text_wrap_pos();
}

/// What follows a name in the log, as a sentence of its own.
pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// Begins a card whose bottom right corner is at `corner`.
fn begin_card(id: &str, corner: gui::Vec2) {
    gui::set_next_window_pos(corner, 0, gui::v2(1.0, 1.0));
    gui::set_next_window_size(gui::v2(WIDTH, 0.0), 0);
    gui::set_next_window_bg_alpha(1.0);
    gui::begin(
        id,
        None,
        gui::WINDOW_NO_TITLE_BAR
            | gui::WINDOW_NO_RESIZE
            | gui::WINDOW_NO_MOVE
            | gui::WINDOW_NO_SAVED_SETTINGS
            | gui::WINDOW_NO_DOCKING
            | gui::WINDOW_NO_FOCUS_ON_APPEARING
            | gui::WINDOW_NO_NAV,
    );
}

impl Editor {
    /// Shows a notice; it is in the log too.
    pub(crate) fn notify(&mut self, notice: Notice) {
        wce_foundation::log::info(notice.describe());
        self.imports.notices.push(notice);
        let over = self.imports.notices.len().saturating_sub(MOST);
        self.imports.notices.drain(..over);
    }

    pub(super) fn draw_import_notices(&mut self) {
        let vp = gui::main_viewport();
        let margin = 12.0;
        let mut corner = gui::v2(vp.WorkPos.x + vp.WorkSize.x - margin, vp.WorkPos.y + vp.WorkSize.y - margin);

        // The import under way, once it takes long enough to be read about.
        if let Some(job) = self.imports.job.as_ref().filter(|j| !matches!(j.by, By::Command(Some(_))) && self.clock.time() - j.began > 0.3)
        {
            let (done, all, name) = job.progress.at.lock().unwrap_or_else(PoisonError::into_inner).clone();
            begin_card("##import_progress", corner);
            gui::spinner(gui::text_line_height() * 0.4, 2.0, crate::styled::accent());
            gui::same_line();
            let textures = matches!(job.by, By::Textures(_));
            gui::text(&match (all, textures) {
                (0, false) => "Looking at the files...".to_owned(),
                (0, true) => "Looking for its textures...".to_owned(),
                (_, false) => format!("Importing {name}"),
                (_, true) => format!("Importing the texture {name}"),
            });
            let width = gui::content_region_avail().x;
            if all > 1 {
                gui::progress_bar(done as f32 / all as f32, width, &format!("{} of {all}", done + 1));
            } else {
                gui::busy_bar(width, "");
            }

            let stopping = job.progress.stop.load(Ordering::Relaxed);
            gui::begin_disabled(stopping);
            if gui::button(if stopping { "Stopping...##import" } else { "Cancel##import" }) {
                job.progress.stop.store(true, Ordering::Relaxed);
            }

            gui::end_disabled();
            if gui::is_item_hovered() {
                gui::set_tooltip("Stops after the one it is at. What was imported already stays.");
            }

            corner.y -= gui::window_height() + gui::item_spacing().y;
            gui::end();
        }

        let dt = f64::from(gui::io().DeltaTime);
        let mut pressed = None;
        let mut closed = None;
        for n in (0..self.imports.notices.len()).rev() {
            let uses = self.imports.notices[n].actions.iter().find_map(|a| if let Action::Use(a) = a { Some(a.clone()) } else { None });
            let uses = uses.and_then(|a| self.import_use(&a));
            let blender = self.imports.notices[n].actions.iter().any(|a| matches!(a, Action::Blender)) && self.blender_addon_offered();
            let notice = &mut self.imports.notices[n];
            begin_card(&format!("##import_notice{n}"), corner);
            let worst = notice.said.iter().map(|s| s.0).max();
            let (icon, colour) = match worst {
                Some(level) if level > Level::Note => mark(level),
                _ if notice.actions.iter().any(|a| matches!(a, Action::Undo(_))) => (icons::CIRCLE_CHECK, theme::success()),
                _ => mark(Level::Note),
            };
            gui::text_colored(colour, icon);
            gui::same_line();
            let close = gui::cursor_pos_x() + gui::content_region_avail().x - gui::button_width(icons::X);
            gui::push_text_wrap_pos(close - gui::item_spacing().x);
            gui::text(&notice.text);
            gui::pop_text_wrap_pos();
            gui::same_line_at(close);
            if crate::styled::icon_button(icons::X, &format!("notice_close{n}"), "") {
                closed = Some(n);
            }

            for (level, text) in notice.said.iter().take(LINES) {
                let short: String = text.chars().take(LONGEST).collect();
                if short.len() == text.len() {
                    marked_text(*level, text);
                } else {
                    marked_text(*level, &format!("{short}..."));
                    if gui::is_item_hovered() {
                        gui::set_tooltip(text);
                    }
                }
            }

            if notice.said.len() > LINES {
                gui::text_disabled(&format!("and {} more", notice.said.len() - LINES));
                if gui::is_item_hovered() {
                    let more: Vec<&str> = notice.said.iter().skip(LINES).take(20).map(|s| s.1.as_str()).collect();
                    gui::set_tooltip(&more.join("\n"));
                }
            }

            let mut first = true;
            for (i, action) in notice.actions.iter().enumerate() {
                let (label, tip) = match action {
                    Action::Use(_) => match uses {
                        Some(word) => (word.to_owned(), "Then choose where it goes."),
                        None => continue,
                    },
                    Action::Reimport(_) => (format!("{}  Reimport", icons::REFRESH_CW), "Imports them again, with the settings they have."),
                    Action::Settings(_) => {
                        (format!("{}  Settings...", icons::SETTINGS), "What it was imported with: change it and import it again.")
                    }
                    Action::Undo(_) => (format!("{}  Undo", icons::UNDO_2), "The project's files as they were before."),
                    Action::Mine(_) => (
                        format!("{}  Use my textures", icons::IMAGE),
                        "Imports your files in the place of the game's textures, for everything that uses them.",
                    ),
                    Action::Remove(_) => {
                        (format!("{}  Delete them", icons::TRASH_2), "Somebody deleted the import; the game still reads its files here.")
                    }
                    Action::Folder(_) => (format!("{}  Show in folder", icons::FOLDER_OPEN), ""),
                    Action::Tool(_) => ("Open the Audio tool".to_owned(), ""),
                    Action::Blender if !blender => continue,
                    Action::Blender => {
                        (format!("{}  Install the Blender add-on...", icons::DOWNLOAD), "It exports models from Blender as CS2.")
                    }
                };
                if !std::mem::take(&mut first) {
                    gui::same_line();
                }

                if gui::button(&format!("{label}##notice{n}_{i}")) && notice.age > SETTLES {
                    pressed = Some((n, i));
                }

                if !tip.is_empty() && gui::is_item_hovered() {
                    gui::set_tooltip(tip);
                }
            }

            notice.age += dt;
            if !gui::is_window_hovered_with_children() {
                notice.left -= dt;
            }

            if notice.left <= 0.0 {
                closed = Some(n);
            }

            corner.y -= gui::window_height() + gui::item_spacing().y;
            gui::end();
        }

        if let Some((n, i)) = pressed {
            self.press_notice(n, i);
        } else if let Some(n) = closed {
            self.imports.notices.remove(n);
        }
    }

    /// Does what a notice's button says; the notice goes.
    pub(super) fn press_notice(&mut self, notice: usize, action: usize) {
        let mut notice = self.imports.notices.remove(notice);
        match notice.actions.swap_remove(action) {
            Action::Use(asset) => {
                self.use_or_ask(asset);
            }

            Action::Reimport(settings) => self.import_again(settings, Ask::IfNeeded, By::User),
            Action::Settings(settings) => self.import_again(settings, Ask::Always, By::User),
            Action::Undo(taken) => self.undo_import(&taken),
            Action::Mine(wanted) => self.import_mine(wanted),
            Action::Remove(names) => self.remove_leftovers(&names),
            Action::Folder(file) => super::panel::show_file(&file),
            Action::Tool(id) => {
                self.set_tool(id);
            }

            Action::Blender => {
                self.ask_blender_addon();
            }
        }
    }
}
