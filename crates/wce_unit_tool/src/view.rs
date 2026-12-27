//! How the viewport shows the unit, set in the Preview chip (`preview.rs`; docs/tools/unit.md, "The viewport's chips"): what the soldiers
//! play (an action of theirs, or any clip made for their skeleton), their skeletons drawn over them, one LOD for every part whatever the
//! distance, and the sun moved for a look at the unit. None of it is written to a file of the game's: the skeleton and the LOD are the
//! tool's settings (`[tools.unit] skeleton`, `lod`), the sun is the weather's again when the editor starts.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use wce_editor::editor::Editor;
use wce_editor::shortcuts::{Action, Scope};
use wce_editor::{gui, icons, shortcuts, styled, theme};
use wce_formats::anim::skeleton_name;
use wce_foundation::math::Float3;
use wce_render::model_cache::GpuModel;
use wce_scene::environment::EnvironmentParams;
use wce_scene::render_scene::MODEL_SKINNED_SUFFIX;
use wce_vfs::Vfs;

use super::{UNIT_TOOL_ID, UnitSettings, UnitTool, clips, file_name};

const SUN_DRAG: &str = "unit.sun_drag";
pub(super) const BACK: &str = "unit.back";
const FORWARD: &str = "unit.forward";
pub(super) const ISOLATE: &str = "unit.isolate";

/// The Unit tool's keys (Settings > Shortcuts).
pub(super) const SHORTCUTS: &[Action] = &[
    Action {
        id: SUN_DRAG,
        scope: Scope::Tool(UNIT_TOOL_ID),
        group: "Units",
        label: "Move the preview's sun (hold and move the mouse over the viewport)",
        defaults: &["Ctrl+L"],
        held: true,
    },
    Action {
        id: BACK,
        scope: Scope::Tool(UNIT_TOOL_ID),
        group: "Units",
        label: "Back to the definition this one was opened from",
        defaults: &["MouseX1", "Alt+LeftArrow"],
        held: false,
    },
    Action {
        id: FORWARD,
        scope: Scope::Tool(UNIT_TOOL_ID),
        group: "Units",
        label: "Into the definition last gone back from",
        defaults: &["MouseX2", "Alt+RightArrow"],
        held: false,
    },
    Action {
        id: ISOLATE,
        scope: Scope::Tool(UNIT_TOOL_ID),
        group: "Units",
        label: "Show only the selected part, or all of them again",
        defaults: &["I"],
        held: false,
    },
];

/// Degrees the sun turns per point of mouse motion while its key is held: the Weather tool's.
const SUN_DEG_PER_POINT: f32 = 0.25;

/// How near the cursor must be to a joint to name its bone, and the joints' radius (points).
const JOINT_NEAR: f32 = 9.0;
const JOINT: f32 = 2.5;

/// The LODs offered while the soldiers' models aren't there: as many as the game's have at most.
const USUAL_LODS: usize = 5;

/// The width of the animations' list.
const LIST_WIDTH: f32 = 460.0;

/// Where the game has clips: `animations_cinematic/` has more of `rome_man`'s.
const CLIP_FOLDERS: [&str; 2] = ["animations/", "animations_cinematic/"];

/// The packs' clips by the skeleton they are made for (in lower case), each list sorted.
type ClipsOf = HashMap<String, Vec<String>>;

#[derive(Default)]
pub(super) struct View {
    /// The chips' pill, as last drawn.
    width: f32,

    /// The sun as moved here (azimuth, elevation, degrees); `None`: the weather's.
    sun: Option<(f32, f32)>,

    /// Where the wind in a ship's sails comes from, as moved (degrees from +Z towards +X, as the sun's).
    pub(super) wind: Option<f32>,

    /// The packs' clips: read on a thread when first asked for.
    clips: Option<ClipsOf>,
    clips_rx: Option<Receiver<ClipsOf>>,

    /// The skeletons whose clips the soldiers' skeleton plays, itself first; whose they are.
    plays: (String, Vec<String>),
    search: String,

    /// What the soldiers wear, LOD by LOD, as the LOD chip's popup and the caption tell it: the triangles of one soldier.
    triangles: Vec<u64>,
}

