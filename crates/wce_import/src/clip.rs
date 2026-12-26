//! An animation, from a `.cs2` without a mesh to the `.anim` the game plays (docs/re/bob_assets.md, "Clips").
//!
//! The clip has the bones of a skeleton of the game, in its order. Nodes between two bones (an animator's helpers) are folded into the
//! lower one. What a clip leaves out of a bone (where most of them are, what faces and fingers do) the game takes from the skeleton.

use serde::{Deserialize, Serialize};
use wce_formats::anim::RawAnim;
use wce_formats::cas2::{Cas2File, Cas2Node};

use crate::bone_table::Bone;
use crate::motion::{self, Place, at, from, onto};
use crate::problem::{Answer, Problem};
use crate::rules::Values;
use crate::skeleton::Skeleton;

/// The game's folder of the clips.
pub const FOLDER: &str = "animations";

/// The game's folder of the clips that come from no folder of a kit.
pub const IMPORTED: &str = "animations/imported";

/// What most of the game's clips play at.
const FPS: f32 = 20.0;

/// More frames than any clip should have: a scene in other units of time, or a whole film.
const MANY: usize = 20_000;

/// How far a bone may be from its place on the skeleton, in metres, before it is told that a clip leaves that out.
const OFF: f32 = 0.03;

/// What a clip has of some bones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Carry {
    /// Nothing: the game poses them.
    #[default]
    Still,

    /// How they turn.
    Turn,

    /// How they turn and where they are.
    Move,
}

impl Carry {
    pub const ALL: [Self; 3] = [Self::Still, Self::Turn, Self::Move];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipSettings {
    pub skeleton: String,

    /// Frames a second.
    #[serde(default = "fps")]
    pub fps: f32,

    /// The body turns, or moves too: its bones stretch.
    #[serde(default = "turn")]
    pub body: Carry,
    #[serde(default)]
    pub face: Carry,
    #[serde(default)]
    pub hands: Carry,
}

fn fps() -> f32 {
    FPS
}

fn turn() -> Carry {
    Carry::Turn
}

impl Default for ClipSettings {
    fn default() -> Self {
        Self { skeleton: String::new(), fps: FPS, body: Carry::Turn, face: Carry::Still, hands: Carry::Still }
    }
}

impl ClipSettings {
    /// What the `[Animation]` section of a `rules.bob` says, over the defaults.
    pub fn of_rules(rules: &Values) -> Self {
        let mut out = Self::default();
        let skeleton = rules.get("AnimationType").map(|s| s.trim().to_ascii_lowercase());
        out.skeleton = skeleton.filter(|s| s != "not_used").unwrap_or_default();
        if let Some(fps) = rules.get("FPS").and_then(|f| f.trim().parse().ok()).filter(|&f: &f32| f > 0.0) {
            out.fps = fps;
        }

        let on = |keys: &[&str]| keys.iter().any(|k| rules.on(k));
        let carry = |moves: bool, turns: bool| match (moves, turns) {
            (true, _) => Carry::Move,
            (_, true) => Carry::Turn,
            _ => Carry::Still,
        };
        out.body = carry(on(&["CoreTranslations"]), true);
        out.face = carry(on(&["FaceTranslations"]), on(&["FaceRotations"]));
        let hands = [["LeftHandTranslations", "RightHandTranslations"], ["LeftHandRotations", "RightHandRotations"]];
        out.hands = carry(on(&hands[0]), on(&hands[1]));
        out
    }

    fn of(&self, bone: Bone) -> Carry {
        match bone {
            Bone::Root | Bone::Floating => Carry::Move,

            // A body that stands still is no clip.
            Bone::Core => self.body.max_turn(),
            Bone::Face => self.face,
            Bone::Hand => self.hands,
        }
    }
}

impl Carry {
    fn max_turn(self) -> Self {
        if self == Self::Still { Self::Turn } else { self }
    }
}

/// How many frames a span of time makes: an odd number, as BOB has it.
pub fn frames(span: f32, fps: f32) -> usize {
    2 * (f64::from(span) * f64::from(fps) / 2.0 + 0.5 + 1e-4).floor().max(0.0) as usize + 1
}

/// The bones of a skeleton in a scene, each below its parent.
pub(crate) struct Bones<'a> {
    scene: &'a Cas2File,
    parents: &'a [i32],

