//! The Timeline, on Unreal's Sequencer (tester, 2026-11-28: keys added when dragging, Ctrl+Z doing nothing, nothing told where an
//! animation starts or stops). Each track is a row, a camera's and a unit's opening into a row a list (Location, Rotation, Lens;
//! Movement, Animation, Men, Visible), the closed row showing all their keys. A click selects a key (Ctrl or Shift: adds), a drag
//! moves the selection (seen as it moves, snapped to frames and the playhead, one undo entry), a drag on empty lane boxes keys, a
//! click there moves the playhead. Keys are added by each row's + (at the playhead), the right-click menu (where clicked) or K;
//! Delete deletes the selection. Animations are sections: a bar from start to end with the animation's own length marked, its loops
//! ticked, its edges dragged to trim it. Ctrl+wheel zooms, Shift+wheel (or the middle button) pans.

use std::collections::HashSet;

use wce_cinematic::scene::*;
use wce_editor::editor::Editor;
use wce_editor::gui::{self, Vec2, v2};
use wce_editor::icons;

use crate::keys::{self, KeyRef};
use crate::scene_ui::{SceneUi, add_clip, add_track, edit, for_track, scene_doc};

/// Pixels the mouse moves before a press on a key becomes a drag.
const DRAG_SLOP: f32 = 3.0;
/// Pixels within which a moved key snaps to the playhead.
const SNAP_PX: f32 = 6.0;
/// Pixels between the lanes' edges and the clip's start and end.
const LANE_PAD: f32 = 8.0;
/// Pixels of a section's edge that trim it.
const EDGE_PX: f32 = 5.0;

/// What a press grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Key,
    Start,
    End,
}

/// A thing under the mouse on the lanes: what it selects, which part, its rectangle.
#[derive(Clone, Debug)]
struct Hit {
    keys: Vec<KeyRef>,
    part: Part,
    min: Vec2,
    max: Vec2,
    /// Higher wins where they overlap (a key over a section's body, an edge over both).
    prio: u8,
    row: usize,
}

/// A drag on the lanes.
#[derive(Clone, Debug)]
enum Drag {
    /// Keys (or a section's start or end) grabbed at `t0` (the time under the mouse then): each key's time and span when it began.
    Keys { part: Part, t0: f64, x0: f32, moved: bool, grabbed: f64, from: Vec<(KeyRef, f64, Option<(f64, f64)>)> },
    /// A box from `x0, y0`.
    Box { x0: f32, y0: f32, moved: bool, add: bool, row: usize },
    /// Panning with the middle button: the view when it began, the mouse's x.
    Pan { view: (f64, f64), x0: f32 },
}

/// A row: a track, or a list of it (`list` None: a camera's or a unit's own row, showing all its lists' keys).
#[derive(Clone, Debug)]
struct Row {
    track: u32,
    list: Option<&'static str>,
    label: String,
    depth: u8,
    /// Opens into a row per list.
    parent: bool,
    /// Steps in from the left (a track in a group: one more than its depth).
    indent: u8,
    /// A group's head (no track): its key, colour and tracks.
    group: Option<(String, [f32; 4], Vec<u32>)>,
}

/// The groups the timeline's tracks fall in, as the Scene panel shows the scene (user, 2026-12-09): the battle's own tracks, each
/// army's units, the cameras, the effects.
fn group_of(p: &Project, c: &TrackContent, faction_name: impl Fn(&str) -> String) -> (String, String, [f32; 4]) {
    let grey = [0.8, 0.8, 0.85, 1.0];
    match c {
        TrackContent::Camera(_) | TrackContent::Cuts { .. } => ("cameras".into(), format!("{}  Cameras", icons::CAMERA), grey),
        TrackContent::Vfx { .. } => ("effects".into(), format!("{}  Effects", icons::SPARKLES), grey),
        TrackContent::Unit { unit, .. } => {
            match p.units.iter().find(|u| u.id == *unit).and_then(|u| p.armies.get(u.army).map(|a| (u.army, a))) {
                Some((i, a)) => {
                    (format!("army{i}"), format!("{}  {}", icons::FLAG, faction_name(&a.faction)), crate::outliner::side_colour(a.alliance))
                }
                None => ("units".into(), format!("{}  Other units", icons::USERS), grey),
            }
        }
        _ => ("battle".into(), format!("{}  Battle", icons::CLAPPERBOARD), grey),
    }
}

/// The groups' order: the Scene panel's.
fn group_rank(key: &str) -> (u8, usize) {
    match key {
        "battle" => (0, 0),
        "cameras" => (2, 0),
        "effects" => (3, 0),
        "units" => (1, usize::MAX),
        k => (1, k.trim_start_matches("army").parse().unwrap_or(0)),
    }
}

/// The track rows' height at a zoom of 1 is the frame's; Alt+wheel or the Rows control makes them taller.
const ROW_SCALE: (f32, f32) = (1.0, 4.0);

/// The Timeline's own state.
#[derive(Default)]
pub struct TimelineState {
    /// The keys selected (the Inspector shows `SceneUi::key`, the last one clicked).
    pub selected: Vec<KeyRef>,
    drag: Option<Drag>,
    /// The time shown across the lanes (none: the whole clip).
    view: Option<(f64, f64)>,
    /// Tracks closed to one row.
    collapsed: HashSet<u32>,
    /// Groups closed to their head.
    closed_groups: HashSet<String>,
    /// The rows' height over the frame's (0: 1).
    row_scale: f32,
    /// The right-click menu: its row, the time clicked, the keys under the mouse.
    menu: Option<(usize, f64, Vec<KeyRef>)>,
    /// A section asked for at a time on a unit's track (the + or the menu): the animation picker's popup.
    add_section: Option<(u32, f64, &'static str)>,
    /// The lanes were hovered last frame (the Timeline's keys work then).
    pub hovered: bool,
}

impl TimelineState {
    pub fn is_selected(&self, k: &KeyRef) -> bool {
        self.selected.contains(k)
    }

    /// Closes a track's rows to one (or opens them).
    pub fn set_collapsed(&mut self, track: u32, closed: bool) {
        if closed {
            self.collapsed.insert(track);
        } else {
            self.collapsed.remove(&track);
        }
    }
}

fn frames(t: f64, fps: f64) -> f64 {
    (t * fps).round() / fps
}

/// A tick step for a pixel scale: seconds a major tick (labelled) and its minor ticks.
fn ruler_step(px_per_s: f32, fps: f64) -> (f64, f64) {
    let f = 1.0 / fps;
    let steps = [f, 5.0 * f, 10.0 * f, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0];
    let major = steps.iter().copied().find(|s| *s as f32 * px_per_s >= 70.0).unwrap_or(300.0);
    let minor = steps.iter().copied().rev().find(|s| *s < major - 1e-9 && *s as f32 * px_per_s >= 8.0).unwrap_or(major);
    (major, minor)
}

fn time_label(t: f64, step: f64) -> String {
    if step < 0.5 {
        format!("{t:.2}")
    } else if step < 1.0 {
        format!("{t:.1}")
    } else {
        format!("{t:.0}")
    }
}

/// A shot's or a section's colour (as the Camera Cuts' shots).
const HUES: [(u8, u8, u8); 6] = [(90, 170, 230), (230, 170, 80), (120, 200, 120), (200, 120, 200), (220, 110, 100), (150, 150, 220)];

impl SceneUi {
    pub fn timeline_panel(&mut self, e: &mut Editor) {
        gui::set_next_window_size(v2(900.0, 300.0), gui::COND_FIRST_USE_EVER);
        if !gui::begin("Timeline", None, 0) {
            self.tl.hovered = false;
            gui::end();
            return;
        }
        let Some(p) = scene_doc(e).map(|d| d.project().clone()) else {
            self.start_buttons();
            gui::end();
            return;
        };
        let Some(clip) = self.current_clip(&p).cloned() else {
            if gui::button("Add clip") {
                edit(e, "add clip", |p| add_clip(p, "Clip"));
            }
            gui::end();
            return;
        };
        self.clip_bar(e, &p, &clip);
        self.transport(e, &p, &clip);
        self.lanes(e, &p, &clip);
        gui::end();
    }