/// The clips among `paths` by their skeleton (a file's name says nothing of it): about a quarter of a second for all of the game's.
fn clips_of<'a>(vfs: &Vfs, paths: impl IntoIterator<Item = &'a str>) -> ClipsOf {
    let mut out = ClipsOf::new();
    for path in paths {
        if let Some(skeleton) = vfs.read(path).ok().and_then(|b| skeleton_name(&b)) {
            out.entry(skeleton.to_lowercase()).or_default().push(path.to_owned());
        }
    }

    out.values_mut().for_each(|v| v.sort());
    out
}

/// The angles after the mouse moved: the azimuth in [0, 360), the elevation from the horizon to straight above, to a tenth of a degree.
fn turned_sun((azimuth, elevation): (f32, f32), dx: f32, dy: f32) -> (f32, f32) {
    let tenth = |a: f32| (a * 10.0).round() / 10.0;
    let azimuth = tenth((azimuth + dx * SUN_DEG_PER_POINT).rem_euclid(360.0)) % 360.0;
    (azimuth, tenth((elevation - dy * SUN_DEG_PER_POINT).clamp(0.0, 90.0)))
}

/// The triangles a model has at each of its LODs.
fn triangles(m: &GpuModel) -> Vec<u64> {
    let lods = std::iter::once(&m.meshes).chain(m.lods.iter().map(|l| &l.meshes));
    lods.map(|meshes| meshes.iter().map(|g| u64::from(g.index_count / 3)).sum()).collect()
}

/// Models worn together, LOD by LOD: one with fewer LODs than another stays at its last.
fn together(models: &[Vec<u64>]) -> Vec<u64> {
    let lods = models.iter().map(Vec::len).max().unwrap_or(0);
    (0..lods).map(|l| models.iter().filter_map(|m| m.get(l).or(m.last())).sum()).collect()
}

/// A number with its thousands apart.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }

        out.push(c);
    }

    out
}

impl UnitTool {
    /// The tool's chips at the top right, left of the viewport's snapping and camera, and what they add over the picture.
    pub(super) fn draw_view_chips(&mut self, e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
        if self.settings.skeleton && !self.ship.on {
            self.draw_skeletons(e, origin, size);
        }

        // The viewport moves the whole row under the compass when it does not fit beside it.
        e.viewport.tool_chips_width = self.view.width;
        let left = origin.x + size.x - e.viewport.chips_width - 12.0 - self.view.width;
        gui::set_cursor_screen_pos(gui::v2(left, origin.y + e.viewport.chips_top));
        gui::push_style_color(gui::COL_CHILD_BG, theme::v4(theme::pill_background()));
        if gui::begin_pill("##unitviewchips") {
            self.preview_chip(e);
            gui::same_line_touching();
            self.colours_chip(e);
            if !self.ship.on {
                gui::same_line_touching();
                self.card_chip(e);
            }
        }

        gui::end_child();
        let (lo, hi) = gui::item_rect();
        self.view.width = hi.x - lo.x;
        gui::pop_style_color(1);

        // What isn't as the game would show it is said under them.
        let mut said = self.preview_notes();
        if self.isolate {
            let key = shortcuts::label(ISOLATE).map_or(String::new(), |k| format!(" ({k}: all of it)"));
            said.push((format!("only the selected part{key}"), theme::modified()));
        }

        if let Some(lod) = self.settings.lod {
            let many = self.triangles_at(lod).map_or(String::new(), |n| format!(", {} triangles a soldier", thousands(n)));
            said.push((format!("LOD {lod}{many}"), theme::modified()));
        }

        if let Some((azimuth, elevation)) = self.view.sun {
            said.push((format!("sun {azimuth:.0}\u{b0}, {elevation:.0}\u{b0} high"), theme::modified()));
        }

        let dl = gui::window_draw_list();
        for (k, (line, colour)) in said.iter().enumerate() {
            let right = origin.x + size.x - gui::calc_text_width(line) - 14.0;
            let at = gui::v2(right.min(left + 6.0), hi.y + 8.0 + k as f32 * (gui::text_line_height() + 6.0));
            note(&dl, at, theme::u32(*colour), line);
        }
    }

    // ---- what they play

