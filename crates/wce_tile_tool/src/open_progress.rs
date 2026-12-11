//! The modal window that says a tile is opening: from the click (the open waits until the window has been drawn, so it is on screen
//! before the editor stops to read the tile) through putting it on the scene and its first frame, to the models, trees, grass and map context that keep
//! coming in after it is shown. Any new tile document starts it (however it was opened); scripted runs (fixed step) never show it, so
//! their shots are not covered by it.

use std::time::Instant;

use wce_foundation::log;

use wce_editor::{Editor, gui, theme};
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::tile_document::TileDocument;

use crate::tool::{Profile, TileTool, document_id};

/// The progress bar's width in the tool's progress windows (opening a tile, To mod pack, Launch in game), pixels.
pub(crate) const PROGRESS_WIDTH: f32 = 480.0;

/// An open waiting for the window to be on screen.
type Action = Box<dyn FnOnce(&mut TileTool, &mut Editor) -> String>;

/// How long nothing has to be loading before the window goes (the trees' and grass' jobs start a moment after the tile is shown).
const QUIET_S: f32 = 0.3;

/// Past this the window goes even if something is still loading (the map context can keep streaming as the camera moves).
const GIVE_UP_S: f32 = 120.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    /// The window is shown first; the open runs in the next frame.
    Queued,
    /// The document is made: it is put on the scene and drawn for the first time (the frames that stop the editor).
    Preparing,
    /// The tile is on screen; what loads on threads is still coming in.
    Streaming,
}

#[derive(Default)]
pub(crate) struct OpenProgress {
    run: Option<Run>,

    /// The tile document last seen: a different one is a tile just opened.
    seen: Option<DocumentId>,

    /// The modal is open (it is closed from inside itself, the frame after the run ends).
    popup: bool,
}

struct Run {
    title: String,
    stage: Stage,
    action: Option<Action>,
    doc: Option<DocumentId>,
    started: Instant,
    stage_started: Instant,
    /// Frames the current stage has been drawn in.
    frames: u32,
    /// The most models seen waiting at once, the bar's whole.
    models_max: usize,
    /// When everything was last seen loaded, while it still is.
    quiet_since: Option<Instant>,
    /// The bar never goes back.
    fraction: f32,
    step: String,
}

impl Run {
    fn new(title: String, stage: Stage, action: Option<Action>, doc: Option<DocumentId>) -> Self {
        let now = Instant::now();
        Self {
            title,
            stage,
            action,
            doc,
            started: now,
            stage_started: now,
            frames: 0,
            models_max: 0,
            quiet_since: None,
            fraction: 0.0,
            step: "Reading the tile".to_owned(),
        }
    }

    fn enter(&mut self, stage: Stage) {
        self.stage = stage;
        self.stage_started = Instant::now();
        self.frames = 0;
    }
}

/// The name a path to open is shown by: a tile.ted / tile.wce by its tile and variation folders, a folder by its last two names (a tile's
/// variation), an entry by its file's.
pub(crate) fn title_of(path: &std::path::Path) -> String {
    let name = |p: &std::path::Path| p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let file = name(path).to_lowercase();
    let dir = if file == wce_tile::project_files::TED_FILE || file == wce_tile::project_files::WCE_FILE {
        path.parent()
    } else if path.is_dir() {
        Some(path)
    } else {
        return path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    };

    let Some(dir) = dir else { return String::new() };
    match dir.parent().map(name).filter(|n| !n.is_empty()) {
        Some(up) => format!("{up}/{}", name(dir)),
        None => name(dir),
    }
}

