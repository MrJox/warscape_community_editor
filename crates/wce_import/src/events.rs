//! What happens during a clip: its sounds (`<clip>.snd.meta`) and all else (`<clip>.meta`), beside its `.cs2` in the project and beside its
//! `.anim` in the game. An artist's own come along when the clip is imported. For a clip that takes the place of another they are made of
//! the other's ([`fit`]): at the same share of the new clip, and the footsteps where the new clip's feet land ([`steps`]). [`keep`] stores
//! what was edited since.

use std::collections::BTreeSet;
use std::sync::Arc;

use wce_formats::anim::Animation;
use wce_formats::anim_events::new_event;
use wce_formats::anim_meta::{Meta, MetaEntry, MetaField};

use crate::hash;
use crate::import::{Change, Outcome};
use crate::motion::{Place, onto};
use crate::problem::Problem;
use crate::publish::{all_or_none, output};
use crate::settings::{Entry, Kind, Project, loose_path};

/// How the names of the two files end, in the order of [`Events`].
pub const ENDINGS: [&str; 2] = [".meta", ".snd.meta"];

/// The version of the files the game has.
const VERSION: u32 = 2;

/// A clip's two files, the sounds last: None, there is no such file.
pub type Events = [Option<Meta>; 2];

/// The same as they are on the disk.
pub type EventFiles = [Option<Arc<[u8]>>; 2];

/// Which of the two a file is by its name.
pub fn which(name: &str) -> Option<usize> {
    let name = name.to_ascii_lowercase();
    ENDINGS.iter().rposition(|e| name.ends_with(e))
}

/// The name without the ending of events: `walk.snd.meta` is of `walk`.
pub fn stem(name: &str) -> &str {
    which(name).map_or(name, |k| &name[..name.len() - ENDINGS[k].len()])
}

/// The game's paths of a clip's two files, by its own.
pub fn paths(clip: &str) -> [String; 2] {
    let stem = clip.strip_suffix(".anim").unwrap_or(clip);
    ENDINGS.map(|e| format!("{stem}{e}"))
}

/// Reads the two files; one that is damaged counts as none.
pub fn decode(files: &EventFiles) -> Events {
    [0, 1].map(|k| files[k].as_ref().and_then(|b| Meta::decode(b)))
}

/// The two files of these events: none for one without any.
pub fn encode(events: &Events) -> EventFiles {
    [0, 1].map(|k| events[k].as_ref().filter(|m| !m.entries.is_empty()).map(|m| m.encode().into()))
}

/// A foot that lands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub time: f32,
    pub right: bool,
}

/// How fast a clip takes who plays it along the ground, in metres a second.
pub fn speed(clip: &Animation) -> f32 {
    let root = |f: Option<&Vec<Place>>| f.and_then(|f| f.first()).map_or([0.0; 3], |p| p.0);
    let (a, b) = (root(clip.frames.first()), root(clip.frames.last()));
    (a[0] - b[0]).hypot(a[2] - b[2]) / clip.duration().max(1e-3)
}

/// From this speed on a clip is one of moving along, played over and over: its first step may begin before it does.
const MOVING: f32 = 0.6;

/// From this speed on it is a run.
const RUNNING: f32 = 2.6;

/// How long before the foot is still its sound begins, as the median of the game's own clips has it.
const EARLY: f32 = 0.045;