    /// What they play, on the timeline: a button with its name that lists the others.
    pub(super) fn pick_animation(&mut self, e: &mut Editor, width: f32) {
        const POPUP: &str = "unitanimations";
        let shown = self.shown_animation();
        let tip = format!("{shown}\nWhat they play: an action of the unit, or any animation made for its skeleton.");
        let name = super::thumbs::fit_middle(&shown, width - gui::button_width(icons::CHEVRON_DOWN) - 8.0);
        if styled::wide_button(&format!("{name}  {}##unitanimation", icons::CHEVRON_DOWN), width, !self.models.is_empty(), &tip) {
            gui::open_popup(POPUP);
        }

        if gui::begin_popup(POPUP) {
            self.animation_list(e);
            self.put_back(e);
            gui::end_popup();
        }
    }

    /// Play or hold, and the moment shown.
    pub(super) fn moment(&mut self, width: f32) {
        let icon = if self.playing { icons::PAUSE } else { icons::PLAY };
        if gui::button(&format!("{icon}##unitplaypause")) {
            self.playing = !self.playing;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(if self.playing { "Hold it as it is" } else { "Play it" });
        }

        gui::same_line();
        let round = self.models.first().map_or(0.0, |m| m.round()).max(0.01);
        let mut time = self.time.rem_euclid(round);
        gui::set_next_item_width(width - gui::button_width(icon) - gui::item_spacing().x);
        if gui::slider_float("##unitplaytime", &mut time, 0.0, round, "%.2f s") {
            self.time = time;
            self.playing = false;
        }
    }

    /// The unit's actions, then every clip made for the soldiers' skeleton; a click plays one.
    fn animation_list(&mut self, e: &mut Editor) {
        gui::set_next_item_width(LIST_WIDTH);
        let hint = format!("{}  search the animations (words are and-ed)", icons::SEARCH);
        gui::input_text("##unit_animation_search", Some(&hint), &mut self.view.search, 256, 0);
        self.read_clips(e);
        let words: Vec<String> = self.view.search.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let passes = |s: &str| {
            let s = s.to_lowercase();
            words.iter().all(|w| s.contains(w))
        };
        let skeleton = self.skeleton();
        let actions: Vec<String> =
            self.models.first().map(|m| m.slots().into_iter().filter(|s| passes(s)).map(str::to_owned).collect()).unwrap_or_default();
        let files: Vec<&String> = self.their_clips().filter(|p| passes(p)).collect();
        let made_for = if self.view.plays.1.len() > 1 { self.view.plays.1.join(", ") } else { skeleton.clone() };
        let reading = self.view.clips.is_none();
        let playing = if self.slot.is_empty() { "STAND" } else { self.slot.as_str() };
        let mut pick = None;
        gui::begin_child("unitanimationlist", gui::v2(LIST_WIDTH, 300.0), gui::CHILD_BORDERS, 0);
        let titles = [
            format!("{} actions of the unit", actions.len()),
            if reading {
                format!("reading which animations are made for {skeleton}...")
            } else {
                format!("{} animations made for {made_for}", files.len())
            },
        ];
        let first_file = actions.len() + 2;
        gui::clipped(first_file + files.len(), |k| {
            if k == 0 {
                gui::text_disabled(&titles[0]);
            } else if k <= actions.len() {
                let action = &actions[k - 1];
                if gui::selectable(&format!("{action}##a{k}"), action == playing, 0) {
                    pick = Some(action.clone());
                }
            } else if k + 1 == first_file {
                gui::text_disabled(&titles[1]);
            } else {
                let path = files[k - first_file];
                let on = playing.strip_prefix(clips::FILE).is_some_and(|p| p == path);
                if gui::selectable(&format!("{}##f{k}", file_name(path).trim_end_matches(".anim")), on, 0) {
                    pick = Some(format!("{}{path}", clips::FILE));
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(path);
                }
            }
        });
        gui::end_child();
        if let Some(slot) = pick {
            self.slot = slot;
            (self.time, self.playing) = (0.0, true);
            gui::close_current_popup();
        }
    }

    /// What the soldiers play, as the chip names it.
    pub(super) fn shown_animation(&self) -> String {
        match self.slot.strip_prefix(clips::FILE) {
            Some(file) => file_name(file).to_owned(),
            None if self.slot.is_empty() => "STAND".to_owned(),
            None => self.slot.clone(),
        }
    }

