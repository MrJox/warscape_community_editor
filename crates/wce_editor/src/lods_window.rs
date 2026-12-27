//! The LODs window of the Unit and Tile tools (a model's right-click menu, "Generate LODs..."): what levels of detail a model has, the ones
//! to make (`wce_lod`), and a look at each in the viewport. Build writes the model's file into the project's loose folder; Revert puts back
//! what was there when the window took the model.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use rpfm_lib::files::rigidmodel::RigidModel;
use wce_editor_core::command_registry::CommandRegistry;
use wce_foundation::jobs::io_pool;
use wce_lod::{InnerFaces, Kind, Level, Made, MeshRule, Request, Settings, Silhouette};
use wce_render::draw_set::ShownLod;
use wce_vfs::normalize;

use crate::commands::{fail, ok};
use crate::editor::Editor;
use crate::{gui, icons, styled, theme};

const TITLE: &str = "LODs";
const WIDTH: f32 = 470.0;
const DETAIL: std::ops::RangeInclusive<f32> = 0.25..=3.0;

type Built = Result<(Vec<u8>, Vec<Made>), String>;

/// A LOD's row.
#[derive(Clone, Debug)]
struct Row {
    build: bool,

    /// Of LOD 0's triangles, before `detail`.
    share: f32,
    distance: f32,

    /// How it came out when it was last made here.
    made: Option<Made>,
}

/// The model the window shows.
struct Loaded {
    model: RigidModel,
    levels: Vec<Level>,
    meshes: Vec<Option<(String, usize)>>,
    refusal: Option<String>,
    rows: Vec<Row>,
    kind: Kind,
}

/// A model's file before the window changed it: its bytes, and whether they were a loose copy.
struct Original {
    bytes: Vec<u8>,
    loose: bool,
}

/// What the active tool had selected when the window last looked, and its models.
struct Followed {
    selection: u64,
    version: u64,
    models: Vec<String>,
}

pub(crate) struct LodsWindow {
    open: bool,
    focus: bool,
    followed: Option<Followed>,

    /// The models to choose from (a building's pieces), and the one shown.
    paths: Vec<String>,
    current: usize,
    loaded: Option<Loaded>,
    error: String,
    detail: f32,
    silhouette: Silhouette,
    inner_faces: InnerFaces,
    inner_faces_from: usize,
    rules: Vec<MeshRule>,

    /// The LOD the viewport shows the model at (`None`: by its distance).
    shown: Option<usize>,
    job: Option<(String, Receiver<Built>)>,
    originals: HashMap<String, Original>,
}

impl Default for LodsWindow {
    fn default() -> Self {
        Self {
            open: false,
            focus: false,
            followed: None,
            paths: vec![],
            current: 0,
            loaded: None,
            error: String::new(),
            detail: 1.0,
            silhouette: Silhouette::default(),
            inner_faces: InnerFaces::default(),
            inner_faces_from: 0,
            rules: vec![],
            shown: None,
            job: None,
            originals: HashMap::new(),
        }
    }
}

impl LodsWindow {
    fn path(&self) -> Option<&String> {
        self.paths.get(self.current)
    }

    fn settings(&self, kind: Kind) -> Settings {
        Settings {
            kind,
            silhouette: self.silhouette,
            inner_faces: self.inner_faces,
            inner_faces_from: self.inner_faces_from,
            meshes: self.rules.clone(),
        }
    }

    /// Takes a model's file: its rows as the kind has them, the missing LODs and the copies ticked.
    fn take(&mut self, bytes: Result<Vec<u8>, String>) {
        self.loaded = None;
        self.error.clear();
        self.rules.clear();
        let Some(path) = self.path().cloned() else { return };
        match bytes.and_then(|b| wce_formats::rigid_model::decode(&b)) {
            Ok(model) => {
                let kind = Kind::of(&path);
                self.loaded = Some(Loaded {
                    levels: wce_lod::levels(&model),
                    meshes: wce_lod::meshes(&model),
                    refusal: wce_lod::refusal(&model),
                    rows: rows(&model, kind),
                    kind,
                    model,
                });
            }

            Err(error) => self.error = error,
        }
    }

