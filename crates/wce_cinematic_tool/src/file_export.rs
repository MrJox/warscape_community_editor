//! File > Export > Video's formats (docs/plans/cinematic.md, the export remake): MP4 (H.264 or H.265) made by ffmpeg (the user's own,
//! or one fetched from BtbN's builds), the frames piped to it as they render; or the game's VP8 movie, in a mod pack (with its sound
//! event and subtitles' rows) or as loose files (`<name>.ca_vp8` and its sound as `<name>.wem`). Whole, or one file per shot of the
//! Camera Cuts with handle frames (a shot's handles keep its camera, so a video editor can trim).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use serde::{Deserialize, Serialize};
use wce_audio::decode::Pcm;
use wce_cinematic::movie_export::MovieEncoder;

/// What a video export writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Format {
    /// MP4 through ffmpeg: to watch and share.
    #[default]
    Mp4,
    /// The game's VP8 movie.
    CaVp8,
}

impl Format {
    pub const ALL: [Format; 2] = [Format::Mp4, Format::CaVp8];

    pub fn label(self) -> &'static str {
        match self {
            Format::Mp4 => "MP4",
            Format::CaVp8 => "ca_vp8 (the game's movie)",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Format::Mp4 => "A video to watch or share, made by ffmpeg",
            Format::CaVp8 => "The game's own movie format",
        }
    }
}

/// MP4's video codec.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Codec {
    #[default]
    H264,
    H265,
}

impl Codec {
    pub const ALL: [Codec; 2] = [Codec::H264, Codec::H265];

    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::H265 => "H.265 (HEVC)",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Codec::H264 => "Plays everywhere",
            Codec::H265 => "About half the size at the same quality; slower to encode, not every player has it",
        }
    }

    /// ffmpeg's encoder.
    pub fn encoder(self) -> &'static str {
        match self {
            Codec::H264 => "libx264",
            Codec::H265 => "libx265",
        }
    }
}

/// MP4's balance of quality and size: a constant quality (CRF), or a bitrate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Quality {
    Best,
    #[default]
    High,
    Balanced,
    Small,
    /// The bitrate field's average rate.
    Bitrate,
}

impl Quality {
    pub const ALL: [Quality; 5] = [Quality::Best, Quality::High, Quality::Balanced, Quality::Small, Quality::Bitrate];

    pub fn label(self) -> &'static str {
        match self {
            Quality::Best => "Best (largest)",
            Quality::High => "High",
            Quality::Balanced => "Balanced",
            Quality::Small => "Small (smallest)",
            Quality::Bitrate => "Bitrate",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Quality::Best => "Visually lossless: for editing or uploading",
            Quality::High => "Hard to tell from the render; a sensible size",
            Quality::Balanced => "ffmpeg's default: good to watch, much smaller",
            Quality::Small => "For sharing where size matters; detail softens",
            Quality::Bitrate => "An average rate you choose (a size you can predict)",
        }
    }

    /// The codec's constant rate factor (x265's scale sits about five above x264's for the same picture); none for a bitrate.
    pub fn crf(self, codec: Codec) -> Option<u32> {
        let x264 = match self {
            Quality::Best => 16,
            Quality::High => 19,
            Quality::Balanced => 23,
            Quality::Small => 28,
            Quality::Bitrate => return None,
        };
        Some(if codec == Codec::H265 { x264 + 4 } else { x264 })
    }
}

/// Where a ca_vp8 export goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Vp8Into {
    /// A mod pack with the movie, its sound event and its subtitles' rows (the game plays it as is).
    #[default]
    Pack,
    /// `<name>.ca_vp8` and its sound as `<name>.wem`.
    Files,
}

impl Vp8Into {
    pub fn label(self) -> &'static str {
        match self {
            Vp8Into::Pack => "Movie pack",
            Vp8Into::Files => "Files",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Vp8Into::Pack => "A mod pack with the movie, its sound event, its videos row and its subtitles: the game plays it as it is",
            Vp8Into::Files => "The movie as a .ca_vp8 file and its sound as a .wem beside it, to add to a pack yourself",
        }
    }
}