    /// The game's animations given back to a unit that has its own in the project.
    fn put_back(&mut self, e: &mut Editor) {
        const CONFIRM: &str = "put_back_animations";
        if !self.has_own_clips() {
            return;
        }

        let mut put_back = false;
        if gui::button(&format!("{}  Put back the game's", icons::UNDO_2)) {
            put_back = self.own_event_files(e).is_empty();
            if !put_back {
                gui::open_popup(CONFIRM);
            }
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("The unit has animations of its own in the project. This gives it the game's again; imported clips stay.");
        }

        if gui::begin_popup(CONFIRM) {
            let count = self.own_event_files(e).len();
            gui::text(&format!("The events made for this unit only are deleted: {count} file{}.", if count == 1 { "" } else { "s" }));
            if gui::button("Delete them and put back the game's") {
                put_back = true;
                gui::close_current_popup();
            }

            gui::end_popup();
        }

        if put_back {
            let said = self.put_back_games(e);
            e.status(said.as_ref().unwrap_or_else(|why| why), said.is_err());
        }
    }

    /// The clips by skeleton: asked for, or taken once they are read.
    fn read_clips(&mut self, e: &Editor) {
        if let Some(rx) = &self.view.clips_rx {
            match rx.try_recv() {
                Ok(clips) => self.view.clips = Some(clips),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.view.clips = Some(ClipsOf::default()),
            }

            self.view.clips_rx = None;
        }

        let Some(vfs) = e.vfs().cloned() else { return };
        if let Some(clips) = &self.view.clips {
            let own = self.skeleton().to_lowercase();
            if let Some(model) = self.models.first()
                && self.view.plays.0 != own
            {
                let read = |p: &str| vfs.read(p).ok();
                let others = clips.keys().filter(|s| **s != own && model.man.rig.carries(&read, s));
                self.view.plays = (own.clone(), std::iter::once(own.clone()).chain(others.cloned()).collect());
            }

            return;
        }

        let (tx, rx) = channel();
        self.view.clips_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(clips_of(&vfs, CLIP_FOLDERS.iter().flat_map(|f| vfs.list(f, ".anim"))));
        });
    }

    /// The clips the soldiers can play: those of their skeleton, then those of the ones it goes on after.
    fn their_clips(&self) -> impl Iterator<Item = &String> {
        let clips = self.view.clips.as_ref();
        self.view.plays.1.iter().filter_map(move |s| clips?.get(s)).flatten()
    }

    /// Clips that changed (one imported, one removed): their places in the lists.
    pub(super) fn forget_view_files(&mut self, e: &Editor, paths: &[String]) {
        if self.environment.as_ref().is_some_and(|(p, _)| paths.contains(p)) {
            self.environment = None;
        }

        let changed: Vec<String> =
            paths.iter().filter(|p| CLIP_FOLDERS.iter().any(|f| p.starts_with(f)) && p.ends_with(".anim")).cloned().collect();
        if changed.is_empty() {
            return;
        }

        // A list still being read may have the old ones: again.
        self.view.clips_rx = None;
        let Some(vfs) = e.vfs() else { return };
        if let Some(clips) = &mut self.view.clips {
            clips.values_mut().for_each(|v| v.retain(|p| !changed.contains(p)));
            for (skeleton, new) in clips_of(vfs, changed.iter().map(String::as_str)) {
                let list = clips.entry(skeleton).or_default();
                list.extend(new);
                list.sort();
            }
        }
    }

    /// How many clips are made for the soldiers' skeleton; `None` while they are read.
    pub(super) fn clip_count(&mut self, e: &Editor) -> Option<usize> {
        self.read_clips(e);
        self.view.clips.as_ref()?;
        Some(self.their_clips().count())
    }

    // ---- the skeleton

    pub(super) fn preview_skeleton(&mut self, e: &mut Editor) {
        let mut on = self.settings.skeleton;
        if gui::checkbox("Skeleton", &mut on) {
            self.show_skeleton(e, on);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("The skeletons over the soldiers, with their names; the cursor on a joint names its bone.");
        }
    }

    pub(super) fn show_skeleton(&mut self, e: &mut Editor, on: bool) {
        self.settings.skeleton = on;
        e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| s.skeleton = on);
    }

    /// The soldiers' skeletons over the picture, their names beside the soldier furthest right, and the name of the bone under the cursor.
    fn draw_skeletons(&self, e: &Editor, origin: gui::Vec2, size: gui::Vec2) {
        let dl = gui::window_draw_list();
        dl.push_clip_rect(origin, gui::v2(origin.x + size.x, origin.y + size.y));
        let units = e.scene.game_units.max(1e-3);
        let density = gui::io().DisplayFramebufferScale.x.max(1e-3);
        let (mouse, hovered) = (gui::io().MousePos, e.viewport.hovered);
        let palette = theme::palette();
        let shade = gui::col32(10, 10, 12, 170);
        let mut near: Option<(f32, gui::Vec2, String)> = None;
        let mut names: Vec<(gui::Vec2, u32, String)> = vec![];
        let mut furthest = f32::NEG_INFINITY;
        for (k, model) in self.models.iter().enumerate() {
            let place = self.place_of(k, units);
            let mut theirs = vec![];
            let mut mounts = 0;
            for (j, (mount, posed)) in model.skeletons(self.time).into_iter().enumerate() {
                // The first of the mount's is its own, the others those of what it carries.
                mounts += usize::from(mount);
                let held = mounts > 1;
                if !self.draws(model, mount, held) {
                    continue;
                }

                // The man's, what he holds, the mount's.
                let colour = theme::u32(if mount {
                    palette.success
                } else if j > 0 {
                    palette.error
                } else {
                    palette.highlight
                });
                let at: Vec<Option<gui::Vec2>> = posed
                    .points
                    .iter()
                    .map(|p| {
                        let (px, py) = e.viewport.project(place + Float3::new(p.x, p.y, p.z) * (1.0 / units))?;
                        Some(gui::v2(origin.x + px / density, origin.y + py / density))
                    })
                    .collect();
                let links = |thickness: f32, colour: u32| {
                    for (bone, &parent) in posed.skeleton.parents.iter().enumerate() {
                        let from = usize::try_from(parent).ok().and_then(|p| at.get(p).copied().flatten());
                        if let (Some(a), Some(b)) = (from, at.get(bone).copied().flatten()) {
                            dl.line(a, b, colour, thickness);
                        }
                    }
                };
                links(3.5, shade);
                links(1.5, colour);
                for (bone, p) in at.iter().enumerate().filter_map(|(b, p)| Some((b, (*p)?))) {
                    dl.circle_filled(p, JOINT + 1.0, shade);
                    dl.circle_filled(p, JOINT, colour);
                    let away = (mouse.x - p.x).hypot(mouse.y - p.y);
                    if hovered && away <= JOINT_NEAR && near.as_ref().is_none_or(|(d, ..)| away < *d) {
                        near = Some((away, p, format!("{}\n{}", posed.skeleton.bones[bone], posed.skeleton.skeleton)));
                    }
                }

                let there = || at.iter().flatten();
                let right = there().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
                let top = there().map(|p| p.y).fold(f32::INFINITY, f32::min);
                if right.is_finite() && top.is_finite() {
                    theirs.push((gui::v2(right + 16.0, top), colour, posed.skeleton.skeleton.clone()));
                }
            }

            let right = theirs.iter().map(|(at, ..)| at.x).fold(f32::NEG_INFINITY, f32::max);
            if right > furthest {
                (furthest, names) = (right, theirs);
            }
        }

        // One under the other where they would meet, and in the picture.
        names.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        let line = gui::text_line_height() + 6.0;
        let mut below = origin.y + 8.0;
        for (at, colour, name) in names {
            let y = at.y.max(below);
            let x = at.x.min(origin.x + size.x - gui::calc_text_width(&name) - 12.0);
            note(&dl, gui::v2(x, y), colour, &name);
            below = y + line;
        }

        if let Some((_, p, name)) = near {
            dl.circle_filled(p, JOINT + 2.0, theme::u32([1.0; 4]));
            gui::set_tooltip(&name);
        }

        dl.pop_clip_rect();
    }

    // ---- the LODs

    /// Per frame: every model at the LOD of choice, and what one soldier has at each (none of a ship; those of the models loaded).
    pub(super) fn update_lod(&mut self, e: &mut Editor) {
        self.view.triangles.clear();
        let Some(r) = e.renderer() else { return };
        r.settings.lods.all = self.settings.lod;
        if !self.ship.on {
            let first = self.posed.iter().filter(|p| p.soldier == 0).flat_map(|p| p.instance.parts.iter());
            let models = first.filter_map(|p| r.models().try_get(&format!("{}{MODEL_SKINNED_SUFFIX}", p.model), 0.0));
            self.view.triangles = together(&models.map(|m| triangles(&m)).collect::<Vec<_>>());
        }
    }

    fn triangles_at(&self, lod: usize) -> Option<u64> {
        self.view.triangles.get(lod).or(self.view.triangles.last()).copied()
    }

    pub(super) fn show_lod(&mut self, e: &mut Editor, lod: Option<usize>) {
        self.settings.lod = lod;
        e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| s.lod = lod);
    }

    pub(super) fn preview_lod(&mut self, e: &mut Editor) {
        let r = styled::row("LOD", "Every part at one LOD whatever the distance; a part with fewer shows its last.");
        gui::set_next_item_width(r.width);
        let said =
            |lod: usize, n: Option<u64>| format!("LOD {lod}{}", n.map_or(String::new(), |n| format!(", {} triangles", thousands(n))));
        let shown = self.settings.lod.map_or("By the distance".to_owned(), |lod| said(lod, self.triangles_at(lod)));
        if !gui::begin_combo("##unitlod", &shown) {
            return;
        }

        let mut pick = None;
        if gui::selectable("By the distance, as in the game", self.settings.lod.is_none(), 0) {
            pick = Some(None);
        }

        let count = if self.view.triangles.is_empty() { USUAL_LODS } else { self.view.triangles.len() };
        for lod in 0..count.max(self.settings.lod.map_or(0, |l| l + 1)) {
            if gui::selectable(&said(lod, self.triangles_at(lod)), self.settings.lod == Some(lod), 0) {
                pick = Some(Some(lod));
            }
        }

        gui::end_combo();
        if let Some(lod) = pick {
            self.show_lod(e, lod);
        }
    }

    // ---- the sun

    /// The sun moved here in place of the weather's (the light shown; no file is touched).
    pub(super) fn move_sun(&self, params: &mut EnvironmentParams) {
        if let Some((azimuth, elevation)) = self.view.sun {
            (params.sun_azimuth, params.sun_elevation) = (azimuth, elevation);
        }
    }

    pub(super) fn set_sun(&mut self, sun: Option<(f32, f32)>) {
        self.view.sun = sun.map(|s| turned_sun(s, 0.0, 0.0));
    }

    /// The sun shown: as moved, else the weather's.
    pub(super) fn sun(&self) -> (f32, f32) {
        let weather = || self.environment.as_ref().map_or((0.0, 45.0), |(_, p)| (p.sun_azimuth, p.sun_elevation));
        turned_sun(self.view.sun.unwrap_or_else(weather), 0.0, 0.0)
    }

    /// Every frame the cursor is over the viewport: the key held, the mouse moves the sun.
    pub(super) fn sun_key(&mut self) {
        if gui::io().WantTextInput || !shortcuts::down(SUN_DRAG) {
            return;
        }

        let delta = gui::io().MouseDelta;
        if delta.x != 0.0 || delta.y != 0.0 {
            self.view.sun = Some(turned_sun(self.sun(), delta.x, delta.y));
        }
    }

    /// Back and forward between definitions, wherever the mouse is. The keys not while something is typed or a popup is open; the mouse's
    /// buttons then too (what is open closes, as with any click beside it), but not in a drag or under a dialog.
    pub(super) fn way_keys(&self) -> Option<super::Action> {
        let keys = !gui::is_any_item_active() && !gui::is_any_popup_open();
        let mouse = !gui::is_any_modal_open() && !(0..3).any(gui::is_mouse_down);
        let pressed = |id: &str| {
            let by_key = shortcuts::pressed_here(id, false, false);
            if by_key { keys } else { shortcuts::pressed_here(id, false, mouse) }
        };
        let action = if pressed(BACK) {
            self.trail.len().checked_sub(1).map(super::Action::Back)
        } else if pressed(FORWARD) && !self.ahead.is_empty() {
            Some(super::Action::Forward)
        } else if pressed(ISOLATE) {
            self.selected.clone().map(super::Action::Isolate)
        } else {
            None
        };
        if action.is_some() {
            gui::close_popups();
        }

        action
    }

    pub(super) fn sun_moved(&self) -> bool {
        self.view.sun.is_some()
    }

    pub(super) fn preview_sun(&mut self) {
        let key = shortcuts::label(SUN_DRAG).map_or(String::new(), |k| format!(" Or hold {k} and move the mouse."));
        let (mut azimuth, mut elevation) = self.sun();
        let r = styled::row("Sun from", &format!("Where the sun is, for this preview only.{key}"));
        gui::set_next_item_width(r.width - gui::button_width(icons::UNDO_2) - gui::item_spacing().x);
        let mut moved = gui::slider_float("##unitsunfrom", &mut azimuth, 0.0, 359.9, "%.0f\u{b0}");
        gui::same_line();
        if styled::icon_button_enabled(icons::UNDO_2, "unitsunback", self.sun_moved(), "Where the weather has it.") {
            self.view.sun = None;
        }

        let r = styled::row("Sun height", &format!("How high it stands, for this preview only.{key}"));
        gui::set_next_item_width(r.width);
        moved |= gui::slider_float("##unitsunheight", &mut elevation, 0.0, 90.0, "%.0f\u{b0}");
        if moved {
            self.set_sun(Some((azimuth, elevation)));
        }
    }

    /// `unit_view`'s answer.
    pub(super) fn view_state(&self) -> String {
        let bones: Vec<String> = self
            .models
            .first()
            .map(|m| m.skeletons(self.time).iter().map(|(_, s)| format!("{} ({} bones)", s.skeleton.skeleton, s.points.len())).collect())
            .unwrap_or_default();
        let (azimuth, elevation) = self.sun();
        format!(
            "plays {}; skeleton {} {}; lod {} triangles {:?}; sun {azimuth} {elevation} {}; fov {}; mount {}{}",
            self.shown_animation(),
            if self.settings.skeleton { "on" } else { "off" },
            bones.join(", "),
            self.settings.lod.map_or_else(|| "auto".to_owned(), |l| l.to_string()),
            self.view.triangles,
            if self.view.sun.is_some() { "moved" } else { "the weather's" },
            self.fov(),
            match self.models.first() {
                Some(m) if m.plays_mounted() =>
                    if self.draws(m, true, false) {
                        "shown"
                    } else {
                        "hidden"
                    },
                _ => "none",
            },
            if self.dressed_mount && self.hide_rider { ", rider hidden" } else { "" },
        )
    }
}

