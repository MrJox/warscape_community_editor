//! A skeleton of one's own, from its `.cs2` and `.bone_table` to the two files the game reads (docs/re/bob_assets.md, "Skeletons"): the
//! `.anim` with every bone's place, and the `.bone_inv_trans_mats` that takes a model's vertices back to their bones.

use std::sync::Arc;

use wce_formats::anim::RawAnim;
use wce_formats::cas2::Cas2File;

use crate::bone_table::{Bone, BoneTable, Line};
use crate::clip::{Bones, some};
use crate::motion::{self, Place, onto};
use crate::problem::Problem;

/// A model's vertex names its bones in a byte.
const MOST: usize = 256;

/// The files of a skeleton, by the ends of their names.
pub struct Made {
    pub anim: Arc<[u8]>,
    pub inverse: Arc<[u8]>,
    pub table: BoneTable,
}

/// A table for a scene without one: every node below its root is a bone.
fn every_node(scene: &Cas2File) -> BoneTable {
    let line = |n: &wce_formats::cas2::Cas2Node| {
        let top = n.parent <= 0;
        Line { name: n.name.clone(), bone: if top { Bone::Root } else { Bone::Core }, order: i32::from(!top) }
    };
    BoneTable { version: 1, cinematic: false, bones: scene.nodes.iter().skip(1).map(line).collect() }
}

/// Converts a skeleton. None: a problem says why.
pub fn make(name: &str, scene: &Cas2File, table: Option<BoneTable>, problems: &mut Vec<Problem>) -> Option<Made> {
    let table = table.unwrap_or_else(|| {
        problems.push(Problem::warning(format!(
            "there is no {name}.bone_table beside it, which tells bones from helpers and what each is for: all of its {} nodes are bones",
            scene.nodes.len().saturating_sub(1)
        )));
        every_node(scene)
    });
    let node = |name: &str| scene.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name));
    let missing: Vec<&str> = table.bones.iter().map(|b| b.name.as_str()).filter(|b| node(b).is_none()).collect();
    if !missing.is_empty() {
        let text = format!("its bone table names {}, which the scene doesn't have: correct the names in one of the two", some(&missing));
        problems.push(Problem::error(text));
        return None;
    }

    if table.bones.is_empty() || table.bones.len() > MOST {
        problems.push(Problem::error(format!("it has {} bones: the game takes 1 to {MOST}", table.bones.len())));
        return None;
    }

    // What hangs from which, and how deep.
    let nodes: Vec<usize> = table.bones.iter().filter_map(|b| node(&b.name)).collect();
    let above = |bone: usize| {
        if table.bones[bone].bone == Bone::Floating {
            return None;
        }

        let mut at = nodes[bone];
        while let Some(up) = usize::try_from(scene.nodes[at].parent).ok().filter(|&u| u < at) {
            if let Some(p) = nodes.iter().position(|&n| n == up) {
                return Some(p);
            }

            at = up;
        }

        None
    };
    let parents: Vec<Option<usize>> = (0..nodes.len()).map(above).collect();
    let depth = |bone: usize| std::iter::successors(parents[bone], |&p| parents[p]).count();
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_cached_key(|&b| (table.bones[b].order, depth(b), table.bones[b].name.to_ascii_lowercase()));
    let number = |bone: usize| order.iter().position(|&o| o == bone);
    let parents: Vec<i32> = order.iter().map(|&b| parents[b].and_then(number).map_or(-1, |n| n as i32)).collect();
    if parents.iter().enumerate().any(|(i, &p)| p >= i as i32) {
        problems.push(Problem::error("a bone comes before the one it hangs from: give it a higher sort order in the bone table"));
        return None;
    }

    let names: Vec<String> = order.iter().map(|&b| table.bones[b].name.clone()).collect();
    let bones = Bones::new(scene, &names, &parents);
    let pose: Vec<Place> = (0..names.len()).map(|b| bones.place(b, scene.timeline.start, &[])).collect();
    let tracks: Vec<i32> = (0..names.len() as i32).collect();
    let mut world: Vec<Place> = vec![];
    for (place, &parent) in pose.iter().zip(&parents) {
        let up = usize::try_from(parent).ok().map(|p| world[p]);
        world.push(up.map_or(*place, |up| onto(*place, up)));
    }

    let mut inverse = vec![];
    inverse.extend(1u32.to_le_bytes());
    inverse.extend((names.len() as u32).to_le_bytes());
    for place in &world {
        crate::motion::inverse(*place).iter().flatten().for_each(|v| inverse.extend(v.to_le_bytes()));
    }

    // Two frames, both the pose.
    let anim = RawAnim {
        table_version: table.version,
        fps: 20.0,
        skeleton: name.to_owned(),
        end: 0.1,
        bones: names,
        parents,
        translation_track: tracks.clone(),
        rotation_track: tracks,
        translations: vec![pose.iter().map(|p| p.0).collect(); 2],
        rotations: vec![pose.iter().map(|p| motion::packed(p.1)).collect(); 2],
        tail: vec![],
    };
    Some(Made { anim: anim.encode().into(), inverse: inverse.into(), table })
}