    /// The LODs ticked, or why they can't be made.
    fn requests(&self) -> Result<Vec<Request>, String> {
        let l = self.loaded.as_ref().ok_or("no model")?;
        if let Some(why) = &l.refusal {
            return Err(why.clone());
        }

        let wanted: Vec<Request> = (0..l.rows.len())
            .filter(|&i| l.rows[i].build)
            .map(|i| Request { level: i, share: self.share(&l.rows[i]), distance: l.rows[i].distance })
            .collect();
        let last = wanted.last().ok_or("tick a LOD to build")?.level;
        match (1..last).find(|&i| i >= l.levels.len() && !l.rows[i].build) {
            Some(gap) => Err(format!("LOD {gap} is missing: tick it too")),
            None => Ok(wanted),
        }
    }

    fn share(&self, r: &Row) -> f32 {
        (r.share * self.detail).clamp(0.005, 1.0)
    }
}

fn rows(model: &RigidModel, kind: Kind) -> Vec<Row> {
    let row = |(level, build)| {
        let r = wce_lod::request(model, kind, level, 1.0);
        Row { build, share: r.share, distance: r.distance, made: None }
    };
    wce_lod::wanted(model, kind).into_iter().enumerate().map(row).collect()
}

/// The models among paths, each once, as the game's files name them.
fn models_of(paths: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    paths.iter().map(|p| normalize(p)).filter(|p| p.ends_with(".rigid_model_v2") && seen.insert(p.clone())).collect()
}

/// Whether two lists without doubles have the same models, in whatever order.
fn same_models(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().collect::<std::collections::HashSet<_>>() == b.iter().collect()
}

fn file_name(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".rigid_model_v2").unwrap_or(name)
}

fn thousands(n: usize) -> String {
    if n < 1000 { n.to_string() } else { format!("{},{:03}", n / 1000, n % 1000) }
}

impl Editor {
    /// Opens the LODs window on a model, or on several to choose from (a building's pieces): paths in the game's files.
    pub fn open_lods(&mut self, paths: &[String]) {
        let paths = models_of(paths);
        if paths.is_empty() {
            self.status("no model to make LODs for", true);
            return;
        }

        self.lods.open = true;
        self.lods.focus = true;
        self.lods.followed = None;
        self.lods.paths = paths;
        self.choose_lods_model(0);
    }

    /// Moves the open LODs window on to what is selected, when that changes or gets other models; the active tool calls it each frame.
    /// `selection` tells one selection from another, `version` one state of the document from another; `models` finds the selection's
    /// models. With none the window stays where it is, as it does on what it was opened on (a picture's model) until the next selection.
    pub fn follow_lods(&mut self, selection: u64, version: u64, models: impl FnOnce(&mut Self) -> Vec<String>) {
        if !self.lods.open {
            self.lods.followed = None;
            return;
        }

        if self.lods.followed.as_ref().is_some_and(|f| f.selection == selection && f.version == version) {
            return;
        }

        let models = models_of(&models(self));
        if models.is_empty() && self.lods.followed.is_some() {
            return;
        }

        let Some(was) = self.lods.followed.replace(Followed { selection, version, models: models.clone() }) else { return };
        let other = was.selection != selection || !same_models(&was.models, &models);
        if other && !same_models(&self.lods.paths, &models) {
            self.lods.paths = models;
            self.choose_lods_model(0);
        }
    }

    /// The model the LODs window is on, while it is open: a tool shows it.
    pub fn lods_model(&self) -> Option<&str> {
        self.lods.path().filter(|_| self.lods.open).map(String::as_str)
    }

    fn choose_lods_model(&mut self, i: usize) {
        self.lods.current = i;
        self.lods.shown = None;
        let bytes = self.lods.path().cloned().map_or_else(|| Err("no model".to_owned()), |p| self.model_bytes(&p));
        self.lods.take(bytes);
    }

