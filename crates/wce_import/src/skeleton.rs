//! The game's skeletons, and which of them a skinned part was made for.
//!
//! A model's vertices name bones by their number in the skeleton, and the game moves them from the skeleton's own pose: a part made for
//! another skeleton is torn apart. The parts of men fit three of the game's by their bones' names alone (`rome_man_game`, `rome_man` and
//! `female_cine`), so the one of ordinary battles comes first, and a dialog offers the others.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock, PoisonError};

use wce_formats::anim::{Animation, BoneLocal};

use crate::geometry::{self, IDENTITY, Matrix, times, transform};

/// The game's folder of the skeletons.
pub const FOLDER: &str = "animations/skeletons";

/// Skeletons whose models have four bones a vertex, not two. Their `.bone_table`, which says so, is in no pack: these are the ones the
/// game's own models have it for.
const FOUR_BONES: [&str; 4] = ["rome_man", "female_cine", "roman_dignitary_male", "carroballista_roman01"];

/// A mesh is stored half a turn about the up axis from how the scene has it, as the skeletons are.
pub const HALF_TURN: Matrix = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

#[derive(Clone, Debug, Default)]
pub struct Skeleton {
    pub name: String,

    /// The bones' names in lower case; their places in the list are the numbers a model has.
    pub bones: Vec<String>,

    /// Where each bone is in the pose the models are made in.
    pub places: Vec<Matrix>,

    /// The most bones a vertex moves with.
    pub most: usize,
}

impl Skeleton {
    /// Reads a skeleton's `.anim`.
    pub fn read(name: &str, bytes: &[u8]) -> Option<Self> {
        let anim = Animation::decode(bytes, 1)?;
        let pose = anim.frames.first()?;
        let mut places: Vec<Matrix> = vec![];
        for (&(place, turn), &parent) in pose.iter().zip(&anim.parents) as std::iter::Zip<std::slice::Iter<'_, BoneLocal>, _> {
            let own = transform(place, turn, [1.0; 3]);
            let parent = usize::try_from(parent).ok().and_then(|p| places.get(p)).copied().unwrap_or(IDENTITY);
            places.push(times(&own, &parent));
        }

        let bones: Vec<String> = anim.bones.iter().map(|b| b.to_ascii_lowercase()).collect();
        let most = if FOUR_BONES.contains(&name) { 4 } else { 2 };
        (places.len() == bones.len() && bones.len() <= 256).then(|| Self { name: name.to_owned(), bones, places, most })
    }

    pub fn bone(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.eq_ignore_ascii_case(name))
    }
}

/// Reads the files of the skeletons: each one's name and `.anim`.
type Load = Box<dyn FnOnce() -> Vec<(String, Vec<u8>)> + Send>;

/// The skeletons there are, read when they are first needed.
pub struct Skeletons {
    load: Mutex<Option<Load>>,
    all: OnceLock<Vec<Skeleton>>,
}

impl std::fmt::Debug for Skeletons {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Skeletons({:?})", self.all.get().map(Vec::len))
    }
}

impl Default for Skeletons {
    fn default() -> Self {
        Self::new(Vec::new)
    }
}

/// How well a skeleton fits a scene, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Fit {
    /// Its bones that the scene doesn't have.
    missing: usize,

    /// How far its bones are from the scene's, in steps of 5 cm.
    apart: u32,
    four_bones: bool,
    bones: usize,
}

/// What a scene's mesh moves with: the bones its vertices name, and every bone the scene has with where it is.
#[derive(Clone, Debug, Default)]
pub struct Rig {
    pub used: Vec<String>,
    pub all: Vec<(String, [f32; 3])>,
}

impl Skeletons {
    pub fn new(load: impl FnOnce() -> Vec<(String, Vec<u8>)> + Send + 'static) -> Self {
        Self { load: Mutex::new(Some(Box::new(load))), all: OnceLock::new() }
    }

    pub fn all(&self) -> &[Skeleton] {
        self.all.get_or_init(|| {
            let read = |(name, bytes): (String, Vec<u8>)| Skeleton::read(&name, &bytes);
            let load = self.load.lock().unwrap_or_else(PoisonError::into_inner).take();
            let mut all: Vec<Skeleton> = load.map(|load| load()).unwrap_or_default().into_iter().filter_map(read).collect();
            all.sort_by(|a, b| a.name.cmp(&b.name));
            all
        })
    }