/// Where the feet of a clip land: a foot that was swinging comes to rest near the ground. None without the two feet of a man. The clip is on
/// its skeleton ([`Animation::on_skeleton`]), whose pose tells how high a foot is that stands. Against the sounds of the game's own clips:
/// `examples/events_check.rs`.
pub fn steps(clip: &Animation, skeleton: &Animation) -> Vec<Step> {
    let bones = ["bn_leftfoot", "bn_lefttoebase", "bn_rightfoot", "bn_righttoebase"];
    let all = |a: &Animation| bones.map(|b| a.bones.iter().position(|n| n == b));
    let ([Some(a), Some(b), Some(c), Some(d)], Some(rest)) = (all(clip), skeleton.frames.first()) else { return vec![] };
    let [Some(ra), Some(rb), Some(rc), Some(rd)] = all(skeleton) else { return vec![] };
    let n = clip.frames.len();
    if n < 3 {
        return vec![];
    }

    let (moving, dt) = (speed(clip) > MOVING, clip.duration() / (n - 1) as f32);
    let (swings, rests, near) = if moving { (1.2, 0.8, 0.1) } else { (0.8, 0.5, 0.06) };
    let places: Vec<Vec<Place>> = clip.frames.iter().map(|f| placed(f, &clip.parents)).collect();
    let stands = placed(rest, &skeleton.parents);

    // How fast a bone is at a frame, and how high above where it is when he stands.
    let at = |bone: usize, rest: usize, k: usize| {
        let (p, q) = (places[k.saturating_sub(1)][bone].0, places[(k + 1).min(n - 1)][bone].0);
        let span = ((k + 1).min(n - 1) - k.saturating_sub(1)) as f32 * dt;
        let moved = (0..3).map(|i| (q[i] - p[i]).powi(2)).sum::<f32>().sqrt();
        (moved / span.max(1e-6), places[k][bone].0[1] - stands[rest].0[1])
    };
    let mut out = vec![];
    for (right, foot, toe) in [(false, (a, ra), (b, rb)), (true, (c, rc), (d, rd))] {
        let mut swinging = false;

        // A clip that is played over and over goes on from its end.
        for k in if moving { 0 } else { n }..2 * n {
            let ((v, y), (w, z)) = (at(foot.0, foot.1, k % n), at(toe.0, toe.1, k % n));
            let (speed, height) = (v.min(w), y.min(z));
            if speed > swings {
                swinging = true;
            } else if swinging && speed < rests && height < near {
                swinging = false;
                if k >= n {
                    out.push(Step { time: ((k - n) as f32 * dt - EARLY).max(0.0), right });
                }
            }
        }
    }

    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    out
}

/// Where each bone is, from where it is on its parent.
fn placed(frame: &[Place], parents: &[i32]) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::with_capacity(frame.len());
    for (i, &place) in frame.iter().enumerate() {
        let parent = parents.get(i).and_then(|&p| usize::try_from(p).ok()).and_then(|p| out.get(p));
        out.push(parent.map_or(place, |&p| onto(place, p)));
    }

    out
}

/// The game's footsteps, as rows of its table of sounds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Footsteps {
    /// Left and right.
    walk: Option<[u32; 2]>,
    run: Option<[u32; 2]>,
    light: Option<[u32; 2]>,
    all: BTreeSet<u32>,
}

impl Footsteps {
    /// By the names of the rows, in their order (`11_Footstep_Walk_1_L`).
    pub fn of<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let mut out = Self::default();
        let mut sides: [[Option<u32>; 2]; 2] = [[None; 2]; 2];
        for (row, name) in names.into_iter().enumerate() {
            let (row, name) = (row as u32, name.to_ascii_lowercase());
            if !name.contains("footstep") {
                continue;
            }

            out.all.insert(row);
            let side = [name.ends_with("_l"), name.ends_with("_r")].iter().position(|s| *s);
            match (["walk", "run"].iter().position(|g| name.contains(g)), side) {
                (Some(gait), Some(side)) => _ = sides[gait][side].get_or_insert(row),
                _ if name.contains("light") => out.light = out.light.or(Some([row; 2])),
                _ => {}
            }
        }