    /// The clip: which one, a new one, its name, length and motion blur.
    fn clip_bar(&mut self, e: &mut Editor, p: &Project, clip: &Clip) {
        let names: Vec<String> = p.clips.iter().map(|c| format!("{}##{}", c.name, c.id)).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut current = p.clips.iter().position(|c| c.id == clip.id).unwrap_or(0) as i32;
        gui::set_next_item_width(160.0);
        if gui::combo("##clip", &mut current, &refs) {
            self.clip = Some(p.clips[current as usize].id);
            self.time = 0.0;
            self.key = None;
            self.tl.selected.clear();
            self.tl.view = None;
        }
        gui::same_line();
        if gui::small_button("+##clip") {
            edit(e, "add clip", |p| add_clip(p, "Clip"));
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("New clip");
        }
        gui::same_line();
        gui::begin_disabled(p.clips.len() < 2);
        if gui::small_button("-##clip") {
            let id = clip.id;
            edit(e, "delete clip", |p| p.clips.retain(|c| c.id != id));
            self.clip = None;
            self.key = None;
            self.track = None;
            self.tl.selected.clear();
        }
        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("Delete this clip (a scene keeps one)");
        }
        gui::same_line();
        let mut name = clip.name.clone();
        gui::set_next_item_width(140.0);
        if gui::input_text("##clipname", Some("name"), &mut name, 64, gui::INPUT_ENTER_RETURNS_TRUE) {
            let id = clip.id;
            edit(e, "rename clip", |p| {
                if let Some(c) = p.clip_mut(id) {
                    c.name = name;
                }
            });
        }
        gui::same_line();
        let mut length = clip.length as f32;
        gui::set_next_item_width(90.0);
        if gui::drag_float("##length", &mut length, 0.1, 0.5, 600.0, "%.1f s") {
            let id = clip.id;
            if let Some(d) = scene_doc(e) {
                let mut q = d.project().clone();
                if let Some(c) = q.clip_mut(id) {
                    c.length = f64::from(length);
                }
                d.push_merged("clip length", q, 0xC11F_1E46);
            }
        }
        if gui::is_item_deactivated()
            && let Some(d) = scene_doc(e)
        {
            d.end_gesture();
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("The clip's length (drag, or Ctrl+click to type)");
        }
        gui::same_line();
        let mut blur = clip.motion_blur;
        if gui::checkbox("Blur", &mut blur) {
            let id = clip.id;
            edit(e, "motion blur", |p| {
                if let Some(c) = p.clip_mut(id) {
                    c.motion_blur = blur;
                }
            });
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("Motion blur in this clip's movie (4 sub-frames a frame, 180 degree shutter; not a game effect)");
        }
        gui::same_line();
        let (mut gore, mut burning) = (clip.gore, clip.burning);
        let mut c = gui::checkbox("Gore", &mut gore);
        if gui::is_item_hovered() {
            gui::set_tooltip("Blood on the men, their sprays and the limbs their animations cut off, in this clip's movie");
        }
        gui::same_line();
        c |= gui::checkbox("Burning", &mut burning);
        if gui::is_item_hovered() {
            gui::set_tooltip("Men on fire, by their Burning keys or their animations, in this clip's movie");
        }
        if c {
            let id = clip.id;
            edit(e, "gore and burning", |p| {
                if let Some(c) = p.clip_mut(id) {
                    (c.gore, c.burning) = (gore, burning);
                }
            });
        }
        gui::same_line();
        gui::checkbox("Battle", &mut self.battle_preview);
        if gui::is_item_hovered() {
            gui::set_tooltip("Play it as the battle would: units under orders at their own speeds, movie-only tracks gone");
        }
        gui::same_line();
        let mut limits = !self.no_game_limits;
        if gui::checkbox("Game limits", &mut limits) {
            self.no_game_limits = !limits;
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("The camera held 2 to 90 m over the ground, as the battle camera is (off: as keyed, as a movie shows it)");
        }
    }

    /// Play, step, the time, Add track, Key and Record.
    fn transport(&mut self, e: &mut Editor, p: &Project, clip: &Clip) {
        let fps = f64::from(clip.fps.max(1));
        let all: Vec<f64> = {
            let mut t: Vec<f64> = clip.tracks.iter().flat_map(|tr| tr.content.times()).collect();
            t.sort_by(f64::total_cmp);
            t.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            t
        };
        let go = |ui: &mut SceneUi, t: f64| {
            ui.time = t.clamp(0.0, clip.length);
            ui.playing = false;
        };
        if gui::small_button(&format!("{}##tostart", icons::ARROW_BIG_DOWN)) {
            go(self, 0.0);
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("To the clip's start");
        }
        gui::same_line();
        if gui::small_button("<##prevkey") {
            let t = all.iter().rev().find(|t| **t < self.time - 1e-6).copied().unwrap_or(0.0);
            go(self, t);
        }
        if gui::is_item_hovered() {
            gui::set_tooltip(&tip_with("To the previous key", "cinematic.prev_key"));
        }
        gui::same_line();
        if gui::button(if self.playing { icons::PAUSE } else { icons::PLAY }) {
            self.toggle_play(clip.length);
        }
        gui::same_line();
        if gui::small_button(">##nextkey") {
            let t = all.iter().find(|t| **t > self.time + 1e-6).copied().unwrap_or(clip.length);
            go(self, t);
        }
        if gui::is_item_hovered() {
            gui::set_tooltip(&tip_with("To the next key", "cinematic.next_key"));
        }
        gui::same_line();
        let frame = (self.time * fps).round() as i64;
        let last = (clip.length * fps).round() as i64;
        let mut f = frame as i32;
        gui::set_next_item_width(110.0);
        if gui::drag_int_range("##frame", &mut f, 0.3, 0, last as i32, "frame %d") {
            go(self, f64::from(f) / fps);
        }
        if gui::is_item_hovered() {
            gui::set_tooltip(&format!(
                "{:.2} s of {:.1} s at {} fps  ·  {} / {}: a frame back / on",
                self.time,
                clip.length,
                clip.fps,
                wce_editor::shortcuts::label("cinematic.prev_frame").unwrap_or_default(),
                wce_editor::shortcuts::label("cinematic.next_frame").unwrap_or_default()
            ));
        }
        gui::same_line();
        gui::text_disabled(&format!("{:.2} s", self.time));
        gui::same_line();
        gui::set_next_item_width(120.0);
        if gui::begin_combo("##addtrack", &format!("{}  Add track", icons::PLUS)) {
            self.add_track_menu(e, p, clip);
            gui::end_combo();
        }
        gui::same_line();
        if gui::button(&format!("{}  Key", icons::CAMERA)) {
            self.key_now(e);
        }
        if gui::is_item_hovered() {
            gui::set_tooltip(&tip_with(
                "Key at the playhead: the camera you look through (its view as you flew it), else the selected row",
                "cinematic.key",
            ));
        }
        gui::same_line();
        let rec_label = if self.recording { format!("{}  Stop", icons::SQUARE) } else { format!("{}  Record", icons::CIRCLE_DOT_DASHED) };
        if gui::button(&rec_label) {
            self.toggle_recording();
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("The clip plays from the playhead; fly the viewport and the camera is keyed every half second");
        }
        gui::same_line();
        let len = clip.length.max(0.001);
        let (v0, v1) = self.tl.view.unwrap_or((0.0, len));
        for (label, k, tip) in [("-##zoomout", 1.0 / 0.7, "Zoom out (Ctrl+wheel)"), ("+##zoomin", 0.7, "Zoom in (Ctrl+wheel)")] {
            if gui::small_button(label) {
                // About the playhead when it is in view, else the view's middle.
                let at = if (v0..=v1).contains(&self.time) { self.time } else { (v0 + v1) * 0.5 };
                let w = ((v1 - v0) * k).clamp(3.0 / fps, len * 4.0);
                let a = at - (at - v0) * (w / (v1 - v0).max(1e-9));
                self.tl.view = Some((a, a + w));
            }
            if gui::is_item_hovered() {
                gui::set_tooltip(tip);
            }
            gui::same_line();
        }
        if gui::small_button("Fit##zoom") {
            self.tl.view = None;
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("The whole clip across the lanes  ·  Ctrl+wheel: zoom  ·  Shift+wheel or middle drag: pan");
        }
        gui::same_line();
        let mut scale = if self.tl.row_scale > 0.0 { self.tl.row_scale } else { 1.0 };
        gui::set_next_item_width(80.0);
        if gui::slider_float("##rowscale", &mut scale, ROW_SCALE.0, ROW_SCALE.1, "rows %.1fx") {
            self.tl.row_scale = scale;
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("The rows' height (Alt+wheel over the tracks)");
        }
    }

    fn add_track_menu(&mut self, e: &mut Editor, p: &Project, clip: &Clip) {
        let mut add: Option<(&str, Option<u32>)> = None;
        if gui::selectable(&format!("{}  Camera (from this view)", icons::CAMERA), false, 0) {
            self.new_camera(e);
        }
        if gui::selectable(&format!("{}  Camera Cuts", icons::SCISSORS), false, 0) {
            add = Some(("Camera Cuts", None));
        }
        gui::separator();
        // Depth of field is a camera's channel (its Inspector), no longer a track of its own (user, 2026-12-09).
        for kind in ["Sound", "Music", "Subtitles", "Fade", "Letterbox", "Weather", "VFX"] {
            if gui::selectable(kind, false, 0) {
                add = Some((kind, None));
            }
        }
        // A unit's track: the units without one in this clip, by name.
        let tracked: Vec<u32> =
            clip.tracks.iter().filter_map(|t| if let TrackContent::Unit { unit, .. } = &t.content { Some(*unit) } else { None }).collect();
        let free: Vec<&SceneUnit> = p.units.iter().filter(|u| !tracked.contains(&u.id)).collect();
        if !free.is_empty() {
            gui::separator_text("A unit's moves and animations");
        }
        for u in free {
            if gui::selectable(&format!("{}  {}##addunit{}", icons::USERS, u.name, u.id), false, 0) {
                add = Some(("Unit", Some(u.id)));
            }
        }
        if p.units.is_empty() {
            gui::text_disabled("Units: place some first (Create)");
        }
        if let Some((kind, unit)) = add {
            let env = p.battle.environment.clone();
            let mut made = None;
            let id = clip.id;
            edit(e, "add track", |p| made = add_track(p, id, kind, unit, &env));
            self.track = made;
            if unit.is_some() {
                self.unit = unit;
            }
        }
    }

