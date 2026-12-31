//! The Animation panel: what the soldiers play, and what happens during the clip the first soldier plays, on a timeline: sounds, how the hands are held, blows,
//! effects. A mark is dragged to its moment, and the soldier shown at it; a right click adds and removes; the selected one's values are at
//! the side. What is changed is kept when the mouse lets go: in the project, for the unit alone or for all that use the same files
//! ([`super::own_events`]).
//!
//! The files aren't the document's, but their changes are undone among its own: a command that only asks for them to be written.

use std::any::Any;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use wce_audio::anim_sounds::trigger_events;
use wce_audio::mix::Cue;
use wce_audio_format::triggers::Triggers;
use wce_editor::editor::Editor;
use wce_editor::gui::{self, v2};
use wce_editor::pickers::{Filters, Item, item_picker, item_picker_of};
use wce_editor::{icons, styled, theme};
use wce_editor_core::command::Command;
use wce_formats::anim_events::{EventKind, Field, Group, KINDS, Meaning, always, fields, kind, new_event};
use wce_formats::anim_meta::{Meta, MetaEntry, MetaField};
use wce_formats::xml_doc::XmlDoc;
use wce_import::events::{EventFiles, Events, Footsteps, decode, empty, encode, insert, paths, speed, steps, with_steps};

use super::clips::{FILE, OWN, file_path, label};
use super::own_events::{Others, UNITS, UsesReader, Whose, both, new_files};
use super::{UNIT_TOOL_ID, UnitSettings, UnitTool, document, file_name};
use crate::speaker::{Score, Speaker};

pub(super) const TITLE: &str = "Animation";

/// The width of the button with what is played.
const ANIMATION: f32 = 170.0;

const NO_FILE: &str = "the animation names no file for this: change its events for this unit only";

/// Where the game's sounds of animations are listed.
const TRIGGERS: &str = "audio/sound_animation_triggers.csv";

/// If a pack has a file, whatever the project has.
fn packed(e: &Editor, path: &str) -> bool {
    e.vfs().is_some_and(|v| v.owners(path).iter().any(|&p| !v.packs()[p].path.is_dir()))
}

/// The width of the lanes' names, and of the values at the side.
const NAMES: f32 = 130.0;
const SIDE: f32 = 320.0;

/// Half a mark's width, and the space beside the first and last moment.
const MARK: f32 = 5.0;
const PAD: f32 = 10.0;

/// How far the mouse moves in a click, in pixels.
const CLICK: f32 = 3.0;

/// The sounds of the game's table, by row.
pub(super) struct Sounds {
    /// Named as they are read, with the table's names as their keys.
    items: Vec<Item>,

    /// Those that play something, for the picker.
    heard: Vec<Item>,

    /// What each plays in battle; else on the campaign map.
    events: Vec<String>,
    pub(super) footsteps: Footsteps,
}

/// `11_Footstep_Walk_1_L`: `Footstep Walk 1 L`.
fn spoken(name: &str) -> String {
    name.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches('_').replace('_', " ")
}

impl Sounds {
    fn read(e: &Editor) -> Option<Self> {
        let table = Triggers::read(&e.vfs()?.read(TRIGGERS).ok()?).ok()?;
        let all: Vec<_> = (0..table.rows.len()).map(|row| trigger_events(&table, row)).collect();
        Some(Self {
            footsteps: Footsteps::of(all.iter().map(|(name, ..)| name.as_str())),
            items: all.iter().map(|(name, ..)| Item { key: name.clone(), name: spoken(name) }).collect(),
            heard: all
                .iter()
                .filter(|(_, b, c)| !b.is_empty() || !c.is_empty())
                .map(|(n, ..)| Item { key: n.clone(), name: spoken(n) })
                .collect(),
            events: all.into_iter().map(|(_, battle, campaign)| if battle.is_empty() { campaign } else { battle }).collect(),
        })
    }
}

/// Names of the game's files for the pickers.
#[derive(Default)]
struct Lists {
    effects: Vec<Item>,
    clips: Vec<Item>,
    models: Vec<Item>,
}

/// If an event of a kind is nothing without a file of the game.
fn needs_file(id: &str) -> bool {
    kind(id).is_some_and(|k| fields(id, k.version).first().is_some_and(|f| matches!(f.meaning, Meaning::Effect | Meaning::Model)))
}

impl Lists {
    /// What a new event of a kind has until another is picked.
    fn usual(&self, id: &str) -> Option<String> {
        let (items, name) = match id {
            "BLOOD" => (&self.effects, "blood"),
            "EFFECT" => (&self.effects, "action_vfx_fire_man"),
            // One that is held, not of a building.
            _ => (&self.models, "torch"),
        };
        let held = |i: &&Item| id == "BLOOD" || id == "EFFECT" || i.key.starts_with("variantmeshes/");
        items.iter().filter(held).find(|i| i.name.contains(name)).or(items.first()).map(|i| i.key.clone())
    }
}

/// The clip on the timeline.
struct Shown {
    /// Its file, and those a change of its events goes into; empty where there can be none.
    paths: [String; 3],

    /// Those its line of the animation table names now; empty where it names none.
    named: [String; 2],
    whose: Whose,

    /// Who else uses them, once it is known.
    others: Option<Others>,

    /// A change makes files of the unit's own (`paths`) and has the unit's lines name them.
    moves: bool,

    /// Of the unit's own files: those the game's line names in their place, if it plays this clip too. Outer `None`: not looked up yet.
    games: Option<Option<[String; 2]>>,

    /// As they are on the disk, and as they are now.
    files: EventFiles,
    saved: Events,
    events: Events,

    /// Files that don't read.
    damaged: bool,
    length: f32,
    fps: f32,
}

/// An event: in which of the two files, and where in it.
type At = (usize, usize);

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Whole,
    Start,
    End,
}

/// What the mouse holds: an event, from how far off its start; or the playhead.
#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Event(At, Part, f32),
    Time,
}

/// The files of a clip's events, by name and as they are on the disk.
#[derive(Clone)]
struct State {
    names: [String; 2],
    files: EventFiles,
}

/// A change of a clip's events.
#[derive(Clone)]
struct Change {
    clip: String,
    unit: String,
    whose: Whose,

    /// The unit's lines name other files after it; else what is in the files changes.
    moves: bool,
}

/// What an undo or redo asks to be written: only over what it was made of.
struct Ask {
    change: Change,
    from: State,
    to: State,
}

type Asks = Arc<Mutex<Vec<Ask>>>;

struct EventsCommand {
    name: String,
    change: Change,
    before: State,
    after: State,
    asks: Asks,
}

impl EventsCommand {
    fn ask(&self, from: &State, to: &State) {
        let ask = Ask { change: self.change.clone(), from: from.clone(), to: to.clone() };
        self.asks.lock().unwrap_or_else(PoisonError::into_inner).push(ask);
    }
}

impl Command<XmlDoc> for EventsCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, _: &mut XmlDoc) {
        self.ask(&self.before, &self.after);
    }

    fn revert(&mut self, _: &mut XmlDoc) {
        self.ask(&self.after, &self.before);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Default)]
pub(super) struct Timeline {
    sounds: Option<Arc<Sounds>>,
    lists: Option<Lists>,
    shown: Option<Shown>,

    /// The events of the clips he plays, by their files.
    known: BTreeMap<[String; 3], Events>,

    /// The clip the selected event is of.
    clip: String,
    selected: Option<At>,
    hold: Option<Hold>,

    /// The selected event is at another time: it goes to its place among the others when it is let go.
    moved: bool,

    /// What the change that isn't kept yet is called.
    doing: String,

    /// Only the clip on the timeline is played, over and over; how often it was.
    repeat: bool,
    rounds: u32,
    segment: usize,

    /// What undo and redo ask for, until the next frame.
    asks: Asks,
    filters: Filters,

    /// Which animations and units use which files.
    uses: UsesReader,

    /// The time the menu was opened at.
    menu_at: f32,
    pub(super) dock: gui::ImGuiID,
    speaker: Speaker,
}

fn at(events: &Events, (file, index): At) -> Option<&MetaEntry> {
    events[file].as_ref()?.entries.get(index)
}

fn at_mut(events: &mut Events, (file, index): At) -> Option<&mut MetaEntry> {
    events[file].as_mut()?.entries.get_mut(index)
}

/// All of a clip's events, the ones of the sounds' file last.
fn all(events: &Events) -> impl Iterator<Item = (At, &MetaEntry)> {
    let of = |k: usize| events[k].iter().flat_map(|m| &m.entries).enumerate().map(move |(i, e)| ((k, i), e));
    of(0).chain(of(1))
}

