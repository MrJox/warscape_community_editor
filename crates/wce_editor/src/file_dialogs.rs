//! Open, save and folder dialogs: the platform's own, through SDL (`SDL_ShowFileDialogWithProperties`: the Common Item Dialog on Windows,
//! the XDG Desktop Portal or zenity on Linux, the native panel on macOS). They are asynchronous: asking returns at once, the editor keeps
//! drawing, and the answer comes back to a callback on the main thread in a later frame (`Editor::poll_file_dialog`). One dialog at a time;
//! while it is open the app takes no input (wce_app drops the presses) and a card over the window says what it waits for.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::{Arc, Mutex};

use sdl3_sys::dialog::{
    SDL_DialogFileFilter, SDL_FileDialogType, SDL_PROP_FILE_DIALOG_FILTERS_POINTER, SDL_PROP_FILE_DIALOG_LOCATION_STRING,
    SDL_PROP_FILE_DIALOG_MANY_BOOLEAN, SDL_PROP_FILE_DIALOG_NFILTERS_NUMBER, SDL_PROP_FILE_DIALOG_TITLE_STRING,
    SDL_PROP_FILE_DIALOG_WINDOW_POINTER, SDL_ShowFileDialogWithProperties,
};
use sdl3_sys::error::SDL_GetError;
use sdl3_sys::properties::{
    SDL_CreateProperties, SDL_DestroyProperties, SDL_SetBooleanProperty, SDL_SetNumberProperty, SDL_SetPointerProperty,
    SDL_SetStringProperty,
};
use sdl3_sys::stdinc::SDL_free;
use sdl3_sys::video::{SDL_GetWindows, SDL_Window};

use crate::editor::Editor;
use crate::{gui, icons, theme};
use dear_imgui_sys as sys;
use wce_foundation::log;
use wce_vfs::steam_detect::dialog_start;

/// What the user did in the dialog.
#[derive(Debug)]
enum Outcome {
    /// At least one; more only of [`Kind::OpenMany`].
    Picked(Vec<PathBuf>),
    Cancelled,
    Failed(String),
}

/// Where SDL's callback (on any thread) leaves the outcome for the main thread.
type Slot = Arc<Mutex<Option<Outcome>>>;

/// What runs with the chosen paths, on the main thread. Nothing runs when the dialog was cancelled.
type Done = Box<dyn FnOnce(&mut Editor, Vec<PathBuf>)>;

/// `done`, for a dialog that gives one path.
fn one(done: impl FnOnce(&mut Editor, PathBuf) + 'static) -> Done {
    Box::new(|e, paths| {
        if let Some(path) = paths.into_iter().next() {
            done(e, path);
        }
    })
}

/// The dialog open now.
pub(crate) struct Pending {
    slot: Slot,
    done: Done,
    /// What the card over the window names.
    what: String,
    /// The filters' strings and the array SDL reads: SDL wants them alive until it answers.
    _names: Vec<CString>,
    _filters: Vec<SDL_DialogFileFilter>,
}

#[derive(Clone, Copy)]
enum Kind {
    Open,
    OpenMany,
    Save,
    Folder,
}

/// A dialog asked for by a widget that has no `Editor` at hand (`ask_file`, `ask_folder`): opened at the start of the next frame.
struct Asked {
    key: String,
    /// Some(save) for a file dialog, None for a folder picker.
    save: Option<bool>,
    title: String,
    start: PathBuf,
    filters: Vec<(String, String)>,
}

thread_local! {
    static ASKED: std::cell::RefCell<Option<Asked>> = const { std::cell::RefCell::new(None) };
    static ANSWERS: std::cell::RefCell<std::collections::HashMap<String, PathBuf>> = std::cell::RefCell::new(Default::default());
}

/// For a widget drawn without the `Editor` (a settings field): asks for a file dialog (as `Editor::file_dialog`) whose answer the widget
/// takes later with `answer(key)`. `key` names the widget (unique among those that ask).
pub fn ask_file(key: &str, save: bool, initial: &Path, filters: &[(String, String)]) {
    let asked =
        Asked { key: key.to_owned(), save: Some(save), title: String::new(), start: initial.to_path_buf(), filters: filters.to_vec() };
    ASKED.with(|a| *a.borrow_mut() = Some(asked));
}

