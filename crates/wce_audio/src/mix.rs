//! Sound events mixed to one stereo sound, to be heard beside pictures: an animation's sounds played over and over ([`repeated`]). What
//! the game decides as it plays (the ground, his armour) is each switch's default here; distance and effects are left out.

use std::collections::BTreeMap;

use wce_audio_format::fnv;
use wce_audio_format::hirc::Object;
use wce_vfs::files::Files;

use crate::decode::{Pcm, decode_wem};
use crate::library::{MediaRef, SoundLibrary};

/// Samples a second.
pub const MIX_RATE: u32 = 48_000;

/// A sound's samples in stereo.
pub type Stereo = Vec<[f32; 2]>;

/// How deep an event's objects may be in one another.
const DEEPEST: usize = 32;

/// A Wwise volume (a node's first property, in decibels).
const VOLUME: u8 = 0;

pub fn to_stereo_48k(pcm: &Pcm) -> Stereo {
    let ch = usize::from(pcm.channels.max(1));
    let frames = pcm.samples.len() / ch;
    let frame = |i: usize| -> [f32; 2] {
        let s = &pcm.samples[i * ch..i * ch + ch];
        match ch {
            1 => [s[0], s[0]],
            2 => [s[0], s[1]],
            // Wwise 5.1 (FL FR C LFE BL BR): centre and back folded in at -3 dB, LFE dropped.
            6 => {
                let k = std::f32::consts::FRAC_1_SQRT_2;
                [s[0] + k * s[2] + k * s[4], s[1] + k * s[2] + k * s[5]]
            }
            _ => [s[0], s[1.min(ch - 1)]],
        }
    };
    if pcm.sample_rate == MIX_RATE || pcm.sample_rate == 0 {
        return (0..frames).map(frame).collect();
    }
    // Linear resampling: plenty for a guide mix of the game's own sounds.
    let ratio = pcm.sample_rate as f64 / MIX_RATE as f64;
    let out = (frames as f64 / ratio).floor() as usize;
    (0..out)
        .map(|i| {
            let x = i as f64 * ratio;
            let (a, w) = (x.floor() as usize, (x - x.floor()) as f32);
            let (p, q) = (frame(a.min(frames - 1)), frame((a + 1).min(frames - 1)));
            [p[0] + (q[0] - p[0]) * w, p[1] + (q[1] - p[1]) * w]
        })
        .collect()
}

/// What an event plays the `turn`th time, with its volume in decibels: all that sounds together. Of a container's variations it is the next
/// one each time.
pub fn played(lib: &SoundLibrary, files: &dyn Files, event: &str, turn: usize) -> Vec<(MediaRef, f32)> {
    let mut out = vec![];
    play(lib, files, fnv::id(event), turn, 0, &mut out);
    out
}

fn play(lib: &SoundLibrary, files: &dyn Files, id: u32, turn: usize, depth: usize, out: &mut Vec<(MediaRef, f32)>) {
    let Some(object) = lib.merged(id).filter(|_| depth < DEEPEST) else { return };
    let mut then = |id: u32| play(lib, files, id, turn, depth + 1, out);
    match &object {
        Object::Event(e) => e.actions.iter().for_each(|a| then(*a)),
        Object::Action(a) if a.action_type >> 8 == 0x04 => then(a.target_id),
        Object::RandomSequence(c) if !c.children.is_empty() => then(c.children[turn % c.children.len()]),
        Object::Blend(b) => b.children.iter().for_each(|c| then(*c)),
        Object::Switch(s) => {
            let set = s.assignments.iter().find(|(v, c)| *v == s.default_switch && !c.is_empty());
            let set = set.or_else(|| s.assignments.iter().find(|(_, c)| !c.is_empty()));
            set.iter().flat_map(|(_, c)| c).for_each(|c| then(*c));
        }

        Object::Sound(s) => out.push((lib.media_of(&s.source, lib.language_at(id), files), volume(lib, &object))),
        _ => {}
    }
}