    fn model_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        self.vfs().ok_or("no game files")?.read(path).map_err(|e| e.to_string())
    }

    fn build_lods(&mut self) -> Result<(), String> {
        if self.lods.job.is_some() {
            return Err("still building".to_owned());
        }

        let requests = self.lods.requests()?;
        let (Some(path), Some(l)) = (self.lods.path().cloned(), &self.lods.loaded) else { return Err("no model".to_owned()) };
        let (model, settings) = (l.model.clone(), self.lods.settings(l.kind));
        let (tx, rx) = channel();
        self.lods.job = Some((path, rx));
        io_pool().post(
            move || {
                let made = wce_lod::generate(&model, &requests, &settings).and_then(|(m, made)| Ok((wce_lod::encode(&m)?, made)));

                // Nobody waits for it any more: the editor closed.
                let _ = tx.send(made);
            },
            0.0,
        );
        Ok(())
    }

    /// Takes the finished build, if any: the file written, drawn and read by every loader from then on.
    fn follow_lods_job(&mut self) {
        let Some((path, rx)) = &self.lods.job else { return };
        let built = match rx.try_recv() {
            Ok(built) => built,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the build failed (see the log)".to_owned()),
        };
        let path = path.clone();
        self.lods.job = None;
        let made = built.and_then(|(bytes, made)| {
            let original = Original { bytes: self.model_bytes(&path)?, loose: self.loose_copy(&path).is_some() };
            self.write_model(&path, bytes)?;
            self.lods.originals.entry(path.clone()).or_insert(original);
            Ok(made)
        });
        match made {
            Ok(made) => {
                let list: Vec<String> = made.iter().map(|m| format!("LOD {}: {}", m.level, thousands(m.triangles))).collect();
                self.status(&format!("{}: {} triangles, saved in the project", file_name(&path), list.join(", ")), false);
                if self.lods.path() == Some(&path) {
                    self.reload_lods(&path, &made);
                }
            }

            Err(error) => {
                self.status(&format!("{}: {error}", file_name(&path)), true);
                self.lods.error = error;
            }
        }
    }

    /// The model's file again after a build or a revert, the window's choices kept.
    fn reload_lods(&mut self, path: &str, made: &[Made]) {
        let model = self.model_bytes(path).and_then(|b| wce_formats::rigid_model::decode(&b));
        let lods = &mut self.lods;
        lods.error.clear();
        match (model, &mut lods.loaded) {
            (Ok(model), Some(l)) => {
                l.levels = wce_lod::levels(&model);
                l.model = model;
                for (i, r) in l.rows.iter_mut().enumerate() {
                    r.made = made.iter().find(|m| m.level == i).copied().or(r.made.filter(|_| !made.is_empty()));
                }

                lods.shown = lods.shown.filter(|s| *s < l.levels.len());
            }

            (Err(error), _) => lods.error = error,
            _ => {}
        }
    }

    fn write_model(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), String> {
        let file = self.loose_path(path);
        let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
        folder
            .and_then(|()| wce_foundation::files::write_replacing(&file, &bytes))
            .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        self.model_changed(path, bytes);
        Ok(())
    }

    fn model_changed(&mut self, path: &str, bytes: Vec<u8>) {
        self.loose_changed(path);
        if let Some(r) = self.renderer() {
            r.models().replace_file(path, bytes);
        }
    }

    /// The model's file as it was before the window's first build of it: the loose copy there was, or none.
    fn revert_lods(&mut self) -> Result<(), String> {
        let path = self.lods.path().cloned().ok_or("no model")?;
        let original = self.lods.originals.remove(&path).ok_or("nothing was built")?;
        if original.loose {
            if let Err(e) = self.write_model(&path, original.bytes.clone()) {
                self.lods.originals.insert(path, original);
                return Err(e);
            }
        } else {
            let file = self.loose_path(&path);
            if let Err(e) = std::fs::remove_file(&file) {
                self.lods.originals.insert(path, original);
                return Err(format!("cannot delete {}: {e}", file.display()));
            }

            self.model_changed(&path, original.bytes);
        }

        self.reload_lods(&path, &[]);
        self.status(&format!("{}: as it was", file_name(&path)), false);
        Ok(())
    }

    pub(crate) fn draw_lods_window(&mut self) {
        self.follow_lods_job();
        if self.lods.open {
            // The window's state apart while it is drawn: what is clicked acts on the editor after.
            let mut w = std::mem::take(&mut self.lods);
            let act = w.draw();
            self.lods = w;
            let done = match act {
                Some(Act::Choose(i)) => {
                    self.choose_lods_model(i);
                    Ok(())
                }

                Some(Act::Build) => self.build_lods(),
                Some(Act::Revert) => self.revert_lods(),
                None => Ok(()),
            };
            if let Err(error) = done {
                self.status(&error, true);
            }
        }

        let shown = self.lods.shown.filter(|_| self.lods.open).zip(self.lods.path().cloned()).map(|(lod, model)| ShownLod { model, lod });
        if let Some(r) = self.renderer()
            && r.settings.lods.one != shown
        {
            r.settings.lods.one = shown;
        }
    }
}