/// A run of frames written as one file: clip frames `from` to `to` (end exclusive), seen through `camera` (a shot's own, for its
/// handles; None: the live one), named `stem`.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub from: usize,
    pub to: usize,
    pub camera: Option<u32>,
    pub stem: String,
}

/// The runs a clip is written as: whole (`shots` None), or one per shot (`(from s, to s, camera, camera's name)`) with `handles`
/// frames more each side within the clip, named `<base>_010_<camera>`, `_020_`...
pub fn runs(base: &str, frames: usize, fps: f64, shots: Option<&[(f64, f64, u32, String)]>, handles: usize) -> Vec<Shot> {
    let Some(shots) = shots.filter(|s| s.len() > 1) else {
        return vec![Shot { from: 0, to: frames, camera: None, stem: base.to_owned() }];
    };
    shots
        .iter()
        .enumerate()
        .map(|(k, (a, b, cam, name))| {
            let (from, to) = (((a * fps).round() as usize).min(frames), ((b * fps).round() as usize).min(frames));
            Shot {
                from: from.saturating_sub(handles),
                to: (to + handles).min(frames),
                camera: Some(*cam),
                stem: format!("{base}_{:03}_{}", (k + 1) * 10, wce_cinematic::scene::sanitize_key(name)),
            }
        })
        .collect()
}

/// A stretch of the sound (seconds); past the sound's end, silence (the clip may be longer than its last sound).
pub fn stretch(pcm: &Pcm, from_s: f64, to_s: f64) -> Pcm {
    let ch = usize::from(pcm.channels.max(1));
    let rate = pcm.sample_rate.max(1);
    let frames = pcm.samples.len() / ch;
    let a = ((from_s.max(0.0) * f64::from(rate)).round() as usize).min(frames);
    let b = ((to_s.max(0.0) * f64::from(rate)).round() as usize).clamp(a, frames);
    let want = ((to_s - from_s).max(0.0) * f64::from(rate)).round() as usize;
    let mut samples = pcm.samples[a * ch..b * ch].to_vec();
    samples.resize(samples.len() + want.saturating_sub(b - a) * ch, 0.0);
    Pcm { channels: pcm.channels, sample_rate: pcm.sample_rate, samples }
}

