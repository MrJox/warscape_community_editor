//! What a unit wears or holds, from a `.cs2`: a body part, a helmet, clothes (skinned: they move with a skeleton's bones), or a weapon,
//! a shield, a crest (rigid: put on a place of another model). One `.rigid_model_v2` (docs/re/bob_assets.md, "Unit parts").
//!
//! | Name | What it is |
//! |---|---|
//! | `helmet_lod1` ... `helmet_lod5` | the drawn meshes, a level of detail each; several may have the same number |
//! | `AP_crest` | a place others are put on, called `crest` |
//! | `bn_weapon_01` ... | bones of the skeleton that are places for weapons too |

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wce_formats::cas2::{Cas2File, Cas2Mesh, Cas2Skin};

use crate::geometry::{IDENTITY, Matrix, below, length, minus, times, undone, unscaled, world};
use crate::material::Family;
use crate::model::{self, DISTANCES, Materials, Model, Part, Point, Skin};
use crate::names;
use crate::problem::Problem;
use crate::rules::Values;
use crate::skeleton::{HALF_TURN, Rig, Skeleton, apart};
use crate::wanted::Stored;

/// The game's folder of what units wear and hold.
pub const FOLDER: &str = "variantmeshes/_variantmodels";

/// The kit's folder of the same, below `raw_data`.
const KIT_FOLDER: &str = "variantmeshes/variantmodels";

/// More triangles than a unit's part should have: a unit is up to 200 men. The game's heaviest have about half.
const MANY: usize = 10_000;

/// How far a bone may be from the skeleton's: more, and the mesh is bent in the game.
const BENT: f32 = 0.05;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartSettings {
    /// The skeleton it moves with; empty: it is rigid.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub skeleton: String,

    /// The folder for its textures, below its own.
    #[serde(default = "tex")]
    pub textures: String,
    #[serde(default = "distances")]
    pub lod_distances: Vec<f32>,
}

fn tex() -> String {
    "tex".to_owned()
}

fn distances() -> Vec<f32> {
    DISTANCES.to_vec()
}

impl Default for PartSettings {
    fn default() -> Self {
        Self { skeleton: String::new(), textures: tex(), lod_distances: distances() }
    }
}

impl PartSettings {
    /// What the `[RigidModelV2]` section of a `rules.bob` says, over the defaults.
    pub fn of_rules(rules: &Values) -> Self {
        let mut out = Self::default();
        if let Some(s) = rules.get("AnimationType") {
            out.skeleton = s.trim().to_ascii_lowercase();
        }

        if let Some(t) = rules.get("TextureSubFolder") {
            out.textures = names::folder(t);
        }

        out
    }
}

/// The game's folder for a file of a kit's `raw_data`, by its folder there.
pub fn kit_target(inner: &str) -> Option<String> {
    let inner = names::folder(inner);
    let below = inner.strip_prefix(KIT_FOLDER).or_else(|| inner.strip_prefix(FOLDER))?;
    (below.is_empty() || below.starts_with('/')).then(|| names::join(FOLDER, below.trim_start_matches('/')))
}

/// The number of a level of detail at the end of a mesh's name, and the name without it.
fn level(name: &str) -> Option<(&str, u32)> {
    let at = name.to_ascii_lowercase().rfind("_lod")?;
    let number = name.get(at + 4..)?;
    let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    Some((&name[..at], number.parse().ok().filter(|&n| digits && n > 0)?))
}

/// If the mesh is drawn: a helper has no material.
fn drawn(mesh: &Cas2Mesh) -> bool {
    !mesh.faces.is_empty() && mesh.groups.iter().any(|g| g.1 >= 0)
}

fn point_name(name: &str) -> Option<&str> {
    let end = name.get(..3).filter(|p| p.eq_ignore_ascii_case("AP_")).and(name.get(3..))?;
    (!end.is_empty()).then_some(end)
}

/// The scene's node of a mesh.
fn node(scene: &Cas2File, mesh: &Cas2Mesh) -> usize {
    // The object's number is its node's; an exporter that numbers otherwise still has the names.
    let named = |i: &usize| scene.nodes.get(*i).is_some_and(|n| n.name == mesh.object.name);
    let id = mesh.object.id as usize;
    Some(id).filter(named).or_else(|| (0..scene.nodes.len()).find(named)).unwrap_or(0)
}

/// The skinned meshes that are drawn.
fn skinned(scene: &Cas2File) -> impl Iterator<Item = (&Cas2Mesh, &[Cas2Skin])> {
    scene.skinned.iter().filter(|s| drawn(&s.mesh)).map(|s| (&s.mesh, s.skin.as_slice()))
}