/// What an event is called on its mark: what it is set to, where that tells.
fn called(e: &MetaEntry, sounds: Option<&Sounds>) -> String {
    let name = kind(&e.kind).map_or(e.kind.as_str(), |k| k.name);
    let first = fields(&e.kind, e.version.unwrap_or_default()).first().copied();
    let value = match (first.map(|f| f.meaning), e.fields.first()) {
        (Some(Meaning::Sound), Some(MetaField::U32(row))) => {
            return sounds.and_then(|s| s.items.get(*row as usize)).map_or_else(|| format!("Sound {row}"), |i| i.name.clone());
        }

        (Some(Meaning::Choice(all)), Some(MetaField::U32(n))) => all.get(*n as usize).map_or_else(|| n.to_string(), ToString::to_string),
        (Some(Meaning::Clip | Meaning::Model | Meaning::Effect | Meaning::Words(_)), Some(MetaField::Str(s))) if !s.is_empty() => {
            let file = s.rsplit(['/', '\\']).next().unwrap_or(s);
            file.split('.').next().unwrap_or(file).to_owned()
        }

        _ => return name.to_owned(),
    };
    format!("{name}: {value}")
}

fn group(e: &MetaEntry) -> Group {
    kind(&e.kind).map_or(Group::Effects, |k| k.group)
}

/// The colour of a group's marks.
fn colour(group: Group) -> [f32; 4] {
    let (r, g, b) = match group {
        Group::Sounds => (90, 170, 230),
        Group::Hands => (230, 170, 80),
        Group::Weapons => (120, 200, 120),
        Group::Combat => (220, 110, 100),
        Group::Effects => (200, 120, 200),
        Group::Clips => (150, 150, 220),
    };
    [r, g, b, 255].map(|c| c as f32 / 255.0)
}

/// A mark of the timeline: an event, from where to where in pixels, in which row of its group.
struct Mark {
    at: At,
    from: f32,
    to: f32,
    row: usize,
    whole: bool,
}

/// The marks of a group, in as few rows as keep them apart.
fn rows(events: &Events, of: Group, to_x: impl Fn(f32) -> f32, length: f32) -> (Vec<Mark>, usize) {
    let mut marks: Vec<Mark> = all(events)
        .filter(|(_, e)| group(e) == of)
        .map(|(at, e)| {
            let whole = always(e);
            let lasts = kind(&e.kind).is_some_and(|k| k.lasts) && e.end > e.start;
            let (from, to) = match (whole, lasts) {
                (true, _) => (to_x(0.0), to_x(length)),
                (_, true) => (to_x(e.start), to_x(e.end).max(to_x(e.start) + 2.0 * MARK)),
                _ => (to_x(e.start) - MARK, to_x(e.start) + MARK),
            };
            Mark { at, from, to, row: 0, whole }
        })
        .collect();
    marks.sort_by(|a, b| b.whole.cmp(&a.whole).then(a.from.total_cmp(&b.from)));
    let mut ends: Vec<f32> = vec![];
    for m in &mut marks {
        m.row = ends.iter().position(|end| *end < m.from).unwrap_or(ends.len());
        if m.row == ends.len() {
            ends.push(0.0);
        }

        ends[m.row] = m.to;
    }

    (marks, ends.len().max(1))
}

/// The ruler's steps, labelled and between.
fn ruler(per_second: f32) -> (f32, f32) {
    const STEPS: [f32; 9] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0];
    let major = STEPS.into_iter().find(|s| s * per_second >= 60.0).unwrap_or(60.0);
    (major, major / 5.0)
}

impl Timeline {
    /// The game's sounds of animations.
    pub(super) fn sounds(&mut self, e: &Editor) -> Option<Arc<Sounds>> {
        if self.sounds.is_none() {
            self.sounds = Sounds::read(e).map(Arc::new);
        }

        self.sounds.clone()
    }

    /// Files of the game or the project changed.
    pub(super) fn forget_files(&mut self, paths: &[String]) {
        let theirs = |of: &[String; 3]| of.iter().any(|f| paths.contains(f));
        self.known.retain(|of, _| !theirs(of));
        if self.shown.as_ref().is_some_and(|s| theirs(&s.paths)) {
            self.shown = None;
        }

        if paths.iter().any(|p| p.starts_with("animations/animation_")) {
            self.shown = None;
        }

        if paths.iter().any(|p| p == TRIGGERS) {
            self.sounds = None;
        }

        if paths.iter().any(|p| p.starts_with("audio/")) {
            self.speaker.forget();
        }
    }

    fn lists(&mut self, e: &Editor) -> &Lists {
        self.lists.get_or_insert_with(|| {
            let Some(vfs) = e.vfs() else { return Lists::default() };
            let item = |p: &str| Item { key: p.to_owned(), name: file_name(p).split('.').next().unwrap_or(p).to_owned() };
            let list = |folders: &[&str], ending: &str| {
                let mut out: Vec<Item> = folders.iter().flat_map(|f| vfs.list(f, ending)).map(item).collect();
                out.sort_by(|a, b| a.name.cmp(&b.name).then(a.key.cmp(&b.key)));
                out
            };
            let mut effects = list(&["vfx/"], ".xml");
            // They are named without folder and ending.
            effects.iter_mut().for_each(|i| i.key.clone_from(&i.name));
            effects.dedup();
            Lists { effects, clips: list(&["animations/"], ".anim"), models: list(&["variantmeshes/", "rigidmodels/"], ".rigid_model_v2") }
        })
    }

    /// Adds an event at a time of the clip, and selects it.
    fn add(&mut self, e: &Editor, id: &str, time: f32) -> Result<(), String> {
        let (sounds, lists) = (self.sounds(e), needs_file(id).then(|| self.lists(e)));
        let file = lists.and_then(|l| l.usual(id));
        let shown = self.shown.as_mut().ok_or("no animation is played")?;
        let mut entry = new_event(id, time).ok_or_else(|| format!("there is no kind of event {id}"))?;
        // Something the game has, until another is picked: a sound as the one before, an effect or a model, this animation over itself.
        let meanings: Vec<Meaning> = fields(id, entry.version.unwrap_or_default()).iter().map(|f| f.meaning).collect();
        for (k, (value, meaning)) in entry.fields.iter_mut().zip(meanings).enumerate() {
            match (meaning, value) {
                (Meaning::Sound, MetaField::U32(v)) => {
                    let last = all(&shown.events).filter(|(_, o)| o.kind == id && o.start <= time).last().and_then(|(_, o)| o.u32(0));
                    let any = || sounds.as_ref().and_then(|s| s.events.iter().position(|e| !e.is_empty())).unwrap_or(0);
                    *v = last.unwrap_or_else(|| any() as u32);
                }

                (Meaning::Effect | Meaning::Model, MetaField::Str(v)) => *v = file.clone().unwrap_or_default(),
                (Meaning::Clip, MetaField::Str(v)) if k == 0 || id == "CAMPAIGN_DISMEMBER" => v.clone_from(&shown.paths[0]),
                _ => {}
            }
        }

        self.put(entry)
    }

    /// Puts a new event into the file of its kind, and selects it.
    fn put(&mut self, entry: MetaEntry) -> Result<(), String> {
        let shown = self.shown.as_mut().ok_or("no animation is played")?;
        let kind = kind(&entry.kind);
        let sound = kind.is_some_and(|k| k.sound);
        self.doing = format!("Add {}", kind.map_or(entry.kind.as_str(), |k| k.name).to_lowercase());
        // The game's own clips have sounds in either file.
        let file = match (sound, shown.paths[1].is_empty(), shown.paths[2].is_empty()) {
            (true, _, false) => 1,
            (_, false, _) => 0,
            _ => return Err(NO_FILE.to_owned()),
        };
        let index = insert(shown.events[file].get_or_insert_with(empty), entry);
        self.selected = Some((file, index));
        Ok(())
    }

    fn remove(&mut self, at: At) {
        let Some(meta) = self.shown.as_mut().and_then(|s| s.events[at.0].as_mut()) else { return };
        if at.1 < meta.entries.len() {
            let gone = meta.entries.remove(at.1);
            self.selected = None;
            self.doing = format!("Remove {}", kind(&gone.kind).map_or(gone.kind.as_str(), |k| k.name).to_lowercase());
        }
    }

    /// Moves an event, or one end of it, within the clip.
    fn shift(&mut self, at: At, part: Part, time: f32) {
        let Some(shown) = &mut self.shown else { return };
        let length = shown.length;
        let Some(e) = at_mut(&mut shown.events, at) else { return };
        let time = time.clamp(0.0, length);
        match part {
            Part::Whole => {
                let lasts = e.end - e.start;
                (e.start, e.end) = (time, time + lasts);
            }

            Part::Start => e.start = time.min(e.end),
            Part::End => e.end = time.max(e.start),
        }

        self.moved |= part != Part::End;
        self.doing = format!("Move {}", kind(&e.kind).map_or(e.kind.as_str(), |k| k.name).to_lowercase());
    }