    /// The rows of the clip's tracks.
    fn rows(&self, p: &Project, clip: &Clip) -> Vec<Row> {
        let mut rows = vec![];
        let mut groups: Vec<(String, String, [f32; 4], Vec<&wce_cinematic::scene::Track>)> = vec![];
        for tr in &clip.tracks {
            let (key, label, col) = group_of(p, &tr.content, |f| self.lists.faction_name(f));
            match groups.iter_mut().find(|g| g.0 == key) {
                Some(g) => g.3.push(tr),
                None => groups.push((key, label, col, vec![tr])),
            }
        }
        groups.sort_by_key(|g| group_rank(&g.0));
        for (key, label, col, tracks) in groups {
            let open = !self.tl.closed_groups.contains(&key);
            rows.push(Row {
                track: u32::MAX,
                list: None,
                label: format!("{label}  ({})", tracks.len()),
                depth: 0,
                parent: true,
                indent: 0,
                group: Some((key, col, tracks.iter().map(|t| t.id).collect())),
            });
            if open {
                self.track_rows(&mut rows, &tracks);
            }
        }
        rows
    }

    /// A group's tracks' rows.
    fn track_rows(&self, rows: &mut Vec<Row>, tracks: &[&wce_cinematic::scene::Track]) {
        let row = |track: u32, list: Option<&'static str>, label: String, depth: u8, parent: bool| Row {
            track,
            list,
            label,
            depth,
            parent,
            indent: depth + 1,
            group: None,
        };
        for tr in tracks.iter().copied() {
            let lists = keys::lists(&tr.content);
            if lists.len() > 1 {
                rows.push(row(tr.id, None, tr.name.clone(), 0, true));
                if !self.tl.collapsed.contains(&tr.id) {
                    // A unit on foot has no Mounted row (unless it has keys there).
                    let rides = match &tr.content {
                        TrackContent::Unit { unit, mount, .. } => !mount.is_empty() || self.mountable.contains(unit),
                        _ => true,
                    };
                    for (l, name) in lists.into_iter().filter(|(l, _)| !matches!(*l, "mount" | "mount_actions") || rides) {
                        rows.push(row(tr.id, Some(l), name.to_owned(), 1, false));
                    }
                }
            } else {
                rows.push(row(tr.id, Some(lists[0].0), tr.name.clone(), 0, false));
            }
        }
    }

    /// The track names and their buttons, the ruler, the lanes with their keys and sections, and what the mouse does there.
    fn lanes(&mut self, e: &mut Editor, p: &Project, clip: &Clip) {
        let fps = f64::from(clip.fps.max(1));
        let len = clip.length.max(0.001);
        let (v0, v1) = self.tl.view.unwrap_or((0.0, len));
        let avail = gui::content_region_avail();
        let names_w = 230.0f32;
        let scale = if self.tl.row_scale > 0.0 { self.tl.row_scale } else { 1.0 };
        let row_h = (gui::frame_height() + 4.0) * scale;
        let origin = gui::cursor_screen_pos();
        let area_x = origin.x + names_w;
        // Room on the right for the tracks' scrollbar, so that the ruler and the lanes line up.
        let area_w = (avail.x - names_w - 8.0 - gui::style_scrollbar_size()).max(50.0);
        let span = (v1 - v0).max(1e-3);
        // The times inside the lanes, a key's width in from each edge (keys at 0 and at the clip's end whole).
        let (inner_x, inner_w) = (area_x + LANE_PAD, (area_w - 2.0 * LANE_PAD).max(10.0));
        let to_x = |t: f64| inner_x + ((t - v0) / span) as f32 * inner_w;
        let from_x = |x: f32| v0 + f64::from((x - inner_x) / inner_w) * span;
        let px_per_s = inner_w / span as f32;
        let draw = gui::window_draw_list();
        let ruler_h = 20.0;
        let mouse = gui::mouse_pos();
        let io = gui::io();
        let (ctrl, shift) = (io.KeyCtrl, io.KeyShift);

        // While playing, the view follows the playhead a page at a time.
        if self.playing && self.tl.view.is_some() && (self.time > v1 || self.time < v0) {
            let w = v1 - v0;
            let s = (self.time - w * 0.1).clamp(0.0, (len - w).max(0.0));
            self.tl.view = Some((s, s + w));
        }

        // The ruler: ticks at the zoom's step, labelled; a press or drag moves the playhead.
        let (major, minor) = ruler_step(px_per_s, fps);
        draw.rect_filled(v2(area_x, origin.y), v2(area_x + area_w, origin.y + ruler_h), gui::col32(40, 40, 46, 255), 0.0);
        draw.push_clip_rect(v2(area_x, origin.y), v2(area_x + area_w, origin.y + ruler_h));
        let mut s = (v0 / minor).floor() * minor;
        while s <= v1 + 1e-9 {
            let x = to_x(s);
            let is_major = ((s / major).round() * major - s).abs() < 1e-6;
            draw.line(v2(x, origin.y + if is_major { 3.0 } else { 12.0 }), v2(x, origin.y + ruler_h), gui::col32(150, 150, 160, 255), 1.0);
            if is_major {
                draw.text(v2(x + 3.0, origin.y + 2.0), gui::col32(185, 185, 195, 255), &time_label(s, major));
            }
            s += minor;
        }
        // The clip's end, when the view goes past it.
        draw.pop_clip_rect();
        gui::set_cursor_screen_pos(v2(area_x, origin.y));
        gui::invisible_button("##ruler", v2(area_w, ruler_h), 0);
        let ruler_hovered = gui::is_item_hovered();
        if gui::is_item_active() {
            self.time = frames(from_x(mouse.x), fps).clamp(0.0, clip.length);
            self.playing = false;
        }
        if ruler_hovered {
            gui::set_tooltip(&format!(
                "{:.2} s, frame {}  ·  click or drag: the playhead here",
                from_x(mouse.x),
                (from_x(mouse.x) * fps).round()
            ));
        }
        // The tracks scroll under the ruler, which stays in sight (the playhead's head on it).
        let head = draw;
        let ruler_bottom = origin.y + ruler_h + 2.0;
        gui::set_cursor_screen_pos(v2(origin.x, ruler_bottom));
        let tracks_h = (avail.y - ruler_h - 2.0).max(row_h);
        gui::begin_child("##tracks", v2(0.0, tracks_h), 0, gui::WINDOW_NO_SCROLL_WITH_MOUSE);
        let draw = gui::window_draw_list();
        let rows = self.rows(p, clip);
        let lanes_top = gui::cursor_screen_pos().y;
        let lanes_h = rows.len() as f32 * row_h;

        // The drag as it is now: how far the grabbed keys have moved (snapped to frames, then to the playhead).
        let drag_delta = match &self.tl.drag {
            Some(Drag::Keys { t0, moved: true, grabbed, .. }) => {
                let raw = from_x(mouse.x) - t0;
                let mut d = frames(grabbed + raw, fps) - grabbed;
                if (to_x(grabbed + raw) - to_x(self.time)).abs() <= SNAP_PX && !ctrl {
                    d = self.time - grabbed;
                }
                Some(d)
            }
            _ => None,
        };
        let dragged_part = match &self.tl.drag {
            Some(Drag::Keys { part, .. }) => *part,
            _ => Part::Key,
        };
        let dragged: Vec<KeyRef> = match &self.tl.drag {
            Some(Drag::Keys { from, moved: true, .. }) => from.iter().map(|(k, _, _)| k.clone()).collect(),
            _ => vec![],
        };
        // A key's time and span as drawn (moved while dragged).
        let shown = |k: &KeyRef, t: f64, span: Option<(f64, f64)>| -> (f64, Option<(f64, f64)>) {
            match drag_delta {
                Some(d) if dragged.contains(k) => match (dragged_part, span) {
                    (Part::Key, s) => (t + d, s.map(|(a, b)| (a + d, b + d))),
                    (Part::Start, Some((a, b))) => ((a + d).min(b - 1.0 / fps), Some(((a + d).min(b - 1.0 / fps), b))),
                    (Part::End, Some((a, b))) => (t, Some((a, (b + d).max(a + 1.0 / fps)))),
                    _ => (t, span),
                },
                _ => (t, span),
            }
        };

        let mut hits: Vec<Hit> = vec![];
        let mut pending: Option<(String, Box<dyn FnOnce(&mut Project)>)> = None;
        let mut key_list: Option<(u32, &'static str)> = None;
        let lane_clip = |d: &gui::DrawList| d.push_clip_rect(v2(area_x, lanes_top), v2(area_x + area_w, lanes_top + lanes_h));
        for (r, row) in rows.iter().enumerate() {
            let y = lanes_top + r as f32 * row_h;
            if let Some((key, col, members)) = &row.group {
                // A group's head: opens and closes it; its lane shows its tracks' keys.
                gui::push_id_int(r as i32 + 1);
                gui::set_cursor_screen_pos(v2(origin.x, y + 1.0));
                let open = !self.tl.closed_groups.contains(key);
                if gui::invisible_button("##group", v2(names_w - 12.0, row_h - 4.0), 0) {
                    if open {
                        self.tl.closed_groups.insert(key.clone());
                    } else {
                        self.tl.closed_groups.remove(key);
                    }
                }
                if gui::is_item_hovered() {
                    gui::set_tooltip(if open { "Click: close the group" } else { "Click: open the group" });
                }
                gui::pop_id();
                let c = v2(origin.x + 7.0, y + row_h * 0.5);
                let tc = gui::col32(190, 190, 200, 255);
                if open {
                    draw.triangle_filled(v2(c.x - 4.5, c.y - 2.5), v2(c.x + 4.5, c.y - 2.5), v2(c.x, c.y + 3.5), tc);
                } else {
                    draw.triangle_filled(v2(c.x - 2.5, c.y - 4.5), v2(c.x - 2.5, c.y + 4.5), v2(c.x + 3.5, c.y), tc);
                }
                let colour = gui::col32((col[0] * 255.0) as u8, (col[1] * 255.0) as u8, (col[2] * 255.0) as u8, 255);
                draw.text(v2(origin.x + 18.0, y + (row_h - gui::text_line_height()) * 0.5), colour, &row.label);
                draw.rect_filled(v2(area_x, y), v2(area_x + area_w, y + row_h - 2.0), gui::col32(44, 46, 54, 255), 2.0);
                lane_clip(&draw);
                let cy = y + row_h * 0.5;
                for tr in clip.tracks.iter().filter(|t| members.contains(&t.id) && !t.muted) {
                    for t in tr.content.times() {
                        let x = to_x(t);
                        draw.line(v2(x, cy - 4.0), v2(x, cy + 4.0), gui::col32(150, 150, 165, 200), 1.0);
                    }
                }
                draw.pop_clip_rect();
                continue;
            }
            let Some(track) = clip.tracks.iter().find(|t| t.id == row.track) else { continue };
            let selected = self.track == Some(track.id);
            let on = !track.muted;
            gui::push_id_int(r as i32 + 1);
            // The name column: open / close, on / off, the name, the + .
            let x = origin.x + f32::from(row.indent) * 16.0;
            gui::set_cursor_screen_pos(v2(x, y + 1.0));
            if row.parent {
                let open = !self.tl.collapsed.contains(&track.id);
                if gui::invisible_button("##open", v2(14.0, row_h - 4.0), 0) {
                    if open {
                        self.tl.collapsed.insert(track.id);
                    } else {
                        self.tl.collapsed.remove(&track.id);
                    }
                }
                let c = v2(x + 7.0, y + row_h * 0.5);
                let col = gui::col32(190, 190, 200, 255);
                if open {
                    draw.triangle_filled(v2(c.x - 4.5, c.y - 2.5), v2(c.x + 4.5, c.y - 2.5), v2(c.x, c.y + 3.5), col);
                } else {
                    draw.triangle_filled(v2(c.x - 2.5, c.y - 4.5), v2(c.x - 2.5, c.y + 4.5), v2(c.x + 3.5, c.y), col);
                }
                gui::same_line();
            }
            if row.depth == 0 {
                if !on {
                    gui::push_style_color(gui::COL_TEXT, gui::style_color(gui::COL_TEXT_DISABLED));
                }
                if gui::small_button(if on { icons::EYE } else { icons::EYE_OFF }) {
                    let id = track.id;
                    let cid = clip.id;
                    pending = Some((
                        if on { "track off".into() } else { "track on".into() },
                        Box::new(move |p: &mut Project| for_track(p, cid, id, |t| t.muted = !t.muted)),
                    ));
                }
                if !on {
                    gui::pop_style_color(1);
                }
                if gui::is_item_hovered() {
                    gui::set_tooltip(if on { "On: click to leave it out (kept, not deleted)" } else { "Off: click to use it again" });
                }
                gui::same_line();
            }
            let label = if on { row.label.clone() } else { format!("{}  (off)", row.label) };
            let plus_w = 22.0;
            let w = (origin.x + names_w - 12.0 - plus_w - gui::cursor_screen_pos().x).max(20.0);
            if !on {
                gui::push_style_color(gui::COL_TEXT, gui::style_color(gui::COL_TEXT_DISABLED));
            }
            let row_selected = selected && (row.parent || row.list == self.tl_list() || row.depth == 0);
            if gui::selectable_sized(&label, row_selected, 0, v2(w, row_h - 4.0)) {
                self.track = Some(track.id);
                self.tl_set_list(row.list);
                if let TrackContent::Unit { unit, .. } = &track.content {
                    self.unit = Some(*unit);
                }
            }
            if !on {
                gui::pop_style_color(1);
            }
            if gui::is_item_hovered() {
                let (support, why) = wce_cinematic::support::track_support(&track.content);
                gui::set_tooltip(&format!("{}: {} ({why})", track.content.kind_name(), support.label()));
            }
            if row.depth == 0 && gui::begin_popup_context_item("##trackmenu") {
                if gui::menu_item(if track.muted { "Turn on" } else { "Turn off" }, None, false, true) {
                    let (id, cid) = (track.id, clip.id);
                    pending = Some(("mute track".into(), Box::new(move |p: &mut Project| for_track(p, cid, id, |t| t.muted = !t.muted))));
                }
                // Rows (user, 2026-12-09): a lane per row of the unit, front first; a row without sections plays the unit's.
                if let TrackContent::Unit { unit, rows, .. } = &track.content {
                    let ranks = self.durations.lock().map_or(0, |d| d.rows_of(*unit)).min(wce_cinematic::scene::MAX_ROWS);
                    let split = rows.len();
                    if gui::menu_item(&format!("{}  Split into rows", icons::SPLIT), None, false, ranks > split) {
                        let (id, cid) = (track.id, clip.id);
                        pending = Some((
                            "split into rows".into(),
                            Box::new(move |p: &mut Project| {
                                for_track(p, cid, id, |t| {
                                    if let TrackContent::Unit { rows, .. } = &mut t.content {
                                        rows.resize(ranks.max(rows.len()), vec![]);
                                    }
                                })
                            }),
                        ));
                    }
                    if gui::is_item_hovered_allow_disabled() {
                        gui::set_tooltip(&if ranks == 0 {
                            "A lane for each row of the unit (once its men show in the viewport)".to_owned()
                        } else {
                            format!(
                                "A lane for each of its {ranks} rows, front row first: a row's sections play instead of the unit's; a \
                                 matched combat made on a row lane pairs that row with the opponent's same row"
                            )
                        });
                    }
                    if gui::menu_item("Remove empty row lanes", None, false, rows.iter().any(Vec::is_empty)) {
                        let (id, cid) = (track.id, clip.id);
                        pending = Some((
                            "remove empty rows".into(),
                            Box::new(move |p: &mut Project| {
                                for_track(p, cid, id, |t| {
                                    if let TrackContent::Unit { rows, .. } = &mut t.content {
                                        while rows.last().is_some_and(Vec::is_empty) {
                                            rows.pop();
                                        }
                                    }
                                })
                            }),
                        ));
                    }
                }
                // The command group: an Animations and a Weapon lane for each kind of its men (user, 2026-12-25).
                if let TrackContent::Unit { unit, command_lanes, .. } = &track.content {
                    let kinds = p.unit(*unit).map(|u| self.command_kinds(u)).unwrap_or_default();
                    let missing: Vec<CommandKind> = kinds.iter().copied().filter(|k| !command_lanes.iter().any(|l| l.kind == *k)).collect();
                    if gui::menu_item(&format!("{}  Split out command group", icons::FLAG), None, false, !missing.is_empty()) {
                        let (id, cid) = (track.id, clip.id);
                        pending = Some((
                            "split out command group".into(),
                            Box::new(move |p: &mut Project| {
                                for_track(p, cid, id, |t| {
                                    if let TrackContent::Unit { command_lanes, .. } = &mut t.content {
                                        command_lanes.extend(missing.iter().map(|k| CommandLane::new(*k)));
                                    }
                                })
                            }),
                        ));
                    }
                    if gui::is_item_hovered_allow_disabled() {
                        gui::set_tooltip(if kinds.is_empty() {
                            "The unit shows no command group"
                        } else {
                            "Animations and weapons of their own for its officers, standard bearers and musicians, instead of the unit's"
                        });
                    }
                    let empty = command_lanes.iter().any(CommandLane::is_empty);
                    if gui::menu_item("Remove empty command group lanes", None, false, empty) {
                        let (id, cid) = (track.id, clip.id);
                        pending = Some((
                            "remove empty command group lanes".into(),
                            Box::new(move |p: &mut Project| {
                                for_track(p, cid, id, |t| {
                                    if let TrackContent::Unit { command_lanes, .. } = &mut t.content {
                                        command_lanes.retain(|l| !l.is_empty());
                                    }
                                })
                            }),
                        ));
                    }
                }
                if gui::menu_item(&format!("{}  Delete track", icons::TRASH_2), None, false, true) {
                    let (id, cid) = (track.id, clip.id);
                    pending = Some((
                        "delete track".into(),
                        Box::new(move |p: &mut Project| {
                            if let Some(c) = p.clip_mut(cid) {
                                c.tracks.retain(|t| t.id != id);
                            }
                        }),
                    ));
                }
                gui::end_popup();
            }
            // The + : a key of this row at the playhead (a camera's own row: all its channels).
            gui::set_cursor_screen_pos(v2(origin.x + names_w - plus_w - 8.0, y + 1.0));
            if gui::small_button(&format!("{}##plus", icons::PLUS)) {
                key_list = Some((track.id, row.list.unwrap_or("")));
            }
            if gui::is_item_hovered() {
                gui::set_tooltip(&plus_tip(&track.content, row.list));
            }
            // The battle's support: a dot by the name (green exact, amber approximate, grey movie only).
            if row.depth == 0 {
                let (support, _) = wce_cinematic::support::track_support(&track.content);
                let col = match support {
                    wce_cinematic::support::Support::Exact => gui::col32(90, 200, 120, 255),
                    wce_cinematic::support::Support::Approximate => gui::col32(230, 180, 60, 255),
                    wce_cinematic::support::Support::MovieOnly => gui::col32(140, 140, 140, 255),
                };
                draw.circle_filled(v2(origin.x + names_w - 4.0, y + row_h * 0.5), 3.0, col);
            }
            gui::pop_id();

            // The lane.
            let bg = if row_selected {
                gui::col32(52, 58, 72, 255)
            } else if row.depth > 0 {
                gui::col32(30, 30, 35, 255)
            } else {
                gui::col32(36, 36, 42, 255)
            };
            draw.rect_filled(v2(area_x, y), v2(area_x + area_w, y + row_h - 2.0), bg, 2.0);
            lane_clip(&draw);
            let cy = y + row_h * 0.5;
            // Past the clip's end: darker.
            if to_x(clip.length) < area_x + area_w {
                draw.rect_filled(v2(to_x(clip.length), y), v2(area_x + area_w, y + row_h - 2.0), gui::col32(0, 0, 0, 90), 0.0);
            }
            match row.list {
                // A camera's or a unit's own row: every key of its lists, small; a unit's sections as thin bars.
                None => {
                    if let TrackContent::Unit { actions, .. } = &track.content {
                        for (i, a) in actions.iter().enumerate() {
                            let k = KeyRef { track: track.id, list: "actions", index: i };
                            let (_, sp) = shown(&k, a.t, Some((a.t, a.end())));
                            let (s0, s1) = sp.unwrap_or((a.t, a.end()));
                            draw.rect_filled(
                                v2(to_x(s0), cy + 3.0),
                                v2(to_x(s1.min(clip.length)), cy + 6.0),
                                gui::col32(120, 170, 230, 150),
                                1.0,
                            );
                        }
                    }
                    let mut times: Vec<(f64, Vec<KeyRef>)> = vec![];
                    for (list, i, t) in keys::key_times(&track.content) {
                        let k = KeyRef { track: track.id, list, index: i };
                        let (t, _) = shown(&k, t, None);
                        match times.iter_mut().find(|(u, _)| (u - t).abs() < 1e-3) {
                            Some((_, v)) => v.push(k),
                            None => times.push((t, vec![k])),
                        }
                    }
                    for (t, ks) in times {
                        let x = to_x(t);
                        let all_sel = ks.iter().all(|k| self.tl.is_selected(k));
                        let col = if all_sel {
                            wce_editor::theme::u32(wce_editor::theme::palette().highlight)
                        } else {
                            gui::col32(170, 170, 185, 255)
                        };
                        diamond(&draw, v2(x, cy), 4.5, col);
                        hits.push(Hit { keys: ks, part: Part::Key, min: v2(x - 6.0, y), max: v2(x + 6.0, y + row_h), prio: 2, row: r });
                    }
                }
                Some(list) => {
                    // The Camera Cuts: each shot a span in its camera's colour, named.
                    if matches!(track.content, TrackContent::Cuts { .. }) {
                        let cams = wce_cinematic::eval::clip_cameras(clip);
                        for (from, to, cam) in wce_cinematic::eval::shots(clip) {
                            let k = cams.iter().position(|c| *c == cam).unwrap_or(0);
                            let (cr, cg, cb) = HUES[k % HUES.len()];
                            let (x0, x1) = (to_x(from), to_x(to));
                            draw.rect_filled(v2(x0 + 1.0, y + 3.0), v2(x1 - 1.0, y + row_h - 5.0), gui::col32(cr, cg, cb, 90), 3.0);
                            let name = clip.tracks.iter().find(|t| t.id == cam).map_or(String::new(), |t| t.name.clone());
                            if x1 - x0 > gui::calc_text_width(&name) + 16.0 {
                                draw.text(v2(x0 + 10.0, cy - 8.0), gui::col32(235, 235, 240, 255), &name);
                            }
                        }
                    }
                    let times = keys::list_times(&track.content, list);
                    for (i, t) in times.iter().copied().enumerate() {
                        let k = KeyRef { track: track.id, list, index: i };
                        let span = keys::key_span(&track.content, list, i, clip.length);
                        let (t, span) = shown(&k, t, span);
                        let sel = self.tl.is_selected(&k);
                        match span {
                            Some((s0, s1)) => {
                                self.section(e, p, &draw, track, list, i, (s0, s1), y, row_h, sel, &to_x, fps);
                                let (x0, x1) = (to_x(s0), to_x(s1.min(clip.length.max(s1))));
                                hits.push(Hit {
                                    keys: vec![k.clone()],
                                    part: Part::Key,
                                    min: v2(x0, y),
                                    max: v2(x1, y + row_h),
                                    prio: 1,
                                    row: r,
                                });
                                if x1 - x0 > 2.0 * EDGE_PX + 4.0 {
                                    hits.push(Hit {
                                        keys: vec![k.clone()],
                                        part: Part::Start,
                                        min: v2(x0 - 2.0, y),
                                        max: v2(x0 + EDGE_PX, y + row_h),
                                        prio: 3,
                                        row: r,
                                    });
                                }
                                hits.push(Hit {
                                    keys: vec![k],
                                    part: Part::End,
                                    min: v2(x1 - EDGE_PX, y),
                                    max: v2(x1 + 3.0, y + row_h),
                                    prio: 3,
                                    row: r,
                                });
                            }
                            None => {
                                let x = to_x(t);
                                let missing = matches!(&track.content, TrackContent::Unit { .. }) && keys::is_sections(list);
                                let col = if sel {
                                    wce_editor::theme::u32(wce_editor::theme::palette().highlight)
                                } else if missing {
                                    wce_editor::theme::u32(wce_editor::theme::palette().error)
                                } else {
                                    gui::col32(205, 205, 220, 255)
                                };
                                key_mark(&draw, v2(x, cy), keys::key_interp(&track.content, list, i), col);
                                hits.push(Hit {
                                    keys: vec![k],
                                    part: Part::Key,
                                    min: v2(x - 7.0, y),
                                    max: v2(x + 7.0, y + row_h),
                                    prio: 2,
                                    row: r,
                                });
                            }
                        }
                    }
                }
            }
            draw.pop_clip_rect();
        }

        // The playhead over the ruler and the lanes, its frame on its head.
        let px = to_x(self.time);
        if px >= area_x - 1.0 && px <= area_x + area_w + 1.0 {
            draw.line(v2(px, lanes_top), v2(px, lanes_top + lanes_h), gui::col32(255, 90, 70, 255), 2.0);
            head.line(v2(px, origin.y), v2(px, ruler_bottom), gui::col32(255, 90, 70, 255), 2.0);
            let label = format!("{}", (self.time * fps).round() as i64);
            let tw = gui::calc_text_width(&label);
            head.rect_filled(
                v2(px - tw * 0.5 - 4.0, origin.y),
                v2(px + tw * 0.5 + 4.0, origin.y + 15.0),
                gui::col32(255, 90, 70, 255),
                3.0,
            );
            head.text(v2(px - tw * 0.5, origin.y), 0xFFFF_FFFF, &label);
        }

        // The mouse on the lanes.
        gui::set_cursor_screen_pos(v2(area_x, lanes_top));
        gui::invisible_button("##lanes", v2(area_w, lanes_h.max(row_h)), gui::BUTTON_LEFT | gui::BUTTON_RIGHT | gui::BUTTON_MIDDLE);
        let hovered = gui::is_item_hovered();
        self.tl.hovered = hovered || ruler_hovered;
        let row_at = |y: f32| (((y - lanes_top) / row_h).floor().max(0.0) as usize).min(rows.len().saturating_sub(1));
        let hit_at = |m: Vec2| -> Option<Hit> {
            hits.iter().filter(|h| m.x >= h.min.x && m.x <= h.max.x && m.y >= h.min.y && m.y < h.max.y).max_by_key(|h| h.prio).cloned()
        };
        let under = if hovered { hit_at(mouse) } else { None };
        // Wheel: Ctrl zooms about the mouse, Shift pans (on the ruler too); alone over the tracks, it scrolls them.
        let alt = io.KeyAlt;
        if alt && io.MouseWheel != 0.0 && gui::is_window_hovered_with_children() {
            self.tl.row_scale = (scale * 1.15f32.powf(io.MouseWheel)).clamp(ROW_SCALE.0, ROW_SCALE.1);
        }
        if !ctrl && !shift && !alt && !ruler_hovered && io.MouseWheel != 0.0 && gui::is_window_hovered_with_children() {
            gui::set_scroll_y((gui::scroll_y() - io.MouseWheel * row_h * 2.0).clamp(0.0, gui::scroll_max_y()));
        }
        if (hovered || ruler_hovered) && !alt && io.MouseWheel != 0.0 {
            let wheel = f64::from(io.MouseWheel);
            if ctrl {
                let at = from_x(mouse.x);
                let k = 0.85f64.powf(wheel);
                let w = ((v1 - v0) * k).clamp(3.0 / fps, len * 4.0);
                let a = at - (at - v0) * (w / (v1 - v0));
                self.tl.view = Some((a, a + w));
            } else if shift || ruler_hovered {
                let d = -(v1 - v0) * 0.1 * wheel;
                self.tl.view = Some((v0 + d, v1 + d));
            }
        }
        // The cursor and a tooltip for what is under the mouse.
        if self.tl.drag.is_none()
            && let Some(h) = &under
        {
            if h.part != Part::Key {
                gui::set_mouse_cursor_resize_ew();
            }
            if let Some(k) = h.keys.first()
                && let Some(tr) = clip.tracks.iter().find(|t| t.id == k.track)
            {
                let t = keys::list_times(&tr.content, k.list).get(k.index).copied().unwrap_or(0.0);
                let mut tip = if h.keys.len() > 1 {
                    format!("{} keys at {t:.2} s (frame {})", h.keys.len(), (t * fps).round())
                } else {
                    let what = keys::describe(p, &tr.content, k.list, k.index, self.lang());
                    let how = keys::key_interp(&tr.content, k.list, k.index)
                        .map_or(String::new(), |m| format!("  ·  then {}", keys::interp_name(m)));
                    format!("{what}\n{t:.2} s, frame {}{how}", (t * fps).round())
                };
                tip += match h.part {
                    Part::Key => "\nDrag: move  ·  Ctrl+click: add to the selection  ·  right click: more",
                    Part::Start => "\nDrag: trim its start (it plays on from later in the animation)",
                    Part::End => "\nDrag: its end (looped, it plays on; else its last frame holds)",
                };
                gui::set_tooltip(&tip);
            }
        } else if hovered && self.tl.drag.is_none() {
            gui::set_tooltip(&format!(
                "{:.2} s  ·  click: the playhead here  ·  drag: box keys  ·  right click: add a key here",
                from_x(mouse.x).clamp(0.0, clip.length)
            ));
        }

        // A press: a key or a section grabbed (selected unless it is), else a box begins; the middle button pans.
        if gui::is_item_activated() {
            if gui::is_mouse_down(2) {
                self.tl.drag = Some(Drag::Pan { view: (v0, v1), x0: mouse.x });
            } else if gui::is_mouse_down(0) {
                match hit_at(mouse) {
                    Some(h) => {
                        let first = h.keys[0].clone();
                        if ctrl || shift {
                            let all = h.keys.iter().all(|k| self.tl.is_selected(k));
                            for k in &h.keys {
                                if all {
                                    self.tl.selected.retain(|s| s != k);
                                } else if !self.tl.is_selected(k) {
                                    self.tl.selected.push(k.clone());
                                }
                            }
                        } else if !h.keys.iter().all(|k| self.tl.is_selected(k)) || h.part != Part::Key {
                            self.tl.selected = h.keys.clone();
                        }
                        self.key = Some(first.clone());
                        self.key_focus = true;
                        self.track = Some(first.track);
                        self.tl_set_list(rows.get(h.row).and_then(|r| r.list));
                        if let Some(TrackContent::Unit { unit, .. }) = clip.tracks.iter().find(|t| t.id == first.track).map(|t| &t.content)
                        {
                            self.unit = Some(*unit);
                        }
                        let from: Vec<(KeyRef, f64, Option<(f64, f64)>)> = if h.part == Part::Key {
                            self.tl.selected.iter().filter_map(|k| key_info(clip, k)).collect()
                        } else {
                            key_info(clip, &first).into_iter().collect()
                        };
                        let grabbed = key_info(clip, &first).map_or(0.0, |(_, t, span)| match (h.part, span) {
                            (Part::Start, Some((a, _))) => a,
                            (Part::End, Some((_, b))) => b,
                            _ => t,
                        });
                        self.tl.drag = Some(Drag::Keys { part: h.part, t0: from_x(mouse.x), x0: mouse.x, moved: false, grabbed, from });
                    }
                    None => {
                        self.tl.drag = Some(Drag::Box { x0: mouse.x, y0: mouse.y, moved: false, add: ctrl || shift, row: row_at(mouse.y) });
                    }
                }
                self.playing = false;
            }
        }
        // Moving.
        if let Some(d) = &mut self.tl.drag {
            match d {
                Drag::Keys { x0, moved, .. } => {
                    if (mouse.x - *x0).abs() > DRAG_SLOP {
                        *moved = true;
                    }
                    if *moved {
                        gui::set_mouse_cursor_resize_ew();
                        if let Some(delta) = drag_delta {
                            gui::set_tooltip(&format!(
                                "{}{:.2} s ({:+} frames)",
                                if delta >= 0.0 { "+" } else { "" },
                                delta,
                                (delta * fps).round()
                            ));
                        }
                    }
                }
                Drag::Box { x0, y0, moved, .. } => {
                    if (mouse.x - *x0).abs() > DRAG_SLOP || (mouse.y - *y0).abs() > DRAG_SLOP {
                        *moved = true;
                    }
                    if *moved {
                        let (a, b) = (v2(x0.min(mouse.x), y0.min(mouse.y)), v2(x0.max(mouse.x), y0.max(mouse.y)));
                        draw.rect_filled(a, b, gui::col32(255, 230, 120, 30), 0.0);
                        draw.rect(a, b, gui::col32(255, 230, 120, 200), 0.0, 1.0);
                    }
                }
                Drag::Pan { view, x0 } => {
                    let dt = f64::from((*x0 - mouse.x) / inner_w) * (view.1 - view.0);
                    self.tl.view = Some((view.0 + dt, view.1 + dt));
                }
            }
        }
        // The release: the drag done (one edit), the box's keys selected, a click's playhead.
        if gui::is_item_deactivated()
            && let Some(d) = self.tl.drag.take()
        {
            match d {
                Drag::Keys { part, moved: true, from, .. } => {
                    if let Some(delta) = drag_delta
                        && delta.abs() > 1e-9
                    {
                        self.commit_drag(e, clip, part, &from, delta, fps);
                    }
                }
                Drag::Keys { .. } => {}
                Drag::Box { x0, y0, moved: true, add, .. } => {
                    let (a, b) = (v2(x0.min(mouse.x), y0.min(mouse.y)), v2(x0.max(mouse.x), y0.max(mouse.y)));
                    if !add {
                        self.tl.selected.clear();
                    }
                    for h in
                        hits.iter().filter(|h| h.part == Part::Key && h.max.x >= a.x && h.min.x <= b.x && h.max.y >= a.y && h.min.y <= b.y)
                    {
                        for k in &h.keys {
                            if !self.tl.is_selected(k) {
                                self.tl.selected.push(k.clone());
                            }
                        }
                    }
                    self.key = self.tl.selected.last().cloned();
                    self.key_focus = self.key.is_some();
                }
                Drag::Box { add, row, .. } => {
                    // A click: the playhead there; the row's track selected; the selection gone (unless adding).
                    if !add {
                        self.tl.selected.clear();
                        self.key = None;
                    }
                    self.time = frames(from_x(mouse.x), fps).clamp(0.0, clip.length);
                    if let Some(rw) = rows.get(row).filter(|rw| rw.group.is_none()) {
                        self.track = Some(rw.track);
                        self.tl_set_list(rw.list);
                    }
                }
                Drag::Pan { .. } => {}
            }
        }
        // The right click's menu: on keys, what to do with them; on an empty lane, a key there.
        if hovered && gui::is_mouse_clicked(1) {
            let r = row_at(mouse.y);
            let under = hit_at(mouse).map(|h| h.keys).unwrap_or_default();
            if !under.is_empty() && !under.iter().all(|k| self.tl.is_selected(k)) {
                self.tl.selected = under.clone();
                self.key = under.first().cloned();
                self.key_focus = true;
            }
            self.tl.menu = Some((r, frames(from_x(mouse.x), fps).clamp(0.0, clip.length), under));
            gui::open_popup("##lanemenu");
        }
        if gui::begin_popup("##lanemenu") {
            if let Some((r, t, under)) = self.tl.menu.clone() {
                self.lane_menu(e, p, clip, rows.get(r), t, &under);
            }
            gui::end_popup();
        }
        if let Some((track, t, lane)) = self.tl.add_section {
            self.section_picker(e, p, clip, track, t, lane);
        }

        gui::set_cursor_screen_pos(v2(origin.x, lanes_top + lanes_h + 4.0));
        gui::dummy(v2(1.0, 1.0));
        gui::end_child();
        if let Some((name, f)) = pending {
            edit(e, &name, f);
        }
        if let Some((track, list)) = key_list {
            self.key_row(e, track, if list.is_empty() { None } else { Some(list) });
        }
    }

    /// One edit for a drag: the keys moved by `delta`, or a section's start or end; then the same keys selected where they went.
    fn commit_drag(&mut self, e: &mut Editor, clip: &Clip, part: Part, from: &[(KeyRef, f64, Option<(f64, f64)>)], delta: f64, fps: f64) {
        let least = 1.0 / fps;
        let (cid, len) = (clip.id, clip.length);
        let moved: Vec<(KeyRef, f64, Option<(f64, f64)>)> = from.to_vec();
        edit(e, if part == Part::Key { "move keys" } else { "trim" }, |p| {
            for (k, t, span) in &moved {
                for_track(p, cid, k.track, |tr| match (part, span) {
                    (Part::Key, _) => keys::set_key_time(&mut tr.content, k.list, k.index, (t + delta).clamp(0.0, len)),
                    (Part::Start, Some((a, _))) => keys::set_span_start(&mut tr.content, k.list, k.index, a + delta, least),
                    (Part::End, Some((_, b))) => keys::set_span_end(&mut tr.content, k.list, k.index, b + delta, least),
                    _ => {}
                });
            }
        });
        // Where they are now (the keys sorted again by time).
        let Some(p) = scene_doc(e).map(|d| d.project().clone()) else { return };
        let Some(c) = p.clip(cid) else { return };
        let mut now = vec![];
        for (k, t, span) in &moved {
            let t1 = match (part, span) {
                (Part::Key, _) => (t + delta).clamp(0.0, len),
                (Part::Start, Some((a, b))) => (a + delta).min(b - least),
                _ => *t,
            };
            if let Some(tr) = c.tracks.iter().find(|tr| tr.id == k.track)
                && let Some(i) = keys::index_at(&tr.content, k.list, t1, k.index)
            {
                now.push(KeyRef { track: k.track, list: k.list, index: i });
            }
        }
        let primary = self.key.as_ref().and_then(|pk| moved.iter().position(|(k, _, _)| k == pk)).and_then(|i| now.get(i).cloned());
        self.tl.selected = now;
        self.key = primary.or_else(|| self.tl.selected.first().cloned());
        if let Some(k) = &self.key
            && let Some(t) =
                c.tracks.iter().find(|tr| tr.id == k.track).and_then(|tr| keys::list_times(&tr.content, k.list).get(k.index).copied())
        {
            self.time = t;
        }
    }

    /// A key that lasts, drawn: an animation section (its name, the animation's own length, its loops, the held end) or a span.
    #[allow(clippy::too_many_arguments)]
    fn section(
        &mut self,
        e: &mut Editor,
        p: &Project,
        draw: &gui::DrawList,
        track: &Track,
        list: &str,
        i: usize,
        (s0, s1): (f64, f64),
        y: f32,
        row_h: f32,
        sel: bool,
        to_x: &dyn Fn(f64) -> f32,
        _fps: f64,
    ) {
        let (x0, x1) = (to_x(s0), to_x(s1));
        let (top, bot) = (y + 2.0, y + row_h - 4.0);
        let hi = wce_editor::theme::u32(wce_editor::theme::palette().highlight);
        let (name, k, natural) = match (&track.content, list) {
            (c @ TrackContent::Unit { unit, .. }, l) if keys::is_sections(l) => {
                let a = &c.sections(l).expect("a section lane")[i];
                let su = p.unit(*unit);
                let own = su.and_then(|u| self.lane_slots(u, l));
                let missing = crate::pickers::slot_missing(&a.slot, own.as_deref().map(Vec::as_slice));
                let natural = su.and_then(|u| self.lane_anim_length(u, l, &a.slot));
                let mut name = keys::slot_label(&a.slot);
                if missing {
                    name = format!("{}  {name}: the unit hasn't it", icons::TRIANGLE_ALERT);
                }
                (name, if missing { 4 } else { 0 }, natural.map(|d| (d, a.looped, a.offset, a.rate)))
            }
            (TrackContent::Subtitles { lines }, _) => (p.text(&lines[i].text, self.lang()).unwrap_or_default().to_owned(), 1, None),
            (TrackContent::Vfx { instances }, _) => (instances[i].vfx.rsplit('/').next().unwrap_or_default().to_owned(), 2, None),
            (TrackContent::Music { cues }, _) => {
                (cues[i].moods.iter().map(|m| m.trim_start_matches("music_set_")).collect::<Vec<_>>().join(", "), 3, None)
            }
            _ => (String::new(), 5, None),
        };
        let (r, g, b) = if k == 4 { (220, 110, 100) } else { HUES[k % HUES.len()] };
        draw.rect_filled(v2(x0, top), v2(x1, bot), gui::col32(r, g, b, if sel { 170 } else { 110 }), 3.0);
        // The animation's own length: where it ends (looped: each repeat ticked); not looped, the held last frame hatched after it.
        if let Some((d, looped, offset, rate)) = natural
            && d > 1e-3
        {
            let rate = if rate > 0.0 { rate } else { 1.0 };
            let first_end = s0 + f64::from(((d - offset) / rate).max(0.0));
            if looped {
                let mut t = first_end;
                let step = f64::from(d / rate);
                let mut n = 0;
                while t < s1 - 1e-6 && n < 400 {
                    let x = to_x(t);
                    draw.line(v2(x, top + 2.0), v2(x, bot - 2.0), gui::col32(255, 255, 255, 120), 1.0);
                    t += step;
                    n += 1;
                }
            } else if first_end < s1 - 1e-6 {
                let xe = to_x(first_end).max(x0);
                draw.rect_filled(v2(xe, top), v2(x1, bot), gui::col32(0, 0, 0, 90), 3.0);
                let mut x = xe + 4.0;
                while x < x1 {
                    draw.line(v2(x, bot - 1.0), v2((x + 6.0).min(x1), top + 1.0), gui::col32(255, 255, 255, 40), 1.0);
                    x += 7.0;
                }
                draw.line(v2(xe, top), v2(xe, bot), gui::col32(255, 255, 255, 160), 1.5);
            }
        }
        if sel {
            draw.rect(v2(x0, top), v2(x1, bot), hi, 3.0, 2.0);
        }
        // Its edges: handles.
        draw.rect_filled(v2(x0, top), v2(x0 + 2.0, bot), gui::col32(255, 255, 255, 110), 0.0);
        draw.rect_filled(v2(x1 - 2.0, top), v2(x1, bot), gui::col32(255, 255, 255, 110), 0.0);
        let loop_mark = matches!(natural, Some((_, true, _, _)));
        let label = if loop_mark { format!("{}  {name}", icons::REPEAT) } else { name };
        if x1 - x0 > 24.0 {
            draw.push_clip_rect(v2(x0 + 4.0, top), v2(x1 - 4.0, bot));
            draw.text(v2(x0 + 6.0, y + row_h * 0.5 - 8.0), gui::col32(240, 240, 245, 255), &label);
            draw.pop_clip_rect();
        }
        let _ = e;
    }

    /// The right-click menu on the lanes.
    fn lane_menu(&mut self, e: &mut Editor, p: &Project, clip: &Clip, row: Option<&Row>, t: f64, under: &[KeyRef]) {
        let cid = clip.id;
        if !under.is_empty() {
            let sel = self.tl.selected.clone();
            let n = sel.len();
            gui::text_disabled(&if n > 1 { format!("{n} keys") } else { "Key".to_owned() });
            // The interpolation of those that have one.
            let with_interp: Vec<KeyRef> = sel
                .iter()
                .filter(|k| {
                    clip.tracks
                        .iter()
                        .find(|tr| tr.id == k.track)
                        .is_some_and(|tr| keys::key_interp(&tr.content, k.list, k.index).is_some())
                })
                .cloned()
                .collect();
            if !with_interp.is_empty() {
                for (m, label) in [
                    (Interp::Smooth, "Smooth (on through the keys)"),
                    (Interp::Linear, "Linear"),
                    (Interp::Step, "Hold (jump at the next key)"),
                ] {
                    if gui::menu_item(label, None, false, true) {
                        let ks = with_interp.clone();
                        edit(e, "key interpolation", move |p| {
                            for k in &ks {
                                for_track(p, cid, k.track, |tr| keys::set_key_interp(&mut tr.content, k.list, k.index, m));
                            }
                        });
                    }
                }
                gui::separator();
            }
            // A section: loop, fit to its animation.
            if let [k] = under
                && keys::is_sections(k.list)
                && let Some(content @ TrackContent::Unit { unit, .. }) =
                    clip.tracks.iter().find(|tr| tr.id == k.track).map(|tr| &tr.content)
                && let Some(a) = content.sections(k.list).and_then(|v| v.get(k.index))
            {
                let looped = a.looped;
                if gui::menu_item(&format!("{}  Loop", icons::REPEAT), None, looped, true) {
                    let k = k.clone();
                    edit(e, "section loop", move |p| {
                        for_track(p, cid, k.track, |tr| {
                            if let Some(a) = tr.content.sections_mut(k.list).and_then(|v| v.get_mut(k.index)) {
                                a.looped = !looped;
                            }
                        });
                    });
                }
                let natural = p.unit(*unit).and_then(|u| self.lane_anim_length(u, k.list, &a.slot));
                if gui::menu_item("Fit to the animation's length", None, false, natural.is_some()) {
                    let (k, d, rate, offset) = (k.clone(), natural.unwrap_or(1.0), a.rate, a.offset);
                    edit(e, "section length", move |p| {
                        for_track(p, cid, k.track, |tr| {
                            if let Some(a) = tr.content.sections_mut(k.list).and_then(|v| v.get_mut(k.index)) {
                                a.length = f64::from(((d - offset) / if rate > 0.0 { rate } else { 1.0 }).max(0.05));
                            }
                        });
                    });
                }
                gui::separator();
            }
            if gui::menu_item("Playhead here", None, false, true)
                && let Some(t0) = under.first().and_then(|k| key_info(clip, k)).map(|(_, t, _)| t)
            {
                self.time = t0;
                self.playing = false;
            }
            if gui::menu_item(
                &format!("{}  Delete", icons::TRASH_2),
                wce_editor::shortcuts::label("cinematic.delete").as_deref(),
                false,
                true,
            ) {
                self.delete_keys(e);
            }
            return;
        }
        let Some(row) = row else { return };
        let Some(track) = clip.tracks.iter().find(|tr| tr.id == row.track) else { return };
        let what = match (row.list, &track.content) {
            (Some(l), _) if keys::is_sections(l) => "Add an animation here...".to_owned(),
            (None, TrackContent::Camera(_)) => "Key the camera here (all channels)".to_owned(),
            (Some(_), _) | (None, _) => format!("Add a key here ({:.2} s)", t),
        };
        if gui::menu_item(&format!("{}  {what}", icons::PLUS), None, false, true) {
            self.time = t;
            self.playing = false;
            self.key_row(e, track.id, row.list);
        }
        if gui::menu_item("Playhead here", None, false, true) {
            self.time = t;
            self.playing = false;
        }
    }

    /// The animation picker for a new section of a unit's track at `t`.
    fn section_picker(&mut self, e: &mut Editor, p: &Project, clip: &Clip, track: u32, t: f64, lane: &'static str) {
        let Some(TrackContent::Unit { unit, .. }) = clip.tracks.iter().find(|tr| tr.id == track).map(|tr| &tr.content) else {
            self.tl.add_section = None;
            return;
        };
        let Some(su) = p.unit(*unit).cloned() else { return };
        gui::open_popup("##addsection");
        if gui::begin_popup("##addsection") {
            let whose = match (lane, wce_cinematic::scene::list_row(lane)) {
                ("mount_actions", _) => format!("{}'s mounts", su.name),
                (_, Some(r)) => format!("{} row {}", su.name, r + 1),
                (l, None) if CommandKind::of_list(l).is_some() => format!("{}'s {}", su.name, l.replace('_', " ")),
                _ => su.name.clone(),
            };
            gui::text(&format!("An animation for {whose} at {t:.2} s"));
            let own = self.lane_slots(&su, lane);
            let items = crate::pickers::slot_items(own.as_deref().map(Vec::as_slice));
            if let Some(slot) = crate::pickers::picker(&mut self.filters, "newsection", "Pick an animation...", &items, 320.0) {
                let length = self.section_length(&su, lane, &slot);
                let cid = clip.id;
                edit(e, "add animation", |p| {
                    for_track(p, cid, track, |tr| {
                        if let Some(actions) = tr.content.sections_mut(lane) {
                            actions.push(ActionKey::new(t, &slot, length));
                        }
                    });
                });
                self.select_key_at(e, track, lane, t);
                self.tl.add_section = None;
                gui::close_current_popup();
            }
            if lane != "mount_actions" && CommandKind::of_list(lane).is_none() && !self.matched_pairs_for(&su).is_empty() {
                gui::separator();
                if gui::selectable(&format!("{}  Matched combat with another unit...", icons::SWORDS), false, 0) {
                    self.matched.open = Some((track, t));
                    self.matched.lane = lane;
                    self.tl.add_section = None;
                    gui::close_current_popup();
                }
            }
            if gui::is_key_pressed(gui::KEY_ESCAPE, false) {
                self.tl.add_section = None;
                gui::close_current_popup();
            }
            gui::end_popup();
        } else {
            self.tl.add_section = None;
        }
    }

    /// A key of a row at the playhead: a list's, or a camera's every channel; a unit's Animation row opens the animation picker.
    pub fn key_row(&mut self, e: &mut Editor, track: u32, list: Option<&'static str>) {
        let Some(p) = scene_doc(e).map(|d| d.project().clone()) else { return };
        let Some(clip) = self.current_clip(&p).cloned() else { return };
        let Some(tr) = clip.tracks.iter().find(|t| t.id == track) else { return };
        self.track = Some(track);
        self.tl_set_list(list);
        match (&tr.content, list) {
            (TrackContent::Unit { .. }, Some(l)) if keys::is_sections(l) => {
                self.tl.add_section = Some((track, self.time, l));
            }
            (TrackContent::Unit { .. }, None) => {
                self.tl.add_section = Some((track, self.time, "actions"));
            }
            _ => {
                self.add_key_to(e, &p, &clip, track, list);
                let t = self.time;
                if let Some(l) = list.or_else(|| keys::lists(&tr.content).first().map(|l| l.0)) {
                    self.select_key_at(e, track, l, t);
                }
            }
        }
    }

    /// Selects the key of a list at `t` (the one just added).
    pub fn select_key_at(&mut self, e: &mut Editor, track: u32, list: &'static str, t: f64) {
        let Some(p) = scene_doc(e).map(|d| d.project().clone()) else { return };
        let Some(tr) = p.clips.iter().flat_map(|c| &c.tracks).find(|tr| tr.id == track) else { return };
        if let Some(i) = keys::index_at(&tr.content, list, t, 0) {
            let k = KeyRef { track, list, index: i };
            self.tl.selected = vec![k.clone()];
            self.key = Some(k);
            self.key_focus = true;
        }
    }

    /// Deletes the selected keys (one edit).
    pub fn delete_keys(&mut self, e: &mut Editor) {
        let mut sel = self.tl.selected.clone();
        if sel.is_empty()
            && let Some(k) = self.key.clone()
        {
            sel.push(k);
        }
        if sel.is_empty() {
            return;
        }
        let Some(cid) = self.clip else { return };
        // Highest index first in each list, so the others stay where they are.
        sel.sort_by_key(|a| std::cmp::Reverse(a.index));
        edit(e, if sel.len() > 1 { "delete keys" } else { "delete key" }, |p| {
            for k in &sel {
                for_track(p, cid, k.track, |tr| keys::remove_key(&mut tr.content, k.list, k.index));
            }
        });
        self.tl.selected.clear();
        self.key = None;
    }

    /// The list of the row selected (the + and K key it).
    pub fn tl_list(&self) -> Option<&'static str> {
        self.track_list
    }

    pub fn tl_set_list(&mut self, list: Option<&'static str>) {
        self.track_list = list;
    }

    /// The Timeline's keys, over its lanes: delete, step a frame or a key.
    pub fn timeline_keys(&mut self, e: &mut Editor) {
        use wce_editor::shortcuts::pressed;
        if !self.tl.hovered || gui::io().WantTextInput {
            return;
        }
        let Some(p) = scene_doc(e).map(|d| d.project().clone()) else { return };
        let Some(clip) = self.current_clip(&p).cloned() else { return };
        let fps = f64::from(clip.fps.max(1));
        if pressed("cinematic.delete", false) && (!self.tl.selected.is_empty() || self.key.is_some()) {
            self.delete_keys(e);
        }
        if pressed("cinematic.prev_frame", true) {
            self.time = (frames(self.time, fps) - 1.0 / fps).max(0.0);
            self.playing = false;
        }
        if pressed("cinematic.next_frame", true) {
            self.time = (frames(self.time, fps) + 1.0 / fps).min(clip.length);
            self.playing = false;
        }
        let mut all: Vec<f64> = clip.tracks.iter().flat_map(|tr| tr.content.times()).collect();
        all.sort_by(f64::total_cmp);
        if pressed("cinematic.prev_key", true) {
            self.time = all.iter().rev().find(|t| **t < self.time - 1e-6).copied().unwrap_or(0.0);
            self.playing = false;
        }
        if pressed("cinematic.next_key", true) {
            self.time = all.iter().find(|t| **t > self.time + 1e-6).copied().unwrap_or(clip.length);
            self.playing = false;
        }
        if gui::is_key_pressed(gui::KEY_ESCAPE, false) {
            self.tl.selected.clear();
            self.key = None;
        }
    }
}