        let both = |s: [Option<u32>; 2]| Some([s[0]?, s[1]?]);
        (out.walk, out.run) = (both(sides[0]), both(sides[1]));
        out
    }

    pub fn is(&self, e: &MetaEntry) -> bool {
        e.kind == "SOUND_TRIGGER" && e.u32(0).is_some_and(|row| self.all.contains(&row))
    }

    /// Those that most of some footsteps are of; without any, by how fast the clip goes.
    fn like<'a>(&self, old: impl IntoIterator<Item = &'a MetaEntry>, speed: f32) -> Option<[u32; 2]> {
        let mut count = [0usize; 3];
        let kinds = [self.walk, self.run, self.light];
        for row in old.into_iter().filter_map(|e| e.u32(0)) {
            // The third and fourth steps of a gait are called as the first two are, and follow them.
            let near = |k: &Option<[u32; 2]>| k.is_some_and(|[a, _]| (a..a + 4).contains(&row));
            if let Some(k) = kinds.iter().rposition(near) {
                count[k] += 1;
            }
        }

        let most = (0..3).rev().max_by_key(|&k| count[k]).filter(|&k| count[k] > 0);
        kinds[most.unwrap_or(usize::from(speed > RUNNING))].or(self.walk).or(self.light)
    }
}

/// Puts an event where its time tells, after those of the same time.
pub fn insert(meta: &mut Meta, e: MetaEntry) -> usize {
    let at = meta.entries.iter().position(|o| o.start > e.start).unwrap_or(meta.entries.len());
    meta.entries.insert(at, e);
    at
}

/// A file of events with none in it.
pub fn empty() -> Meta {
    Meta { version: VERSION, entries: vec![] }
}

/// Takes the footsteps out of a clip's events and puts these in, in the files that had some, or else with the sounds.
pub fn with_steps(events: &mut Events, steps: &[Step], speed: f32, sounds: &Footsteps) {
    let had: [Vec<MetaEntry>; 2] =
        [0, 1].map(|k| events[k].iter_mut().flat_map(|m| m.entries.extract_if(.., |e| sounds.is(e)).collect::<Vec<_>>()).collect());
    let none = had.iter().all(Vec::is_empty);
    let Some(rows) = sounds.like(had.iter().flatten(), speed) else { return };
    for k in (0..2).filter(|&k| !had[k].is_empty() || none && k == 1) {
        let meta = events[k].get_or_insert_with(empty);
        for s in steps {
            let Some(mut e) = new_event("SOUND_TRIGGER", s.time) else { continue };
            e.fields[0] = MetaField::U32(rows[usize::from(s.right)]);
            insert(meta, e);
        }
    }
}

/// The events of a clip for another that takes its place: all at the same share of the new one, but for the footsteps, which are where its
/// feet land. If none of its feet do, the old footsteps stay.
pub fn fit(old: &Events, length: f32, clip: &Animation, skeleton: &Animation, sounds: &Footsteps) -> Events {
    let mut out = old.clone();
    if length > 1e-3 && clip.duration() > 1e-3 {
        let by = clip.duration() / length;
        for e in out.iter_mut().flatten().flat_map(|m| &mut m.entries) {
            (e.start, e.end) = (e.start * by, e.end * by);
        }
    }

    if out.iter().flatten().flat_map(|m| &m.entries).any(|e| sounds.is(e)) {
        let steps = steps(clip, skeleton);
        if !steps.is_empty() {
            with_steps(&mut out, &steps, speed(clip), sounds);
        }
    }

    out
}