/// A short text over the picture, on a dark ground.
fn note(dl: &gui::DrawList, at: gui::Vec2, colour: u32, text: &str) {
    let end = gui::v2(at.x + gui::calc_text_width(text) + 5.0, at.y + gui::text_line_height() + 2.0);
    dl.rect_filled(gui::v2(at.x - 5.0, at.y - 2.0), end, theme::u32(theme::pill_background()), 3.0);
    dl.text(at, colour, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_goes_round_and_stays_above_the_horizon() {
        assert_eq!(turned_sun((350.0, 45.0), 80.0, 0.0), (10.0, 45.0));
        assert_eq!(turned_sun((10.0, 45.0), -80.0, 40.0), (350.0, 35.0));
        assert_eq!(turned_sun((0.0, 5.0), 0.0, 400.0), (0.0, 0.0));
        assert_eq!(turned_sun((0.0, 80.0), 0.0, -400.0), (0.0, 90.0));
        assert_eq!(turned_sun((359.99, 0.0), 0.0, 0.0).0, 0.0);
    }

    #[test]
    fn a_part_with_fewer_lods_counts_at_its_last() {
        assert_eq!(together(&[vec![100, 50, 10], vec![7]]), [107, 57, 17]);
        assert!(together(&[]).is_empty());
        assert_eq!([0, 999, 1000, 1_234_567].map(thousands), ["0", "999", "1,000", "1,234,567"]);
    }
}