    /// Puts the event that was moved to its place among the others.
    fn settle(&mut self) {
        if !std::mem::take(&mut self.moved) {
            return;
        }

        if let (Some((file, index)), Some(shown)) = (self.selected, &mut self.shown)
            && let Some(meta) = shown.events[file].as_mut().filter(|m| index < m.entries.len())
        {
            let e = meta.entries.remove(index);
            self.selected = Some((file, insert(meta, e)));
        }
    }
}

impl UnitTool {
    /// The clip the first soldier plays now, and what of it is known.
    fn show_clip(&mut self, e: &Editor) {
        let Some(model) = self.models.first() else {
            self.timeline.shown = None;
            return;
        };
        // What was asked to be written is told by the soldiers only once they are loaded again.
        let wanted = self.wanted();
        let loading = self.models_for.as_ref() != Some(&wanted) && !self.failed.contains(&wanted);
        if loading || !self.timeline.asks.lock().unwrap_or_else(PoisonError::into_inner).is_empty() {
            return;
        }

        let (Some((k, _)), Some(vfs)) = (model.playing(self.time), e.vfs()) else { return };
        let segment = &model.man.segments[k];
        let files = segment.clip.files.as_ref();
        let named = [files[1].clone(), files[2].clone()];
        let place = self.own_place(e);
        let mut others = None;
        let whose = if !files[0].is_empty() && e.loose_copy(&files[0]).is_some() {
            Whose::Import
        } else if segment.slot.starts_with(FILE) {
            Whose::Clip
        } else if named.iter().all(String::is_empty) {
            Whose::Unnamed
        } else if named.iter().any(|f| f.starts_with(UNITS)) {
            Whose::Unit
        } else {
            let uses = place.as_ref().zip(self.timeline.uses.get());
            others = uses.map(|(p, uses)| uses.others(&named, &files[0], &p.land, &p.table));
            if others.as_ref().is_some_and(Others::none) { Whose::Unit } else { Whose::Shared }
        };
        let own = place.filter(|_| whose == Whose::Unnamed || (whose == Whose::Shared && !self.settings.events_for_all));
        let moves = own.is_some();
        let [meta, sounds] = match (whose, own) {
            (Whose::Import | Whose::Clip, _) => paths(&files[0]),
            (_, Some(own)) => new_files(vfs, &own.own, &files[0]),
            // Its own line can name a second file; one that is there and isn't named isn't the clip's.
            (Whose::Unit, _) if model.man.set.fragment_of(&segment.slot).is_some_and(|f| f.starts_with(OWN)) => {
                let all = both(&named);
                [0, 1].map(|k| if named[k].is_empty() && vfs.owner(&all[k]).is_some() { String::new() } else { all[k].clone() })
            }
            _ => named.clone(),
        };
        let paths = [files[0].clone(), meta, sounds];
        let games = (whose == Whose::Unit && named.iter().any(|f| f.starts_with(UNITS))).then(|| segment.slot.clone());
        let files = files.clone();
        self.timeline.segment = k;
        if let Some(s) = self.timeline.shown.as_mut().filter(|s| s.paths == paths) {
            if s.named != named {
                s.games = None;
            }

            (s.named, s.whose, s.others, s.moves) = (named, whose, others, moves);
        } else if self.timeline.hold.is_none() {
            self.read_shown(e, &files, paths);
            if let Some(s) = &mut self.timeline.shown {
                (s.named, s.whose, s.others, s.moves) = (named, whose, others, moves);
            }
        }

        if let Some(s) = self.timeline.shown.as_ref().filter(|s| s.games.is_none()) {
            let own = self.own_place(e);
            let games = games.zip(own).and_then(|(action, own)| self.games_events(e, &own.own, &action, &s.paths[0]));
            if let Some(s) = &mut self.timeline.shown {
                s.games = Some(games);
            }
        }
    }

    /// Takes a clip to the timeline: `files` as the soldier plays it, `paths` where its events are kept.
    fn read_shown(&mut self, e: &Editor, files: &[String; 3], paths: [String; 3]) {
        let Some((k, _)) = self.models.first().and_then(|m| m.playing(self.time)) else { return };
        let segment = &self.models[0].man.segments[k];

        let read = |p: &String| e.vfs().filter(|_| !p.is_empty()).and_then(|v| v.read(p).ok()).map(Arc::from);
        // An import given with the events of another names those.
        let files = [1, 2].map(|k| read(&paths[k]).or_else(|| read(&files[k])));
        let saved = decode(&files);
        let damaged = (0..2).any(|k| files[k].is_some() && saved[k].is_none());
        let (length, fps) = (segment.clip.anim.duration(), segment.clip.anim.fps.max(1.0));
        if self.timeline.clip != paths[0] {
            self.timeline.selected = None;
            self.timeline.clip.clone_from(&paths[0]);
        }

        self.timeline.shown = Some(Shown {
            paths,
            named: Default::default(),
            whose: Whose::Shared,
            others: None,
            moves: false,
            games: None,
            events: saved.clone(),
            files,
            saved,
            damaged,
            length,
            fps,
        });
        if let (Some(a), Some(s)) = (self.timeline.selected, &self.timeline.shown)
            && at(&s.events, a).is_none()
        {
            self.timeline.selected = None;
        }
    }

    /// What is heard of what he plays, and how far it is.
    fn score(&mut self, e: &Editor) -> Option<(Score, f64)> {
        let sounds = self.timeline.sounds(e)?;
        let model = self.models.first()?;
        let t = &mut self.timeline;
        let (now, inside) = model.playing(self.time)?;
        let mut score = Score::default();
        let mut place = 0.0;
        for (k, s) in model.man.segments.iter().enumerate() {
            if t.repeat && k != now {
                continue;
            }

            if k == now {
                place = score.length + f64::from(inside);
            }

            let own = t.shown.as_ref().filter(|o| k == now && o.paths[0] == s.clip.files[0]).map(|o| o.events.clone());
            let events = own.unwrap_or_else(|| {
                let read = |p: &String| Some(Meta::decode(&e.vfs().filter(|_| !p.is_empty())?.read(p).ok()?)).flatten();
                t.known.entry(s.clip.files.as_ref().clone()).or_insert_with(|| [1, 2].map(|k| read(&s.clip.files[k]))).clone()
            });
            let mut heard: Vec<(f32, u32)> =
                all(&events).filter(|(_, e)| e.kind == "SOUND_TRIGGER").filter_map(|(_, e)| Some((e.start, e.u32(0)?))).collect();
            // Some clips have the same sounds in both files.
            heard.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            heard.dedup();
            for (time, row) in heard.into_iter().filter(|(time, _)| *time < s.length) {
                if let Some(event) = sounds.events.get(row as usize).filter(|e| !e.is_empty()) {
                    score.cues.push(Cue { time: score.length + f64::from(time), event: event.clone() });
                }
            }

            score.length += f64::from(s.length);
        }

        let before = if t.repeat { f64::from(t.rounds) * score.length } else { f64::from(self.time - model.time_of(now, inside)) };
        Some((score, before.max(0.0) + place))
    }

    /// Before the soldiers are posed: only the clip on the timeline if that is asked for; the sounds; what undo and redo ask to be written.
    pub(super) fn update_timeline(&mut self, e: &mut Editor) {
        if let (Some(vfs), Some(catalog)) = (e.vfs(), &self.catalog) {
            self.timeline.uses.update(vfs, catalog);
        }

        // The tables may still be read again after the last change.
        let ready = self.catalog.is_some() || self.catalog_failed;
        let asks = if ready { std::mem::take(&mut *self.timeline.asks.lock().unwrap_or_else(PoisonError::into_inner)) } else { vec![] };
        for ask in asks {
            if let Err(why) = self.write_events(e, &ask) {
                e.status(&why, true);
                self.timeline.shown = None;
            }
        }

        if self.timeline.repeat
            && let (Some(model), Some(_)) = (self.models.first(), &self.timeline.shown)
            && let Some((k, _)) = model.playing(self.time)
            && k != self.timeline.segment
        {
            if self.playing && self.timeline.segment < model.man.segments.len() {
                self.time = model.time_of(self.timeline.segment, 0.0);
                self.timeline.rounds += 1;
            } else {
                self.timeline.segment = k;
            }
        }

        self.show_clip(e);
        self.timeline.speaker.on = !self.settings.silent;
        if e.scripted_input() || !self.timeline.speaker.on {
            return;
        }

        // With nothing played, what was heard before stops: its mix goes round by itself.
        match (e.vfs().cloned(), self.score(e)) {
            (Some(vfs), Some((score, at))) => self.timeline.speaker.update(&vfs, &score, self.playing, at),
            _ => self.hush(e),
        }
    }