    /// The node of each bone.
    pub nodes: Vec<Option<usize>>,

    /// From each bone up to its parent's node, or to the top of the scene. None: it hangs from another bone than on the skeleton, or one
    /// of the two isn't there.
    chains: Vec<Option<Vec<usize>>>,
}

impl<'a> Bones<'a> {
    pub fn new(scene: &'a Cas2File, names: &[String], parents: &'a [i32]) -> Self {
        let find = |name: &String| scene.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name));
        let nodes: Vec<Option<usize>> = names.iter().map(find).collect();
        let chains = nodes
            .iter()
            .zip(parents)
            .map(|(&node, &parent)| {
                let end = match usize::try_from(parent) {
                    Ok(p) => Some((*nodes.get(p)?)?),
                    Err(_) => None,
                };
                let mut chain = vec![node?];
                loop {
                    match usize::try_from(scene.nodes[*chain.last()?].parent) {
                        Ok(up) if Some(up) == end => return Some(chain),

                        // Parents come before their children, so this ends.
                        Ok(up) if up < *chain.last()? => chain.push(up),
                        _ => return end.is_none().then_some(chain),
                    }
                }
            })
            .collect();
        Self { scene, parents, nodes, chains }
    }

    /// Where a bone is on its parent's bone; `pose` is where the skeleton has it, for one the scene lacks.
    pub fn place(&self, bone: usize, t: f32, pose: &[Place]) -> Place {
        let node = |i: usize| at(&self.scene.nodes[i], t);
        match (&self.chains[bone], self.nodes[bone]) {
            (Some(chain), _) => chain[1..].iter().fold(node(chain[0]), |place, &up| onto(place, node(up))),
            (None, None) => pose[bone],
            (None, Some(_)) => {
                let parent = usize::try_from(self.parents[bone]).unwrap_or(0);
                from(self.world(bone, t, pose), self.world(parent, t, pose))
            }
        }
    }

    fn world(&self, bone: usize, t: f32, pose: &[Place]) -> Place {
        match (self.nodes[bone], usize::try_from(self.parents[bone])) {
            (Some(n), _) => {
                let mut place = at(&self.scene.nodes[n], t);
                let mut i = n;
                while let Some(up) = usize::try_from(self.scene.nodes[i].parent).ok().filter(|&u| u < i) {
                    place = onto(place, at(&self.scene.nodes[up], t));
                    i = up;
                }

                place
            }

            // A bone's parent comes before it.
            (None, Ok(p)) if p < bone => onto(pose[bone], self.world(p, t, pose)),
            _ => pose[bone],
        }
    }

    /// The nodes that say where a bone is.
    fn chain(&self, bone: usize) -> impl Iterator<Item = &Cas2Node> {
        self.chains[bone].iter().flatten().map(|&n| &self.scene.nodes[n])
    }
}

/// If a node's values change with time.
fn turns(node: &Cas2Node) -> bool {
    node.rotation.as_ref().is_some_and(|r| r.values.iter().any(|v| v.iter().zip(&r.values[0]).any(|(a, b)| (a - b).abs() > 1e-4)))
}

fn moves(node: &Cas2Node) -> bool {
    node.position.as_ref().is_some_and(|p| p.values.iter().any(|v| v.iter().zip(&p.values[0]).any(|(a, b)| (a - b).abs() > 1e-4)))
}

/// Up to three names, and how many more there are.
pub(crate) fn some(names: &[&str]) -> String {
    let first = names.iter().take(3).map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    if names.len() > 3 { format!("{first} and {} more", names.len() - 3) } else { first }
}