enum Act {
    Choose(usize),
    Build,
    Revert,
}

impl LodsWindow {
    fn draw(&mut self) -> Option<Act> {
        let vp = gui::main_viewport();
        // At the right, over the Inspector rather than the model it shows.
        gui::set_next_window_pos(gui::v2(vp.Pos.x + vp.Size.x - 12.0, vp.Pos.y + 96.0), gui::COND_FIRST_USE_EVER, gui::v2(1.0, 0.0));
        if std::mem::take(&mut self.focus) {
            gui::set_next_window_focus();
        }

        let mut open = true;
        let mut act = None;
        if gui::begin(TITLE, Some(&mut open), gui::WINDOW_NO_DOCKING | gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            gui::dummy(gui::v2(WIDTH, 0.0));
            act = self.draw_body();
        }

        gui::end();
        self.open = open;
        act
    }

    fn draw_body(&mut self) -> Option<Act> {
        let mut act = None;
        let path = self.path().cloned().unwrap_or_default();
        let r = styled::row("Model", &path);
        if self.paths.len() > 1 {
            gui::set_next_item_width(r.width);
            if gui::begin_combo("##lods_model", file_name(&path)) {
                for (i, p) in self.paths.iter().enumerate() {
                    if gui::selectable(&format!("{}##{i}", file_name(p)), i == self.current, 0) {
                        act = Some(Act::Choose(i));
                    }

                    if gui::is_item_hovered() {
                        gui::set_tooltip(p);
                    }
                }

                gui::end_combo();
            }
        } else {
            gui::text(file_name(&path));
            if gui::is_item_hovered() {
                gui::set_tooltip(&path);
            }
        }

        if self.loaded.is_some() {
            self.draw_kind();
            self.draw_table();
            if let Some(why) = self.loaded.as_ref().and_then(|l| l.refusal.clone()) {
                gui::text_colored(theme::warning(), &format!("{}  No LODs: {why}.", icons::INFO));
            } else {
                self.draw_settings();
            }

            self.draw_shown();
        }

        if !self.error.is_empty() {
            gui::text_colored(theme::error(), &self.error);
        }

        gui::separator();
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        if self.job.is_some() {
            gui::align_text_to_frame_padding();
            gui::spinner(gui::text_line_height() * 0.35, 1.5, theme::dim());
            gui::same_line();
            gui::text_disabled("Building...");
            return act;
        }

        let ready = self.requests();
        let n = ready.as_ref().map_or(0, Vec::len);
        let what = match n {
            0 => "Build LODs".to_owned(),
            1 => "Build 1 LOD".to_owned(),
            n => format!("Build {n} LODs"),
        };
        let label = format!("{}  {what}##lods_build", icons::LAYERS);
        let tip = match &ready {
            Ok(_) => "Makes the ticked LODs from LOD 0 and saves the model in the project; the game's files stay as they are.".to_owned(),
            Err(why) => why.clone(),
        };
        if styled::primary_button(&label, half, ready.is_ok(), &tip) {
            act = Some(Act::Build);
        }

        gui::same_line();
        let built = self.originals.contains_key(&path);
        let tip = "Puts the model back as it was before the first build here.";
        if styled::wide_button(&format!("{}  Revert##lods_revert", icons::UNDO_2), half, built, tip) {
            act = Some(Act::Revert);
        }

        act
    }