/// What still loads for the open tile: the steps' names (empty when nothing does) and how much of the whole is done.
fn loading(tool: &TileTool, e: &mut Editor, id: DocumentId, models_max: &mut usize) -> (Vec<String>, f32) {
    let waiting = e.renderer().map_or(0, |r| r.draw_stats().waiting_models.max(r.models().pending()));
    *models_max = (*models_max).max(waiting);
    let (trees, grass) =
        e.docs.find_as::<TileDocument>(id).map_or((false, false), |d| (d.tile().generating_trees(), d.tile().generating_grass()));

    // The map around the tile: its map read, then its first ring of chunks built.
    let c = &tool.context;
    let context = c.shown && (!c.busy.is_empty() || c.view.streamer.as_ref().is_some_and(|s| s.stats().first_s.is_none()));

    let mut steps = vec![];
    let mut parts = vec![];
    if waiting > 0 {
        steps.push(format!("Loading models ({waiting} left)"));
    }

    parts.push(if *models_max == 0 { 1.0 } else { 1.0 - waiting as f32 / *models_max as f32 });
    if trees {
        steps.push("Generating trees".to_owned());
    }

    if grass {
        steps.push("Generating grass".to_owned());
    }

    parts.push(if trees || grass { 0.0 } else { 1.0 });
    if c.shown {
        if context {
            steps.push(if c.busy.is_empty() { "Building the map around the tile".to_owned() } else { c.busy.clone() });
        }

        parts.push(if context { 0.0 } else { 1.0 });
    }

    let done = parts.iter().sum::<f32>() / parts.len() as f32;
    (steps, done)
}

impl TileTool {
    /// Opens a tile (`open`, the whole action: its message goes to the status bar) once the window saying so is on screen: in the next
    /// frame's update (a scripted run, which shows no window, as well: its clicks open the same way). What this returns is for the status
    /// bar meanwhile.
    pub(crate) fn open_later(
        &mut self,
        e: &mut Editor,
        title: &str,
        open: impl FnOnce(&mut TileTool, &mut Editor) -> String + 'static,
    ) -> String {
        if self.profile != Profile::Tile {
            return open(self, e);
        }

        self.opening.run = Some(Run::new(title.to_owned(), Stage::Queued, Some(Box::new(open)), None));
        format!("opening {title}...")
    }

    /// Each frame, before the scene is drawn: the waiting open runs, a new tile document starts the window, the stages move on.
    pub(crate) fn update_open_progress(&mut self, e: &mut Editor) {
        if self.profile != Profile::Tile {
            return;
        }

        // The open waiting for the window: it was drawn last frame, so it is on screen while the editor stops to read the tile (a scripted
        // run draws none).
        let scripted = e.scripted_input();
        if let Some(run) = self.opening.run.as_mut()
            && run.stage == Stage::Queued
            && (run.frames > 0 || scripted || run.started.elapsed().as_secs_f32() > 1.0)
            && let Some(open) = run.action.take()
        {
            let msg = open(self, e);
            e.status(&msg, msg.starts_with("open failed"));
        }

        // A tile document that was not there: a tile opened (by the waiting open, a command, a prompt, a reload...).
        let id = document_id(e);
        let fresh = id.is_some() && id != self.opening.seen;
        self.opening.seen = id;
        if e.scripted_input() {
            self.opening.run = None;
            return;
        }

        if fresh && let Some(id) = id {
            let title = e.docs.find(id).map(|d| d.title()).unwrap_or_default();
            match self.opening.run.as_mut() {
                Some(run) => {
                    run.doc = Some(id);
                    run.title = title;
                    run.enter(Stage::Preparing);
                }

                None => self.opening.run = Some(Run::new(title, Stage::Preparing, None, Some(id))),
            }

            if let Some(run) = self.opening.run.as_mut() {
                run.step = "Putting the tile on the scene".to_owned();
                run.fraction = run.fraction.max(0.15);
            }

            return;
        }

        let Some(stage) = self.opening.run.as_ref().map(|r| r.stage) else { return };
        match stage {
            // The open ran and made no document (it failed, the tile was open already, or a prompt asks first): nothing is opening.
            Stage::Queued => {
                if self.opening.run.as_ref().is_some_and(|r| r.action.is_none()) {
                    self.opening.run = None;
                }
            }

            // Published in the first frame after the open, drawn in it: the frame after that, the tile is on screen.
            Stage::Preparing => {
                let run = self.opening.run.as_mut().expect("a run");
                if run.doc != document_id(e) {
                    self.opening.run = None;
                } else if run.frames >= 2 || run.stage_started.elapsed().as_secs_f32() > 5.0 {
                    run.enter(Stage::Streaming);
                    run.fraction = run.fraction.max(0.3);
                } else if run.frames >= 1 {
                    run.step = "Drawing the tile for the first time".to_owned();
                }
            }

            Stage::Streaming => {
                let Some(id) = self.opening.run.as_ref().and_then(|r| r.doc).filter(|&d| Some(d) == document_id(e)) else {
                    self.opening.run = None;
                    return;
                };

                let mut models_max = self.opening.run.as_ref().map_or(0, |r| r.models_max);
                let (steps, done) = loading(self, e, id, &mut models_max);
                let run = self.opening.run.as_mut().expect("a run");
                run.models_max = models_max;
                run.fraction = run.fraction.max(0.3 + 0.7 * done);
                if steps.is_empty() {
                    let quiet = *run.quiet_since.get_or_insert_with(Instant::now);
                    if quiet.elapsed().as_secs_f32() >= QUIET_S {
                        let took = run.started.elapsed().as_secs_f32();
                        log::info(format!("{}: opened and loaded in {took:.1} s", run.title));
                        self.opening.run = None;
                        return;
                    }
                } else {
                    run.quiet_since = None;
                    run.step = steps.join(", ");
                }

                if run.started.elapsed().as_secs_f32() > GIVE_UP_S {
                    self.opening.run = None;
                }
            }
        }
    }

