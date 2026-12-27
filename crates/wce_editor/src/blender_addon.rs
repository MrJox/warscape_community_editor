//! The Total War add-on for Blender, offered where Blender is found (`wce_updater::blender` finds it and installs): the Blender section of
//! Settings > Integrations, a dialog that asks before anything of Blender's is changed and stays for the outcome, and a notice in the window's
//! corner, once, at an interactive start with a Blender that lacks the add-on. The looking and the installing run on threads.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use wce_foundation::log;
use wce_foundation::settings::BlenderSettings;
use wce_updater::Version;
use wce_updater::blender::{self, Blender};

use crate::editor::Editor;
use crate::settings_window::label;
use crate::{gui, icons, theme};

const TITLE: &str = "Blender add-on";
const PICK: &str = "blender_addon.pick";

/// Where to find the add-on in Blender.
const WHERE: &str = "In Blender, press N in the 3D view and open the Total War tab.";

/// The dialog.
#[derive(Default)]
enum Dialog {
    #[default]
    Closed,

    /// Install (or update) in this Blender?
    Ask(Blender),
    Installing(Blender),
    Done(Blender, Version),
    Failed(Blender, String),
}

#[derive(Default)]
pub(crate) struct BlenderAddon {
    /// The Blenders found (none: not looked for yet).
    found: Option<Vec<Blender>>,
    scan: Option<Receiver<Vec<Blender>>>,

    /// The add-on's newest version, asked for when the Settings show the section (none: not asked; an error: not known).
    latest: Option<Result<Version, String>>,
    latest_rx: Option<Receiver<Result<Version, String>>>,

    /// The Blender being installed into: its program.
    installing: Option<(PathBuf, Receiver<Result<Version, String>>)>,
    dialog: Dialog,

    /// The start's scan answers with the notice.
    notice_due: bool,

    /// The notice is shown for this Blender.
    notice: Option<Blender>,
}

impl BlenderAddon {
    /// The install going on, named for the status line: quitting waits for it.
    pub(crate) fn writing(&self) -> Option<&'static str> {
        self.installing.is_some().then_some("the Blender add-on's install")
    }

    /// The Blender to offer the add-on for: the newest it runs in, when no Blender has it.
    fn lacking(&self) -> Option<&Blender> {
        let found = self.found.as_ref()?;
        if found.iter().any(|b| b.addon.is_some()) {
            return None;
        }

        found.iter().find(|b| b.supported())
    }
}

impl Editor {
    /// An interactive start: looks for a Blender without the add-on, once (`BlenderSettings::notice_seen`).
    pub(crate) fn blender_at_start(&mut self) {
        if !self.settings_ref().blender.notice_seen {
            self.blender_notice();
        }
    }

    /// Shows the notice when a Blender lacks the add-on.
    pub(crate) fn blender_notice(&mut self) {
        self.blender.notice_due = true;
        self.blender_scan();
    }