    fn draw_kind(&mut self) {
        let Some(l) = &mut self.loaded else { return };
        let r = styled::row("Type", "What the model is: how far its LODs go down, as the game's own models of the type.");
        gui::set_next_item_width(r.width);
        let names = Kind::ALL.map(Kind::name);
        let mut at = Kind::ALL.iter().position(|k| *k == l.kind).unwrap_or(0) as i32;
        if gui::combo("##lods_kind", &mut at, &names) {
            l.set_kind(Kind::ALL[at as usize]);
        }
    }

    fn draw_table(&mut self) {
        let detail = self.detail;
        let Some(l) = &mut self.loaded else { return };
        let full = l.levels.first().map_or(0, |l| l.triangles);
        let flags = gui::TABLE_ROW_BG | gui::TABLE_SIZING_STRETCH_PROP;
        if !gui::begin_table("lods_table", 5, flags, gui::v2(0.0, 0.0)) {
            return;
        }

        for (name, weight) in [("Build", 1.1), ("Now", 1.6), ("New", 1.6), ("Up to", 0.9), ("##state", 0.4)] {
            gui::table_setup_column(name, gui::COLUMN_WIDTH_STRETCH, weight);
        }

        gui::table_headers_row_tips(&[
            ("Build", "The LODs to make; the others stay as they are."),
            ("Now", "The triangles the model's file has."),
            ("New", "About how many triangles it gets: more where the silhouette asks for them."),
            ("Up to", "The distance up to which the LOD is shown."),
            ("##state", ""),
        ]);
        for (i, r) in l.rows.iter_mut().enumerate() {
            let have = l.levels.get(i);
            gui::table_next_row();
            gui::table_next_column();
            gui::begin_disabled(i == 0 || l.refusal.is_some());
            let mut on = r.build;
            if gui::checkbox(&format!("LOD {i}##lods_tick"), &mut on) {
                r.build = on;
            }

            gui::end_disabled();
            if i == 0 && gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip("The model itself: it never changes.");
            }

            gui::table_next_column();
            gui::align_text_to_frame_padding();
            match have {
                None => gui::text_disabled("none"),
                Some(h) if h.copy => {
                    gui::text_colored(theme::warning(), &format!("{} copy", thousands(h.triangles)));
                    if gui::is_item_hovered() {
                        gui::set_tooltip("No fewer triangles than the LOD before.");
                    }
                }

                Some(h) => gui::text(&thousands(h.triangles)),
            }

            gui::table_next_column();
            if r.build {
                gui::align_text_to_frame_padding();
                let share = (r.share * detail).clamp(0.005, 1.0);
                gui::text(&format!("{} ({:.0}%)", thousands((full as f32 * share).round() as usize), share * 100.0));
            }

            gui::table_next_column();
            gui::align_text_to_frame_padding();
            let distance = if r.build { Some(r.distance) } else { have.map(|h| h.distance) };
            gui::text_disabled(&distance.map_or(String::new(), |d| format!("{d:.0} m")));
            gui::table_next_column();
            if let Some(m) = &r.made {
                gui::align_text_to_frame_padding();
                let (icon, colour) = if m.within { (icons::CHECK, theme::success()) } else { (icons::TRIANGLE_ALERT, theme::warning()) };
                gui::text_colored(colour, icon);
                if gui::is_item_hovered() {
                    let d = m.difference;
                    let what = if m.within { "Made" } else { "Made, but past the silhouette's limit: look at it" };
                    let look = if m.look > 0.0 { format!(", looks {:.1}% off from its distance", m.look) } else { String::new() };
                    gui::set_tooltip(&format!("{what}. Outline changed {:.1}%, holes {:.1}%{look}.", d.outline, d.holes));
                }
            }
        }