    pub fn find(&self, name: &str) -> Option<&Skeleton> {
        self.all().iter().find(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// The skeletons with every bone a rig's mesh moves with, the likeliest first, and whether the first one is sure: the scene has all of
    /// its bones, or there is no other.
    pub fn fitting(&self, rig: &Rig) -> (Vec<&Skeleton>, bool) {
        let names: HashSet<&str> = rig.all.iter().map(|b| b.0.as_str()).collect();
        let mut found: Vec<(Fit, &Skeleton)> = vec![];
        for s in self.all().iter().filter(|s| rig.used.iter().all(|u| s.bone(u).is_some())) {
            let missing = s.bones.iter().filter(|b| !names.contains(b.as_str())).count();
            let fit = Fit { missing, apart: (apart(s, rig) * 20.0) as u32, four_bones: s.most > 2, bones: s.bones.len() };
            found.push((fit, s));
        }

        found.sort_by_key(|f| f.0);
        let sure = found.len() == 1 || found.first().is_some_and(|f| f.0.missing == 0);
        (found.into_iter().map(|f| f.1).collect(), sure)
    }
}

/// The furthest that a bone the mesh moves with is from the skeleton's, in metres.
pub fn apart(skeleton: &Skeleton, rig: &Rig) -> f32 {
    let far = |name: &String| {
        let there = rig.all.iter().find(|b| b.0 == *name)?.1;
        let place = &skeleton.places[skeleton.bone(name)?];
        let here = [0, 1, 2].map(|i| place[3][i] as f32);
        Some(geometry::length(geometry::minus(there, here)))
    };
    rig.used.iter().filter_map(far).fold(0.0, f32::max)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use wce_formats::anim::RawAnim;

    /// A skeleton's file: each bone 1 m above the last.
    pub(crate) fn file(bones: &[&str]) -> Vec<u8> {
        let n = bones.len();
        let anim = RawAnim {
            table_version: 0,
            fps: 20.0,
            skeleton: "x".to_owned(),
            end: 0.0,
            bones: bones.iter().map(|&b| b.to_owned()).collect(),
            parents: (0..n as i32).map(|i| i - 1).collect(),
            translation_track: (0..n as i32).collect(),
            rotation_track: (0..n as i32).collect(),
            translations: vec![vec![[0.0, 1.0, 0.0]; n]],
            rotations: vec![vec![[0, 0, 0, 32767]; n]],
            tail: vec![],
        };
        anim.encode()
    }

    fn rig(used: &[&str], all: &[&str]) -> Rig {
        let place = |(i, b): (usize, &&str)| ((*b).to_owned(), [0.0, i as f32 + 1.0, 0.0]);
        Rig { used: used.iter().map(|&u| u.to_owned()).collect(), all: all.iter().enumerate().map(place).collect() }
    }

    #[test]
    fn the_battle_skeleton_comes_before_the_cinematic_one() {
        let all = Skeletons::new(|| {
            vec![
                ("rome_man".to_owned(), file(&["hips", "head", "jaw"])),
                ("rome_man_game".to_owned(), file(&["hips", "head"])),
                ("horse".to_owned(), file(&["hips", "tail"])),
                ("damaged".to_owned(), vec![1, 2, 3]),
            ]
        });
        assert_eq!(all.all().len(), 3);
        let names = |r: &Rig| {
            let (found, sure) = all.fitting(r);
            (found.iter().map(|s| s.name.clone()).collect::<Vec<_>>(), sure)
        };
        let two = |a: &str, b: &str| vec![a.to_owned(), b.to_owned()];
        assert_eq!(names(&rig(&["head"], &["hips", "head", "jaw"])), (two("rome_man_game", "rome_man"), true));
        assert_eq!(names(&rig(&["jaw"], &["hips", "head", "jaw"])), (vec!["rome_man".to_owned()], true));
        assert_eq!(names(&rig(&["wing"], &["wing"])), (vec![], false));

        // Only the bone used: nothing tells a man from a horse.
        let (found, sure) = names(&rig(&["hips"], &["hips"]));
        assert_eq!((found.len(), sure), (3, false));
        assert_eq!(all.find("rome_man").map(|s| (s.most, s.places[2][3][1])), Some((4, 3.0)));
    }

    #[test]
    fn bones_elsewhere_are_measured() {
        let s = Skeleton::read("x", &file(&["hips", "head"])).unwrap();
        let mut r = rig(&["head"], &["hips", "head"]);
        assert!(apart(&s, &r) < 1e-6);
        r.all[1].1 = [0.0, 2.5, 0.0];
        assert!((apart(&s, &r) - 0.5).abs() < 1e-6);
    }
}