    /// Nothing is heard while another tool is used, a ship is shown or no file is open.
    pub(super) fn hush(&mut self, e: &Editor) {
        if let Some(vfs) = e.vfs() {
            self.timeline.speaker.update(vfs, &Score::default(), false, 0.0);
        }
    }

    fn write_events(&mut self, e: &mut Editor, ask: &Ask) -> Result<(), String> {
        crate::require_editable(e.game().key)?;
        let vfs = e.vfs().cloned().ok_or("the game's files aren't read")?;
        let Ask { change: Change { clip, unit, whose, moves }, from, to } = ask;
        if vfs.owner(clip).is_none() {
            return Err(format!("{} isn't there any more", file_name(clip)));
        }

        let now = [0, 1].map(|k| Some(&from.names[k]).filter(|p| !p.is_empty()).and_then(|p| vfs.read(p).ok()));
        if (0..2).any(|k| now[k].as_deref() != from.files[k].as_deref()) {
            return Err(format!("the events of {} were changed since by something else: they are left as they are", file_name(clip)));
        }

        // The timeline stays as it is while the soldiers are loaded again, but after an undo.
        let shown = self.timeline.shown.take().filter(|s| s.paths[0] == *clip && s.files == to.files);
        let there = |e: &Editor| {
            let names = from.names.clone();
            names.map(|p| if e.vfs().is_some_and(|v| v.owner(&p).is_some()) { p } else { String::new() })
        };
        let files = |state: &State| [clip.clone(), state.names[0].clone(), state.names[1].clone()];
        if *moves {
            let own = |state: &State| state.names.iter().any(|f| f.starts_with(UNITS));
            if own(to) {
                e.keep_events(&files(to), &to.files)?;
            }

            let told = self.rename_events(e, unit, clip, &from.names, &to.names);
            // The files nothing names: those before, or the new ones when that failed.
            let gone = if told.is_ok() { from } else { to };
            if own(gone) {
                e.keep_events(&files(gone), &[None, None])?;
            }

            let others = told?;
            e.status(&format!("the events of {} are changed for {unit}{others}", file_name(clip)), false);
        } else {
            let before = there(e);
            e.keep_events(&files(to), &to.files)?;
            let after = there(e);
            match whose {
                Whose::Import => self.name_events(e, clip, &after, None)?,
                _ if before == after => {}
                Whose::Unit => self.rename_events(e, unit, clip, &before, &after).map(|_| ())?,
                Whose::Clip if before.iter().any(|f| !f.is_empty()) => self.name_events(e, clip, &after, Some(&before))?,
                _ => {}
            }
        }

        self.timeline.shown = shown;
        Ok(())
    }

    /// Keeps what was changed on the timeline: one step to undo.
    fn keep_changes(&mut self, e: &mut Editor) {
        if e.game().key == "three_kingdoms" {
            return;
        }

        self.timeline.settle();
        let t = &mut self.timeline;
        let Some(shown) = t.shown.as_mut().filter(|s| s.events != s.saved) else { return };
        let mut after = encode(&shown.events);
        for k in 0..2 {
            if shown.events[k] == shown.saved[k] {
                after[k].clone_from(&shown.files[k]);
            } else if after[k].is_none() && shown.whose != Whose::Import && packed(e, &shown.paths[k + 1]) {
                // Without a file of the project's the game's would be there again.
                after[k] = Some(empty().encode().into());
            }
        }

        let paths = [shown.paths[1].clone(), shown.paths[2].clone()];
        let made = [0, 1].map(|k| if after[k].is_some() { paths[k].clone() } else { String::new() });
        let command = EventsCommand {
            name: format!("{} in {}", std::mem::take(&mut t.doing), file_name(&shown.paths[0])),
            change: Change { clip: shown.paths[0].clone(), unit: self.unit.clone(), whose: shown.whose, moves: shown.moves },
            before: State { names: if shown.moves { shown.named.clone() } else { paths.clone() }, files: shown.files.clone() },
            after: State { names: if shown.moves { made.clone() } else { paths }, files: after.clone() },
            asks: t.asks.clone(),
        };
        (shown.files, shown.saved) = (after, shown.events.clone());
        if shown.moves {
            (shown.named, shown.whose, shown.moves, shown.games) = (made, Whose::Unit, false, None);
        }

        let clip = shown.paths[0].clone();
        let meta = shown.events[0].clone();
        match document(e) {
            Some(d) => d.push(Box::new(command)),
            None => command.ask(&command.before, &command.after),
        }

        self.preview_events(e, &clip, meta.as_ref());
    }

    /// The soldiers show the clip with these events.
    fn preview_events(&mut self, e: &Editor, clip: &str, meta: Option<&Meta>) {
        let Some(vfs) = e.vfs() else { return };
        let read = |p: &str| vfs.read(p).ok();
        self.models.iter_mut().for_each(|m| m.show_events(&read, clip, meta));
    }

    /// The soldier at a moment of the clip.
    fn seek(&mut self, time: f32) {
        if let Some(model) = self.models.first() {
            self.time = model.time_of(self.timeline.segment, time);
            self.playing = false;
        }
    }

    /// The events of one of the unit's actions, made to fit the clip.
    fn take_events(&mut self, e: &Editor, action: &str) -> Result<(), String> {
        let lines =
            self.models.first().and_then(|m| m.man.set.slots.get(action)).ok_or_else(|| format!("the unit has no action {action}"))?;
        let line = lines.iter().find(|l| !l.metadata.is_empty() || !l.metadata_sound.is_empty());
        let line = line.ok_or_else(|| format!("{} has no events", label(action)))?.clone();
        let clip = self.timeline.shown.as_ref().ok_or("no animation is played")?.paths[0].clone();
        let files = self.events_like(e, &clip, [&line.filename, &line.metadata, &line.metadata_sound]).ok_or("they can't be read")?;
        let shown = self.timeline.shown.as_mut().ok_or("no animation is played")?;
        let new = decode(&files);
        if (0..2).any(|k| new[k].is_some() && shown.paths[k + 1].is_empty()) {
            return Err(NO_FILE.to_owned());
        }

        shown.events = new;
        self.timeline.selected = None;
        self.timeline.doing = format!("Take the events of {}", label(action).to_lowercase());
        Ok(())
    }

    /// Footsteps where the feet land, in the place of those that are there.
    fn put_steps(&mut self, e: &Editor) -> Result<usize, String> {
        let sounds = self.timeline.sounds(e).ok_or("the game's sounds of animations can't be read")?;
        let clip = self.timeline.shown.as_ref().ok_or("no animation is played")?.paths[0].clone();
        let anim = self.on_their_skeleton(e, &clip).ok_or("the animation can't be read")?;
        let skeleton = &self.models.first().ok_or("the unit is still loading")?.man.rig.skeleton;
        let found = steps(&anim, skeleton);
        if found.is_empty() {
            return Err("no foot lands in this animation".to_owned());
        }

        let shown = self.timeline.shown.as_mut().ok_or("no animation is played")?;
        let mut events = shown.events.clone();
        with_steps(&mut events, &found, speed(&anim), &sounds.footsteps);
        if events[1].is_some() && shown.paths[2].is_empty() {
            return Err(NO_FILE.to_owned());
        }

        shown.events = events;
        self.timeline.selected = None;
        "Put footsteps".clone_into(&mut self.timeline.doing);
        Ok(found.len())
    }

    /// The game's own events of the clip again.
    fn game_events(&self, e: &Editor) -> Option<Events> {
        let shown = self.timeline.shown.as_ref().filter(|s| s.whose != Whose::Import && !s.moves)?;
        let vfs = e.vfs()?;
        let changed = shown.paths[1..].iter().any(|p| !p.is_empty() && e.loose_copy(p).is_some());
        let theirs = |p: &String| {
            let pack = vfs.owners(p).iter().copied().find(|&k| !vfs.packs()[k].path.is_dir())?;
            Meta::decode(&vfs.read_from(pack, p).ok()?)
        };
        changed.then(|| [1, 2].map(|k| theirs(&shown.paths[k])))
    }

    /// The unit's lines name the game's files again, and its own go.
    fn name_games_events(&mut self, e: &mut Editor, names: [String; 2]) {
        let Some(vfs) = e.vfs().cloned() else { return };
        let Some(shown) = &self.timeline.shown else { return };
        let read = |p: &String| Some(p).filter(|p| !p.is_empty()).and_then(|p| vfs.read(p).ok()).map(Arc::from);
        let files = [read(&names[0]), read(&names[1])];
        let command = EventsCommand {
            name: format!("Put back the game's events in {}", file_name(&shown.paths[0])),
            change: Change { clip: shown.paths[0].clone(), unit: self.unit.clone(), whose: Whose::Unit, moves: true },
            before: State { names: shown.named.clone(), files: shown.files.clone() },
            after: State { names, files },
            asks: self.timeline.asks.clone(),
        };
        self.timeline.selected = None;
        match document(e) {
            Some(d) => d.push(Box::new(command)),
            None => command.ask(&command.before, &command.after),
        }
    }

