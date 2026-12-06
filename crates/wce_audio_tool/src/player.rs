//! Playback through SDL3: the default output kept open between sounds, and a stream per sound with its own rate and channels (SDL
//! converts them to the device's). The player keeps the decoded sound, so it can seek, loop and replay, and its peak envelope for the waveform.
//! `tick` runs every frame, whatever panel is shown: it queues the next loop ahead of time (no gap) and handles the end.

use std::ptr::null_mut;
use std::sync::Arc;

use sdl3_sys::audio::{
    SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, SDL_AUDIO_F32, SDL_AudioDeviceID, SDL_AudioSpec, SDL_AudioStream, SDL_BindAudioStream,
    SDL_ClearAudioStream, SDL_CloseAudioDevice, SDL_CreateAudioStream, SDL_DestroyAudioStream, SDL_FlushAudioStream,
    SDL_GetAudioStreamQueued, SDL_OpenAudioDevice, SDL_PutAudioStreamData, SDL_SetAudioStreamGain, SDL_UnbindAudioStream,
};
use sdl3_sys::init::{SDL_INIT_AUDIO, SDL_InitSubSystem};
use wce_audio::analysis::{Stats, analyse};
use wce_audio::decode::Pcm;
use wce_audio::library::MediaRef;

/// How many columns a waveform has.
pub const PEAKS: usize = 600;

/// The loudest sample of each of `columns` equal slices of a sound (all channels), 0 to 1: its amplitude envelope.
pub fn peaks(pcm: &Pcm, columns: usize) -> Vec<f32> {
    let channels = usize::from(pcm.channels.max(1));
    let frames = pcm.frames();
    if frames == 0 || columns == 0 {
        return vec![];
    }
    (0..columns)
        .map(|c| {
            let (a, b) = (c * frames / columns, ((c + 1) * frames / columns).max(c * frames / columns + 1).min(frames));
            pcm.samples[a * channels..b * channels].iter().fold(0.0f32, |m, s| m.max(s.abs())).min(1.0)
        })
        .collect()
}

/// Where a loop's next copy is queued: when less than this many seconds are left in the stream.
const LOOP_AHEAD: f64 = 0.5;

/// Silence played before the first sound on a device just opened: an output waking up (Bluetooth, some USB and HDMI ones) drops its
/// first tenths of a second, which would cut the sound's start.
const WAKE_UP: f64 = 0.2;

/// How long the device stays open with nothing playing (an open output keeps the system awake).
const IDLE_CLOSE: std::time::Duration = std::time::Duration::from_secs(30);

pub struct Player {
    /// The default output, kept open between sounds: closing it after each one cut their ends (still in its buffer) and reopening it
    /// their starts (the output waking up).
    device: SDL_AudioDeviceID,
    /// The sound's stream (its rate and channels; SDL converts them to the device's), bound to `device` while playing.
    stream: *mut SDL_AudioStream,
    pcm: Option<Arc<Pcm>>,
    /// The waveform of the loaded sound, and its levels.
    pub peaks: Vec<f32>,
    pub stats: Option<Stats>,
    pub label: String,
    /// The loaded sound's media, when it came from one.
    pub media: Option<MediaRef>,
    /// The frame the stream's data starts at (a seek moves it); the bytes put since (more than one copy when looping), the silence
    /// before the sound among them.
    start_frame: usize,
    bytes_put: usize,
    lead_bytes: usize,
    /// The stream has been told no more data comes (its last frames converted).
    flushed: bool,
    /// Since when nothing has played (the device closes after [`IDLE_CLOSE`]).
    idle_since: Option<std::time::Instant>,
    pub paused: bool,
    pub looping: bool,
    pub volume: f32,
    audio_ready: Option<bool>,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            device: SDL_AudioDeviceID(0),
            stream: null_mut(),
            pcm: None,
            peaks: vec![],
            stats: None,
            label: String::new(),
            media: None,
            start_frame: 0,
            bytes_put: 0,
            lead_bytes: 0,
            flushed: false,
            idle_since: None,
            paused: false,
            looping: false,
            volume: 1.0,
            audio_ready: None,
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.close();
        self.close_device();
    }
}

impl Player {
    /// Loads a sound and plays it from the start.
    ///
    /// # Errors
    ///
    /// When SDL's audio can't start or the device can't be opened.
    pub fn play(&mut self, pcm: Arc<Pcm>, label: &str, media: Option<MediaRef>) -> Result<(), String> {
        if pcm.samples.is_empty() || pcm.channels == 0 {
            return Err("the sound is empty".into());
        }
        // A new stream: the old one has the previous sound's rate and channels (kept, it would play this one too fast or slow).
        self.close();
        self.peaks = peaks(&pcm, PEAKS);
        self.stats = Some(analyse(&pcm));
        self.pcm = Some(pcm);
        self.label = label.to_owned();
        self.media = media;
        self.paused = false;
        self.start_at(0)
    }