        gui::end_table();
    }

    fn draw_settings(&mut self) {
        let r = styled::row("Detail", "More or fewer triangles in every LOD made.");
        gui::set_next_item_width(r.width);
        gui::slider_float("##lods_detail", &mut self.detail, *DETAIL.start(), *DETAIL.end(), "%.2fx");
        let r = styled::row(
            "Silhouette",
            "How closely the outline and the look are kept: a LOD that changes them too much gets more triangles.",
        );
        let tips = [
            "Half the usual change allowed.",
            "2, 4, 8, 12% change of the outline allowed at LOD 1, 2, 3, 4; the look of far ones may be 1 to 3% off.",
            "The triangle count alone decides.",
        ];
        if let Some(i) =
            styled::segmented_tips("lods_outline", &["Strict", "Normal", "Off"], &tips, Some(self.silhouette as usize), r.width)
        {
            self.silhouette = [Silhouette::Strict, Silhouette::Normal, Silhouette::Off][i];
        }

        let r = styled::row("Inner faces", "Faces that hardly show from outside: the far LODs can do without them.");
        let tips = [
            "Every surface stays.",
            "Linings and insides go in the far LODs, as in the game's own models.",
            "Also the flat ends that close an opening, as a trouser waist.",
        ];
        let options = ["Keep", "Drop linings", "Linings, caps"];
        if let Some(i) = styled::segmented_tips("lods_inner", &options, &tips, Some(self.inner_faces as usize), r.width) {
            self.inner_faces = [InnerFaces::Keep, InnerFaces::Linings, InnerFaces::LiningsAndCaps][i];
        }

        if gui::collapsing_header("Advanced##lods", 0) {
            self.draw_advanced();
        }
    }

    fn draw_advanced(&mut self) {
        let (detail, inner) = (self.detail, self.inner_faces != InnerFaces::Keep);
        let Some(l) = &mut self.loaded else { return };
        let count = l.rows.len();
        if inner {
            let r = styled::row("Inner faces from", "The first LOD without its inner faces.");
            gui::set_next_item_width(r.width);
            let usual = format!("LOD {} (usual)", l.kind.inner_faces_from());
            let mut options = vec![usual];
            options.extend((1..count).map(|i| format!("LOD {i}")));
            let options: Vec<&str> = options.iter().map(String::as_str).collect();
            let mut at = self.inner_faces_from as i32;
            if gui::combo("##lods_from", &mut at, &options) {
                self.inner_faces_from = at as usize;
            }
        }

        for (i, row) in l.rows.iter_mut().enumerate().filter(|(_, r)| r.build) {
            let r = styled::row(&format!("LOD {i}"), "Its share of LOD 0's triangles, and the distance up to which it is shown.");
            let half = (r.width - gui::item_spacing().x) * 0.5;
            let mut percent = (row.share * detail * 100.0).clamp(0.5, 100.0);
            gui::set_next_item_width(half);
            if gui::drag_float(&format!("##lods_share{i}"), &mut percent, 0.2, 0.5, 100.0, "%.1f%%") {
                row.share = percent / 100.0 / detail;
            }

            gui::same_line();
            gui::set_next_item_width(half);
            gui::drag_float(&format!("##lods_distance{i}"), &mut row.distance, 1.0, 1.0, 10_000.0, "%.0f m");
        }

        // What each mesh does, when there is more than one.
        if l.meshes.iter().flatten().count() < 2 {
            return;
        }

        gui::separator_text("Meshes");
        let mut options = vec!["Simplify".to_owned(), "Keep as it is".to_owned()];
        options.extend((1..count).map(|i| format!("Gone from LOD {i}")));
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        self.rules.resize(l.meshes.len(), MeshRule::Simplify);
        for (i, mesh) in l.meshes.iter().enumerate() {
            let Some((name, triangles)) = mesh else { continue };
            let r = styled::row(name, &format!("{name}: {} triangles", thousands(*triangles)));
            gui::set_next_item_width(r.width);
            let mut at = match self.rules[i] {
                MeshRule::Simplify => 0,
                MeshRule::Keep => 1,
                MeshRule::DropFrom(n) => n as i32 + 1,
            };
            if gui::combo(&format!("##lods_mesh{i}"), &mut at, &options) {
                self.rules[i] = rule(at as usize);
            }
        }
    }

    fn draw_shown(&mut self) {
        let Some(l) = &self.loaded else { return };
        let r = styled::row("Show", "The LOD the viewport shows this model at, whatever the distance.");
        let mut options = vec!["Auto".to_owned()];
        options.extend((0..l.levels.len()).map(|i| format!("LOD {i}")));
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        let current = self.shown.map_or(0, |s| s + 1);
        if let Some(i) = styled::segmented("lods_show", &options, Some(current), r.width) {
            self.shown = i.checked_sub(1);
        }
    }
}