/// Keeps the events of an imported clip, by the game's path of it: its files in the game, the ones beside its source, which the team gets,
/// and what the import knows of them. None: the clip isn't an import's.
///
/// # Errors
///
/// A file can't be written: all are as they were.
pub fn keep(project: &Project, clip: &str, files: &EventFiles) -> Result<Option<Outcome>, String> {
    let of = |o: &Entry| o.file.eq_ignore_ascii_case(clip);
    let all = project.imports().into_iter().filter_map(|(p, f)| Some((p, f.ok()?)));
    let Some((settings, mut file)) = all.into_iter().find(|(_, f)| f.outputs.iter().any(of)) else { return Ok(None) };
    let name = project.asset_name(&settings);
    let before = file.recipe();
    let scene = file.sources.first().map(|s| s.file.clone()).ok_or("the import has no source")?;
    let scene = crate::names::split(&scene).0.to_owned();
    let mut outcome = Outcome { asset: name.clone(), kind: Some(file.kind), ..Outcome::default() };
    let mut writes = vec![];
    for (k, game) in paths(&clip.to_ascii_lowercase()).into_iter().enumerate() {
        let is = |e: &Entry| which(&e.file) == Some(k);
        let source = file.sources.iter().find(|e| is(e)).map_or_else(|| format!("{scene}{}", ENDINGS[k]), |e| e.file.clone());
        file.sources.retain(|e| !is(e));
        file.outputs.retain(|e| !is(e));
        let bytes = files[k].clone();
        if let Some(b) = &bytes {
            file.sources.push(Entry { file: source.clone(), hash: hash(b) });
            file.outputs.push(Entry { file: game.clone(), hash: hash(b) });
            outcome.written.push(game.clone());
        } else if loose_path(project, &game)?.exists() {
            outcome.deleted.push(game.clone());
        }

        for (path, order) in [(settings.with_file_name(source), 0), (loose_path(project, &game)?, 1)] {
            if bytes.is_some() || path.exists() {
                writes.push((path, bytes.clone(), order));
            }
        }
    }

    writes.push((settings, Some(file.text().into_bytes().into()), 2));
    let after: Vec<Option<String>> = writes.iter().map(|w| w.1.as_ref().map(|b| hash(b))).collect();
    let undo = all_or_none(writes.into_iter().map(|(p, b, order)| output(p, b, order)).collect(), project)?;
    outcome.changes = undo.0.into_iter().zip(after).map(|((path, before), after)| Change { path, before, after }).collect();

    // Files that others made of the import stay to be made here.
    let remembered = project.remember(|m| {
        outcome.originals = m.originals.get(&name).cloned();
        outcome.built = m.built.get(&name).cloned();
        if let Some(built) = m.built.get_mut(&name).filter(|b| b.recipe == before) {
            built.recipe = file.recipe();
            built.files.retain(|f, _| which(f).is_none());
            built.files.extend(file.outputs.iter().filter(|o| which(&o.file).is_some()).map(|o| (o.file.clone(), o.hash.clone())));
        }
    });
    if let Err(e) = remembered {
        outcome.problems.push(Problem::warning(e));
    }

    Ok(Some(outcome))
}

