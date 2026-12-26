//! The sounds of what the first soldier plays, heard while he does. The game's banks are read when it is first turned on, the sounds are
//! mixed beside the editor's work, for some rounds of what he plays: each with other variations of them. Scripted runs are silent.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use wce_audio::decode::Pcm;
use wce_audio::library::SoundLibrary;
use wce_audio::mix::{Cue, repeated};
use wce_audio_tool::player::Player;
use wce_vfs::Vfs;

/// How long a mix is at least, and how many rounds at most.
const LONG: f64 = 30.0;
const ROUNDS: f64 = 30.0;

/// How loud the loudest of a mix is made, and how many times as loud as in the game at most.
const LOUD: f32 = 0.5;
const LOUDER: f32 = 16.0;

/// How far what is heard may be from what is seen, in seconds.
const APART: f64 = 0.12;

/// What is heard of something that is played over and over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub cues: Vec<Cue>,
    pub length: f64,
}

impl Score {
    fn key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.length.to_bits().hash(&mut h);
        for c in &self.cues {
            (c.time.to_bits(), &c.event).hash(&mut h);
        }

        h.finish()
    }

    fn rounds(&self) -> f64 {
        (LONG / self.length.max(0.05)).ceil().clamp(1.0, ROUNDS)
    }
}

/// A mix of some rounds, and the events that play nothing.
type Mix = (Pcm, Vec<String>);

#[derive(Default)]
pub struct Speaker {
    pub on: bool,
    library: Option<Arc<SoundLibrary>>,
    loading: Option<Receiver<SoundLibrary>>,
    player: Player,

    /// The score asked for last, and its mix once it is there.
    key: Option<u64>,
    mixing: Option<Receiver<Mix>>,
    mix: Option<Arc<Pcm>>,
    sounding: bool,

    /// Events of the score that play nothing.
    pub missing: Vec<String>,
}

impl Speaker {
    /// If it is still getting ready.
    pub fn busy(&self) -> bool {
        self.on && (self.loading.is_some() || self.mixing.is_some())
    }

    /// Every frame. `at`: how far what is seen is, the rounds before counted.
    pub fn update(&mut self, vfs: &Arc<Vfs>, score: &Score, playing: bool, at: f64) {
        self.player.tick();
        if !self.on || score.length <= 0.0 {
            self.hush();
            return;
        }

        if let Some(library) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            (self.library, self.loading) = (Some(Arc::new(library)), None);
        }

        let Some(library) = &self.library else {
            if self.loading.is_none() {
                let (tx, rx) = channel();
                let vfs = vfs.clone();
                std::thread::spawn(move || _ = tx.send(SoundLibrary::load(vfs.as_ref())));
                self.loading = Some(rx);
            }

            return;
        };

        if self.key != Some(score.key()) {
            self.key = Some(score.key());
            let (tx, rx) = channel();
            let (library, vfs, score) = (library.clone(), vfs.clone(), score.clone());
            std::thread::spawn(move || {
                let mut missing = vec![];
                let mut mix = repeated(&library, vfs.as_ref(), &score.cues, score.length, score.rounds() as usize, &mut missing);
                // As loud as other sounds of the editor: in the game they are quiet beside all else.
                let by = LOUD / loudest(&mix).max(LOUD / LOUDER);
                mix.samples.iter_mut().for_each(|s| *s *= by);
                _ = tx.send((mix, missing));
            });
            self.mixing = Some(rx);
        }

        if let Some((mix, missing)) = self.mixing.as_ref().and_then(|rx| rx.try_recv().ok()) {
            (self.mix, self.missing, self.mixing) = (Some(Arc::new(mix)), missing, None);
            self.hush();
        }

        let Some(mix) = self.mix.clone().filter(|_| playing) else {
            self.hush();
            return;
        };
        let whole = mix.seconds().max(1e-3);
        let share = (at / whole).rem_euclid(1.0);
        if !self.sounding {
            self.player.looping = true;
            if self.player.play(mix, "unit", None).is_err() {
                self.on = false;
                return;
            }

            self.sounding = true;
            self.player.seek(share as f32);
            return;
        }

        let apart = (f64::from(self.player.position()) - share).rem_euclid(1.0);
        if self.player.playing() && apart.min(1.0 - apart) * whole > APART {
            self.player.seek(share as f32);
        }
    }

    fn hush(&mut self) {
        if std::mem::take(&mut self.sounding) {
            self.player.stop();
        }
    }

    /// The sounds may be others now: they are read again.
    pub fn forget(&mut self) {
        (self.library, self.key) = (None, None);
    }
}

fn loudest(mix: &Pcm) -> f32 {
    mix.samples.iter().fold(0.0, |m, s| s.abs().max(m))
}

/// How long the mix of a score is, how loud at most, and which of its events play nothing: for the scripts.
pub fn measure(vfs: &Vfs, score: &Score) -> (f64, f32, Vec<String>) {
    let mut missing = vec![];
    let mix = repeated(&SoundLibrary::load(vfs), vfs, &score.cues, score.length, 2, &mut missing);
    (mix.seconds(), loudest(&mix), missing)
}