    /// For whom a change is: said, or chosen where others use the same files.
    fn draw_whose(&mut self, e: &mut Editor) {
        let can = self.own_place(e).is_some();
        let Some(shown) = &self.timeline.shown else { return };
        let who = shown.others.as_ref().map_or_else(|| "Other units may use them too".to_owned(), Others::told);
        let said = match shown.whose {
            Whose::Import => return,
            Whose::Shared if can => {
                let tips = [
                    format!("A change is for this unit only: it gets events of its own.\n{who}"),
                    format!("A change is for all that use the same events.\n{who}"),
                ];
                let r = styled::row("Changes for", "Who gets what is changed on this timeline.");
                let now = usize::from(self.settings.events_for_all);
                let tips = [tips[0].as_str(), tips[1].as_str()];
                if let Some(k) = styled::segmented_tips("tl_for", &["This unit", "All that use it"], &tips, Some(now), r.width) {
                    self.set_events_for_all(e, k == 1);
                }

                return;
            }

            Whose::Shared => (theme::warning(), "all that use it", format!("A change is for all that use the same events.\n{who}")),
            // Nothing plays events the game doesn't have, until the animation is used for an action.
            Whose::Clip if shown.named.iter().all(|p| p.is_empty() || !packed(e, p)) => return,
            Whose::Clip => (
                theme::warning(),
                "all that use it",
                "A change is for every unit that plays this animation with the events beside it".to_owned(),
            ),

            Whose::Unit | Whose::Unnamed => (theme::dim(), "this unit", "A change is for this unit only".to_owned()),
        };
        styled::row("Changes for", &said.2);
        gui::align_text_to_frame_padding();
        gui::text_colored(said.0, said.1);
        if gui::is_item_hovered() {
            gui::set_tooltip(&said.2);
        }
    }