/// A key's (or section's) time and span, from the clip.
fn key_info(clip: &Clip, k: &KeyRef) -> Option<(KeyRef, f64, Option<(f64, f64)>)> {
    let tr = clip.tracks.iter().find(|t| t.id == k.track)?;
    let t = *keys::list_times(&tr.content, k.list).get(k.index)?;
    Some((k.clone(), t, keys::key_span(&tr.content, k.list, k.index, clip.length)))
}

fn tip_with(text: &str, action: &str) -> String {
    match wce_editor::shortcuts::label(action) {
        Some(k) => format!("{text} ({k})"),
        None => text.to_owned(),
    }
}

fn plus_tip(c: &TrackContent, list: Option<&str>) -> String {
    match (c, list) {
        (TrackContent::Camera(_), None) => "Key the camera at the playhead: location, rotation and lens".into(),
        (TrackContent::Camera(_), Some("location")) => "Key its location at the playhead (it won't turn)".into(),
        (TrackContent::Camera(_), Some("rotation")) => "Key its rotation at the playhead (it won't move)".into(),
        (TrackContent::Camera(_), Some(_)) => "Key its lens at the playhead".into(),
        (TrackContent::Unit { .. }, Some("mount_actions")) => "Add an animation of the mounts at the playhead".into(),
        (TrackContent::Unit { .. }, Some(l)) if keys::is_sections(l) => "Add an animation at the playhead".into(),
        (TrackContent::Unit { .. }, None) => "Add an animation at the playhead".into(),
        (TrackContent::Unit { .. }, Some(l)) if keys::is_weapons(l) => "A weapon key at the playhead".into(),
        (TrackContent::Unit { .. }, Some("path")) => "A movement key at the playhead (where the unit is then)".into(),
        (TrackContent::Unit { .. }, Some("men")) => "A men key at the playhead".into(),
        (TrackContent::Unit { .. }, Some("blood")) => "Key how bloodied its men are at the playhead (movies only)".into(),
        (TrackContent::Unit { .. }, Some("burn")) => "Key its men burning at the playhead (movies only)".into(),
        (TrackContent::Unit { .. }, Some(_)) => "A visibility key at the playhead".into(),
        (TrackContent::Cuts { .. }, _) => "A cut at the playhead (to the selected camera, else the next one)".into(),
        _ => "A key at the playhead".into(),
    }
}