    /// True while a sound is loaded (playing, paused, or ended and ready to play again).
    pub fn loaded(&self) -> bool {
        self.pcm.is_some()
    }

    pub fn playing(&self) -> bool {
        !self.stream.is_null() && !self.paused
    }

    /// Seconds of the loaded sound.
    pub fn length(&self) -> f64 {
        self.pcm.as_ref().map_or(0.0, |p| p.seconds())
    }

    /// The loaded sound's rate and channels.
    pub fn format(&self) -> Option<(u32, u16)> {
        self.pcm.as_ref().map(|p| (p.sample_rate, p.channels))
    }

    /// Drops the sound's stream; the device stays open (what it has already mixed plays to the end).
    fn close(&mut self) {
        if !self.stream.is_null() {
            unsafe { SDL_DestroyAudioStream(self.stream) };
            self.stream = null_mut();
        }
        self.idle_since = Some(std::time::Instant::now());
    }

    fn close_device(&mut self) {
        if self.device.0 != 0 {
            unsafe { SDL_CloseAudioDevice(self.device) };
            self.device = SDL_AudioDeviceID(0);
        }
    }

    /// (Re)opens the stream and queues the sound from `frame`.
    fn start_at(&mut self, frame: usize) -> Result<(), String> {
        let Some(pcm) = self.pcm.clone() else { return Ok(()) };
        let ready = *self.audio_ready.get_or_insert_with(|| unsafe { SDL_InitSubSystem(SDL_INIT_AUDIO) });
        if !ready {
            return Err(format!("SDL audio did not start: {}", sdl_error()));
        }
        let frame = frame.min(pcm.frames());
        let woken = self.device.0 == 0;
        unsafe {
            if woken {
                self.device = SDL_OpenAudioDevice(SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, std::ptr::null());
                if self.device.0 == 0 {
                    return Err(format!("no audio device: {}", sdl_error()));
                }
            }
            if self.stream.is_null() {
                let spec = SDL_AudioSpec { format: SDL_AUDIO_F32, channels: i32::from(pcm.channels), freq: pcm.sample_rate as i32 };
                self.stream = SDL_CreateAudioStream(&spec, &spec);
                if self.stream.is_null() {
                    return Err(format!("no audio stream: {}", sdl_error()));
                }
            } else {
                SDL_UnbindAudioStream(self.stream);
                SDL_ClearAudioStream(self.stream);
            }
            SDL_SetAudioStreamGain(self.stream, self.volume);
        }
        self.idle_since = None;
        self.bytes_put = 0;
        self.lead_bytes = 0;
        self.flushed = false;
        self.start_frame = frame;
        if woken {
            let silence = vec![0.0f32; (WAKE_UP * f64::from(pcm.sample_rate)) as usize * usize::from(pcm.channels)];
            self.put_samples(&silence)?;
            self.lead_bytes = self.bytes_put;
        }
        self.put(frame)?;
        if !self.paused && !unsafe { SDL_BindAudioStream(self.device, self.stream) } {
            return Err(format!("the audio device refused the sound: {}", sdl_error()));
        }
        Ok(())
    }

    fn put_samples(&mut self, data: &[f32]) -> Result<(), String> {
        let bytes = std::mem::size_of_val(data);
        if !unsafe { SDL_PutAudioStreamData(self.stream, data.as_ptr().cast(), bytes as i32) } {
            return Err(format!("SDL refused the sound: {}", sdl_error()));
        }
        self.bytes_put += bytes;
        Ok(())
    }

    /// Queues the sound from `frame` to its end; played once, the stream is then told it has everything (SDL keeps a sound's last
    /// frames back for its conversion until then, and they were never played).
    fn put(&mut self, frame: usize) -> Result<(), String> {
        let Some(pcm) = self.pcm.clone() else { return Ok(()) };
        self.put_samples(&pcm.samples[frame * usize::from(pcm.channels)..])?;
        if !self.looping {
            self.flush();
        }
        Ok(())
    }

    fn flush(&mut self) {
        if !self.flushed && !self.stream.is_null() {
            unsafe { SDL_FlushAudioStream(self.stream) };
            self.flushed = true;
        }
    }

    /// Stops and goes back to the start (the sound stays loaded).
    pub fn stop(&mut self) {
        self.close();
        self.paused = false;
        self.start_frame = 0;
        self.bytes_put = 0;
        self.lead_bytes = 0;
    }