/// A 16-bit PCM WAV of a sound.
pub fn wav_bytes(pcm: &Pcm) -> Vec<u8> {
    let ch = u32::from(pcm.channels.max(1));
    let rate = pcm.sample_rate.max(1);
    let data: Vec<u8> = pcm.samples.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16).flat_map(i16::to_le_bytes).collect();
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend(b"RIFF");
    out.extend((36 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((ch as u16).to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * ch * 2).to_le_bytes());
    out.extend((ch as u16 * 2).to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

/// MP4's encoding: the codec, the quality, the bitrate (Mbit/s, for `Quality::Bitrate`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mp4 {
    pub codec: Codec,
    pub quality: Quality,
    pub mbps: f32,
}

/// ffmpeg's arguments: raw RGBA frames on its input, the WAV beside it (when there is sound), the codec and its rate.
pub fn ffmpeg_args(mp4: Mp4, w: u32, h: u32, fps: u32, wav: Option<&Path>, out: &Path) -> Vec<String> {
    let mut a: Vec<String> = ["-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba"].map(str::to_owned).to_vec();
    a.extend(["-s".into(), format!("{w}x{h}"), "-framerate".into(), fps.to_string(), "-i".into(), "-".into()]);
    if let Some(wav) = wav {
        a.extend(["-i".into(), wav.display().to_string(), "-map".into(), "0:v".into(), "-map".into(), "1:a".into()]);
    }
    a.extend(["-c:v".into(), mp4.codec.encoder().into(), "-preset".into(), "medium".into()]);
    match mp4.quality.crf(mp4.codec) {
        Some(crf) => a.extend(["-crf".into(), crf.to_string()]),
        None => {
            let kbps = (mp4.mbps.clamp(0.1, 500.0) * 1000.0).round() as u32;
            a.extend([
                "-b:v".into(),
                format!("{kbps}k"),
                "-maxrate".into(),
                format!("{}k", kbps * 3 / 2),
                "-bufsize".into(),
                format!("{}k", kbps * 2),
            ]);
        }
    }
    // Quiet x265's banner; tag HEVC as players expect it in MP4.
    if mp4.codec == Codec::H265 {
        a.extend(["-x265-params".into(), "log-level=error".into(), "-tag:v".into(), "hvc1".into()]);
    }
    a.extend(["-pix_fmt", "yuv420p", "-movflags", "+faststart"].map(str::to_owned));
    if wav.is_some() {
        a.extend(["-c:a", "aac", "-b:a", "192k"].map(str::to_owned));
    }
    a.push(out.display().to_string());
    a
}

/// Which of MP4's codecs an ffmpeg has (`ffmpeg -encoders`): (H.264, H.265).
pub fn encoders(ffmpeg: &Path) -> (bool, bool) {
    let out = Command::new(ffmpeg).args(["-hide_banner", "-encoders"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    (text.contains(" libx264 "), text.contains(" libx265 "))
}

/// Where a run's frames go.
pub enum Sink {
    Ffmpeg {
        child: Child,
        stdin: Option<ChildStdin>,
        out: PathBuf,
        wav: Option<PathBuf>,
        log: PathBuf,
    },
    /// A loose ca_vp8, and its sound (the wem written when the run ends).
    Vp8 {
        encoder: Box<MovieEncoder>,
        out: PathBuf,
        sound: Option<Pcm>,
    },
}

impl Sink {
    /// MP4: ffmpeg started on the run's file in `dir` (the run's sound written first, beside it).
    pub fn ffmpeg(ffmpeg: &Path, mp4: Mp4, dir: &Path, run: &Shot, size: (u32, u32), fps: u32, sound: Option<Pcm>) -> Result<Self, String> {
        let out = dir.join(format!("{}.mp4", run.stem));
        let wav = match sound {
            Some(pcm) => {
                let p = dir.join(format!("{}.wce_sound.wav", run.stem));
                std::fs::write(&p, wav_bytes(&pcm)).map_err(|e| format!("{}: {e}", p.display()))?;
                Some(p)
            }
            None => None,
        };
        let log = dir.join(format!("{}.wce_ffmpeg.log", run.stem));
        let err = std::fs::File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
        let mut child = Command::new(ffmpeg)
            .args(ffmpeg_args(mp4, size.0, size.1, fps, wav.as_deref(), &out))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(err)
            .spawn()
            .map_err(|e| format!("ffmpeg: {e}"))?;
        let stdin = child.stdin.take();
        Ok(Sink::Ffmpeg { child, stdin, out, wav, log })
    }

    /// A loose ca_vp8 for the run in `dir`, at `kbps`.
    pub fn vp8(dir: &Path, run: &Shot, size: (u32, u32), fps: u32, kbps: u32, sound: Option<Pcm>) -> Result<Self, String> {
        let mut settings = wce_video::EncoderSettings::movie(size.0, size.1, fps);
        settings.target_kbps = kbps;
        Ok(Sink::Vp8 { encoder: Box::new(MovieEncoder::new(&settings)?), out: dir.join(format!("{}.ca_vp8", run.stem)), sound })
    }

    pub fn push(&mut self, rgba: &[u8]) -> Result<(), String> {
        match self {
            Sink::Ffmpeg { stdin, .. } => {
                stdin.as_mut().ok_or("ffmpeg's input is closed")?.write_all(rgba).map_err(|e| format!("ffmpeg stopped taking frames: {e}"))
            }
            Sink::Vp8 { encoder, .. } => encoder.push_rgba(rgba),
        }
    }

    /// Ends the run: ffmpeg finishes its file (its sound's WAV and its log removed when it succeeds); the ca_vp8 and its wem are written.
    /// Returns the files written.
    pub fn finish(self) -> Result<Vec<PathBuf>, String> {
        match self {
            Sink::Ffmpeg { mut child, stdin, out, wav, log } => {
                drop(stdin);
                let status = child.wait().map_err(|e| format!("ffmpeg: {e}"))?;
                if let Some(w) = &wav {
                    let _ = std::fs::remove_file(w);
                }
                if !status.success() {
                    let said = std::fs::read_to_string(&log).unwrap_or_default();
                    return Err(format!("ffmpeg failed ({status}): {}", said.lines().last().unwrap_or("see its log")));
                }
                let _ = std::fs::remove_file(&log);
                Ok(vec![out])
            }
            Sink::Vp8 { encoder, out, sound } => {
                let bytes = encoder.finish()?.to_ca_vp8().map_err(|e| e.to_string())?;
                std::fs::write(&out, bytes).map_err(|e| format!("{}: {e}", out.display()))?;
                let mut written = vec![out.clone()];
                if let Some(pcm) = sound {
                    let wem = wce_audio::encode::encode_wem(&pcm, wce_audio::encode::DEFAULT_QUALITY).map_err(|e| e.to_string())?;
                    let path = out.with_extension("wem");
                    std::fs::write(&path, wem).map_err(|e| format!("{}: {e}", path.display()))?;
                    written.push(path);
                }
                Ok(written)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_cover_the_clip_or_its_shots() {
        assert_eq!(runs("m", 300, 30.0, None, 5), [Shot { from: 0, to: 300, camera: None, stem: "m".into() }]);
        let shots = vec![(0.0, 4.0, 7, "Wide".to_owned()), (4.0, 10.0, 9, "Close up".to_owned())];
        let r = runs("m", 300, 30.0, Some(&shots), 6);
        assert_eq!(r[0], Shot { from: 0, to: 126, camera: Some(7), stem: "m_010_wide".into() });
        assert_eq!(r[1], Shot { from: 114, to: 300, camera: Some(9), stem: "m_020_close_up".into() });
        // One shot: the clip whole.
        assert_eq!(runs("m", 300, 30.0, Some(&shots[..1]), 6).len(), 1);
    }

    #[test]
    fn a_wav_of_a_stretch() {
        let pcm = Pcm { channels: 2, sample_rate: 48_000, samples: vec![0.5; 48_000 * 2] };
        let w = wav_bytes(&stretch(&pcm, 0.5, 1.5));
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 48_000 * 2 * 2, "a second: half sound, half silence");
        assert_eq!(i16::from_le_bytes([w[44], w[45]]), 16384);
        assert_eq!(i16::from_le_bytes([w[w.len() - 2], w[w.len() - 1]]), 0);
    }

    #[test]
    fn ffmpeg_gets_the_frames_the_codec_and_the_rate() {
        let mp4 = Mp4 { codec: Codec::H265, quality: Quality::High, mbps: 8.0 };
        let s = ffmpeg_args(mp4, 1920, 1080, 30, Some(Path::new("s.wav")), Path::new("o.mp4")).join(" ");
        assert!(s.contains("-f rawvideo -pix_fmt rgba -s 1920x1080 -framerate 30 -i -"), "{s}");
        assert!(s.contains("-c:v libx265") && s.contains("-crf 23") && s.contains("-tag:v hvc1") && s.contains("-c:a aac"), "{s}");
        assert!(s.ends_with("o.mp4"), "{s}");
        let mp4 = Mp4 { codec: Codec::H264, quality: Quality::Bitrate, mbps: 8.0 };
        let s = ffmpeg_args(mp4, 640, 360, 24, None, Path::new("o.mp4")).join(" ");
        assert!(
            s.contains("libx264") && s.contains("-b:v 8000k") && !s.contains("-crf") && !s.contains("-c:a") && !s.contains("-map"),
            "{s}"
        );
    }
}