/// A key's mark by how it goes on: smooth a circle, linear a diamond, hold a square; a key without one a diamond.
fn key_mark(d: &gui::DrawList, c: Vec2, m: Option<Interp>, col: u32) {
    match m {
        Some(Interp::Smooth) => d.circle_filled(c, 5.0, col),
        Some(Interp::Step) => d.rect_filled(v2(c.x - 4.5, c.y - 4.5), v2(c.x + 4.5, c.y + 4.5), col, 0.0),
        _ => diamond(d, c, 6.0, col),
    }
}

fn diamond(d: &gui::DrawList, c: Vec2, r: f32, col: u32) {
    d.triangle_filled(v2(c.x, c.y - r), v2(c.x + r, c.y), v2(c.x, c.y + r), col);
    d.triangle_filled(v2(c.x, c.y - r), v2(c.x - r, c.y), v2(c.x, c.y + r), col);
}

#[cfg(test)]
mod tests {
    use super::ruler_step;

    #[test]
    fn the_ruler_steps_with_the_zoom() {
        assert_eq!(ruler_step(80.0, 30.0).0, 1.0);
        let (major, minor) = ruler_step(2000.0, 30.0);
        assert!(major < 0.2 && minor <= major, "{major} {minor}");
        assert!(ruler_step(2.0, 30.0).0 >= 30.0);
    }
}