/// For a widget drawn without the `Editor`: asks for a folder picker (as `Editor::pick_folder`); `answer(key)` gives the folder later.
pub fn ask_folder(key: &str, title: &str, start: &Path) {
    let asked = Asked { key: key.to_owned(), save: None, title: title.to_owned(), start: start.to_path_buf(), filters: vec![] };
    ASKED.with(|a| *a.borrow_mut() = Some(asked));
}

/// The path chosen in the dialog `key` asked for (`ask_file`, `ask_folder`), once; None until then and when it was cancelled.
pub fn answer(key: &str) -> Option<PathBuf> {
    ANSWERS.with(|a| a.borrow_mut().remove(key))
}

impl Editor {
    /// An open (`save` false) or save file dialog starting at `initial` (a folder, or a file's path whose name is filled in: see
    /// `dialog_start`); `filters` are (name, patterns separated by spaces: `*.png`, `*.*`, `tile.wce`) pairs. `done` runs with the chosen
    /// path in a later frame; nothing runs when the user cancels.
    pub fn file_dialog(
        &mut self,
        save: bool,
        initial: &Path,
        filters: &[(String, String)],
        done: impl FnOnce(&mut Editor, PathBuf) + 'static,
    ) {
        let (dir, name) = dialog_start(initial);
        let location = match (dir, name.is_empty()) {
            (Some(d), _) => format!("{}{MAIN_SEPARATOR}{name}", d.display().to_string().trim_end_matches(['/', '\\'])),
            (None, false) => name,
            (None, true) => String::new(),
        };

        let kind = if save { Kind::Save } else { Kind::Open };
        let what = if save { "Choose where to save" } else { "Choose a file" };
        self.show_file_dialog(kind, None, &location, filters, what, one(done));
    }

    /// An open file dialog that takes several files, starting in the folder `start` (where the last one was, when it is none).
    pub fn files_dialog(&mut self, start: &Path, filters: &[(String, String)], done: impl FnOnce(&mut Editor, Vec<PathBuf>) + 'static) {
        let location = if start.is_dir() { format!("{}{MAIN_SEPARATOR}", start.display()) } else { String::new() };
        self.show_file_dialog(Kind::OpenMany, None, &location, filters, "Choose files", Box::new(done));
    }

    /// A folder picker titled `title`, starting at `start` when it is a folder. `done` runs with the chosen folder in a later frame.
    pub fn pick_folder(&mut self, title: &str, start: &Path, done: impl FnOnce(&mut Editor, PathBuf) + 'static) {
        let location = if start.is_dir() { start.display().to_string() } else { String::new() };
        self.show_file_dialog(Kind::Folder, Some(title), &location, &[], title, one(done));
    }

    /// Whether a file dialog is open (the app takes no input then).
    pub fn file_dialog_open(&self) -> bool {
        self.file_dialog.is_some()
    }