/// If a source is a clip's events: they aren't what it was made of, and are edited in the project.
pub(crate) fn of_clip(kind: Kind, source: &str) -> bool {
    matches!(kind, Kind::Clip | Kind::Ready) && which(source).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 8] = [
        "empty_slot",
        "11_Limb_Slow",
        "11_Footstep_Walk_1_L",
        "11_Footstep_Walk_2_R",
        "11_Footstep_Walk_3_L",
        "12_Footstep_Run_1_L",
        "12_Footstep_Run_2_R",
        "10_Footstep_Light",
    ];

    fn sound(time: f32, row: u32) -> MetaEntry {
        let mut e = new_event("SOUND_TRIGGER", time).unwrap();
        e.fields[0] = MetaField::U32(row);
        e
    }

    fn told(m: &Option<Meta>) -> Vec<(f32, u32)> {
        m.iter().flat_map(|m| &m.entries).map(|e| (e.start, e.u32(0).unwrap())).collect()
    }

    /// A man of two legs that are only feet, who lifts one after the other: 21 frames of a tenth of a second.
    fn man(goes: f32) -> (Animation, Animation) {
        let bones = ["root", "bn_leftfoot", "bn_lefttoebase", "bn_rightfoot", "bn_righttoebase"].map(str::to_owned).to_vec();
        let still = [0.0, 0.0, 0.0, 1.0];
        let frame = |k: usize| {
            // A foot is in the air for eight frames, and goes twice as far as the man then.
            let foot = |from: usize| {
                let t = (k.saturating_sub(from) as f32 / 8.0).min(1.0);
                [0.0, 0.07 + 0.3 * (t * std::f32::consts::PI).sin(), goes * 2.0 * t - goes * k as f32 / 10.0]
            };
            let root = ([0.0, 0.0, goes * k as f32 / 10.0], still);
            vec![root, (foot(0), still), ([0.0, -0.06, 0.1], still), (foot(10), still), ([0.0, -0.06, 0.1], still)]
        };
        let made = |frames: Vec<_>| Animation {
            fps: 10.0,
            end: (frames.len() - 1) as f32 / 10.0,
            bones: bones.clone(),
            parents: vec![-1, 0, 1, 0, 3],
            tracked: vec![(true, true); 5],
            frames,
            ..Animation::default()
        };
        (made((0..=20).map(frame).collect()), made(vec![frame(0)]))
    }

    #[test]
    fn feet_are_heard_where_they_land() {
        let (clip, skeleton) = man(1.0);
        assert!((speed(&clip) - 1.0).abs() < 1e-3);
        let found = steps(&clip, &skeleton);
        assert_eq!(found.iter().map(|s| s.right).collect::<Vec<_>>(), [false, true], "{found:?}");
        assert!((found[0].time - 0.8).abs() < 0.16 && (found[1].time - 1.8).abs() < 0.16, "{found:?}");
        let mut horse = clip.clone();
        horse.bones[1] = "bn_hoof".to_owned();
        assert!(steps(&horse, &skeleton).is_empty(), "no two feet");
    }

    #[test]
    fn footsteps_are_known_by_their_names() {
        let f = Footsteps::of(NAMES);
        assert_eq!((f.walk, f.run, f.light), (Some([2, 3]), Some([5, 6]), Some([7, 7])));
        assert!(f.is(&sound(0.0, 4)) && !f.is(&sound(0.0, 1)));
        assert_eq!(f.like([&sound(0.0, 5), &sound(0.0, 6), &sound(0.0, 2)], 0.0), Some([5, 6]));
        assert_eq!((f.like([], 1.0), f.like([], 4.0)), (Some([2, 3]), Some([5, 6])), "by the speed");
        assert_eq!(Footsteps::of(["walk"]).like([], 1.0), None);
    }

    #[test]
    fn a_clip_in_the_place_of_another_has_its_events() {
        let (clip, skeleton) = man(1.0);
        let sounds = Footsteps::of(NAMES);
        let hand = new_event("RHAND_POSE", 0.25).unwrap();
        let held = new_event("WEAPON_RHAND", 0.0).unwrap();
        let old = [
            Some(Meta { entries: vec![held.clone(), hand], ..empty() }),
            Some(Meta { entries: vec![sound(0.1, 2), sound(0.5, 1), sound(0.6, 3)], ..empty() }),
        ];
        let new = fit(&old, 1.0, &clip, &skeleton, &sounds);
        let all = &new[0].as_ref().unwrap().entries;
        assert_eq!((all[0].clone(), all[1].start), (held, 0.5), "twice as long; what is there all through has no time");
        let heard = told(&new[1]);
        assert_eq!(heard.iter().map(|h| h.1).collect::<Vec<_>>(), [2, 1, 3], "{heard:?}");
        assert!((heard[0].0 - 0.8).abs() < 0.16 && heard[1].0 == 1.0, "{heard:?}");

        // Of the same length and without footsteps, they are the same files.
        let quiet = [old[0].clone(), Some(Meta { entries: vec![sound(0.5, 1)], ..empty() })];
        assert_eq!(encode(&fit(&quiet, 2.0, &clip, &skeleton, &sounds)), encode(&quiet));

        // One that stands still keeps the old footsteps.
        let mut still = clip.clone();
        still.frames = vec![clip.frames[0].clone(); 21];
        assert_eq!(told(&fit(&old, 2.0, &still, &skeleton, &sounds)[1]), told(&old[1]));
    }

    #[test]
    fn the_files_are_told_by_their_names() {
        assert_eq!((which("A/Walk.SND.META"), which("walk.meta"), which("walk.anim")), (Some(1), Some(0), None));
        assert_eq!((stem("Walk.snd.meta"), stem("Walk.meta")), ("Walk", "Walk"));
        assert_eq!(paths("a/walk.anim"), ["a/walk.meta", "a/walk.snd.meta"]);
    }
}