/// The bones of a scene, and those its meshes move with.
pub fn rig(scene: &Cas2File) -> Rig {
    let mut used = vec![false; scene.nodes.len()];
    for (node, _) in skinned(scene).flat_map(|(_, skin)| skin).flat_map(|v| &v.bones).filter(|b| b.1 > 0.0) {
        if let Some(u) = used.get_mut(*node as usize) {
            *u = true;
        }
    }

    let name = |i: usize| scene.nodes[i].name.to_ascii_lowercase();
    let place = |i: usize| times(&world(&scene.nodes, i), &HALF_TURN)[3];
    Rig {
        used: (0..scene.nodes.len()).filter(|&i| used[i]).map(name).collect(),
        all: (1..scene.nodes.len()).map(|i| (name(i), [0, 1, 2].map(|k| place(i)[k] as f32))).collect(),
    }
}

/// A part's game file.
#[derive(Default)]
pub struct Made {
    pub file: Option<Arc<[u8]>>,

    /// The textures it names.
    pub textures: Vec<Stored>,
}

fn list(names: &[String]) -> String {
    let more = if names.len() > 6 { format!(" and {} more", names.len() - 6) } else { String::new() };
    let first: Vec<String> = names.iter().take(6).map(|n| format!("`{n}`")).collect();
    format!("{}{more}", first.join(", "))
}

/// What keeps the scene's vertices from moving with the skeleton's bones.
fn check_bones(scene: &Cas2File, skeleton: &Skeleton, bones: &[Option<u8>], problems: &mut Vec<Problem>) {
    let mut missing: Vec<String> = vec![];
    let (mut loose, mut left_out, mut all) = (vec![], 0, 0);
    for (mesh, skin) in skinned(scene) {
        let mut without = 0;
        for v in skin {
            let used: Vec<u32> = v.bones.iter().filter(|b| b.1 > 0.0).map(|b| b.0).collect();
            for &b in used.iter().filter(|&&b| bones.get(b as usize).copied().flatten().is_none()) {
                let name = scene.nodes.get(b as usize).map_or("?", |n| n.name.as_str()).to_owned();
                if !missing.contains(&name) {
                    missing.push(name);
                }
            }

            without += usize::from(used.is_empty());
            left_out += usize::from(used.len() > skeleton.most);
            all += 1;
        }

        if without > 0 || skin.len() < mesh.positions.len() {
            loose.push(format!("`{}`", mesh.object.name));
        }
    }

    if !missing.is_empty() {
        problems.push(Problem::error(format!(
            "it moves with bones that the skeleton {} doesn't have: {}. Choose another skeleton, or move their weights to its bones.",
            skeleton.name,
            list(&missing)
        )));
    }

    if !loose.is_empty() {
        problems.push(Problem::error(format!(
            "{} has vertices that move with no bone. Give every vertex a weight, then export again.",
            loose.join(", ")
        )));
    }

    if left_out > 0 {
        problems.push(Problem::note(format!(
            "{left_out} of {all} vertices move with more than {} bones, the most this skeleton's models have: the strongest are kept",
            skeleton.most
        )));
    }

    let far = apart(skeleton, &rig(scene));
    if missing.is_empty() && far > BENT {
        problems.push(Problem::warning(format!(
            "its bones are up to {:.0} cm from where the skeleton {} has them: it will look bent. Is it the right skeleton, and is the model \
             in the pose it was skinned in?",
            far * 100.0,
            skeleton.name
        )));
    }
}

/// The places others are put on.
fn points(scene: &Cas2File, skeleton: Option<&Skeleton>) -> Vec<Point> {
    let mut out = vec![];
    for (mesh, name) in scene.meshes.iter().filter_map(|m| Some((m, point_name(&m.object.name)?))) {
        let bone = |i: usize| scene.nodes.get(i).and_then(|n| skeleton?.bone(&n.name));
        let (place, parent) = below(&scene.nodes, node(scene, mesh), |i| bone(i).is_some());
        let place = unscaled(&place);
        if skeleton.is_none() || parent.is_some() {
            out.push(Point { name: name.to_owned(), bone: parent.and_then(bone).map_or(-1, |b| b as i32), place });
            continue;
        }

        // It is below no bone: the nearest one.
        let Some(skeleton) = skeleton else { continue };
        let place = times(&place, &HALF_TURN);
        let at = |m: &Matrix| [0, 1, 2].map(|i| m[3][i] as f32);
        let far = |b: &Matrix| length(minus(at(b), at(&place)));
        let nearest = (0..skeleton.places.len()).min_by(|&a, &b| far(&skeleton.places[a]).total_cmp(&far(&skeleton.places[b])));
        if let Some(bone) = nearest {
            out.push(Point { name: name.to_owned(), bone: bone as i32, place: times(&place, &undone(&skeleton.places[bone])) });
        }
    }

    // What a man holds, in the order the game's own models have it.
    for number in ["01", "03", "02", "04", "05"] {
        if let Some(bone) = skeleton.and_then(|s| s.bone(&format!("bn_weapon_{number}"))) {
            out.push(Point { name: format!("weapon_{number}"), bone: bone as i32, place: IDENTITY });
        }
    }

    out
}