    fn show_file_dialog(&mut self, kind: Kind, title: Option<&str>, location: &str, filters: &[(String, String)], what: &str, done: Done) {
        if self.file_dialog.is_some() {
            self.status("A file dialog is open already: finish it first", true);
            return;
        }

        let mut names = vec![];
        let mut patterns = vec![];
        for (name, pattern) in filters {
            let Some(pattern) = sdl_pattern(pattern) else { continue };
            let (Ok(name), Ok(pattern)) = (CString::new(name.as_str()), CString::new(pattern)) else { continue };
            names.push(name);
            patterns.push(pattern);
        }

        let filters =
            names.iter().zip(&patterns).map(|(n, p)| SDL_DialogFileFilter { name: n.as_ptr(), pattern: p.as_ptr() }).collect::<Vec<_>>();
        names.extend(patterns);

        let slot: Slot = Arc::default();
        let location = CString::new(location).unwrap_or_default();
        let title = title.and_then(|t| CString::new(t).ok());
        let ty = match kind {
            Kind::Open | Kind::OpenMany => SDL_FileDialogType::OPENFILE,
            Kind::Save => SDL_FileDialogType::SAVEFILE,
            Kind::Folder => SDL_FileDialogType::OPENFOLDER,
        };

        // The pending dialog first: SDL may answer before it returns (an error), into the slot it already holds.
        self.file_dialog = Some(Pending { slot: slot.clone(), done, what: what.to_owned(), _names: names, _filters: filters });
        let pending = self.file_dialog.as_ref().expect("set above");

        // SAFETY: SDL copies the strings before it returns and reads the filters until it answers (`Pending` keeps them until then); the
        // window is the editor's live one; the callback gets the slot's reference back (`Arc::into_raw`) and takes it.
        unsafe {
            let props = SDL_CreateProperties();
            if !pending._filters.is_empty() {
                SDL_SetPointerProperty(props, SDL_PROP_FILE_DIALOG_FILTERS_POINTER, pending._filters.as_ptr() as *mut c_void);
                SDL_SetNumberProperty(props, SDL_PROP_FILE_DIALOG_NFILTERS_NUMBER, pending._filters.len() as i64);
            }

            SDL_SetPointerProperty(props, SDL_PROP_FILE_DIALOG_WINDOW_POINTER, main_window().cast());
            if !location.is_empty() {
                SDL_SetStringProperty(props, SDL_PROP_FILE_DIALOG_LOCATION_STRING, location.as_ptr());
            }

            if matches!(kind, Kind::OpenMany) {
                SDL_SetBooleanProperty(props, SDL_PROP_FILE_DIALOG_MANY_BOOLEAN, true);
            }

            if let Some(t) = &title {
                SDL_SetStringProperty(props, SDL_PROP_FILE_DIALOG_TITLE_STRING, t.as_ptr());
            }

            SDL_ShowFileDialogWithProperties(ty, Some(answered), Arc::into_raw(slot).cast_mut().cast(), props);
            SDL_DestroyProperties(props);
        }
    }

    /// Once a frame: when the dialog has answered, runs what was waiting for a chosen path (a failure goes to the log and the status bar).
    pub(crate) fn poll_file_dialog(&mut self) {
        // A widget's dialog (`ask_file`, `ask_folder`): opened now, its answer kept for `answer`.
        if let Some(a) = ASKED.with(|a| a.borrow_mut().take()) {
            let key = a.key.clone();
            let keep = move |_: &mut Editor, p: PathBuf| ANSWERS.with(|answers| _ = answers.borrow_mut().insert(key, p));
            match a.save {
                Some(save) => self.file_dialog(save, &a.start, &a.filters, keep),
                None => self.pick_folder(&a.title, &a.start, keep),
            }
        }

        let Some(outcome) = self.file_dialog.as_ref().and_then(|p| p.slot.lock().ok()?.take()) else { return };
        let pending = self.file_dialog.take().expect("answered above");
        match outcome {
            Outcome::Picked(paths) => (pending.done)(self, paths),
            Outcome::Cancelled => {}
            Outcome::Failed(why) => {
                let msg = format!("The file dialog could not open: {why}");
                log::error(&msg);
                self.status(&msg, true);
            }
        }
    }

    /// While a dialog is open: the window dimmed under a card that says what the editor waits for. On the foreground draw list, over every
    /// window and popup (a modal popup of its own would close the one the dialog was asked from).
    pub(crate) fn draw_file_dialog_overlay(&self) {
        let Some(pending) = &self.file_dialog else { return };
        let vp = gui::main_viewport();
        let dl = gui::foreground_draw_list();
        let (min, size) = (vp.Pos, vp.Size);
        dl.rect_filled(min, gui::v2(min.x + size.x, min.y + size.y), theme::u32(style(sys::ImGuiCol_ModalWindowDimBg)), 0.0);

        let head = format!("{}  {}", icons::FOLDER_OPEN, pending.what);
        let sub = "Waiting for the file dialog. Pick something there, or cancel it.";
        let (h, s) = (gui::calc_text_size(&head), gui::calc_text_size(sub));
        let pad = 16.0;
        let w = h.x.max(s.x) + pad * 2.0;
        let card_h = h.y + s.y + pad * 2.0 + 6.0;
        let c0 = gui::v2(min.x + (size.x - w) * 0.5, min.y + (size.y - card_h) * 0.5);
        let c1 = gui::v2(c0.x + w, c0.y + card_h);
        dl.rect_filled(c0, c1, theme::u32(theme::palette_background()), 6.0);
        dl.rect(c0, c1, theme::u32(style(sys::ImGuiCol_Border)), 6.0, 1.0);
        dl.text(gui::v2(c0.x + pad, c0.y + pad), theme::u32(theme::text()), &head);
        dl.text(gui::v2(c0.x + pad, c0.y + pad + h.y + 6.0), theme::u32(theme::dim()), sub);
    }
}