impl Loaded {
    /// The kind's shares; what is ticked and the distances stay.
    fn set_kind(&mut self, kind: Kind) {
        self.kind = kind;
        let old = std::mem::replace(&mut self.rows, rows(&self.model, kind));
        for (new, old) in self.rows.iter_mut().zip(old) {
            *new = Row { share: new.share, ..old };
        }
    }
}

fn rule(option: usize) -> MeshRule {
    match option {
        0 => MeshRule::Simplify,
        1 => MeshRule::Keep,
        n => MeshRule::DropFrom(n - 1),
    }
}

const USAGE: &str = "lods open <model path>... | model <number> | tick <LOD>... | set <type|detail|silhouette|inner|inner_from> <value> | \
                     lod <LOD> <share %> <metres> | mesh <number> <simplify|keep|LOD it goes from> | show <LOD|auto> | build | wait | \
                     revert | info | close";

impl Editor {
    fn lods_command(&mut self, a: &[String]) -> Result<String, String> {
        let arg = |i: usize| a.get(i).map(String::as_str).ok_or_else(|| format!("usage: {USAGE}"));
        let number = |i: usize| arg(i)?.parse::<usize>().map_err(|_| format!("not a number: {}", a[i]));
        let decimal = |i: usize| arg(i)?.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("not a number: {}", a[i]));
        let choice = |i: usize, options: &[&str]| {
            let v = arg(i)?;
            options.iter().position(|o| *o == v).ok_or_else(|| format!("{v}: one of {}", options.join(", ")))
        };
        let what = arg(0)?;
        match what {
            "open" => {
                self.open_lods(&a[1..]);
                return self.lods_info();
            }

            "close" => {
                self.lods.open = false;
                return Ok("closed".to_owned());
            }

            _ if !self.lods.open => return Err("the LODs window is closed".to_owned()),
            "model" => {
                let i = number(1)?;
                if i >= self.lods.paths.len() {
                    return Err(format!("{} models", self.lods.paths.len()));
                }

                self.choose_lods_model(i);
            }

            "build" => {
                self.build_lods()?;
                return Ok("building".to_owned());
            }

            "revert" => self.revert_lods()?,
            "show" => {
                let shown = if arg(1)? == "auto" { None } else { Some(number(1)?) };
                let have = self.lods.loaded.as_ref().map_or(0, |l| l.levels.len());
                if shown.is_some_and(|s| s >= have) {
                    return Err(format!("the model has {have} LODs"));
                }

                self.lods.shown = shown;
            }

            "tick" => {
                let ticked = (1..a.len()).map(number).collect::<Result<Vec<_>, _>>()?;
                let l = self.lods.loaded.as_mut().ok_or("no model")?;
                if ticked.iter().any(|t| *t == 0 || *t >= l.rows.len()) {
                    return Err(format!("LOD 1 to {}", l.rows.len().saturating_sub(1)));
                }

                l.rows.iter_mut().enumerate().for_each(|(i, r)| r.build = ticked.contains(&i));
            }

            "set" => match arg(1)? {
                "type" => {
                    let kind = Kind::ALL[choice(2, &Kind::ALL.map(Kind::name))?];
                    self.lods.loaded.as_mut().ok_or("no model")?.set_kind(kind);
                }

                "detail" => self.lods.detail = decimal(2)?.clamp(*DETAIL.start(), *DETAIL.end()),
                "silhouette" => {
                    self.lods.silhouette =
                        [Silhouette::Strict, Silhouette::Normal, Silhouette::Off][choice(2, &["strict", "normal", "off"])?];
                }

                "inner" => {
                    self.lods.inner_faces =
                        [InnerFaces::Keep, InnerFaces::Linings, InnerFaces::LiningsAndCaps][choice(2, &["keep", "linings", "caps"])?];
                }

                "inner_from" => self.lods.inner_faces_from = number(2)?,
                other => return Err(format!("no setting {other}")),
            },

            "lod" => {
                let (i, share, distance) = (number(1)?, decimal(2)?, decimal(3)?);
                let detail = self.lods.detail;
                let row = self.lods.loaded.as_mut().and_then(|l| l.rows.get_mut(i)).ok_or("no such LOD")?;
                row.share = share.clamp(0.5, 100.0) / 100.0 / detail;
                row.distance = distance.clamp(1.0, 10_000.0);
            }

            "mesh" => {
                let i = number(1)?;
                let count = self.lods.loaded.as_ref().map_or(0, |l| l.meshes.len());
                if i >= count {
                    return Err(format!("{count} meshes"));
                }

                self.lods.rules.resize(count, MeshRule::Simplify);
                self.lods.rules[i] = match arg(2)? {
                    "simplify" => MeshRule::Simplify,
                    "keep" => MeshRule::Keep,
                    _ => MeshRule::DropFrom(number(2)?.max(1)),
                };
            }

            "info" => {}
            other => return Err(format!("no action {other}; usage: {USAGE}")),
        }