/// How loud a node is, with all it is in.
fn volume(lib: &SoundLibrary, object: &Object) -> f32 {
    let own = |o: &Object| o.node().and_then(|n| n.props.iter().find(|p| p.0 == VOLUME)).map_or(0.0, |p| p.1);
    let mut sum = own(object);
    let mut parent = object.node().map_or(0, |n| n.parent_id);
    for _ in 0..DEEPEST {
        let Some(up) = (parent != 0).then(|| lib.merged(parent)).flatten() else { break };
        sum += own(&up);
        parent = up.node().map_or(0, |n| n.parent_id);
    }

    sum
}

/// A sound event at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub time: f64,
    pub event: String,
}

/// The sounds of something `length` seconds long that is played `times` over, each time with other variations. Every sound goes on into the
/// next time; past the end, none does. Events that play nothing are named in `missing`.
pub fn repeated(lib: &SoundLibrary, files: &dyn Files, cues: &[Cue], length: f64, times: usize, missing: &mut Vec<String>) -> Pcm {
    let mut mix: Stereo = vec![[0.0; 2]; (length * times as f64 * f64::from(MIX_RATE)).round() as usize];
    let mut sounds: BTreeMap<String, Option<Stereo>> = BTreeMap::new();
    let mut heard: BTreeMap<&str, usize> = BTreeMap::new();
    for round in 0..times {
        for cue in cues {
            // Two of one event in a round are two variations.
            let turn = heard.entry(&cue.event).or_default();
            let all = played(lib, files, &cue.event, *turn);
            *turn += 1;
            let start = ((round as f64 * length + cue.time.max(0.0)) * f64::from(MIX_RATE)).round() as usize;
            let mut any = false;
            for (media, volume) in all {
                let sound = sounds.entry(format!("{media:?}")).or_insert_with(|| {
                    let pcm = lib.media_bytes(&media, files).and_then(|b| decode_wem(&b).ok());
                    pcm.map(|p| to_stereo_48k(&p))
                });
                let Some(sound) = sound else { continue };
                any = true;
                let gain = 10f32.powf(volume / 20.0);
                for (m, s) in mix.iter_mut().skip(start).zip(sound.iter()) {
                    m[0] += s[0] * gain;
                    m[1] += s[1] * gain;
                }
            }

            if !any && !missing.contains(&cue.event) {
                missing.push(cue.event.clone());
            }
        }
    }

    stereo(mix)
}

/// Stereo samples as a sound.
pub fn stereo(samples: Stereo) -> Pcm {
    let samples = samples.into_iter().flat_map(|s| [s[0].clamp(-1.0, 1.0), s[1].clamp(-1.0, 1.0)]).collect();
    Pcm { channels: 2, sample_rate: MIX_RATE, samples }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_are_made_stereo_at_the_rate_of_the_mix() {
        let mono = Pcm { channels: 1, sample_rate: 24_000, samples: vec![0.0, 1.0, 0.0] };
        let made = to_stereo_48k(&mono);
        assert_eq!(made.len(), 6);
        assert_eq!((made[1], made[2]), ([0.5; 2], [1.0; 2]));
        let both = Pcm { channels: 2, sample_rate: MIX_RATE, samples: vec![0.25, -2.0] };
        assert_eq!(stereo(to_stereo_48k(&both)).samples, [0.25, -1.0]);
    }

    #[test]
    fn a_mix_is_as_long_as_its_rounds() {
        let files = wce_vfs::files::FolderFiles("none".into());
        let cues = [Cue { time: 0.1, event: "nothing".to_owned() }];
        let mut missing = vec![];
        let mix = repeated(&SoundLibrary::default(), &files, &cues, 0.5, 3, &mut missing);
        assert_eq!((mix.samples.len(), missing), (72_000 * 2, vec!["nothing".to_owned()]));
    }
}