    fn blender_scan(&mut self) {
        let picked = self.settings_ref().blender.program.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(blender::scan(picked.as_deref(), &crate::steam_detect::steam_library_folders()));
        });

        self.blender.scan = Some(rx);
    }

    /// Whether a Blender is there that lacks the add-on (for a button that offers it); the first call starts looking.
    pub fn blender_addon_offered(&mut self) -> bool {
        if self.blender.found.is_none() && self.blender.scan.is_none() {
            self.blender_scan();
        }

        self.blender.installing.is_none() && self.blender.lacking().is_some()
    }

    /// Opens the dialog for the Blender that lacks the add-on. False when there is none.
    pub fn ask_blender_addon(&mut self) -> bool {
        let Some(b) = self.blender.lacking().cloned() else { return false };
        self.blender.notice = None;
        self.blender.dialog = Dialog::Ask(b);
        true
    }

    /// What was found, for scripts: `Blender 5.2: add-on 1.3.0`; none while looking.
    pub(crate) fn blender_text(&mut self) -> Option<String> {
        self.poll_blender();
        let found = self.blender.found.as_ref().filter(|_| self.blender.scan.is_none() && self.blender.installing.is_none())?;
        let addon = |b: &Blender| match &b.addon {
            Some(blender::Addon { version: Some(v) }) => format!("add-on {v}"),
            Some(_) => "an old add-on".to_owned(),
            None => "no add-on".to_owned(),
        };
        let lines: Vec<String> = found.iter().map(|b| format!("{}: {} ({})", b.name(), addon(b), b.program.display())).collect();
        Some(if lines.is_empty() { "no Blender found".to_owned() } else { lines.join("\n") })
    }

    /// Changes the settings' Blender part at once, in the open Settings window's copies too.
    fn set_blender(&mut self, change: impl Fn(&mut BlenderSettings)) {
        change(&mut self.settings().blender);
        self.settings_window.each_copy(|s| change(&mut s.blender));
        self.save_settings();
    }

    /// Installs into the Blender that lacks the add-on. False when there is none.
    pub(crate) fn install_blender_addon_offered(&mut self) -> bool {
        let b = self.blender.lacking().cloned();
        let there = b.is_some();
        if let Some(b) = b {
            self.install_blender_addon(b);
        }

        there
    }

    fn install_blender_addon(&mut self, b: Blender) {
        if self.blender.installing.is_some() {
            return;
        }

        log::info(format!("Blender: installing the add-on into {} ({})", b.name(), b.program.display()));
        let (tx, rx) = channel();
        let target = b.clone();
        std::thread::spawn(move || {
            let _ = tx.send(blender::install(&target));
        });

        self.blender.installing = Some((b.program.clone(), rx));
        self.blender.notice = None;
        self.blender.dialog = Dialog::Installing(b);
    }

    /// Takes the threads' answers when they are there.
    fn poll_blender(&mut self) {
        let b = &mut self.blender;
        match b.scan.as_ref().map(Receiver::try_recv) {
            Some(Ok(found)) => {
                b.scan = None;
                b.found = Some(found);
                if std::mem::take(&mut b.notice_due) {
                    b.notice = b.lacking().cloned();
                }
            }

            Some(Err(TryRecvError::Disconnected)) => {
                b.scan = None;
                b.found = Some(vec![]);
            }

            _ => {}
        }

        if let Some(Ok(latest)) = b.latest_rx.as_ref().map(Receiver::try_recv) {
            b.latest_rx = None;
            if let Err(e) = &latest {
                log::warn(format!("Blender: {e}"));
            }

            b.latest = Some(latest);
        }

        let Some((program, rx)) = &b.installing else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the install stopped".to_owned()),
        };

        let done = b.found.iter().flatten().find(|f| f.program == *program).cloned();
        let shown = matches!(b.dialog, Dialog::Installing(_));
        b.installing = None;
        self.blender_scan();
        let Some(done) = done else { return };
        match result {
            Ok(version) => {
                self.status(&format!("The Total War add-on {version} is installed in {}. {WHERE}", done.name()), false);
                if shown {
                    self.blender.dialog = Dialog::Done(done, version);
                }
            }

            // A failure is shown even when the dialog was closed meanwhile.
            Err(e) => {
                log::error(format!("Blender: the add-on was not installed: {e}"));
                self.blender.dialog = Dialog::Failed(done, e);
            }
        }
    }

    pub(crate) fn draw_blender_addon(&mut self) {
        self.poll_blender();
        self.draw_blender_dialog();

        // Not under a window that opened at the start, nor where the imports' cards are.
        if self.blender.notice.is_some() && !self.updates.is_open() && !self.changelog.is_open() && !self.imports.shows_cards() {
            self.draw_blender_notice();
        }
    }

    /// The notice, over the viewport's corner: no modal, it doesn't take the keyboard.
    fn draw_blender_notice(&mut self) {
        let Some(b) = self.blender.notice.clone() else { return };
        if !self.settings_ref().blender.notice_seen {
            self.set_blender(|s| s.notice_seen = true);
        }

        const MARGIN: f32 = 16.0;
        let vp = gui::main_viewport();
        let corner = gui::v2(vp.WorkPos.x + vp.WorkSize.x - MARGIN, vp.WorkPos.y + vp.WorkSize.y - MARGIN);
        gui::set_next_window_pos(corner, 0, gui::v2(1.0, 1.0));
        let flags = gui::WINDOW_NO_TITLE_BAR
            | gui::WINDOW_NO_RESIZE
            | gui::WINDOW_NO_MOVE
            | gui::WINDOW_ALWAYS_AUTO_RESIZE
            | gui::WINDOW_NO_SAVED_SETTINGS
            | gui::WINDOW_NO_DOCKING
            | gui::WINDOW_NO_COLLAPSE
            | gui::WINDOW_NO_FOCUS_ON_APPEARING;
        gui::begin("##blender_notice", None, flags);
        gui::text(&format!("{}  Making Total War models in {}?", icons::BOX, b.name()));
        gui::spacing();
        if gui::button(&format!("{}  Install the add-on...", icons::DOWNLOAD)) {
            self.ask_blender_addon();
        }

        gui::same_line();
        if gui::button("Not now") {
            self.blender.notice = None;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("It stays available in Settings > Integrations");
        }

        gui::end();
    }

    fn draw_blender_dialog(&mut self) {
        if matches!(self.blender.dialog, Dialog::Closed) {
            return;
        }

        gui::open_popup(TITLE);
        let vp = gui::main_viewport();
        gui::set_next_window_pos(gui::v2(vp.Pos.x + vp.Size.x * 0.5, vp.Pos.y + vp.Size.y * 0.5), gui::COND_APPEARING, gui::v2(0.5, 0.5));
        gui::set_next_window_size(gui::v2(480.0, 0.0), 0);
        let mut open = true;
        if !gui::begin_popup_modal(TITLE, Some(&mut open), gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            // The title bar's X closes the popup and returns false: an install goes on without the dialog.
            if !open {
                self.blender.dialog = Dialog::Closed;
            }

            return;
        }

        let mut close = !open;
        let mut install = None;
        match &self.blender.dialog {
            Dialog::Closed => {}
            Dialog::Ask(b) => {
                let what = if b.addon.is_some() { "Update the Total War add-on in" } else { "Install the Total War add-on in" };
                gui::text_wrapped(&format!("{what} {}?", b.name()));
                gui::spacing();
                gui::text_disabled("Adds the add-on's update source to Blender's preferences.");
                if b.addon.is_some() {
                    gui::text_disabled("A copy installed by hand is switched off, not deleted.");
                }

                gui::spacing();
                if gui::button(&format!("{}  {}", icons::DOWNLOAD, if b.addon.is_some() { "Update" } else { "Install" })) {
                    install = Some(b.clone());
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("From github.com/MrJox/blender-cs2-toolkit (GPL-3.0). Close Blender first");
                }

                gui::same_line();
                close |= gui::button("Cancel");
            }

            Dialog::Installing(b) => {
                gui::spinner(gui::text_line_height() * 0.5, 2.0, crate::styled::accent());
                gui::same_line();
                gui::text(&format!("Installing the add-on in {}...", b.name()));
                gui::spacing();
                close |= gui::button("Hide");
            }

            Dialog::Done(b, version) => {
                gui::text_colored(theme::success(), &format!("{}  Add-on {version} is installed in {}.", icons::CIRCLE_CHECK, b.name()));
                gui::text_wrapped(WHERE);
                gui::spacing();
                close |= gui::button("Close");
            }

            Dialog::Failed(b, e) => {
                gui::push_text_wrap_pos(464.0);
                let mut message = e.clone();
                if let Some(first) = message.get_mut(..1) {
                    first.make_ascii_uppercase();
                }

                gui::text_colored(theme::error(), &format!("{}  {message}", icons::TRIANGLE_ALERT));
                gui::pop_text_wrap_pos();
                gui::spacing();
                if gui::button(&format!("{}  Try again", icons::REFRESH_CW)) {
                    install = Some(b.clone());
                }

                gui::same_line();
                if gui::button("Add-on's page") {
                    crate::updates::open_url(blender::PAGE);
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("How to install it by hand");
                }

                gui::same_line();
                close |= gui::button("Close");
            }
        }

        if close {
            gui::close_current_popup();
            self.blender.dialog = Dialog::Closed;
        }

        gui::end_popup();
        if let Some(b) = install {
            self.install_blender_addon(b);
        }
    }

    /// The Settings window's section: a row per Blender with its add-on, and a picker for one that wasn't found. What it does is done at
    /// once, not with the window's OK.
    pub(crate) fn draw_blender_settings(&mut self) {
        if self.blender.found.is_none() && self.blender.scan.is_none() {
            self.blender_scan();
        }

        if self.blender.latest.is_none() && self.blender.latest_rx.is_none() {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(blender::latest());
            });

            self.blender.latest_rx = Some(rx);
        }

        gui::separator_text("Blender");
        let mut ask = None;
        match &self.blender.found {
            None => {
                label("Blender");
                gui::text_disabled("Looking for it...");
            }

            Some(found) if found.is_empty() => {
                label("Blender");
                gui::text_disabled("Not found");
            }

            Some(found) => {
                let latest = self.blender.latest.as_ref().and_then(|l| l.as_ref().ok());
                for (i, b) in found.iter().enumerate() {
                    gui::push_id_int(i as i32);
                    let installing = self.blender.installing.as_ref().is_some_and(|(p, _)| *p == b.program);
                    if draw_row(b, latest, installing, self.blender.installing.is_some()) {
                        ask = Some(b.clone());
                    }

                    gui::pop_id();
                }
            }
        }

        if let Some(b) = ask {
            self.blender.dialog = Dialog::Ask(b);
        }

        gui::set_cursor_pos_x(crate::settings_window::LABEL_WIDTH);
        let picked = self.settings_ref().blender.program.clone();
        if gui::small_button(&format!("{}  Pick...##blender", icons::FOLDER_OPEN)) {
            let pattern = if cfg!(windows) { "blender.exe" } else { "*.*" };
            let start = picked.clone().unwrap_or_default();
            crate::file_dialogs::ask_file(PICK, false, &start, &[("Blender".to_owned(), pattern.to_owned())]);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Use a Blender that is not listed");
        }

        // The picker answers in a later frame.
        let mut change = crate::file_dialogs::answer(PICK).map(Some);
        if let Some(p) = &picked {
            gui::same_line();
            if gui::small_button(&format!("{}##blender_clear", icons::X)) {
                change = Some(None);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(&format!("Forget the one picked: {}", p.display()));
            }
        }

        if let Some(program) = change {
            self.set_blender(|s| s.program.clone_from(&program));
            self.blender_scan();
        }
    }
}

