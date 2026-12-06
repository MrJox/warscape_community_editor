//! File > Export > Video (docs/plans/cinematic.md, the export remake): a clip rendered frame by frame offscreen through the preview (the
//! same scene the viewport shows), the fades, cinematic bars and (burned in) subtitles laid over each picture, then written as MP4
//! through ffmpeg or as the game's VP8 movie: loose (`.ca_vp8`, its sound a `.wem`) or in a mod pack with its sound mixed down and given
//! a `Play_Movie_<name>` event, and the `videos` and `subtitle_timings` rows and loc. A live export renders a few frames per editor frame
//! (the editor stays responsive, with its progress); a scripted one all at once.

use std::path::PathBuf;
use std::sync::Arc;

use rpfm_lib::schema::Schema;
use serde::{Deserialize, Serialize};
use wce_audio::decode::Pcm;
use wce_audio::library::SoundLibrary;
use wce_cinematic::eval::{SceneFrame, SpeedTable, evaluate};
use wce_cinematic::movie_export::{MovieEncoder, frame_count, mixdown, movie_files, subtitle_frames};
use wce_cinematic::scene::{Project, sanitize_key};
use wce_editor::editor::Editor;
use wce_render::render_target::RenderTarget;
use wce_scene::render_scene::DocumentId;
use wce_ui_model::fonts::ResolvedFont;
use wce_vfs::files::Files;
use wce_video::EncoderSettings;

use crate::file_export::{Codec, Format, Mp4, Quality, Shot, Sink, Vp8Into};
use crate::preview::{Preview, camera_of};

/// The video export's choices (kept in the tool's settings between exports, but the clip's frame rate and motion blur, which the clip
/// has).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    pub format: Format,
    pub codec: Codec,
    pub quality: Quality,
    /// MP4's bitrate, Mbit/s (`Quality::Bitrate`).
    pub mbps: f32,
    pub vp8_into: Vp8Into,
    /// ca_vp8's rate cap, kbit/s.
    pub vp8_kbps: u32,
    pub width: u32,
    pub height: u32,
    pub audio: bool,
    /// Subtitles: burned into the pictures; a movie pack's are the game's (its rows), drawn by the game.
    pub subtitles: bool,
    pub language: String,
    pub per_shot: bool,
    pub handles: usize,
    pub fade: bool,
    pub bars: bool,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            format: Format::Mp4,
            codec: Codec::H264,
            quality: Quality::High,
            mbps: 12.0,
            vp8_into: Vp8Into::Pack,
            vp8_kbps: 20000,
            width: 1920,
            height: 1080,
            audio: true,
            subtitles: true,
            language: "en".to_owned(),
            per_shot: false,
            handles: 0,
            fade: true,
            bars: true,
        }
    }
}

impl Output {
    /// The game's movie in a mod pack (the clip whole, one movie).
    pub fn pack(&self) -> bool {
        self.format == Format::CaVp8 && self.vp8_into == Vp8Into::Pack
    }

    /// The file's extension.
    pub fn extension(&self) -> &'static str {
        match (self.format, self.vp8_into) {
            (Format::Mp4, _) => "mp4",
            (Format::CaVp8, Vp8Into::Pack) => "pack",
            (Format::CaVp8, Vp8Into::Files) => "ca_vp8",
        }
    }

    fn mp4(&self) -> Mp4 {
        Mp4 { codec: self.codec, quality: self.quality, mbps: self.mbps }
    }
}

pub struct MovieJob {
    pub path: PathBuf,
    pub name: String,
    project: Project,
    clip: u32,
    doc: DocumentId,
    next: usize,
    total: usize,
    /// The movie pack's encoder.
    encoder: Option<MovieEncoder>,
    target: RenderTarget,
    out: Output,
    ffmpeg: Option<PathBuf>,
    /// The subtitles' font, when they are burned in.
    font: Option<ResolvedFont>,
    /// The runs written (the movie pack: the clip whole), the one being written, frames written so far.
    runs: Vec<Shot>,
    run: usize,
    written_frames: usize,
    sink: Option<Sink>,
    /// The clip's sound (files: each run's stretch of it beside its pictures), and the files written.
    sound: Option<Pcm>,
    written: Vec<PathBuf>,
    warnings: Vec<String>,
}

