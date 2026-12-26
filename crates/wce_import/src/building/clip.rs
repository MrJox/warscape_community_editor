//! A collapse, or a gate that opens, closes or breaks: a model of its own with a bone for each part, and the clip that moves them.
//!
//! Two things are not as BOB has them. It takes the last frame at the end of the scene's timeline even when the parts move on after it, so
//! that what has fallen is back in the air for good; here it is where the parts end. And between two keys whose quaternions have opposite
//! signs it turns a part the long way round, which shows as a flicker; here every part turns the short way.

use wce_formats::anim::RawAnim;
use wce_formats::cas2::Cas2File;

use super::parts::Item;
use crate::motion;
use crate::problem::Problem;

/// The skeleton's name in the model and the clip.
pub const SKELETON: &str = "building";

/// The clip of some parts, at a number of frames a second.
pub fn clip(scene: &Cas2File, parts: &[Item<'_>], fps: f32, problems: &mut Vec<Problem>) -> RawAnim {
    let nodes: Vec<_> = parts.iter().filter_map(|p| scene.nodes.get(p.node)).collect();
    let last = |keys: Option<&Vec<f32>>| keys.and_then(|k| k.last()).copied().unwrap_or(0.0);
    let ends = nodes.iter().flat_map(|n| [last(n.position.as_ref().map(|t| &t.keys)), last(n.rotation.as_ref().map(|t| &t.keys))]);
    let span = ends.fold(0.0f32, f32::max);
    if let Some(first) = parts.first().filter(|_| span <= 0.0) {
        problems.push(Problem::warning(format!("`{}` doesn't move: its collapse is a single pose", first.name)));
    }

    // An odd number of frames.
    let frames = 2 * (f64::from(span) * f64::from(fps) / 2.0 + 0.5 + 1e-4).floor() as usize + 1;
    let step = if frames > 1 { span / (frames - 1) as f32 } else { 0.0 };
    let count = nodes.len() as i32;
    let mut out = RawAnim {
        table_version: 0,
        fps,
        skeleton: SKELETON.to_owned(),
        end: (frames - 1) as f32 / fps,
        bones: nodes.iter().map(|n| n.name.clone()).collect(),
        parents: vec![-1; nodes.len()],
        translation_track: (0..count).collect(),
        rotation_track: (0..count).collect(),
        translations: vec![vec![[0.0; 3]; nodes.len()]; frames],
        rotations: vec![vec![[0; 4]; nodes.len()]; frames],
        tail: vec![],
    };
    for frame in 0..frames {
        let t = frame as f32 * step;
        for (bone, node) in nodes.iter().enumerate() {
            let (place, turn) = motion::at(node, t);
            out.translations[frame][bone] = place;
            out.rotations[frame][bone] = motion::packed(turn);
        }
    }

    out
}
