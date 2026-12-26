//! A collapse, or a gate that opens, closes or breaks: a model of its own with a bone for each part, and the clip that moves them.
//!
//! Two things are not as BOB has them. It takes the last frame at the end of the scene's timeline even when the parts move on after it, so
//! that what has fallen is back in the air for good; here it is where the parts end. And between two keys whose quaternions have opposite
//! signs it turns a part the long way round, which shows as a flicker; here every part turns the short way.

use wce_formats::anim::RawAnim;
use wce_formats::cas2::{Cas2File, Track};

use super::parts::Item;
use crate::problem::Problem;

/// The skeleton's name in the model and the clip.
pub const SKELETON: &str = "building";

/// The keys around a time, and how far it is between them.
fn between<T>(track: &Track<T>, t: f32) -> Option<(&T, &T, f32)> {
    let last = track.keys.len().min(track.values.len()).checked_sub(1)?;
    let next = track.keys[..=last].partition_point(|&k| k <= t);
    if next == 0 {
        return Some((&track.values[0], &track.values[0], 0.0));
    }

    if next > last {
        return Some((&track.values[last], &track.values[last], 0.0));
    }

    let (a, b) = (track.keys[next - 1], track.keys[next]);
    Some((&track.values[next - 1], &track.values[next], if b > a { (t - a) / (b - a) } else { 0.0 }))
}

fn turned(a: [f32; 4], b: [f32; 4], f: f32) -> [f32; 4] {
    let mut cos: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
    let mut b = b;

    // The short way round.
    if cos < 0.0 {
        b = b.map(|v| -v);
        cos = -cos;
    }

    let (p, q) = if cos > 0.9999 {
        (1.0 - f, f)
    } else {
        let angle = cos.min(1.0).acos();
        (((1.0 - f) * angle).sin() / angle.sin(), (f * angle).sin() / angle.sin())
    };
    std::array::from_fn(|i| a[i] * p + b[i] * q)
}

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
            let place = node.position.as_ref().and_then(|p| between(p, t));
            let place = place.map_or([0.0; 3], |(a, b, f)| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f));
            let turn = node.rotation.as_ref().and_then(|r| between(r, t)).map_or([0.0, 0.0, 0.0, 1.0], |(a, b, f)| turned(*a, *b, f));
            out.set_local(frame, bone, (place, turn));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between_keys_and_past_the_ends() {
        let track = Track { keys: vec![1.0, 2.0, 4.0], values: vec![10.0, 20.0, 40.0], ..Track::default() };
        let at = |t: f32| between(&track, t).map(|(a, b, f)| a + (b - a) * f);
        assert_eq!([0.0, 1.0, 1.5, 3.0, 4.0, 9.0].map(at), [10.0, 10.0, 15.0, 30.0, 40.0, 40.0].map(Some));
        assert_eq!(between(&Track::<f32>::default(), 1.0), None);
        let half = turned([0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.0], 0.5);
        assert!((half[1] - 0.5f32.sqrt()).abs() < 1e-6 && (half[3] - 0.5f32.sqrt()).abs() < 1e-6);
    }
}