    /// The window: modal, centred over the editor, until everything is loaded.
    pub(crate) fn draw_open_progress(&mut self, e: &Editor) {
        const ID: &str = "Opening tile##open_progress";
        let wanted = self.opening.run.is_some() && !e.scripted_input();
        if wanted && !self.opening.popup {
            gui::open_popup(ID);
            self.opening.popup = true;
        }

        if !self.opening.popup {
            return;
        }

        let vp = gui::main_viewport();
        gui::set_next_window_pos(
            gui::v2(vp.WorkPos.x + vp.WorkSize.x * 0.5, vp.WorkPos.y + vp.WorkSize.y * 0.5),
            gui::COND_ALWAYS,
            gui::v2(0.5, 0.5),
        );
        let flags = gui::WINDOW_ALWAYS_AUTO_RESIZE | gui::WINDOW_NO_MOVE | gui::WINDOW_NO_SAVED_SETTINGS;
        if !gui::begin_popup_modal(ID, None, flags) {
            self.opening.popup = false;
            return;
        }

        let Some(run) = self.opening.run.as_mut().filter(|_| wanted) else {
            gui::close_current_popup();
            gui::end_popup();
            self.opening.popup = false;
            return;
        };

        // Dear ImGui keeps a window that sizes itself hidden in the frame it appears: only the frames it is drawn in count (the open waits
        // for one, so the window is on screen while the editor stops to read the tile).
        if !gui::is_window_appearing() {
            run.frames += 1;
        }

        {
            gui::text_disabled(&run.title);
            gui::separator();
            let line = gui::text_line_height();
            gui::spinner(line * 0.5, 2.0, theme::text());
            gui::same_line();
            gui::text(&format!("{}...", run.step));
            gui::spacing();

            // Within a stage the bar creeps on (never reaching the next one), so that it moves.
            let creep = 1.0 - 1.0 / (1.0 + run.stage_started.elapsed().as_secs_f32() / 4.0);
            let next = match run.stage {
                Stage::Queued => 0.15,
                Stage::Preparing => 0.3,
                Stage::Streaming => 1.0,
            };
            let shown = run.fraction + (next - run.fraction).max(0.0) * creep * 0.5;
            gui::progress_bar(shown, PROGRESS_WIDTH, &format!("{:.0} s", run.started.elapsed().as_secs_f32()));
        }

        gui::end_popup();
    }
}