        self.lods_info()
    }

    fn lods_info(&self) -> Result<String, String> {
        if !self.lods.error.is_empty() {
            return Err(self.lods.error.clone());
        }

        let l = self.lods.loaded.as_ref().ok_or("no model")?;
        let mut out = format!("{} ({})", self.lods.path().map_or("", |p| file_name(p)), l.kind.name());
        for (i, r) in l.rows.iter().enumerate() {
            let have = l.levels.get(i).map_or("none".to_owned(), |h| format!("{}{}", h.triangles, if h.copy { " copy" } else { "" }));
            out += &format!("; LOD {i}: {have}{}", if r.build { ", ticked" } else { "" });
            if let Some(m) = &r.made {
                out += &format!(
                    ", outline {:.1}%, holes {:.1}%{}",
                    m.difference.outline,
                    m.difference.holes,
                    if m.within { "" } else { " (past)" }
                );
            }
        }

        if let Some(why) = &l.refusal {
            out += &format!("; refused: {why}");
        }

        Ok(out)
    }
}

pub(crate) fn register(c: &mut CommandRegistry<Editor>) {
    c.add("lods", USAGE, "a model's levels of detail: the LODs window's actions (`wait`: until the build is done)", |e, a| {
        if a.first().is_some_and(|x| x == "wait") {
            if e.lods.job.is_some() {
                return ok("").again();
            }

            return e.lods_info().map_or_else(fail, ok);
        }

        e.lods_command(a).map_or_else(fail, ok)
    });
}
