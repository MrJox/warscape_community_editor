//! A clip's scene at a time (docs/plans/cinematic.md, step 3): a pure function of the project, so a timeline can scrub it and a
//! movie render it frame by frame. The renderer, the audio player and the exporters all read a `SceneFrame`.

use std::collections::HashMap;
use std::sync::Arc;

use crate::camera::{CameraRig, LOOK_AT_HEIGHT, LookAt};
use crate::curves::{around, point, scalar, smoothstep};
use crate::path_motion::{Motion, path_run};
use crate::scene::{Clip, Gait, Interp, PathKey, Project, TrackContent};

/// A unit type's speeds, metres per second (`battle_entities` walk, run and charge speed of its man entity).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speeds {
    pub walk: f32,
    pub run: f32,
    pub charge: f32,
}

impl Default for Speeds {
    /// An infantryman's, when the unit's are not known.
    fn default() -> Self {
        Self { walk: 1.6, run: 4.0, charge: 5.5 }
    }
}

/// Speeds by `main_units` key, and how the units' animations move them (by a unit's [`crate::scene::SceneUnit::slots_key`] and a
/// slot of [`crate::path_motion::MOTION_SLOTS`], as its men load): a path's transitions follow them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpeedTable {
    speeds: HashMap<String, Speeds>,
    motions: HashMap<(String, String), Arc<Motion>>,
}

impl SpeedTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, unit: &str) -> Option<&Speeds> {
        self.speeds.get(unit)
    }

    pub fn insert(&mut self, unit: String, speeds: Speeds) {
        self.speeds.insert(unit, speeds);
    }

    pub fn motion(&self, kind: &str, slot: &str) -> Option<&Motion> {
        self.motions.get(&(kind.to_owned(), slot.to_owned())).map(Arc::as_ref)
    }

    pub fn has_motion(&self, kind: &str, slot: &str) -> bool {
        self.motions.contains_key(&(kind.to_owned(), slot.to_owned()))
    }

    pub fn set_motion(&mut self, kind: &str, slot: &str, m: Motion) {
        self.motions.insert((kind.to_owned(), slot.to_owned()), Arc::new(m));
    }
}