    fn set_events_for_all(&mut self, e: &mut Editor, all: bool) {
        self.settings.events_for_all = all;
        e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| s.events_for_all = all);
    }

    pub(super) fn draw_timeline(&mut self, e: &mut Editor) {
        if self.timeline.dock != 0 {
            gui::set_next_window_dock_id(self.timeline.dock, gui::COND_FIRST_USE_EVER);
        }

        gui::set_next_window_size(v2(1000.0, 280.0), gui::COND_FIRST_USE_EVER);
        if !gui::begin(TITLE, None, 0) {
            gui::end();
            return;
        }

        if self.ship.on || self.doc == 0 || self.timeline.shown.is_none() {
            if self.ship.on {
                gui::text_colored(theme::dim(), "A ship plays no animation.");
            } else if self.doc == 0 || self.models.is_empty() {
                gui::text_colored(theme::dim(), "No animation is played.");
            } else {
                self.pick_animation(e, ANIMATION);
            }

            gui::end();
            return;
        }

        // Three Kingdoms' events (`.anm.meta`, versions 10 to 13) aren't read yet, so nothing here may write them.
        if e.game().key == "three_kingdoms" {
            gui::text_colored(theme::dim(), "The events of Three Kingdoms animations can't be read yet.");
            self.draw_play_tools(e);
            gui::end();
            return;
        }

        let said = self.draw_tools(e);
        if let Err(why) = said {
            e.status(&why, true);
        }

        if self.timeline.shown.as_ref().is_some_and(|s| s.damaged) {
            gui::text_colored(theme::error(), "The file of its events is damaged.");
            gui::end();
            return;
        }

        let sounds = self.timeline.sounds(e);
        let room = gui::content_region_avail();
        let wide = (room.x - SIDE.min(room.x * 0.4) - gui::item_spacing().x).max(200.0);
        if gui::begin_child("##lanes", v2(wide, 0.0), 0, 0) {
            self.draw_lanes(e, sounds.as_deref());
        }

        gui::end_child();
        gui::same_line();
        if gui::begin_child("##values", v2(0.0, 0.0), 0, 0) {
            self.draw_whose(e);
            self.draw_values(e, sounds.as_deref());
        }

        gui::end_child();
        if let Some(at) = self.timeline.selected
            && self.timeline.hold.is_none()
            && gui::is_window_focused_with_children()
            && !gui::io().WantTextInput
            && gui::is_key_pressed(gui::KEY_DELETE, false)
        {
            self.timeline.remove(at);
        }

        // Let go: kept.
        if !gui::is_any_item_active() {
            self.keep_changes(e);
        }

        gui::end();
    }

    fn play_button(&mut self) {
        if gui::button(&format!("{}##tl_play", if self.playing { icons::PAUSE } else { icons::PLAY })) {
            self.playing = !self.playing;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Play or hold the animation");
        }
    }

    /// What plays the animation, and no more.
    fn draw_play_tools(&mut self, e: &mut Editor) {
        self.play_button();
        gui::same_line();
        self.pick_animation(e, ANIMATION);
    }

    /// The buttons over the lanes: what is played, and what goes on it.
    fn draw_tools(&mut self, e: &mut Editor) -> Result<(), String> {
        let mut said = Ok(());
        self.play_button();
        gui::same_line();
        self.pick_animation(e, ANIMATION);
        gui::same_line();
        let model = self.models.first();
        let inside = model.and_then(|m| m.playing(self.time)).map_or(0.0, |(_, t)| t);
        let segments: Vec<String> = model.map_or_else(Vec::new, |m| {
            m.man.segments.iter().map(|s| file_name(&s.clip.files[0]).trim_end_matches(".anim").to_owned()).collect()
        });
        // An action may have several takes, played one after the other.
        if !self.slot.starts_with(FILE) {
            gui::set_next_item_width(150.0);
            if gui::begin_combo("##tl_clip", segments.get(self.timeline.segment).map_or("", String::as_str)) {
                for (k, name) in segments.iter().enumerate() {
                    if gui::selectable(&format!("{name}##{k}"), k == self.timeline.segment, 0)
                        && let Some(m) = self.models.first()
                    {
                        self.time = m.time_of(k, 0.0);
                        self.timeline.segment = k;
                        self.timeline.hold = None;
                    }
                }

                gui::end_combo();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("The take on the timeline: those the soldier plays for this action, one after the other");
            }

            gui::same_line();
        }

        self.use_for(e, "tl_use");
        gui::same_line();
        let side = gui::frame_height() * 1.4;
        let names = self.timeline.shown.as_ref().and_then(|s| s.games.clone().flatten());
        let theirs = if names.is_none() { self.game_events(e) } else { None };
        if names.is_some() || theirs.is_some() {
            if gui::button(&format!("{}##tl_back", icons::UNDO_2)) {
                if let Some(names) = names {
                    self.name_games_events(e, names);
                } else if let (Some(s), Some(theirs)) = (&mut self.timeline.shown, theirs) {
                    s.events = theirs;
                    self.timeline.selected = None;
                    "Put back the game's events".clone_into(&mut self.timeline.doing);
                }
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Put back the game's events of this animation");
            }

            gui::same_line();
        }

        if styled::toggle_button("tl_repeat", icons::REPEAT, self.timeline.repeat, side, "Play only this animation, over and over") {
            self.timeline.repeat = !self.timeline.repeat;
            self.timeline.rounds = 0;
        }

        gui::same_line();
        let speaker = &self.timeline.speaker;
        let tip = match (speaker.on, speaker.busy()) {
            (false, _) => "Hear the sounds".to_owned(),
            (_, true) => "The sounds are being read...".to_owned(),
            _ if !speaker.missing.is_empty() => format!("Heard, but for what the game plays nothing for: {}", speaker.missing.join(", ")),
            _ => "The sounds are heard, as on the usual ground and in the usual armour".to_owned(),
        };
        let icon = if speaker.on { icons::VOLUME_2 } else { icons::VOLUME_X };
        if styled::toggle_button("tl_sound", icon, speaker.on, side, &tip) {
            let silent = speaker.on;
            self.timeline.speaker.on = !silent;
            self.settings.silent = silent;
            e.update_tool_settings::<UnitSettings>(UNIT_TOOL_ID, |s| s.silent = silent);
            if silent {
                self.hush(e);
            }
        }

        if self.timeline.speaker.busy() {
            gui::same_line();
            gui::spinner(gui::frame_height() * 0.5, 2.0, theme::dim());
        }

        gui::same_line();
        gui::align_text_to_frame_padding();
        gui::text_colored(theme::dim(), &format!("{inside:.2} s"));
        gui::same_line();
        gui::set_next_item_width(95.0);
        if gui::begin_combo("##tl_add", &format!("{}  Add", icons::PLUS)) {
            // Played on, the timeline would show the next animation by the time a kind is picked.
            self.playing = false;
            said = self.add_menu(e, inside);
            gui::end_combo();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Add an event at the playhead");
        }

        gui::same_line();
        if gui::button("Footsteps") {
            said = self.put_steps(e).map(|_| ());
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Put footsteps where the feet land, in the place of those that are there");
        }

        gui::same_line();
        let actions: Vec<Item> = self.models.first().map_or_else(Vec::new, |m| {
            let told = m.man.set.actions().filter(|(_, l)| l.iter().any(|l| !l.metadata.is_empty() || !l.metadata_sound.is_empty()));
            told.map(|(a, _)| Item { key: a.to_owned(), name: label(a) }).collect()
        });
        if let Some(action) = item_picker(&mut self.timeline.filters, "tl_like", "Events of...", &actions, 125.0) {
            said = self.take_events(e, &action);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("The sounds and events of one of the unit's actions, fitted to this animation, in the place of all it has");
        }

        said
    }

    /// Every kind of event, by group: the one picked is added.
    fn add_menu(&mut self, e: &Editor, time: f32) -> Result<(), String> {
        let mut said = Ok(());
        for group in Group::ALL {
            if !gui::begin_menu(group.name()) {
                continue;
            }

            for k in KINDS.iter().filter(|k| k.group == group) {
                if gui::menu_item(k.name, None, false, true) {
                    said = self.timeline.add(e, k.id, time);
                    gui::close_current_popup();
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(k.hint);
                }
            }

            gui::end_menu();
        }

        said
    }

    fn draw_lanes(&mut self, e: &mut Editor, sounds: Option<&Sounds>) {
        let Some(shown) = &self.timeline.shown else { return };
        let (length, fps) = (shown.length.max(1e-3), shown.fps);
        let clip = shown.paths[0].clone();
        let origin = gui::cursor_screen_pos();
        let room = gui::content_region_avail();
        let left = origin.x + NAMES + PAD;
        let wide = (room.x - NAMES - 2.0 * PAD).max(50.0);
        let to_x = |t: f32| left + t / length * wide;
        let row_h = gui::frame_height();
        let ruler_h = 20.0;
        // The usual ones, and those with something in them.
        let usual = |g: &Group| matches!(g, Group::Sounds | Group::Hands) || all(&shown.events).any(|(_, e)| group(e) == *g);
        let lanes: Vec<_> = Group::ALL.into_iter().filter(usual).map(|g| (g, rows(&shown.events, g, to_x, length))).collect();
        let high = ruler_h + lanes.iter().map(|(_, (_, n))| *n as f32 * row_h + 2.0).sum::<f32>();

        gui::invisible_button("##timeline", v2(room.x, high.max(room.y)), gui::BUTTON_LEFT | gui::BUTTON_RIGHT);
        let (hovered, active) = (gui::is_item_hovered(), gui::is_item_active());
        let mouse = gui::mouse_pos();
        let mouse_time = ((mouse.x - left) / wide * length).clamp(0.0, length);

        let dl = gui::window_draw_list();
        let dim = theme::dim();
        let line = theme::u32([dim[0], dim[1], dim[2], 0.25]);
        let (major, minor) = ruler(wide / length);
        let ticks = (length / minor + 1e-3) as usize;
        for k in 0..=ticks {
            let (t, x) = (k as f32 * minor, to_x(k as f32 * minor));
            if k % 5 == 0 {
                dl.line(v2(x, origin.y + ruler_h - 6.0), v2(x, origin.y + high), line, 1.0);
                let text = if (major * 10.0).fract() > 0.01 { format!("{t:.2}") } else { format!("{t:.1}") };
                dl.text(v2(x + 3.0, origin.y + 1.0), theme::u32(dim), &text);
            } else {
                dl.line(v2(x, origin.y + ruler_h - 4.0), v2(x, origin.y + ruler_h), line, 1.0);
            }
        }

        // Of the marks under the mouse the nearest one is meant.
        let mut under: Option<(At, Part, f32)> = None;
        let mut y = origin.y + ruler_h;
        for (group, (marks, n)) in &lanes {
            dl.line(v2(origin.x, y), v2(origin.x + room.x, y), line, 1.0);
            dl.text(v2(origin.x + 4.0, y + (row_h - gui::text_line_height()) * 0.5), theme::u32(dim), group.name());
            // How far each row is written on.
            let mut written = vec![origin.x + NAMES; *n];
            for m in marks {
                let top = y + 2.0 + m.row as f32 * row_h;
                let Some(event) = at(&shown.events, m.at) else { continue };
                let lit = self.timeline.selected == Some(m.at);
                let mut fill = colour(*group);
                fill[3] = if m.whole { 0.45 } else { 0.9 };
                let (a, b) = (v2(m.from, top + 1.0), v2(m.to, top + row_h - 3.0));
                dl.rect_filled(a, b, theme::u32(fill), styled::ROUNDING);
                if lit {
                    dl.rect(a, b, theme::u32(theme::palette().highlight), styled::ROUNDING, 2.0);
                }

                // Its name on it where it is wide; else after it as far as the next one, or before it if only there is room for all of it.
                let next = marks.iter().filter(|o| o.row == m.row && o.from > m.from).map(|o| o.from).fold(origin.x + room.x, f32::min);
                let name = called(event, sounds);
                let long = gui::calc_text_size(&name).x;
                let (x, end) = if m.to - m.from > 4.0 * MARK {
                    (m.from + 4.0, m.to)
                } else if m.to + 3.0 + long > next && m.from - 3.0 - long > written[m.row] {
                    (m.from - 3.0 - long, m.from)
                } else {
                    (m.to + 3.0, next - 2.0)
                };
                written[m.row] = m.to.max((x + long).min(end));
                dl.push_clip_rect(v2(x, top), v2(end.max(x), top + row_h));
                dl.text(v2(x, top + (row_h - gui::text_line_height()) * 0.5 - 1.0), theme::u32(theme::text()), &name);
                dl.pop_clip_rect();

                let off = (m.from - mouse.x).max(mouse.x - m.to).max(0.0);
                if hovered && (top..top + row_h).contains(&mouse.y) && off < 3.0 && under.is_none_or(|(.., o)| off < o) {
                    let ends = kind(&event.kind).is_some_and(|k| k.lasts) && !m.whole;
                    let part = match (ends, mouse.x) {
                        (true, x) if x > m.to - 4.0 => Part::End,
                        (true, x) if x < m.from + 4.0 => Part::Start,
                        _ => Part::Whole,
                    };
                    under = Some((m.at, part, off));
                }
            }

            y += *n as f32 * row_h + 2.0;
        }

        let inside = self.models.first().and_then(|m| m.playing(self.time)).map_or(0.0, |(_, t)| t);
        let x = to_x(inside.min(length));
        let head = theme::u32(theme::palette().highlight);
        dl.line(v2(x, origin.y), v2(x, origin.y + high.max(room.y)), head, 1.5);
        dl.triangle_filled(v2(x - 5.0, origin.y), v2(x + 5.0, origin.y), v2(x, origin.y + 7.0), head);

        if hovered
            && self.timeline.hold.is_none()
            && let Some((a, part, _)) = under
            && let Some(event) = at(&shown.events, a)
        {
            if part != Part::Whole {
                gui::set_mouse_cursor_resize_ew();
            }

            let when = match (always(event), event.end > event.start) {
                (true, _) => "all through".to_owned(),
                (_, true) => format!("{:.2} to {:.2} s", event.start, event.end),
                _ => format!("{:.2} s", event.start),
            };
            let hint = kind(&event.kind).map_or("", |k| k.hint);
            gui::set_tooltip(&format!("{}, {when}\n{hint}", called(event, sounds)));
        }

        if hovered && gui::is_mouse_clicked(0) {
            let grab = under.and_then(|(a, part, _)| {
                let event = at(&shown.events, a).filter(|e| !always(e))?;
                Some(Hold::Event(a, part, mouse_time - if part == Part::End { event.end } else { event.start }))
            });
            self.timeline.selected = under.map(|(a, ..)| a);
            self.timeline.hold = match (under, grab) {
                (Some(_), grab) => grab,
                (None, _) if mouse.x >= left - PAD => Some(Hold::Time),
                _ => None,
            };
            // Up to a move nothing changes but what is shown.
            if let Some(Hold::Event(a, ..)) = self.timeline.hold
                && let Some(start) = at(&shown.events, a).map(|e| e.start)
            {
                self.seek(start);
            }
        }

        if hovered && gui::is_mouse_clicked(1) {
            self.timeline.selected = under.map(|(a, ..)| a);
            self.timeline.menu_at = mouse_time;
            self.playing = false;
            gui::open_popup("##tl_menu");
        }

        match self.timeline.hold.filter(|_| active && gui::is_mouse_down(0)) {
            Some(Hold::Time) => self.seek(mouse_time),
            Some(Hold::Event(a, part, off)) if gui::io().MouseDragMaxDistanceSqr[0] > CLICK * CLICK => {
                // To the frames of the clip, which its movement has too.
                let time = mouse_time - off;
                let time = if gui::io().KeyShift { time } else { (time * fps).round() / fps };
                let old = self.timeline.shown.as_ref().and_then(|s| at(&s.events, a)).map(|e| (e.start, e.end));
                self.timeline.shift(a, part, time);
                let new = self.timeline.shown.as_ref().and_then(|s| at(&s.events, a)).map(|e| (e.start, e.end));
                if let Some((start, end)) = new.filter(|_| old != new) {
                    let meta = self.timeline.shown.as_ref().and_then(|s| s.events[0].clone());
                    self.preview_events(e, &clip, meta.as_ref());
                    self.seek(if part == Part::End { end } else { start });
                }
            }

            Some(Hold::Event(..)) => {}
            None => self.timeline.hold = None,
        }

        if gui::begin_popup("##tl_menu") {
            if let Some(a) = self.timeline.selected {
                if gui::menu_item(&format!("{}  Remove", icons::TRASH_2), Some("Del"), false, true) {
                    self.timeline.remove(a);
                }

                gui::separator();
            }

            gui::text_colored(theme::dim(), &format!("Add at {:.2} s", self.timeline.menu_at));
            if let Err(why) = self.add_menu(e, self.timeline.menu_at) {
                e.status(&why, true);
            }

            gui::end_popup();
        }
    }

    /// The selected event's values.
    fn draw_values(&mut self, e: &mut Editor, sounds: Option<&Sounds>) {
        let selected = self.timeline.selected;
        let Some((a, mut event)) = selected.and_then(|a| Some((a, at(&self.timeline.shown.as_ref()?.events, a)?.clone()))) else {
            gui::text_colored(theme::dim(), "No event is selected.");
            return;
        };
        let known: Option<&EventKind> = kind(&event.kind);
        let before = event.clone();
        if styled::section(known.map_or(event.kind.as_str(), |k| k.name), &[(icons::TRASH_2, "tl_remove", "Remove it (Del)", true)])
            .is_some()
        {
            self.timeline.remove(a);
            return;
        }

        let length = self.timeline.shown.as_ref().map_or(0.0, |s| s.length);
        if known.is_some_and(|k| k.always || k.lasts) {
            let mut through = always(&event);
            styled::row("All through", "It is there from the clip's beginning to its end");
            if gui::checkbox("##tl_through", &mut through) {
                let lasts = known.is_some_and(|k| k.lasts);
                // A moment at the very beginning is the same as all through.
                let start = 1e-3;
                (event.start, event.end) = if through { (0.0, 0.0) } else { (start, if lasts { length } else { start }) };
                self.timeline.moved = true;
            }
        }

        if !always(&event) {
            let lasts = known.is_some_and(|k| k.lasts);
            let r = styled::row(if lasts { "Start" } else { "Time" }, "Seconds into the clip");
            gui::set_next_item_width(r.width);
            if gui::drag_float("##tl_start", &mut event.start, 0.01, 0.0, length, "%.3f s") {
                event.end = if lasts { event.end.max(event.start) } else { event.start };
                self.timeline.moved = true;
            }

            if lasts {
                let r = styled::row("End", "Seconds into the clip");
                gui::set_next_item_width(r.width);
                gui::drag_float("##tl_end", &mut event.end, 0.01, event.start, length, "%.3f s");
            }
        }

        let all = fields(&event.kind, event.version.unwrap_or_default());
        for (k, value) in event.fields.iter_mut().enumerate() {
            let unknown = Field { name: "Value", hint: "What it does isn't known", meaning: Meaning::Number };
            self.draw_value(e, k, all.get(k).copied().unwrap_or(unknown), value, sounds);
        }

        if event.tag != before.tag || !event.tag.is_empty() {
            let r = styled::row("Only when", "The game takes it only then");
            gui::set_next_item_width(r.width);
            gui::input_text("##tl_tag", None, &mut event.tag, 64, 0);
        }

        if event == before {
            return;
        }

        self.timeline.doing = format!("Change {}", known.map_or(event.kind.as_str(), |k| k.name).to_lowercase());
        if let Some(s) = &mut self.timeline.shown
            && let Some(there) = at_mut(&mut s.events, a)
        {
            *there = event;
            let (clip, meta) = (s.paths[0].clone(), s.events[0].clone());
            self.preview_events(e, &clip, meta.as_ref());
        }
    }

    fn draw_value(&mut self, e: &Editor, k: usize, field: Field, value: &mut MetaField, sounds: Option<&Sounds>) {
        let row = styled::row(field.name, field.hint);
        let id = format!("##tl_value{k}");
        let picker = format!("tl_pick{k}");
        gui::set_next_item_width(row.width);
        match (field.meaning, value) {
            (Meaning::Sound, MetaField::U32(v)) => {
                let Some(sounds) = sounds else { return };
                let shown = sounds.items.get(*v as usize).map_or_else(|| v.to_string(), |i| i.name.clone());
                let picked = item_picker(&mut self.timeline.filters, &picker, &shown, &sounds.heard, row.width);
                if let Some(at) = picked.and_then(|p| sounds.items.iter().position(|i| i.key == p)) {
                    *v = at as u32;
                }
            }

            (Meaning::Choice(all), MetaField::U32(v)) => {
                let mut now = *v as i32;
                if gui::combo(&id, &mut now, all) {
                    *v = now as u32;
                }
            }

            (Meaning::Bone, MetaField::U32(v)) => {
                let bones = self.models.first().map_or(&[][..], |m| &m.man.rig.skeleton.bones);
                let items: Vec<Item> = ["None".to_owned()].iter().chain(bones).map(|b| Item { key: b.clone(), name: b.clone() }).collect();
                let shown = items.get(v.wrapping_add(1) as usize).map_or_else(|| v.to_string(), |i| i.name.clone());
                let picked = item_picker(&mut self.timeline.filters, &picker, &shown, &items, row.width);
                if let Some(at) = picked.and_then(|p| items.iter().position(|i| i.key == p)) {
                    *v = (at as u32).wrapping_sub(1);
                }
            }

            (_, MetaField::U32(v)) => {
                let mut now = *v as i32;
                if gui::input_int(&id, &mut now) {
                    *v = now as u32;
                }
            }

            (Meaning::Weight, MetaField::F32(v)) => _ = gui::slider_float(&id, v, 0.0, 1.0, "%.2f"),
            (Meaning::Seconds, MetaField::F32(v)) => _ = gui::drag_float(&id, v, 0.01, 0.0, 60.0, "%.2f s"),
            (Meaning::Metres, MetaField::F32(v)) => _ = gui::drag_float(&id, v, 0.005, 0.0, 0.0, "%.3f m"),
            (Meaning::Scale, MetaField::F32(v)) => _ = gui::drag_float(&id, v, 0.01, 0.01, 100.0, "%.2f x"),
            (_, MetaField::F32(v)) => _ = gui::drag_float(&id, v, 0.005, 0.0, 0.0, "%.3f"),
            (Meaning::Flag, MetaField::Str(v)) => {
                let mut on = v.eq_ignore_ascii_case("true");
                if gui::checkbox(&id, &mut on) {
                    *v = on.to_string();
                }
            }

            (Meaning::Words(all), MetaField::Str(v)) => {
                if gui::begin_combo(&id, v) {
                    for word in all {
                        if gui::selectable(word, word == v, 0) {
                            (*word).clone_into(v);
                        }
                    }

                    gui::end_combo();
                }
            }

            (Meaning::Clip | Meaning::Model | Meaning::Effect, MetaField::Str(v)) => {
                let clear = field.meaning == Meaning::Clip && !v.is_empty();
                let wide = if clear { row.width - gui::frame_height() - gui::item_spacing().x } else { row.width };
                let shown = if v.is_empty() { "None".to_owned() } else { called_file(v) };
                self.timeline.lists(e);
                let Timeline { lists, filters, .. } = &mut self.timeline;
                let lists = lists.as_ref();
                let items = || -> std::borrow::Cow<'_, [Item]> {
                    lists
                        .map_or(&[][..], |l| match field.meaning {
                            Meaning::Clip => &l.clips,
                            Meaning::Model => &l.models,
                            _ => &l.effects,
                        })
                        .into()
                };
                if let Some(picked) = item_picker_of(filters, &picker, &shown, items, wide) {
                    *v = picked;
                }

                if gui::is_item_hovered() && !v.is_empty() {
                    gui::set_tooltip(v);
                }

                if clear {
                    gui::same_line();
                    if styled::icon_button(icons::X, &picker, "None") {
                        v.clear();
                    }
                }
            }

            (_, MetaField::Str(v)) => _ = gui::input_text(&id, None, v, 256, 0),
        }
    }
}

