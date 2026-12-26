//! The game's skeletons, and which of them a skinned part was made for.
//!
//! A model's vertices name bones by their number in the skeleton, and the game moves them from the skeleton's own pose: a part made for
//! another skeleton is torn apart. The parts of men fit three of the game's by their bones' names alone (`rome_man_game`, `rome_man` and
//! `female_cine`), so the one of ordinary battles comes first, and a dialog offers the others.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use wce_formats::anim::{Animation, BoneLocal, Tracks};
use wce_formats::cas2::Cas2File;

use crate::bone_table::{Bone, BoneTable, still};
use crate::geometry::{self, IDENTITY, Matrix, times, transform};
use crate::motion::{Place, at, onto};

/// The game's folder of the skeletons.
pub const FOLDER: &str = "animations/skeletons";

/// The end of a bone table's name.
pub const TABLE: &str = ".bone_table";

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

    /// The names as the file has them.
    pub names: Vec<String>,

    /// The bone each hangs from; -1: none.
    pub parents: Vec<i32>,

    /// Where each bone is on its parent.
    pub pose: Vec<Place>,

    /// What each bone is for.
    pub kinds: Vec<Bone>,
    pub table_version: u32,

    /// Where each bone is in the pose the models are made in.
    pub places: Vec<Matrix>,

    /// The most bones a vertex moves with.
    pub most: usize,
}

impl Skeleton {
    /// Reads a skeleton's `.anim`.
    pub fn read(name: &str, bytes: &[u8]) -> Option<Self> {
        let table_version = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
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

        // Until its bone table or the game's clips tell more: what hangs from nothing moves.
        let kinds = anim.parents.iter().map(|&p| if p < 0 { Bone::Root } else { Bone::Core }).collect();
        (places.len() == bones.len() && bones.len() <= 256).then(|| Self {
            name: name.to_owned(),
            bones,
            names: anim.bones.clone(),
            parents: anim.parents.clone(),
            pose: pose.clone(),
            kinds,
            table_version,
            places,
            most,
        })
    }

    /// Takes what a bone table says of the bones.
    fn told(&mut self, table: &BoneTable) {
        for (kind, name) in self.kinds.iter_mut().zip(&self.names) {
            if let Some(bone) = table.bone(name) {
                *kind = bone;
            }
        }

        self.table_version = table.version;
        if table.cinematic {
            self.most = 4;
        }
    }

    /// Takes what most of the game's clips have of the bones.
    fn seen(&mut self, tracks: &Tracks) {
        if tracks.bones.len() != self.names.len() {
            return;
        }

        for ((kind, name), has) in self.kinds.iter_mut().zip(&self.names).zip(&tracks.bones) {
            *kind = match has {
                (true, _) => Bone::Root,
                (false, true) => Bone::Core,
                (false, false) => still(name),
            };
        }

        self.table_version = tracks.table_version;
    }

    pub fn bone(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.eq_ignore_ascii_case(name))
    }
}

/// Reads the files of the skeletons: each one's name and `.anim`, or its name with `.bone_table` after it and that.
type Load = Box<dyn FnOnce() -> Vec<(String, Vec<u8>)> + Send>;

/// Shows every clip of the game.
type Clips = Box<dyn FnOnce(&mut dyn FnMut(&[u8])) + Send>;

/// What most of the game's clips have of each skeleton's bones, by its name in lower case.
#[derive(Default)]
struct Usual {
    load: Mutex<Option<Clips>>,
    all: OnceLock<HashMap<String, Tracks>>,
}

impl Usual {
    fn all(&self) -> &HashMap<String, Tracks> {
        self.all.get_or_init(|| {
            let mut counts: HashMap<String, HashMap<Tracks, usize>> = HashMap::new();
            if let Some(load) = self.load.lock().unwrap_or_else(PoisonError::into_inner).take() {
                load(&mut |bytes| {
                    if let Some((skeleton, tracks)) = Tracks::read(bytes) {
                        *counts.entry(skeleton.to_ascii_lowercase()).or_default().entry(tracks).or_default() += 1;
                    }
                });
            }

            // Of two as usual, the one with more to it.
            let size = |t: &Tracks| t.bones.iter().filter(|b| b.0).count() + t.bones.iter().filter(|b| b.1).count();
            let most = |c: HashMap<Tracks, usize>| c.into_iter().max_by_key(|(t, n)| (*n, size(t))).map(|(t, _)| t);
            counts.into_iter().filter_map(|(s, c)| Some((s, most(c)?))).collect()
        })
    }
}

/// The skeletons there are, read when they are first needed.
pub struct Skeletons {
    load: Mutex<Option<Load>>,
    all: OnceLock<Vec<Skeleton>>,