impl FromIterator<(String, Speeds)> for SpeedTable {
    fn from_iter<I: IntoIterator<Item = (String, Speeds)>>(iter: I) -> Self {
        Self { speeds: iter.into_iter().collect(), motions: HashMap::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CameraState {
    pub position: [f32; 3],
    /// A point it looks at: its look-at's, else [`crate::camera::AIM_REACH`] metres ahead.
    pub target: [f32; 3],
    pub fov: f32,
    /// Yaw, pitch, roll (degrees, [`crate::camera`]'s convention).
    pub rotation: [f32; 3],
}

impl CameraState {
    /// The camera's up vector (its roll).
    pub fn up(&self) -> [f32; 3] {
        crate::camera::up(self.rotation)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnitState {
    pub unit: u32,
    pub position: [f32; 2],
    /// Radians, 0 = +z.
    pub facing: f32,
    /// Metres per second along the path.
    pub speed: f32,
    /// The animation slot playing, since `slot_start`; `slot_distance` metres walked in it (a moving clip's phase follows the
    /// ground covered, so feet don't slide).
    pub slot: String,
    pub slot_start: f64,
    pub slot_distance: f32,
    pub men: u32,
    pub visible: bool,
    /// Its men on foot, their mounts gone (a mounted unit dismounted; nothing for one on foot).
    pub dismounted: bool,
    /// The run of animation sections playing now (from `slot_start`): each section's animation for its time, one after the other,
    /// blending.
    pub run: Vec<RunClip>,
    /// The run is its path's (its transitions), not its sections.
    pub path_run: bool,
    /// Each man turned this much from the unit's facing (radians): a turning start turns the formation as its men turn themselves.
    pub figure_turn: f32,
    /// The weapon in hand (a fragment of the unit's table; empty: its default).
    pub weapon: String,
    /// The mounts' own run (from `mount_start`); empty: the mounts follow their riders.
    pub mount_run: Vec<RunClip>,
    pub mount_start: f64,
    /// The rows playing runs of their own lanes now; a row not listed plays the unit's.
    pub rows: Vec<RowState>,
    /// The kinds of its command group's men on a run or a weapon of their own now; the others do as the unit.
    pub command: Vec<CommandState>,
    /// The sections over before what it plays now, each from its start: the blood they drew stays on the men.
    pub past: Vec<(f64, RunClip)>,
    /// How bloodied at least and how charred its men are, 0 to 1 (0 where the clip has gore or burning off).
    pub blood: f32,
    pub burn: f32,
}

/// A row of a unit playing its own lane's run.
#[derive(Clone, Debug, PartialEq)]
pub struct RowState {
    /// 0: the front row.
    pub row: u32,
    pub slot: String,
    pub slot_start: f64,
    pub run: Vec<RunClip>,
    /// As [`UnitState::past`], of its lane.
    pub past: Vec<(f64, RunClip)>,
}

/// A kind of a unit's command group on its own lanes.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandState {
    pub kind: crate::scene::CommandKind,
    /// Its own run, from `slot_start`; empty: the unit's.
    pub run: Vec<RunClip>,
    pub slot_start: f64,
    /// Its own weapon (empty: its default); none: the unit's.
    pub weapon: Option<String>,
    /// As [`UnitState::past`], of its lane.
    pub past: Vec<(f64, RunClip)>,
}

/// A lane's sections started before `before`, each from its start.
fn past_sections(lane: &[crate::scene::ActionKey], before: f64, end: f64) -> Vec<(f64, RunClip)> {
    let mut sorted: Vec<_> = lane.iter().filter(|a| a.t < before - 1e-6).cloned().collect();
    sorted.sort_by(|a, b| a.t.total_cmp(&b.t));
    let ends = section_ends(&sorted, before.min(end));
    sorted.iter().zip(ends).map(|(a, end)| (a.t, run_clip(a, end - a.t))).collect()
}

/// A lane's run at `t` (its sections sorted by start): the run's start, the section playing and the run.
fn lane_run(lane: &[crate::scene::ActionKey], t: f64, end: f64) -> Option<(f64, String, Vec<RunClip>)> {
    let mut sorted = lane.to_vec();
    sorted.sort_by(|a, b| a.t.total_cmp(&b.t));
    let (start, run) = action_run(&sorted, t, end)?;
    let slot = sorted.iter().rev().find(|k| k.t <= t).map_or_else(String::new, |k| k.slot.clone());
    Some((start, slot, run))
}

/// A section in its run: its animation, how long it plays (to its end, or to the next section's start where they overlap), where
/// it goes, and how (looped, from how far in, how fast).
#[derive(Clone, Debug, PartialEq)]
pub struct RunClip {
    pub slot: String,
    pub length: f64,
    pub place: Option<[f32; 3]>,
    pub looped: bool,
    pub offset: f32,
    pub rate: f32,
    /// Its root held on the ground: the unit's place follows the clip (a path's transition).
    pub locked: bool,
}

/// Where each section (sorted by start) stops playing: its end, or the next one's start where they overlap; never past `end`.
pub fn section_ends(actions: &[crate::scene::ActionKey], end: f64) -> Vec<f64> {
    (0..actions.len())
        .map(|i| {
            let own = actions[i].end().min(end);
            actions.get(i + 1).map_or(own, |n| own.min(n.t)).max(actions[i].t)
        })
        .collect()
}

/// The run of sections `t` is in: its start and clips (the sections that meet or overlap it, before and after); none in a gap, where
/// the unit's movement animates it.
pub fn action_run(actions: &[crate::scene::ActionKey], t: f64, end: f64) -> Option<(f64, Vec<RunClip>)> {
    const MEET: f64 = 1e-3;
    let ends = section_ends(actions, end);
    let now = (0..actions.len()).rev().find(|&i| actions[i].t <= t && t < ends[i].max(actions[i].t + MEET))?;
    // A section that meets the next one's start continues the run.
    let mut first = now;
    while first > 0 && ends[first - 1] + MEET >= actions[first].t {
        first -= 1;
    }
    let mut last = now;
    while last + 1 < actions.len() && ends[last] + MEET >= actions[last + 1].t {
        last += 1;
    }
    let run = (first..=last).map(|i| run_clip(&actions[i], (ends[i] - actions[i].t).max(MEET))).collect();
    Some((actions[first].t, run))
}

/// A section as it plays, for `length` seconds.
fn run_clip(a: &crate::scene::ActionKey, length: f64) -> RunClip {
    RunClip {
        slot: a.slot.clone(),
        length,
        place: a.place,
        looped: a.looped,
        offset: a.offset,
        rate: if a.rate > 0.0 { a.rate } else { 1.0 },
        locked: false,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveSound {
    pub event: String,
    pub started: f64,
    pub position: Option<[f32; 3]>,
    pub volume: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveMusic {
    pub event: String,
    pub started: f64,
    /// The fades' gain at the time, 0 to 1.
    pub gain: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DofState {
    pub focus_distance: f32,
    pub focal_length: f32,
    pub blur_size: f32,
}

/// The weather: environment `from`, blending towards `to` by `blend` (0 to 1).
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherState {
    pub from: String,
    pub to: String,
    pub blend: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VfxState {
    pub vfx: String,
    /// Seconds since it started.
    pub age: f64,
    pub position: [f32; 3],
    pub rotation_y: f32,
    pub scale: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneFrame {
    pub t: f64,
    /// The live camera's view (the Camera Cuts' camera at `t`).
    pub camera: Option<CameraState>,
    /// The live camera's track, and every camera's view at `t` (by track id, in the clip's order).
    pub live_camera: Option<u32>,
    pub cameras: Vec<(u32, CameraState)>,
    pub units: Vec<UnitState>,
    /// Sound events started so far (the player decides whether they are still heard).
    pub sounds: Vec<ActiveSound>,
    pub music: Vec<ActiveMusic>,
    /// The subtitle's text id.
    pub subtitle: Option<String>,
    pub fade: f32,
    pub letterbox: f32,
    pub dof: Option<DofState>,
    pub weather: Option<WeatherState>,
    pub vfx: Vec<VfxState>,
    /// Blood and cut limbs show; men burn (the clip's switches, [`Clip::gore`] and [`Clip::burning`]).
    pub gore: bool,
    pub burning: bool,
}

/// The clip's scene at `t` seconds (clamped to the clip).
pub fn evaluate(project: &Project, clip: &Clip, speeds: &SpeedTable, t: f64) -> SceneFrame {
    let t = t.clamp(0.0, clip.length.max(0.0));
    let mut f = SceneFrame { t, gore: clip.gore, burning: clip.burning, ..SceneFrame::default() };
    let mut animated = vec![];
    let mut rigs: Vec<(u32, &CameraRig)> = vec![];
    for track in clip.tracks.iter().filter(|tr| !tr.muted) {
        match &track.content {
            // After the units: a camera may look at one.
            TrackContent::Camera(rig) => rigs.push((track.id, rig)),
            TrackContent::Cuts { .. } => {}
            TrackContent::Unit { unit, path, actions, men, visible, mount, weapon, mount_actions, rows, command_lanes, blood, burn } => {
                let Some(su) = project.unit(*unit) else { continue };
                // Dismounted: the men's own speeds and transitions, on foot (else the unit's: its mount's).
                let dismounted = mount.iter().rev().find(|k| k.t <= t).is_some_and(|k| !k.mounted);
                let own = |key: &str| if dismounted { format!("{key}{}", crate::scene::DISMOUNTED) } else { key.to_owned() };
                let sp = speeds.get(&own(&su.unit)).or_else(|| speeds.get(&su.unit)).copied().unwrap_or_default();
                let mut state = unit_on_path(su.id, su.start, su.facing, path, sp, t);
                let mut playing_from = t;
                // The run of sections it is in: played as one sequence from its first section's start.
                if let Some((start, run)) = action_run(actions, t, clip.length) {
                    state.slot = actions.iter().rev().find(|k| k.t <= t).map_or_else(String::new, |k| k.slot.clone());
                    state.slot_start = start;
                    state.slot_distance = 0.0;
                    state.run = run;
                    playing_from = start;
                } else if let Some(r) = path_run(path, su.facing, sp, speeds, &own(&su.slots_key()), clip.length, t) {
                    // Its path with the start, stop and gait-change animations.
                    (state.position, state.facing, state.speed) = (r.position, r.facing, r.speed);
                    state.figure_turn = r.figure_turn;
                    state.slot = r.slot.into();
                    (state.slot_start, state.slot_distance) = (r.start, 0.0);
                    state.run = r.clips;
                    state.path_run = true;
                }
                if clip.gore {
                    state.past = past_sections(actions, playing_from, clip.length);
                    state.blood = keyed(blood, t).unwrap_or(0.0).clamp(0.0, 1.0);
                }
                if clip.burning {
                    state.burn = keyed(burn, t).unwrap_or(0.0).clamp(0.0, 1.0);
                }
                state.men = men.iter().rev().find(|k| k.t <= t).map_or(su.men, |k| k.men);
                state.visible = visible.iter().rev().find(|k| k.t <= t).is_none_or(|k| k.visible);
                state.dismounted = dismounted;
                state.weapon = weapon.iter().rev().find(|k| k.t <= t).map_or_else(String::new, |k| k.weapon.clone());
                if !dismounted && let Some((start, _, run)) = lane_run(mount_actions, t, clip.length) {
                    (state.mount_start, state.mount_run) = (start, run);
                }
                state.rows = rows
                    .iter()
                    .enumerate()
                    .filter_map(|(r, lane)| {
                        let (slot_start, slot, run) = lane_run(lane, t, clip.length)?;
                        let past = if clip.gore { past_sections(lane, slot_start, clip.length) } else { vec![] };
                        Some(RowState { row: r as u32, slot, slot_start, run, past })
                    })
                    .collect();
                state.command = command_lanes
                    .iter()
                    .filter_map(|lane| {
                        let (slot_start, _, run) = lane_run(&lane.actions, t, clip.length).unwrap_or_default();
                        let weapon = lane.weapon.iter().rev().find(|k| k.t <= t).map(|k| k.weapon.clone());
                        let past =
                            if clip.gore && !run.is_empty() { past_sections(&lane.actions, slot_start, clip.length) } else { vec![] };
                        let own = !run.is_empty() || weapon.is_some();
                        own.then_some(CommandState { kind: lane.kind, run, slot_start, weapon, past })
                    })
                    .collect();
                animated.push(su.id);
                f.units.push(state);
            }
            TrackContent::Sound { events } => {
                for e in events.iter().filter(|e| e.t <= t) {
                    f.sounds.push(ActiveSound { event: e.event.clone(), started: e.t, position: e.position, volume: e.volume });
                }
            }
            TrackContent::Music { cues } => {
                for c in cues.iter().filter(|c| c.t <= t) {
                    let stop = c.stop.unwrap_or(clip.length);
                    if t >= stop {
                        continue;
                    }
                    let fade_in = if c.fade_in > 0.0 { ((t - c.t) / c.fade_in as f64).clamp(0.0, 1.0) } else { 1.0 };
                    let fade_out = if c.fade_out > 0.0 { ((stop - t) / c.fade_out as f64).clamp(0.0, 1.0) } else { 1.0 };
                    f.music.push(ActiveMusic { event: c.event.clone(), started: c.t, gain: (fade_in * fade_out) as f32 });
                }
            }
            TrackContent::Subtitles { lines } => {
                if let Some(l) = lines.iter().rev().find(|l| l.t <= t && t < l.end) {
                    f.subtitle = Some(l.text.clone());
                }
            }
            TrackContent::Vfx { instances } => {
                for v in instances.iter().filter(|v| v.start <= t && t < v.end) {
                    f.vfx.push(VfxState {
                        vfx: v.vfx.clone(),
                        age: t - v.start,
                        position: v.position,
                        rotation_y: v.rotation_y,
                        scale: v.scale,
                    });
                }
            }
            TrackContent::Fade { keys } => f.fade = keyed(keys, t).unwrap_or(0.0),
            TrackContent::Letterbox { keys } => f.letterbox = keyed(keys, t).unwrap_or(0.0),
            TrackContent::DepthOfField { keys } => {
                let times: Vec<f64> = keys.iter().map(|k| k.t).collect();
                if let Some((i, j, u)) = around(&times, t) {
                    let (a, b, m) = (&keys[i], &keys[j], keys[i].interp);
                    f.dof = Some(DofState {
                        focus_distance: scalar(a.focus_distance, b.focus_distance, u, m),
                        focal_length: scalar(a.focal_length, b.focal_length, u, m),
                        blur_size: scalar(a.blur_size, b.blur_size, u, m),
                    });
                }
            }
            TrackContent::Weather { keys } => {
                let times: Vec<f64> = keys.iter().map(|k| k.t).collect();
                if let Some((i, j, u)) = around(&times, t) {
                    let w = match keys[i].interp {
                        Interp::Step => 0.0,
                        Interp::Linear => u,
                        Interp::Smooth => smoothstep(u),
                    };
                    f.weather = Some(WeatherState { from: keys[i].environment.clone(), to: keys[j].environment.clone(), blend: w as f32 });
                }
            }
        }
    }
    // Units without a track stand where the battle starts them.
    for su in project.units.iter().filter(|u| !animated.contains(&u.id)) {
        f.units.push(UnitState {
            unit: su.id,
            position: su.start,
            facing: su.facing,
            speed: 0.0,
            slot: "STAND".into(),
            slot_start: 0.0,
            slot_distance: 0.0,
            men: su.men,
            visible: true,
            dismounted: false,
            run: vec![],
            path_run: false,
            figure_turn: 0.0,
            weapon: String::new(),
            mount_run: vec![],
            mount_start: 0.0,
            rows: vec![],
            command: vec![],
            past: vec![],
            blood: 0.0,
            burn: 0.0,
        });
    }
    f.units.sort_by_key(|u| u.unit);
    for &(id, rig) in &rigs {
        if let Some(c) = rig.view_at(t, look_at_point(rig, &f.units)) {
            f.cameras.push((id, c));
        }
    }
    f.live_camera = live_camera(clip, t).filter(|id| f.cameras.iter().any(|(c, _)| c == id));
    f.camera = f.live_camera.and_then(|id| f.cameras.iter().find(|(c, _)| *c == id)).map(|(_, c)| c.clone());
    // The live camera's depth of field, when it has one keyed (a scene's old Depth of field track gave it otherwise).
    if let Some(d) = f.live_camera.and_then(|id| camera_dof(clip, id, t)) {
        f.dof = Some(d);
    }
    f
}

/// Where a camera's look-at unit is (chest high over its middle) among the evaluated units; none without one.
pub fn look_at_point(rig: &CameraRig, units: &[UnitState]) -> Option<[f32; 3]> {
    let Some(LookAt::Unit(id)) = rig.look_at else { return None };
    units.iter().find(|u| u.unit == id).map(|u| [u.position[0], LOOK_AT_HEIGHT, u.position[1]])
}

/// A camera's view at `t` (none without a place keyed); a look-at unit is not resolved here (see [`evaluate`]).
pub fn camera_at(rig: &CameraRig, t: f64) -> Option<CameraState> {
    rig.view_at(t, None)
}

/// The cameras of a clip that can be live: its Camera tracks that are on and have a place keyed, in order.
pub fn clip_cameras(clip: &Clip) -> Vec<u32> {
    clip.tracks
        .iter()
        .filter(|tr| !tr.muted && matches!(&tr.content, TrackContent::Camera(rig) if !rig.is_empty()))
        .map(|tr| tr.id)
        .collect()
}

/// The clip's cuts (its Camera Cuts track's, on), by time; only cuts to cameras that can be live.
pub fn clip_cuts(clip: &Clip) -> Vec<crate::scene::CutKey> {
    let cams = clip_cameras(clip);
    let mut cuts: Vec<crate::scene::CutKey> = clip
        .tracks
        .iter()
        .filter(|tr| !tr.muted)
        .find_map(|tr| match &tr.content {
            TrackContent::Cuts { cuts } => Some(cuts.clone()),
            _ => None,
        })
        .unwrap_or_default();
    cuts.retain(|c| cams.contains(&c.camera));
    cuts.sort_by(|a, b| a.t.total_cmp(&b.t));
    cuts
}

/// A camera's own depth of field at `t`, live or not: none without one keyed.
pub fn camera_dof(clip: &Clip, camera: u32, t: f64) -> Option<DofState> {
    clip.tracks.iter().find(|tr| tr.id == camera).and_then(|tr| match &tr.content {
        TrackContent::Camera(rig) => rig.dof_at(t),
        _ => None,
    })
}

/// The live camera at `t`: the last cut's at or before it (before the first cut, the first cut's), else the first camera.
pub fn live_camera(clip: &Clip, t: f64) -> Option<u32> {
    let cuts = clip_cuts(clip);
    if let Some(first) = cuts.first() {
        return Some(cuts.iter().rev().find(|c| c.t <= t + 1e-9).unwrap_or(first).camera);
    }
    clip_cameras(clip).first().copied()
}

/// The clip's shots: (from, to, camera) spans where one camera is live, in order, covering the clip.
pub fn shots(clip: &Clip) -> Vec<(f64, f64, u32)> {
    let cuts = clip_cuts(clip);
    let end = clip.length.max(0.0);
    if cuts.is_empty() {
        return clip_cameras(clip).first().map(|&c| vec![(0.0, end, c)]).unwrap_or_default();
    }
    let mut out: Vec<(f64, f64, u32)> = vec![];
    for (k, c) in cuts.iter().enumerate() {
        let from = if k == 0 { 0.0 } else { c.t.clamp(0.0, end) };
        let to = cuts.get(k + 1).map_or(end, |n| n.t.clamp(0.0, end));
        if to <= from + 1e-9 {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.2 == c.camera => last.1 = to,
            _ => out.push((from, to, c.camera)),
        }
    }
    out
}

/// A value's keys at `t`; none without any.
fn keyed(keys: &[crate::scene::ScalarKey], t: f64) -> Option<f32> {
    scalar_track(keys.iter().map(|k| (k.t, k.value, k.interp)), t)
}

fn scalar_track(keys: impl Iterator<Item = (f64, f32, Interp)>, t: f64) -> Option<f32> {
    let keys: Vec<(f64, f32, Interp)> = keys.collect();
    let times: Vec<f64> = keys.iter().map(|k| k.0).collect();
    let (i, j, u) = around(&times, t)?;
    Some(scalar(keys[i].1, keys[j].1, u, keys[i].2))
}

/// Samples per path segment for its length and direction.
pub(crate) const SAMPLES: usize = 16;
/// Slower than this, a unit stands.
pub(crate) const STANDING: f32 = 0.05;

struct Segment {
    t0: f64,
    t1: f64,
    length: f32,
    gait: Option<&'static str>,
}

fn gait_slot(g: Gait) -> &'static str {
    match g {
        Gait::Walk => "WALK",
        Gait::Run => "RUN",
        Gait::Charge => "CHARGE",
    }
}

/// The slot a speed asks for: walking up to 15 % over the walk speed, running up to 10 % over the run speed, then charging.
pub fn slot_for_speed(speed: f32, sp: Speeds) -> &'static str {
    if speed < STANDING {
        "STAND"
    } else if speed <= sp.walk * 1.15 {
        "WALK"
    } else if speed <= sp.run * 1.1 {
        "RUN"
    } else {
        "CHARGE"
    }
}

fn path_point(path: &[PathKey], times: &[f64], i: usize, j: usize, u: f64) -> [f32; 2] {
    let points: Vec<[f32; 2]> = path.iter().map(|k| k.position).collect();
    point(&points, times, i, j, u, path[i].interp)
}

/// Where a unit is on its path at `t`, its facing, speed and the gait's slot (with when it started and the ground covered since).
fn unit_on_path(id: u32, start: [f32; 2], start_facing: f32, path: &[PathKey], sp: Speeds, t: f64) -> UnitState {
    let mut state = UnitState {
        unit: id,
        position: start,
        facing: start_facing,
        speed: 0.0,
        slot: "STAND".into(),
        slot_start: 0.0,
        slot_distance: 0.0,
        men: 0,
        visible: true,
        dismounted: false,
        run: vec![],
        path_run: false,
        figure_turn: 0.0,
        weapon: String::new(),
        mount_run: vec![],
        mount_start: 0.0,
        rows: vec![],
        command: vec![],
        past: vec![],
        blood: 0.0,
        burn: 0.0,
    };
    if path.is_empty() {
        return state;
    }
    let times: Vec<f64> = path.iter().map(|k| k.t).collect();
    let (i, j, u) = around(&times, t).expect("not empty");
    state.position = path_point(path, &times, i, j, u);

    // Every segment's length (sampled) and gait, to find the slot's start and the ground covered in it.
    let mut segments = Vec::with_capacity(path.len().saturating_sub(1));
    for a in 0..path.len().saturating_sub(1) {
        let mut length = 0.0f32;
        let mut prev = path_point(path, &times, a, a + 1, 0.0);
        for s in 1..=SAMPLES {
            let p = path_point(path, &times, a, a + 1, s as f64 / SAMPLES as f64);
            length += ((p[0] - prev[0]).powi(2) + (p[1] - prev[1]).powi(2)).sqrt();
            prev = p;
        }
        let gait = path[a].gait.map(gait_slot);
        segments.push(Segment { t0: times[a], t1: times[a + 1], length, gait });
    }
    let slot_of = |s: &Segment| -> &'static str {
        let speed = if s.t1 > s.t0 { s.length / (s.t1 - s.t0) as f32 } else { 0.0 };
        if speed < STANDING { "STAND" } else { s.gait.unwrap_or_else(|| slot_for_speed(speed, sp)) }
    };

    // Facing: along the motion now, else where the last motion before now ended, else the start's.
    let dir_at = |a: usize, uu: f64| -> Option<f32> {
        let p0 = path_point(path, &times, a, a + 1, (uu - 0.01).max(0.0));
        let p1 = path_point(path, &times, a, a + 1, (uu + 0.01).min(1.0));
        let (dx, dz) = (p1[0] - p0[0], p1[1] - p0[1]);
        if dx * dx + dz * dz > 1e-8 { Some(dx.atan2(dz)) } else { None }
    };
    let moving_now = i != j && segments.get(i).is_some_and(|s| slot_of(s) != "STAND");
    if moving_now {
        let s = &segments[i];
        state.speed = s.length / (s.t1 - s.t0).max(1e-9) as f32;
        if let Some(f) = dir_at(i, u) {
            state.facing = f;
        }
    } else {
        let last = if i == j { i.min(segments.len()) } else { i };
        if let Some(a) = (0..last).rev().find(|&a| slot_of(&segments[a]) != "STAND")
            && let Some(f) = dir_at(a, 1.0)
        {
            state.facing = f;
        }
    }

    // The slot and its run: back over the segments with the same slot.
    if moving_now {
        let slot = slot_of(&segments[i]);
        let mut first = i;
        while first > 0 && slot_of(&segments[first - 1]) == slot && segments[first - 1].t1 == segments[first].t0 {
            first -= 1;
        }
        let mut covered: f32 = segments[first..i].iter().map(|s| s.length).sum();
        // Within the current segment: the ground up to u (sampled).
        let mut prev = path_point(path, &times, i, j, 0.0);
        let steps = ((u * SAMPLES as f64).ceil() as usize).max(1);
        for s in 1..=steps {
            let p = path_point(path, &times, i, j, u * s as f64 / steps as f64);
            covered += ((p[0] - prev[0]).powi(2) + (p[1] - prev[1]).powi(2)).sqrt();
            prev = p;
        }
        state.slot = slot.into();
        state.slot_start = segments[first].t0;
        state.slot_distance = covered;
    } else {
        // Standing since the last moving segment ended (or the start).
        let last = if i == j { i.min(segments.len()) } else { i };
        state.slot_start = (0..last).rev().find(|&a| slot_of(&segments[a]) != "STAND").map_or(0.0, |a| segments[a].t1);
    }
    state
}

/// The clip as a historical battle would play it (docs/plans/cinematic.md, "Battle gap"): what `battle_export` writes, run the way
/// the engine runs it, roughly. A unit is teleported to its first path key, then each later key is an order given when its segment
/// starts: the unit goes there in a straight line at its own walk or run speed (the export's choice) until it arrives or a newer
/// order comes, so it can be late or early against its keys; a Hold segment teleports at its end. Animation slots other than a
/// taunt, VFX, keyed weather, blood and burning are movie only: dropped (the battle has its own of the last two).
/// Men can only be fewer. The camera, sounds, music, subtitles, fades and depth of field are as keyed.
pub fn evaluate_battle(project: &Project, clip: &Clip, speeds: &SpeedTable, t: f64) -> SceneFrame {
    let mut f = evaluate(project, clip, speeds, t);
    f.vfx.clear();
    f.weather = None;
    (f.gore, f.burning) = (false, false);
    for track in clip.tracks.iter().filter(|tr| !tr.muted) {
        let TrackContent::Unit { unit, path, actions, men, .. } = &track.content else { continue };
        let Some(su) = project.unit(*unit) else { continue };
        let Some(state) = f.units.iter_mut().find(|s| s.unit == *unit) else { continue };
        let sp = speeds.get(&su.unit).copied().unwrap_or_default();
        let ordered = ordered_move(su.start, su.facing, path, sp, t.max(0.0));
        (state.blood, state.burn) = (0.0, 0.0);
        state.past.clear();
        // The engine moves it: its own transitions, not the preview's.
        if state.path_run {
            state.run.clear();
            state.path_run = false;
            state.figure_turn = 0.0;
        }
        state.position = ordered.position;
        state.facing = ordered.facing;
        state.speed = ordered.speed;
        state.slot = ordered.slot.into();
        state.slot_start = ordered.since;
        state.slot_distance = ordered.covered;
        if let Some(k) = actions.iter().rev().find(|k| k.t <= t)
            && crate::scene::slot_family(&k.slot) == "TAUNT"
        {
            state.slot = "TAUNT".into();
            state.slot_start = k.t;
            state.slot_distance = 0.0;
        }
        let mut alive = su.men;
        for m in men.iter().filter(|m| m.t <= t) {
            alive = alive.min(m.men);
        }
        state.men = alive;
    }
    f
}

struct Ordered {
    position: [f32; 2],
    facing: f32,
    speed: f32,
    slot: &'static str,
    since: f64,
    covered: f32,
}

/// A unit under orders: teleported to the first key, then sent to each next key when its segment starts (straight, at its gait's
/// speed), stopping where it gets to.
fn ordered_move(start: [f32; 2], start_facing: f32, path: &[PathKey], sp: Speeds, t: f64) -> Ordered {
    let mut o = Ordered { position: start, facing: start_facing, speed: 0.0, slot: "STAND", since: 0.0, covered: 0.0 };
    let Some(first) = path.first() else { return o };
    o.position = first.position;
    // Orders: (when, where to, speed; 0 = teleport at that time).
    let mut orders: Vec<(f64, [f32; 2], f32, &'static str)> = vec![];
    for w in path.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if a.interp == Interp::Step || b.t <= a.t {
            orders.push((b.t, b.position, 0.0, "STAND"));
            continue;
        }
        let dist = ((b.position[0] - a.position[0]).powi(2) + (b.position[1] - a.position[1]).powi(2)).sqrt();
        if dist < 0.01 {
            continue;
        }
        let keyed = dist / (b.t - a.t) as f32;
        let run = matches!(a.gait, Some(Gait::Run | Gait::Charge)) || (a.gait.is_none() && slot_for_speed(keyed, sp) != "WALK");
        let (v, slot) = if run { (sp.run, "RUN") } else { (sp.walk, "WALK") };
        orders.push((a.t, b.position, v.max(0.1), slot));
    }
    orders.sort_by(|a, b| a.0.total_cmp(&b.0));
    // From each order to the next (or to t), move towards its target.
    for (i, &(when, target, v, slot)) in orders.iter().enumerate() {
        if when > t {
            break;
        }
        if v == 0.0 {
            o.position = target;
            (o.speed, o.slot, o.since, o.covered) = (0.0, "STAND", when, 0.0);
            continue;
        }
        let until = orders.get(i + 1).map_or(t, |n| n.0.min(t));
        let (dx, dz) = (target[0] - o.position[0], target[1] - o.position[1]);
        let left = (dx * dx + dz * dz).sqrt();
        if left < 1e-4 {
            continue;
        }
        o.facing = dx.atan2(dz);
        let step = (v as f64 * (until - when)) as f32;
        if step >= left {
            // Arrived on the way: standing since then.
            o.position = target;
            let arrived = when + (left / v) as f64;
            (o.speed, o.slot, o.since, o.covered) = (0.0, "STAND", arrived, 0.0);
        } else {
            o.position = [o.position[0] + dx / left * step, o.position[1] + dz / left * step];
            if o.slot != slot {
                (o.since, o.covered) = (when, 0.0);
            }
            (o.speed, o.slot) = (v, slot);
            o.covered += step;
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{AUTO_SLOT, CameraKey, SceneUnit, Track};

    fn project_with_unit() -> (Project, u32) {
        let mut p = Project::new("Test", "attila");
        let id = p.new_id();
        p.units.push(SceneUnit {
            id,
            name: "Cohors".into(),
            unit: "att_rom_cohors".into(),
            army: 0,
            start: [0.0, 0.0],
            facing: 0.0,
            width: 20.0,
            men: 120,
            seed: 7,
            general: false,
            command: true,
            command_hidden: vec![],
            character: String::new(),
        });
        (p, id)
    }

    #[test]
    fn a_command_groups_lanes_go_their_own_way() {
        use crate::scene::{ActionKey, CommandKind, CommandLane, WeaponKey};
        let (mut p, id) = project_with_unit();
        let mut content = TrackContent::unit(id, vec![], vec![ActionKey::new(0.0, "STAND", 9.0)]);
        let TrackContent::Unit { command_lanes, weapon, .. } = &mut content else { unreachable!() };
        weapon.push(WeaponKey { t: 0.0, weapon: "sword".into() });
        let key = |t: f64, w: &str| WeaponKey { t, weapon: w.into() };
        *command_lanes = vec![
            // Out of order, as a key added before another is.
            CommandLane {
                kind: CommandKind::Officer,
                actions: vec![ActionKey::new(2.0, "TAUNT", 2.0)],
                weapon: vec![key(5.0, ""), key(1.0, "axe")],
            },
            CommandLane::new(CommandKind::StandardBearer),
        ];
        let mut clip = two_cameras(vec![]);
        clip.tracks = vec![Track { id: 5, name: "u".into(), muted: false, content }];
        p.clips = vec![clip];
        let p = Project::from_json(&p.to_json()).unwrap();
        let at = |t: f64| evaluate(&p, &p.clips[0], &SpeedTable::default(), t).units[0].clone();
        assert!(at(0.5).command.is_empty(), "as the unit until their first key; a lane with none always");
        let of = |t: f64| {
            let s = at(t);
            assert_eq!((s.command.len(), s.command[0].kind, s.weapon.as_str()), (1, CommandKind::Officer, "sword"));
            (s.command[0].weapon.clone().unwrap(), s.command[0].run.first().map(|c| c.slot.clone()), s.command[0].slot_start)
        };
        assert_eq!(of(1.5), ("axe".into(), None, 0.0));
        assert_eq!(of(3.0), ("axe".into(), Some("TAUNT".into()), 2.0));
        assert_eq!(of(8.0), (String::new(), None, 0.0));
        // A project without them is written as before.
        let (mut plain, id) = project_with_unit();
        plain.clips = vec![two_cameras(vec![])];
        plain.clips[0].tracks.push(Track { id: 5, name: "u".into(), muted: false, content: TrackContent::unit(id, vec![], vec![]) });
        assert!(!plain.to_json().contains("command_lanes"));
    }

    /// A clip of two cameras (ids 1 and 2, each still at its own place) and cuts.
    fn two_cameras(cuts: Vec<crate::scene::CutKey>) -> Clip {
        let cam = |id: u32, x: f32| Track {
            id,
            name: format!("Camera {id}"),
            muted: false,
            content: TrackContent::Camera(CameraRig::from_keys(vec![CameraKey {
                t: 0.0,
                position: [x, 10.0, 0.0],
                target: [x, 0.0, 10.0],
                fov: 35.0,
                interp: Interp::Smooth,
            }])),
        };
        let mut tracks = vec![cam(1, 0.0), cam(2, 100.0)];
        if !cuts.is_empty() {
            tracks.push(Track { id: 3, name: "Camera Cuts".into(), muted: false, content: TrackContent::Cuts { cuts } });
        }
        Clip { id: 9, name: "c".into(), length: 10.0, fps: 30, tracks, skippable: true, motion_blur: false, gore: true, burning: true }
    }

    #[test]
    fn a_run_of_keys_plays_as_one() {
        use crate::scene::ActionKey;
        let k = |t: f64, slot: &str| ActionKey::new(t, slot, 0.0);
        let format_one = vec![k(1.0, "COMBAT_READY"), k(2.0, "file:a.anim"), k(2.8, "file:b.anim"), k(4.0, AUTO_SLOT), k(5.0, "TAUNT")];
        // Format 1's keys: each to the next, the AUTO a gap.
        let mut p = Project::new("t", "attila");
        let clip = p.clips[0].id;
        p.clip_mut(clip).unwrap().tracks.push(Track {
            id: 77,
            name: "u".into(),
            muted: false,
            content: TrackContent::unit(1, vec![], format_one),
        });
        p.normalize();
        let TrackContent::Unit { actions: keys, .. } = p.clip(clip).unwrap().tracks[1].content.clone() else { unreachable!() };
        assert_eq!(keys.len(), 4, "the AUTO dropped");
        // Within the first run: from its first key, each clip to the next key, the last to the AUTO.
        let (start, run) = action_run(&keys, 2.5, 10.0).unwrap();
        assert_eq!(start, 1.0);
        assert_eq!(
            run.iter().map(|c| (c.slot.as_str(), (c.length * 10.0).round())).collect::<Vec<_>>(),
            [("COMBAT_READY", 10.0), ("file:a.anim", 8.0), ("file:b.anim", 12.0)]
        );
        // AUTO: none; the last run goes on to the clip's end.
        assert!(action_run(&keys, 4.5, 10.0).is_none());
        assert_eq!(action_run(&keys, 6.0, 10.0).unwrap().1[0].length, 5.0);
        assert!(action_run(&keys, 0.5, 10.0).is_none());
    }

    #[test]
    fn sections_play_their_length_and_then_the_movement() {
        use crate::scene::ActionKey;
        let mut a = ActionKey::new(1.0, "ATTACK_1", 1.5);
        a.looped = true;
        let b = ActionKey::new(2.5, "ATTACK_2", 1.0);
        let c = ActionKey::new(6.0, "TAUNT", 9.0);
        let keys = vec![a, b, c];
        // a meets b: one run of two.
        let (start, run) = action_run(&keys, 3.0, 10.0).unwrap();
        assert_eq!((start, run.len()), (1.0, 2));
        assert!(run[0].looped && !run[1].looped);
        // After b's end, a gap: the movement.
        assert!(action_run(&keys, 4.0, 10.0).is_none());
        // c stops at the clip's end.
        assert_eq!(action_run(&keys, 7.0, 10.0).unwrap().1[0].length, 4.0);
        // Overlapping: the first stops where the next starts.
        let keys = vec![ActionKey::new(0.0, "A", 3.0), ActionKey::new(1.0, "B", 1.0)];
        let (_, run) = action_run(&keys, 0.5, 10.0).unwrap();
        assert_eq!(run.iter().map(|c| c.length).collect::<Vec<_>>(), [1.0, 1.0]);
    }

    #[test]
    fn the_cuts_choose_the_live_camera() {
        use crate::scene::CutKey;
        let p = Project::new("Test", "attila");
        // No cuts: the first camera all along.
        let clip = two_cameras(vec![]);
        assert_eq!(evaluate(&p, &clip, &SpeedTable::new(), 5.0).live_camera, Some(1));
        assert_eq!(shots(&clip), [(0.0, 10.0, 1)]);
        // Cut to 2 at 4 s, back to 1 at 7 s; a cut to a camera that isn't there is left out.
        let clip = two_cameras(vec![
            CutKey { t: 7.0, camera: 1 },
            CutKey { t: 4.0, camera: 2 },
            CutKey { t: 8.0, camera: 99 },
            CutKey { t: 0.0, camera: 1 },
        ]);
        let f = evaluate(&p, &clip, &SpeedTable::new(), 5.0);
        assert_eq!(f.live_camera, Some(2));
        assert_eq!(f.camera.map(|c| c.position[0]), Some(100.0));
        assert_eq!(f.cameras.len(), 2);
        assert_eq!(evaluate(&p, &clip, &SpeedTable::new(), 3.9).live_camera, Some(1));
        assert_eq!(evaluate(&p, &clip, &SpeedTable::new(), 7.0).live_camera, Some(1));
        assert_eq!(shots(&clip), [(0.0, 4.0, 1), (4.0, 7.0, 2), (7.0, 10.0, 1)]);
        // Before the first cut: the first cut's camera.
        let clip = two_cameras(vec![CutKey { t: 2.0, camera: 2 }]);
        assert_eq!(evaluate(&p, &clip, &SpeedTable::new(), 1.0).live_camera, Some(2));
        assert_eq!(shots(&clip), [(0.0, 10.0, 2)]);
    }

    #[test]
    fn a_dismounted_unit_moves_at_its_mens_speeds() {
        let (mut p, unit) = project_with_unit();
        // 3 m/s: a horse's walk, a man's run.
        let path = vec![
            PathKey { t: 0.0, position: [0.0, 0.0], interp: Interp::Linear, gait: None, no_transition: true },
            PathKey { t: 10.0, position: [0.0, 30.0], interp: Interp::Linear, gait: None, no_transition: true },
        ];
        let mount = vec![crate::scene::MountKey { t: 5.0, mounted: false }];
        let clip_id = p.clips[0].id;
        let track = p.new_id();
        p.clip_mut(clip_id).unwrap().tracks.push(Track {
            id: track,
            name: "Equites".into(),
            muted: false,
            content: {
                let mut c = TrackContent::unit(unit, path, vec![]);
                if let TrackContent::Unit { mount: m, .. } = &mut c {
                    *m = mount;
                }
                c
            },
        });
        let clip = p.clip(clip_id).unwrap().clone();
        let mut speeds = SpeedTable::new();
        speeds.insert("att_rom_cohors".into(), Speeds { walk: 3.5, run: 8.0, charge: 12.0 });
        speeds.insert(format!("att_rom_cohors{}", crate::scene::DISMOUNTED), Speeds { walk: 1.5, run: 4.0, charge: 5.5 });
        let riding = evaluate(&p, &clip, &speeds, 2.0);
        assert!(!riding.units[0].dismounted);
        assert_eq!(riding.units[0].slot, "WALK");
        let on_foot = evaluate(&p, &clip, &speeds, 7.0);
        assert!(on_foot.units[0].dismounted);
        assert_eq!(on_foot.units[0].slot, "RUN");
    }

    #[test]
    fn walk_then_stand() {
        let (mut p, unit) = project_with_unit();
        let path = vec![
            PathKey { t: 1.0, position: [0.0, 0.0], interp: Interp::Linear, gait: None, no_transition: false },
            PathKey { t: 6.0, position: [0.0, 7.5], interp: Interp::Linear, gait: None, no_transition: false },
        ];
        let track = p.new_id();
        let clip_id = p.clips[0].id;
        p.clip_mut(clip_id).unwrap().tracks.push(Track {
            id: track,
            name: "Cohors".into(),
            muted: false,
            content: TrackContent::unit(unit, path, vec![]),
        });
        let clip = p.clip(clip_id).unwrap().clone();
        let speeds = SpeedTable::new();
        let f = evaluate(&p, &clip, &speeds, 3.5);
        let u = &f.units[0];
        assert_eq!(u.slot, "WALK");
        assert!((u.position[1] - 3.75).abs() < 1e-4);
        assert!((u.speed - 1.5).abs() < 1e-3);
        assert!((u.slot_distance - 3.75).abs() < 1e-2);
        assert_eq!(u.slot_start, 1.0);
        let f = evaluate(&p, &clip, &speeds, 8.0);
        assert_eq!(f.units[0].slot, "STAND");
        assert_eq!(f.units[0].slot_start, 6.0);
        assert_eq!(f.units[0].position, [0.0, 7.5]);
        // The same time twice gives the same frame.
        assert_eq!(evaluate(&p, &clip, &speeds, 4.2), evaluate(&p, &clip, &speeds, 4.2));
    }

    #[test]
    fn camera_keys() {
        let mut p = Project::new("Test", "attila");
        let clip_id = p.clips[0].id;
        if let TrackContent::Camera(rig) = &mut p.clip_mut(clip_id).unwrap().tracks[0].content {
            *rig = CameraRig::from_keys(vec![
                CameraKey { t: 0.0, position: [0.0, 10.0, 0.0], target: [0.0, 0.0, 10.0], fov: 35.0, interp: Interp::Linear },
                CameraKey { t: 2.0, position: [10.0, 10.0, 0.0], target: [10.0, 0.0, 10.0], fov: 45.0, interp: Interp::Linear },
            ]);
        }
        let clip = p.clip(clip_id).unwrap().clone();
        let c = evaluate(&p, &clip, &SpeedTable::new(), 1.0).camera.unwrap();
        assert_eq!(c.position, [5.0, 10.0, 0.0]);
        assert_eq!(c.fov, 40.0);
    }

    #[test]
    fn json_round_trip() {
        let (p, _) = project_with_unit();
        let text = p.to_json();
        assert_eq!(Project::from_json(&text).unwrap(), p);
    }

    #[test]
    fn battle_orders_drift_from_keys() {
        let (mut p, unit) = project_with_unit();
        let clip_id = p.clips[0].id;
        let track = p.new_id();
        // 10 m in 10 s: a 1 m/s walk keyed; the unit walks at 1.6 m/s in battle, so it arrives at 6.25 s and stands.
        let path = vec![
            PathKey { t: 0.0, position: [0.0, 0.0], interp: Interp::Linear, gait: None, no_transition: false },
            PathKey { t: 10.0, position: [0.0, 10.0], interp: Interp::Linear, gait: None, no_transition: false },
        ];
        p.clip_mut(clip_id).unwrap().tracks.push(Track {
            id: track,
            name: "u".into(),
            muted: false,
            content: TrackContent::unit(unit, path, vec![]),
        });
        let clip = p.clip(clip_id).unwrap().clone();
        let speeds = SpeedTable::new();
        let keyed = evaluate(&p, &clip, &speeds, 5.0);
        let battle = evaluate_battle(&p, &clip, &speeds, 5.0);
        assert!((keyed.units[0].position[1] - 5.0).abs() < 1e-3);
        assert!((battle.units[0].position[1] - 8.0).abs() < 1e-3, "{:?}", battle.units[0].position);
        assert_eq!(battle.units[0].slot, "WALK");
        let later = evaluate_battle(&p, &clip, &speeds, 8.0);
        assert_eq!(later.units[0].position, [0.0, 10.0]);
        assert_eq!(later.units[0].slot, "STAND");
        assert!((later.units[0].slot_start - 6.25).abs() < 1e-6);
    }

    #[test]
    fn blood_and_burning_are_keyed_for_movies_alone() {
        use crate::scene::{ActionKey, ScalarKey};
        let mut p = Project::new("t", "b");
        let unit = p.new_id();
        p.units.push(
            serde_json::from_value(serde_json::json!({"id": unit, "name": "a", "unit": "u", "army": 0, "start": [0, 0], "facing": 0,
            "width": 10, "men": 20, "seed": 1}))
            .unwrap(),
        );
        let mut content = TrackContent::unit(unit, vec![], vec![ActionKey::new(1.0, "HIT", 1.0), ActionKey::new(4.0, "DEATH", 2.0)]);
        if let TrackContent::Unit { blood, burn, .. } = &mut content {
            *blood =
                vec![ScalarKey { t: 0.0, value: 0.0, interp: Interp::Linear }, ScalarKey { t: 10.0, value: 1.0, interp: Interp::Linear }];
            *burn = vec![ScalarKey { t: 0.0, value: 0.3, interp: Interp::Step }];
        }
        let mut clip = two_cameras(vec![]);
        clip.tracks.push(Track { id: 7, name: "u".into(), muted: false, content });
        let at = |clip: &Clip, t: f64| evaluate(&p, clip, &SpeedTable::new(), t);
        let u = at(&clip, 5.0).units[0].clone();
        assert!((u.blood - 0.5).abs() < 1e-5 && (u.burn - 0.3).abs() < 1e-5);
        // The hit is over, the death plays.
        assert_eq!(u.past.iter().map(|(t, c)| (*t, c.slot.as_str(), c.length)).collect::<Vec<_>>(), [(1.0, "HIT", 1.0)]);
        assert_eq!(at(&clip, 7.0).units[0].past.len(), 2);
        assert!(at(&clip, 1.5).units[0].past.is_empty());

        let battle = evaluate_battle(&p, &clip, &SpeedTable::new(), 5.0);
        assert!(!battle.gore && !battle.burning && battle.units[0].past.is_empty());
        assert_eq!((battle.units[0].blood, battle.units[0].burn), (0.0, 0.0));
        (clip.gore, clip.burning) = (false, false);
        let off = at(&clip, 5.0);
        assert_eq!((off.gore, off.units[0].blood, off.units[0].burn, off.units[0].past.len()), (false, 0.0, 0.0, 0));
        // Kept in the file only when off.
        assert!(serde_json::to_string(&clip).unwrap().contains("\"gore\":false"));
        clip.gore = true;
        assert!(!serde_json::to_string(&clip).unwrap().contains("gore"));
    }
}