/// A file as a table names it, without folders and ending.
fn called_file(path: &str) -> String {
    let file = file_path(path);
    file_name(&file).split('.').next().unwrap_or_default().to_owned()
}

// ---- the scripts

const USAGE: &str = "usage: unit_event list | add <kind> <time> | move <n> <start> [end] | set <n> <field> <value> | remove <n> | steps | \
                     like <action> | sounds | whose | for <unit|all> | back";

impl UnitTool {
    /// The event of a number: as `list` counts them.
    fn numbered(&self, n: Option<&String>) -> Result<At, String> {
        let shown = self.timeline.shown.as_ref().ok_or("no animation is played")?;
        let n: usize = n.and_then(|n| n.parse().ok()).ok_or(USAGE)?;
        all(&shown.events).nth(n).map(|(a, _)| a).ok_or_else(|| format!("there is no event {n}"))
    }

    pub(super) fn event_command(&mut self, e: &mut Editor, args: &[String]) -> Result<String, String> {
        self.show_clip(e);
        let time = |k: usize| args.get(k).and_then(|t| t.parse::<f32>().ok());
        let said = match args.first().map(String::as_str) {
            Some("list") => {
                let sounds = self.timeline.sounds(e);
                let shown = self.timeline.shown.as_ref().ok_or("no animation is played")?;
                let lines = all(&shown.events).enumerate().map(|(n, (a, ev))| {
                    format!("{n} {} {:.3}-{:.3} {}", ["event", "sound"][a.0], ev.start, ev.end, called(ev, sounds.as_deref()))
                });
                let head = format!("{} ({:.3} s)", shown.paths[0], shown.length);
                return Ok(std::iter::once(head).chain(lines).collect::<Vec<_>>().join("\n"));
            }

            Some("whose") => {
                if !self.timeline.uses.ready() && self.catalog.is_some() {
                    return Err("who uses which events isn't read yet".to_owned());
                }

                let s = self.timeline.shown.as_ref().ok_or("no animation is played")?;
                let others = s.others.as_ref().filter(|o| !o.none()).map(|o| format!("; {}", o.told())).unwrap_or_default();
                let back = if s.games.clone().flatten().is_some() { "; the game's can be put back" } else { "" };
                let made = if s.moves { " (new)" } else { "" };
                return Ok(format!("{:?}; named {:?}; a change goes to {:?}{made}{back}{others}", s.whose, s.named, &s.paths[1..]));
            }

            Some("for") => {
                let all = match args.get(1).map(String::as_str) {
                    Some("unit") => false,
                    Some("all") => true,
                    _ => return Err(USAGE.to_owned()),
                };
                self.set_events_for_all(e, all);
                self.show_clip(e);
                return Ok("set".to_owned());
            }

            Some("back") => {
                let games = self.timeline.shown.as_ref().and_then(|s| s.games.clone().flatten());
                self.name_games_events(e, games.ok_or("they are the game's, or the game has none")?);
                return Ok("put back".to_owned());
            }

            Some("sounds") => {
                let (score, _) = self.score(e).ok_or("no animation is played")?;
                let vfs = e.vfs().cloned().ok_or("the game's files aren't read")?;
                let (long, loud, missing) = crate::speaker::measure(&vfs, &score);
                return Ok(format!(
                    "{} sounds in {:.2} s; two rounds are {long:.2} s, at most {loud:.3} loud; nothing heard of: {}",
                    score.cues.len(),
                    score.length,
                    if missing.is_empty() { "none".to_owned() } else { missing.join(", ") }
                ));
            }

            Some("add") => {
                self.timeline.add(e, args.get(1).ok_or(USAGE)?, time(2).ok_or(USAGE)?)?;
                "added".to_owned()
            }

            Some("move") => {
                let a = self.numbered(args.get(1))?;
                self.timeline.selected = Some(a);
                self.timeline.shift(a, Part::Whole, time(2).ok_or(USAGE)?);
                if let Some(end) = time(3) {
                    self.timeline.shift(a, Part::End, end);
                }

                "moved".to_owned()
            }

            Some("set") => {
                let a = self.numbered(args.get(1))?;
                let (k, value) = (args.get(2).and_then(|k| k.parse::<usize>().ok()).ok_or(USAGE)?, args.get(3).ok_or(USAGE)?);
                let shown = self.timeline.shown.as_mut().ok_or("no animation is played")?;
                let field =
                    at_mut(&mut shown.events, a).and_then(|ev| ev.fields.get_mut(k)).ok_or_else(|| format!("it has no field {k}"))?;
                match field {
                    MetaField::U32(v) => *v = value.parse::<i64>().map_err(|why| why.to_string())? as u32,
                    MetaField::F32(v) => *v = value.parse().map_err(|why| format!("{why}"))?,
                    MetaField::Str(v) => v.clone_from(value),
                }

                self.timeline.selected = Some(a);
                "Change event".clone_into(&mut self.timeline.doing);
                "changed".to_owned()
            }

            Some("remove") => {
                let a = self.numbered(args.get(1))?;
                self.timeline.remove(a);
                "removed".to_owned()
            }

            Some("steps") => format!("{} footsteps", self.put_steps(e)?),
            Some("like") => {
                self.take_events(e, args.get(1).ok_or(USAGE)?)?;
                "taken".to_owned()
            }

            _ => return Err(USAGE.to_owned()),
        };
        self.keep_changes(e);
        Ok(said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(times: &[(&str, f32, f32)]) -> Events {
        let entry = |(id, start, end): &(&str, f32, f32)| MetaEntry { start: *start, end: *end, ..new_event(id, 0.0).unwrap() };
        [Some(Meta { version: 2, entries: times.iter().map(entry).collect() }), None]
    }

    #[test]
    fn marks_that_would_cover_each_other_are_in_rows() {
        let e = events(&[
            ("WEAPON_ON", 0.0, 0.0),
            ("WEAPON_ON", 0.5, 1.0),
            ("WEAPON_ON", 0.9, 1.5),
            ("WEAPON_ON", 1.6, 1.8),
            ("BLOOD", 0.5, 1.0),
        ]);
        let (marks, n) = rows(&e, Group::Weapons, |t| t * 100.0, 2.0);
        assert_eq!(n, 3);
        assert_eq!(
            marks.iter().map(|m| (m.at.1, m.row, m.whole)).collect::<Vec<_>>(),
            [(0, 0, true), (1, 1, false), (2, 2, false), (3, 1, false)]
        );
        assert_eq!(rows(&e, Group::Clips, |t| t, 2.0).1, 1, "a lane without any is as high as one row");
    }

    #[test]
    fn a_moved_event_goes_among_the_others() {
        let events = events(&[("LHAND_POSE", 0.1, 0.1), ("LHAND_POSE", 0.4, 0.4), ("WEAPON_ON", 0.5, 0.9)]);
        let shown = Shown {
            paths: Default::default(),
            named: Default::default(),
            whose: Whose::Shared,
            others: None,
            moves: false,
            games: None,
            files: Default::default(),
            saved: events.clone(),
            events,
            damaged: false,
            length: 1.0,
            fps: 20.0,
        };
        let mut t = Timeline { shown: Some(shown), selected: Some((0, 0)), ..Timeline::default() };
        t.shift((0, 0), Part::Whole, 3.0);
        t.settle();
        assert_eq!(t.selected, Some((0, 2)), "not past the clip's end");
        t.shift((0, 1), Part::Start, 2.0);
        let times = |t: &Timeline| all(&t.shown.as_ref().unwrap().events).map(|(_, e)| (e.start, e.end)).collect::<Vec<_>>();
        assert_eq!(times(&t), [(0.4, 0.4), (0.9, 0.9), (1.0, 1.0)], "its start stays before its end");
        t.put(new_event("RHAND_POSE", 0.6).unwrap()).unwrap_err();
        t.shown.as_mut().unwrap().paths = ["c.anim", "c.meta", ""].map(str::to_owned);
        t.put(new_event("SOUND_TRIGGER", 0.6).unwrap()).unwrap();
        assert_eq!(t.selected, Some((0, 1)), "without a file of sounds it goes with the others");
        t.remove((0, 1));
        assert_eq!((times(&t).len(), t.selected), (3, None));
    }

    #[test]
    fn sounds_are_called_without_their_numbers() {
        assert_eq!(spoken("11_Footstep_Walk_1_L"), "Footstep Walk 1 L");
    }
}