    /// The names of those whose bone table is known.
    tables: OnceLock<HashSet<String>>,
    usual: Arc<Usual>,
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
        Self { load: Mutex::new(Some(Box::new(load))), all: OnceLock::new(), tables: OnceLock::new(), usual: Arc::default() }
    }

    /// With the game's clips, which tell what of its bones a clip has: `show` hands over each file's bytes.
    #[must_use]
    pub fn with_clips(self, show: impl FnOnce(&mut dyn FnMut(&[u8])) + Send + 'static) -> Self {
        Self { usual: Arc::new(Usual { load: Mutex::new(Some(Box::new(show))), all: OnceLock::new() }), ..self }
    }

    /// These and one more, or another in the place of the one of its name.
    #[must_use]
    pub fn and(&self, name: &str, anim: &[u8], table: Option<&BoneTable>) -> Self {
        let mut all = self.all().to_vec();
        let mut tables = self.tables.get().cloned().unwrap_or_default();
        if let Some(mut new) = Skeleton::read(name, anim) {
            all.retain(|s| !s.name.eq_ignore_ascii_case(name));
            if let Some(table) = table {
                new.told(table);
                tables.insert(name.to_ascii_lowercase());
            }

            all.push(new);
            all.sort_by(|a, b| a.name.cmp(&b.name));
        }

        Self { load: Mutex::new(None), all: OnceLock::from(all), tables: OnceLock::from(tables), usual: self.usual.clone() }
    }

    pub fn all(&self) -> &[Skeleton] {
        self.all.get_or_init(|| {
            let load = self.load.lock().unwrap_or_else(PoisonError::into_inner).take();
            let (tables, anims): (Vec<_>, Vec<_>) =
                load.map(|load| load()).unwrap_or_default().into_iter().partition(|(n, _)| n.ends_with(TABLE));
            let mut all: Vec<Skeleton> = vec![];
            for (name, bytes) in anims {
                // The first of a name counts, as in the game.
                if !all.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
                    all.extend(Skeleton::read(&name, &bytes));
                }
            }

            let mut known = HashSet::new();
            for (name, bytes) in tables {
                let name = name.trim_end_matches(TABLE);
                let skeleton = all.iter_mut().find(|s| s.name.eq_ignore_ascii_case(name));
                if let (Some(s), Ok(table)) = (skeleton, BoneTable::parse(&String::from_utf8_lossy(&bytes))) {
                    s.told(&table);
                    known.insert(name.to_ascii_lowercase());
                }
            }

            let _ = self.tables.set(known);
            all.sort_by(|a, b| a.name.cmp(&b.name));
            all
        })
    }

    pub fn find(&self, name: &str) -> Option<&Skeleton> {
        self.all().iter().find(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// A skeleton with what its bones are for: by its bone table, else by the game's clips.
    pub fn for_clips(&self, name: &str) -> Option<Skeleton> {
        let mut found = self.find(name)?.clone();
        let name = name.to_ascii_lowercase();
        if !self.tables.get().is_some_and(|t| t.contains(&name))
            && let Some(tracks) = self.usual.all().get(&name)
        {
            found.seen(tracks);
        }

        Some(found)
    }

    /// The skeletons a clip may have been made on, the likeliest first, and whether the first is sure: the scene has
    /// all of its bones, as long as they are there, or there is no other.
    pub fn of_clip(&self, scene: &Cas2File) -> (Vec<&Skeleton>, bool) {
        let mut found = vec![];
        let start = scene.timeline.start;
        for s in self.all().iter().filter(|s| !s.bones.is_empty()) {
            let nodes: Vec<Option<usize>> =
                s.bones.iter().map(|b| scene.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(b))).collect();
            let missing = nodes.iter().filter(|n| n.is_none()).count();
            if missing * 2 >= nodes.len() {
                continue;
            }

            // How long its bones are tells apart skeletons with the same names.
            let mut apart = 0.0f32;
            for ((bone, node), &parent) in nodes.iter().enumerate().zip(&s.parents) {
                let parent = usize::try_from(parent).ok().and_then(|p| nodes[p]);
                if let (Some(node), Some(parent)) = (node, parent) {
                    let mut place = at(&scene.nodes[*node], start);
                    let mut up = usize::try_from(scene.nodes[*node].parent).ok();
                    while let Some(u) = up.filter(|&u| u != parent && u < scene.nodes.len()) {
                        place = onto(place, at(&scene.nodes[u], start));
                        up = usize::try_from(scene.nodes[u].parent).ok().filter(|&n| n < u);
                    }

                    apart = apart.max((geometry::length(place.0) - geometry::length(s.pose[bone].0)).abs());
                }
            }

            found.push(((missing > 0, (apart * 20.0) as u32, s.most > 2, Reverse(s.bones.len())), s));
        }

        found.sort_by_key(|f| f.0);
        let sure = found.first().is_some_and(|f| !f.0.0 && (f.0.1 == 0 || found.len() == 1));
        (found.into_iter().map(|f| f.1).collect(), sure)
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