    /// Plays or pauses; plays again from the start after the end. A paused stream is unbound from the device, which keeps running.
    pub fn toggle(&mut self) {
        if self.stream.is_null() {
            self.paused = false;
            let _ = self.start_at(0);
            return;
        }
        self.paused = !self.paused;
        unsafe {
            if self.paused {
                SDL_UnbindAudioStream(self.stream);
            } else {
                SDL_BindAudioStream(self.device, self.stream);
            }
        }
    }

    /// Jumps to a point (0 to 1) of the sound and plays from there.
    pub fn seek(&mut self, fraction: f32) {
        let Some(pcm) = &self.pcm else { return };
        let frame = (fraction.clamp(0.0, 1.0) as f64 * pcm.frames() as f64) as usize;
        self.paused = false;
        let _ = self.start_at(frame);
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 2.0);
        if !self.stream.is_null() {
            unsafe { SDL_SetAudioStreamGain(self.stream, self.volume) };
        }
    }

    fn queued(&self) -> usize {
        if self.stream.is_null() { 0 } else { unsafe { SDL_GetAudioStreamQueued(self.stream) }.max(0) as usize }
    }

    /// Every frame: queues the next copy of a looping sound before the stream runs dry, at the end of a sound played once goes back
    /// to the start, and closes the device once nothing has played for a while.
    pub fn tick(&mut self) {
        if self.stream.is_null() {
            if self.idle_since.is_some_and(|t| t.elapsed() > IDLE_CLOSE) {
                self.close_device();
                self.idle_since = None;
            }
            return;
        }
        let Some(pcm) = self.pcm.clone() else { return };
        if self.paused {
            return;
        }
        let queued = self.queued();
        let frame_bytes = usize::from(pcm.channels) * 4;
        let ahead = (LOOP_AHEAD * f64::from(pcm.sample_rate)) as usize * frame_bytes;
        if self.looping && queued < ahead {
            let _ = self.put(0);
        } else if !self.looping {
            // Looping turned off while playing: the copy queued is the last.
            self.flush();
            if queued == 0 {
                self.stop();
            }
        }
    }

    /// Where playback is (0 to 1).
    pub fn position(&self) -> f32 {
        let Some(pcm) = &self.pcm else { return 0.0 };
        if self.stream.is_null() {
            return 0.0;
        }
        let frames = pcm.frames().max(1);
        let played = self.bytes_put.saturating_sub(self.queued()).saturating_sub(self.lead_bytes) / (usize::from(pcm.channels) * 4);
        // The first copy starts at the seek point, the next ones (a loop) at 0.
        let first = frames.saturating_sub(self.start_frame);
        let frame = if played < first { self.start_frame + played } else { (played - first) % frames };
        (frame as f64 / frames as f64) as f32
    }
}

fn sdl_error() -> String {
    unsafe { std::ffi::CStr::from_ptr(sdl3_sys::error::SDL_GetError()).to_string_lossy().into_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope() {
        let pcm = Pcm { channels: 2, sample_rate: 10, samples: vec![0.0, 0.1, -0.5, 0.2, 0.9, 0.0, 0.0, 0.3] };
        assert_eq!(peaks(&pcm, 2), vec![0.5, 0.9]);
        assert_eq!(peaks(&pcm, 4), vec![0.1, 0.5, 0.9, 0.3]);
    }

    /// On SDL's dummy output (it takes audio in real time): a sound plays to its end after the wake-up silence, the device stays
    /// open for the next one, which plays without it.
    #[test]
    fn plays_whole_sound_on_an_open_device() {
        unsafe { sdl3_sys::hints::SDL_SetHint(sdl3_sys::hints::SDL_HINT_AUDIO_DRIVER, c"dummy".as_ptr()) };
        let pcm = Arc::new(Pcm { channels: 1, sample_rate: 48_000, samples: vec![0.1; 14_400] });
        let mut player = Player::default();
        let wait_end = |player: &mut Player| {
            let t = std::time::Instant::now();
            while player.playing() && t.elapsed().as_secs_f64() < 3.0 {
                player.tick();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            t.elapsed().as_secs_f64()
        };

        player.play(pcm.clone(), "a", None).expect("play");
        assert!(player.lead_bytes > 0, "silence first on a device just opened");
        let first = wait_end(&mut player);
        assert!(!player.playing() && first >= 0.45, "0.2 s of silence and 0.3 s of sound took {first} s");
        assert_ne!(player.device.0, 0, "the device stays open");

        player.play(pcm, "b", None).expect("play again");
        assert_eq!(player.lead_bytes, 0, "no silence on an open device");
        let second = wait_end(&mut player);
        assert!(!player.playing() && (0.25..1.0).contains(&second), "0.3 s of sound took {second} s");
    }
}