/// Converts a clip. None: a problem says why.
pub fn make(scene: &Cas2File, skeleton: &Skeleton, settings: &ClipSettings, problems: &mut Vec<Problem>) -> Option<RawAnim> {
    let named = |i: &usize| skeleton.names[*i].as_str();
    let bones = Bones::new(scene, &skeleton.names, &skeleton.parents);
    let count = skeleton.names.len();
    let missing: Vec<&str> = (0..count).filter(|&i| bones.nodes[i].is_none()).map(|i| named(&i)).collect();
    if missing.len() * 2 >= count.max(1) {
        problems.push(Problem::question(
            Answer::Skeleton,
            format!("it has only {} of the {count} bones of {}: choose the skeleton it was made on", count - missing.len(), skeleton.name),
        ));
        return None;
    }

    if !missing.is_empty() {
        let text = format!("it has no {}: what is missing stays as the skeleton {} has it", some(&missing), skeleton.name);
        problems.push(Problem::warning(text));
    }

    let (start, end) = (f64::from(scene.timeline.start), f64::from(scene.timeline.end));
    let frames = frames((end - start) as f32, settings.fps);
    if !(settings.fps > 0.0 && settings.fps <= 120.0) {
        problems.push(Problem::error(format!("{} frames a second is no speed for a clip: choose 1 to 120", settings.fps)));
        return None;
    }

    if frames > MANY {
        problems
            .push(Problem::error(format!("it lasts {:.0} seconds: set the time range to the animation, then export again", end - start)));
        return None;
    }

    let carry: Vec<Carry> = skeleton.kinds.iter().map(|&k| settings.of(k)).collect();
    let numbered = |has: &dyn Fn(Carry) -> bool| {
        let mut next = 0..;
        carry.iter().map(|&c| if has(c) { next.next().unwrap_or(-1) } else { -1 }).collect::<Vec<i32>>()
    };
    let mut out = RawAnim {
        table_version: skeleton.table_version,
        fps: settings.fps,
        skeleton: skeleton.name.clone(),
        end: (frames - 1) as f32 / settings.fps,
        bones: skeleton.names.clone(),
        parents: skeleton.parents.clone(),
        translation_track: numbered(&|c| c == Carry::Move),
        rotation_track: numbered(&|c| c != Carry::Still),
        translations: Vec::with_capacity(frames),
        rotations: Vec::with_capacity(frames),
        tail: vec![],
    };

    // How far a bone gets from where the skeleton has it, where the clip doesn't tell.
    let mut off = vec![0.0f32; count];
    for frame in 0..frames {
        let t = (start + (end - start) * (frame as f64 / (frames - 1).max(1) as f64)) as f32;
        let (mut places, mut turned) = (vec![], vec![]);
        for bone in 0..count {
            let (place, turn) = bones.place(bone, t, &skeleton.pose);
            match carry[bone] {
                Carry::Move => places.push(place),
                _ => off[bone] = off[bone].max(crate::geometry::length(crate::geometry::minus(place, skeleton.pose[bone].0))),
            }

            if carry[bone] != Carry::Still {
                turned.push(motion::packed(turn));
            }
        }

        out.translations.push(places);
        out.rotations.push(turned);
    }

    let mut say = |bones: Vec<&str>, text: &dyn Fn(String) -> Problem| {
        if !bones.is_empty() {
            problems.push(text(some(&bones)));
        }
    };
    let scaled = |n: &Cas2Node| n.scale.as_ref().is_some_and(|s| s.values.iter().flatten().any(|v| (v - 1.0).abs() > 0.01));
    say((0..count).filter(|&b| bones.chain(b).any(scaled)).map(|b| named(&b)).collect(), &|b| {
        Problem::warning(format!("{b} is scaled, which animations can't be: in 3ds Max or Blender apply the scale, then export again"))
    });

    // Faces and fingers are told of when they are animated, bodies when they are of another size.
    let still = |b: &usize| carry[*b] == Carry::Still && bones.chain(*b).next().is_some_and(|n| turns(n) || moves(n));
    say((0..count).filter(still).map(|b| named(&b)).collect(), &|b| {
        Problem::note(format!("left out, though animated: {b}. The game poses faces and hands itself; the settings can keep them"))
    });
    let core = |b: &usize| carry[*b] == Carry::Turn && off[*b] > OFF;
    let most = off.iter().zip(&carry).filter(|(_, c)| **c == Carry::Turn).map(|(o, _)| *o).fold(0.0, f32::max);
    say((0..count).filter(core).map(|b| named(&b)).collect(), &|b| {
        Problem::warning(format!(
            "up to {:.0} cm from where the skeleton {} has them, which clips leave out: {b}. It was made on another skeleton, or its \
             bones stretch. The settings can keep that (body: turns and moves)",
            most * 100.0,
            skeleton.name
        ))
    });
    if frames == 1 || !scene.nodes.iter().any(|n| turns(n) || moves(n)) {
        problems.push(Problem::warning("nothing in it moves: it is a single pose"));
    }

    Some(out)
}