/// A style colour as the theme's [r, g, b, a].
fn style(idx: i32) -> [f32; 4] {
    let c = gui::style_color(idx);
    [c.x, c.y, c.z, c.w]
}

/// The editor's window, the dialog's parent (null when there is none: the dialog has no parent then).
fn main_window() -> *mut SDL_Window {
    // SAFETY: SDL's list of windows, freed after its first entry is read.
    unsafe {
        let mut count: c_int = 0;
        let list = SDL_GetWindows(&mut count);
        if list.is_null() {
            return std::ptr::null_mut();
        }

        let window = if count > 0 { *list } else { std::ptr::null_mut() };
        SDL_free(list.cast());
        window
    }
}

/// SDL's answer, on whichever thread its backend uses: the outcome into the slot.
unsafe extern "C" fn answered(userdata: *mut c_void, filelist: *const *const c_char, _filter: c_int) {
    // SAFETY: `userdata` is the slot `Arc::into_raw` gave (SDL answers once); `filelist` is null (an error: SDL's message is this thread's),
    // or a null-terminated list of UTF-8 paths that lives through the call.
    let outcome = unsafe {
        let slot = Arc::from_raw(userdata.cast_const().cast::<Mutex<Option<Outcome>>>());
        let outcome = if filelist.is_null() {
            Outcome::Failed(CStr::from_ptr(SDL_GetError()).to_string_lossy().into_owned())
        } else if (*filelist).is_null() {
            Outcome::Cancelled
        } else {
            let paths = (0..).map(|i| *filelist.add(i)).take_while(|p| !p.is_null());
            Outcome::Picked(paths.map(|p| PathBuf::from(CStr::from_ptr(p).to_string_lossy().into_owned())).collect())
        };

        (slot, outcome)
    };

    if let Ok(mut s) = outcome.0.lock() {
        *s = Some(outcome.1);
    }
}

/// Our filter's patterns (`*.png *.dds`, `*.*`, `tile.wce`) as SDL's: extensions joined with `;` (`png;dds`), or `*` for any file. None
/// when nothing in it is an extension SDL takes.
fn sdl_pattern(pattern: &str) -> Option<String> {
    let mut exts: Vec<&str> = vec![];
    for p in pattern.split_whitespace() {
        if p == "*" || p == "*.*" {
            return Some("*".to_owned());
        }

        // `*.png` and a whole name (`tile.wce`) alike: what follows the last dot.
        let Some((_, ext)) = p.rsplit_once('.') else { continue };
        let ok = !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if ok && !exts.contains(&ext) {
            exts.push(ext);
        }
    }

    (!exts.is_empty()).then(|| exts.join(";"))
}

#[cfg(test)]
mod tests {
    use super::sdl_pattern;

    #[test]
    fn filter_patterns_become_sdl_extension_lists() {
        assert_eq!(sdl_pattern("*.png").as_deref(), Some("png"));
        assert_eq!(sdl_pattern("*.bin *.xml").as_deref(), Some("bin;xml"));
        assert_eq!(sdl_pattern("*.xml tile.wce tile.ted *.ted").as_deref(), Some("xml;wce;ted"));
        assert_eq!(sdl_pattern("*.*").as_deref(), Some("*"));
        assert_eq!(sdl_pattern("*.png *").as_deref(), Some("*"));
        assert_eq!(sdl_pattern("readme").as_deref(), None);
    }
}