/// A Blender's row: its version, its add-on, and Install or Update where there is something to do; true when that was clicked.
fn draw_row(b: &Blender, latest: Option<&Version>, installing: bool, busy: bool) -> bool {
    label(&b.name());
    path_tooltip(&b.program);
    if installing {
        gui::spinner(gui::text_line_height() * 0.5, 2.0, crate::styled::accent());
        gui::same_line();
        gui::text("Installing the add-on...");
        return false;
    }

    if !b.supported() {
        let (major, minor) = blender::OLDEST;
        gui::text_colored(theme::warning(), &format!("{}  The add-on needs {major}.{minor} or newer", icons::TRIANGLE_ALERT));
        return false;
    }

    let button = match &b.addon {
        None => {
            gui::text_disabled("No Total War add-on");
            Some("Install add-on...")
        }

        Some(blender::Addon { version: Some(v) }) => {
            gui::text_colored(theme::success(), &format!("{}  Total War add-on {v}", icons::CIRCLE_CHECK));
            latest.is_some_and(|l| l > v).then_some("Update...")
        }

        Some(_) => {
            gui::text_colored(theme::warning(), &format!("{}  An old Total War add-on", icons::TRIANGLE_ALERT));
            Some("Update...")
        }
    };

    let Some(button) = button else { return false };
    gui::same_line();
    gui::begin_disabled(busy);
    let clicked = gui::small_button(&format!("{}  {button}", icons::DOWNLOAD));
    gui::end_disabled();
    if gui::is_item_hovered_allow_disabled()
        && let Some(v) = latest
    {
        gui::set_tooltip(&format!("Version {v}: models, skeletons and animations made in Blender, exported as CS2"));
    }

    clicked
}

/// Shows `path` over the row's label.
fn path_tooltip(path: &Path) {
    if gui::is_item_hovered() {
        gui::set_tooltip(&path.display().to_string());
    }
}