/// Makes a part's model. `textures`: the game's folder for its textures; `skeleton`: what it moves with, None: it is rigid.
pub fn make(scene: &Cas2File, textures: &str, settings: &PartSettings, skeleton: Option<&Skeleton>, problems: &mut Vec<Problem>) -> Made {
    let bones: Vec<Option<u8>> = match skeleton {
        Some(s) => scene.nodes.iter().map(|n| s.bone(&n.name).and_then(|b| u8::try_from(b).ok())).collect(),
        None => vec![],
    };

    let mut all: Vec<(&Cas2Mesh, Option<&[Cas2Skin]>)> = vec![];
    if let Some(s) = skeleton {
        check_bones(scene, s, &bones, problems);
        all.extend(skinned(scene).map(|(m, skin)| (m, Some(skin))));

        // A mesh somebody forgot to skin. (Others without a level's name are what the artist measured against.)
        let rigid = scene.meshes.iter().filter(|m| drawn(m) && point_name(&m.object.name).is_none());
        for m in rigid.filter(|m| level(&m.object.name).is_some()) {
            problems.push(Problem::error(format!("`{}` moves with no bone. Skin it, or delete it, then export again.", m.object.name)));
        }
    } else {
        let rigid = scene.meshes.iter().filter(|m| drawn(m) && point_name(&m.object.name).is_none());
        all.extend(rigid.map(|m| (m, None)));
        if !scene.skinned.is_empty() {
            problems.push(Problem::error("some of it moves with bones: it is a unit part, not a prop"));
        }
    }

    if skeleton.is_some() && scene.skinned.is_empty() {
        problems.push(Problem::error("nothing in it moves with bones: it is a weapon or a prop. Choose that, or skin it."));
        return Made::default();
    }

    if all.is_empty() {
        problems.push(Problem::error("it has no mesh with a material: there is nothing to draw"));
        return Made::default();
    }

    // Each level of detail and its meshes.
    let mut levels: BTreeMap<u32, Vec<Part<'_>>> = BTreeMap::new();
    let mut unnamed = vec![];
    let single = all.iter().all(|(m, _)| level(&m.object.name).is_none());
    for (mesh, skin) in all {
        let name = mesh.object.name.as_str();
        let (short, number) = level(name).unwrap_or((name, 1));
        if level(name).is_none() {
            unnamed.push(name.to_owned());
        }

        levels.entry(number).or_default().push(Part {
            mesh,
            name: if skin.is_some() { short } else { name },
            // Vertices with bones are where they are in the scene already.
            place: if skin.is_some() { HALF_TURN } else { world(&scene.nodes, node(scene, mesh)) },
            bone: -1,
            skin: skin.map(|vertices| Skin { vertices, bones: &bones, most: skeleton.map_or(2, |s| s.most) }),
        });
    }

    if single {
        problems.push(Problem::warning(
            "it has one level of detail, drawn at every distance. Add simpler meshes whose names end with _lod2, _lod3 and _lod4 (the first \
             with _lod1), or many of them slow a battle down.",
        ));
    } else if !unnamed.is_empty() {
        problems.push(Problem::error(format!(
            "the name of {} doesn't say how near it is drawn. End it with _lod1 for the nearest, or delete it.",
            list(&unnamed)
        )));
    }

    let triangles = levels.values().next().map_or(0, |l| l.iter().map(|p| p.mesh.faces.len()).sum::<usize>());
    if triangles > MANY {
        problems.push(Problem::warning(format!(
            "it has {triangles} triangles near by: a unit has up to 200 men, and the game's own parts have at most a few thousand each"
        )));
    }

    // One level is drawn as far as four would be.
    let distance = |number: u32| model::distance(&settings.lod_distances, if single { 4 } else { number });
    let lods = levels.into_iter().map(|(number, parts)| (distance(number), parts)).collect();
    let model = Model { skeleton: skeleton.map_or("", |s| &s.name), lods, points: points(scene, skeleton) };
    let family = if skeleton.is_some() { Family::Skinned } else { Family::Prop };
    let mut materials = Materials::new(&scene.materials, textures, family);
    let before = problems.len();
    let file = model::file(&model, &mut materials, problems);
    if file.is_none() && problems[before..].iter().all(|p| !p.blocks()) {
        problems.push(Problem::error("all of its materials are of the type ignore: there is nothing to draw"));
    }

    Made { file: file.map(Into::into), textures: materials.textures() }
}