impl MovieJob {
    /// `path`: the pack, or the first file (its folder and its stem name the files). `sound`: the game's files and sound library, for the
    /// files' sound (mixed at once). `ffmpeg`: MP4's encoder. `font`: the subtitles' (none: not burned in).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        path: PathBuf,
        project: Project,
        clip: u32,
        doc: DocumentId,
        out: Output,
        sound: Option<(&Arc<dyn Files>, Option<&SoundLibrary>)>,
        ffmpeg: Option<PathBuf>,
        font: Option<ResolvedFont>,
    ) -> Result<Self, String> {
        let c = project.clip(clip).ok_or("no such clip")?;
        if out.format == Format::Mp4 && ffmpeg.is_none() {
            return Err("MP4 needs ffmpeg: download it or pick it in the export window".into());
        }
        // A movie pack's movie (and its sound event) is named after the battle and the clip; files after the file picked.
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty());
        let name = format!("{}_{}", sanitize_key(&project.battle.key), sanitize_key(&c.name));
        let total = frame_count(c);
        let pack = out.pack();
        let mut warnings = vec![];
        let shots: Vec<(f64, f64, u32, String)> = wce_cinematic::eval::shots(c)
            .into_iter()
            .map(|(a, b, cam)| (a, b, cam, c.tracks.iter().find(|t| t.id == cam).map_or(String::new(), |t| t.name.clone())))
            .collect();
        let runs = if pack {
            vec![Shot { from: 0, to: total, camera: None, stem: name.clone() }]
        } else {
            let base = stem.unwrap_or_else(|| name.clone());
            crate::file_export::runs(&base, total, f64::from(c.fps.max(1)), out.per_shot.then_some(shots.as_slice()), out.handles)
        };
        // Files: the sound mixed now, each run gets its stretch (the pack mixes when it is written).
        let sound = match (pack, out.audio, sound) {
            (false, true, Some((files, lib))) => {
                let owned;
                let lib = match lib {
                    Some(l) => l,
                    None => {
                        owned = SoundLibrary::load(files.as_ref());
                        &owned
                    }
                };
                let mut missing = vec![];
                let pcm = mixdown(&project, c, lib, files.as_ref(), &mut missing);
                warnings.extend(missing.into_iter().map(|m| format!("no sound event {m}: left out of the mix")));
                (!pcm.samples.iter().all(|s| s.abs() < 1e-6)).then_some(pcm)
            }
            _ => None,
        };
        let font = if out.subtitles && !pack {
            if font.is_none() && c.tracks.iter().any(|t| matches!(t.content, wce_cinematic::scene::TrackContent::Subtitles { .. })) {
                warnings.push("the game's subtitle font can't be read: the subtitles are left out".into());
            }
            font
        } else {
            None
        };
        let encoder = if pack {
            let mut settings = EncoderSettings::movie(out.width, out.height, c.fps.max(1));
            settings.target_kbps = out.vp8_kbps;
            Some(MovieEncoder::new(&settings)?)
        } else {
            None
        };
        Ok(Self {
            path,
            name,
            clip,
            doc,
            next: 0,
            encoder,
            target: RenderTarget::default(),
            project,
            total: runs.iter().map(|r| r.to - r.from).sum(),
            runs,
            run: 0,
            written_frames: 0,
            sink: None,
            sound,
            written: vec![],
            warnings,
            out,
            ffmpeg,
            font,
        })
    }

    pub fn progress(&self) -> (usize, usize) {
        (self.written_frames, self.total)
    }

    /// Renders up to `budget` frames (all with `None`). Ok(true) when every frame is in.
    pub fn step(
        &mut self,
        e: &mut Editor,
        preview: &mut Preview,
        ground: &mut crate::ground::Ground,
        speeds: &SpeedTable,
        budget: Option<usize>,
    ) -> Result<bool, String> {
        let clip = self.project.clip(self.clip).ok_or("the clip is gone")?.clone();
        let fps = clip.fps.max(1) as f64;
        let (width, height) = (self.out.width, self.out.height);
        let pack = self.out.pack();
        let mut done = 0;
        while self.run < self.runs.len() && budget.is_none_or(|b| done < b) {
            let run = self.runs[self.run].clone();
            // A run starts: its first frame, its file (files).
            let first = self.sink.is_none() && (!pack || self.written_frames == 0);
            if first {
                self.next = run.from;
                if !pack {
                    let dir = self.path.parent().map(PathBuf::from).unwrap_or_default();
                    let sound = self.sound.as_ref().map(|s| crate::file_export::stretch(s, run.from as f64 / fps, run.to as f64 / fps));
                    let sink = match self.out.format {
                        Format::Mp4 => {
                            let ffmpeg = self.ffmpeg.as_deref().ok_or("no ffmpeg")?;
                            Sink::ffmpeg(ffmpeg, self.out.mp4(), &dir, &run, (width, height), clip.fps.max(1), sound)?
                        }
                        Format::CaVp8 => Sink::vp8(&dir, &run, (width, height), clip.fps.max(1), self.out.vp8_kbps, sound)?,
                    };
                    self.sink = Some(sink);
                }
            }
            if self.next >= run.to {
                if let Some(s) = self.sink.take() {
                    self.written.extend(s.finish()?);
                }
                self.run += 1;
                continue;
            }
            let t = self.next as f64 / fps;
            // A shot's run sees through its camera all along (its handles too, past its cuts).
            let seen = |f: SceneFrame| match run.camera {
                Some(cam) => {
                    let mut f = f;
                    if let Some((_, c)) = f.cameras.iter().find(|(id, _)| *id == cam) {
                        f.camera = Some(c.clone());
                    }
                    f
                }
                None => f,
            };
            let frame = seen(evaluate(&self.project, &clip, speeds, t));
            // Pose the scene; wait for the units' models (a live export comes back next frame).
            let units = e.scene.game_units.max(1e-3);
            if let Some(c) = &frame.camera {
                e.viewport.controller().set_camera(&camera_of(c, units));
            }
            ground.follow(e);
            let heights = ground.heights();
            preview.update(e, self.doc, &self.project, &frame, heights.as_ref().map(|h| h as &dyn Fn(f32, f32) -> f32));
            if preview.busy() {
                if e.scripted_input() {
                    continue;
                }
                return Ok(false);
            }
            let units = e.scene.game_units.max(1e-3);
            let cam = match &frame.camera {
                Some(c) => camera_of(c, units),
                None => e.viewport.camera(),
            };
            let mut rgba = wce_editor::viewport::render_offscreen(e, &mut self.target, width, height, cam, t as f32, self.next == run.from)
                .ok_or("the renderer could not draw the frame")?;
            // Motion blur: the frame and three more moments of its 180 degree shutter, averaged (the scene posed at each).
            if clip.motion_blur {
                const SUB: usize = 4;
                let mut sum: Vec<u32> = rgba.iter().map(|&v| u32::from(v)).collect();
                for k in 1..SUB {
                    let ts = t + k as f64 / SUB as f64 * 0.5 / fps;
                    let sub = seen(evaluate(&self.project, &clip, speeds, ts));
                    preview.update(e, self.doc, &self.project, &sub, heights.as_ref().map(|h| h as &dyn Fn(f32, f32) -> f32));
                    let cam = sub.camera.as_ref().map_or(cam, |c| camera_of(c, units));
                    let more = wce_editor::viewport::render_offscreen(e, &mut self.target, width, height, cam, ts as f32, false)
                        .ok_or("the renderer could not draw the frame")?;
                    sum.iter_mut().zip(&more).for_each(|(s, &v)| *s += u32::from(v));
                }
                rgba = sum.into_iter().map(|s| ((s + SUB as u32 / 2) / SUB as u32) as u8).collect();
            }
            let bar = overlay(&mut rgba, width, height, &frame, self.out.fade, self.out.bars);
            if let Some(font) = &self.font
                && let Some(text) =
                    frame.subtitle.as_ref().and_then(|id| self.project.text(id, &self.out.language)).filter(|t| !t.is_empty())
            {
                crate::burn::subtitle(&mut rgba, width, height, font, text, bar as f32);
            }
            match &mut self.sink {
                Some(s) => s.push(&rgba)?,
                None => self.encoder.as_mut().ok_or("finished")?.push_rgba(&rgba)?,
            }
            self.next += 1;
            self.written_frames += 1;
            done += 1;
        }
        Ok(self.run >= self.runs.len())
    }

    /// Encodes the rest, mixes the sound, writes the pack. Returns what was written and the warnings.
    pub fn finish(mut self, files: &Arc<dyn Files>, library: Option<&SoundLibrary>) -> Result<(String, Vec<String>), String> {
        let (width, height) = (self.out.width, self.out.height);
        if !self.out.pack() {
            let dir = self.path.parent().map_or(String::new(), |d| d.display().to_string());
            let names: Vec<String> = self.written.iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
            let sound = if self.sound.is_some() { ", with its sound" } else { ", silent" };
            return Ok((format!("wrote {} in {dir} ({} frames, {width} x {height}{sound})", names.join(", "), self.total), self.warnings));
        }
        let movie = self.encoder.take().ok_or("finished already")?.finish()?;
        let bytes = movie.to_ca_vp8().map_err(|e| e.to_string())?;
        let clip = self.project.clip(self.clip).ok_or("the clip is gone")?.clone();
        let owned;
        let lib = match library {
            Some(l) => l,
            None => {
                owned = SoundLibrary::load(files.as_ref());
                &owned
            }
        };
        let mut missing = vec![];
        let sound = if self.out.audio { Some(mixdown(&self.project, &clip, lib, files.as_ref(), &mut missing)) } else { None };
        let sound = sound.filter(|s| !s.samples.iter().all(|v| v.abs() < 1e-6));
        let schema = files
            .game()
            .and_then(wce_foundation::settings::rpfm_schema_path)
            .and_then(|s| Schema::load(&s, None).ok())
            .ok_or("no RPFM schema for the game")?;
        let subs = if self.out.subtitles { subtitle_frames(&self.project, &clip, &self.out.language) } else { vec![] };
        let mf = movie_files(&self.name, sound.as_ref(), &subs, &self.out.language, lib, files.as_ref(), &schema)?;
        let mut out = mf.files;
        out.push((format!("movies/{}.ca_vp8", self.name), bytes));
        wce_vfs::mod_pack::write_pack(&self.path, &self.project.game, out, vec![])?;
        let mut warnings = self.warnings;
        warnings.extend(mf.warnings);
        warnings.extend(missing.into_iter().map(|m| format!("no sound event {m}: left out of the mix")));
        Ok((format!("wrote {} ({} frames, {width} x {height}, event {})", self.path.display(), self.total, mf.event), warnings))
    }
}

/// The fade (towards black) and the cinematic bars (an eighth of the height at full strength, top and bottom) over a picture; the
/// bars' height in pixels.
fn overlay(rgba: &mut [u8], w: u32, h: u32, f: &SceneFrame, fade: bool, bars: bool) -> u32 {
    let keep = if fade { (1.0 - f.fade.clamp(0.0, 1.0)) as f64 } else { 1.0 };
    let bar = if bars { (f.letterbox.clamp(0.0, 1.0) as f64 * h as f64 / 8.0).round() as u32 } else { 0 };
    for y in 0..h {
        let black = y < bar || y >= h - bar;
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            for c in 0..3 {
                rgba[o + c] = if black { 0 } else { (rgba[o + c] as f64 * keep).round() as u8 };
            }
            rgba[o + 3] = 255;
        }
    }
    bar
}
