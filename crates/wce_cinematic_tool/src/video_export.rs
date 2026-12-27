//! File > Export > Video's window (docs/plans/cinematic.md, the export remake): the clip; the format (MP4 with its codec and quality,
//! or the game's ca_vp8 as a movie pack or as files); the shared options (size, frame rate, motion blur, sound, subtitles, a file per
//! shot, fade and bars); and, for MP4, ffmpeg: found on its own (`WCE_FFMPEG`, the settings, the PATH), picked by the user, or
//! downloaded from BtbN's builds into the editor's data folder. The choices and ffmpeg's path are kept in the tool's settings.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};

use serde::{Deserialize, Serialize};
use wce_cinematic::scene::{Clip, Project, sanitize_key};
use wce_editor::editor::Editor;
use wce_editor::gui::{self, v2};
use wce_editor::{icons, settings_window, theme};
use wce_updater::Progress;

use crate::export::Output;
use crate::file_export::{Codec, Format, Quality, Vp8Into};
use crate::tool::CinematicTool;

/// The tool's settings table (`[tools.cinematic]`).
pub const SETTINGS: &str = "cinematic";

/// The key of the ffmpeg Pick button's dialog (`file_dialogs::ask_file`).
const FFMPEG_PICK: &str = "cinematic.ffmpeg_pick";

/// The Cinematic tool's settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The ffmpeg picked or downloaded (none: `WCE_FFMPEG` or the PATH).
    pub ffmpeg: Option<PathBuf>,
    /// The format last exported, and each format's last choices (none: its first ones, `Output::for_format`).
    pub format: Format,
    pub mp4: Option<Output>,
    pub ca_vp8: Option<Output>,
}

impl Settings {
    fn output(&self, format: Format) -> Output {
        let kept = if format == Format::Mp4 { &self.mp4 } else { &self.ca_vp8 };
        let mut out = kept.clone().unwrap_or_else(|| Output::for_format(format));
        out.format = format;
        out
    }
}

/// The export's choices: the clip, its motion blur, gore and burning (written into the clip exported),
/// each format's output, and the one chosen.
#[derive(Clone, Debug)]
pub struct Options {
    pub clip: u32,
    pub blur: bool,
    pub gore: bool,
    pub burning: bool,
    pub format: Format,
    pub mp4: Output,
    pub ca_vp8: Output,
    /// The size is typed rather than one of `RESOLUTIONS`.
    custom: bool,
}

impl Options {
    /// The chosen format's output.
    pub fn out(&self) -> &Output {
        if self.format == Format::Mp4 { &self.mp4 } else { &self.ca_vp8 }
    }

    fn out_mut(&mut self) -> &mut Output {
        if self.format == Format::Mp4 { &mut self.mp4 } else { &mut self.ca_vp8 }
    }
}

/// The sizes offered (the game's movies are 1920 x 1080).
const RESOLUTIONS: &[(&str, u32, u32)] = &[
    ("3840 x 2160 (4K)", 3840, 2160),
    ("2560 x 1440", 2560, 1440),
    ("1920 x 1080 (vanilla)", 1920, 1080),
    ("1280 x 720", 1280, 720),
    ("960 x 540", 960, 540),
];
const FRAME_RATES: &[u32] = &[24, 25, 30, 50, 60];
/// ca_vp8's rate cap, kbit/s.
const VP8_RATES: &[(&str, u32)] =
    &[("Low (5.5 Mbit/s, vanilla)", 5500), ("Medium (10 Mbit/s)", 10000), ("High (20 Mbit/s)", 20000), ("Best (40 Mbit/s)", 40000)];

/// A size in bytes for people: kB, MB or GB.
fn bytes_text(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} kB", (b / 1e3).max(1.0))
    }
}

/// ffmpeg as the window knows it.
#[derive(Default)]
pub struct Ffmpeg {
    /// Looked for (None: not yet): the program, and its codecs (H.264, H.265).
    found: Option<Option<(PathBuf, bool, bool)>>,
    download: Option<(Arc<Progress>, Receiver<Result<PathBuf, String>>)>,
    error: Option<String>,
}

impl Ffmpeg {
    /// Looks for ffmpeg again (the settings' first) and asks it for its codecs.
    pub fn refresh(&mut self, e: &Editor) {
        let s: Settings = e.tool_settings(SETTINGS);
        wce_cinematic::movie_edit::set_ffmpeg(s.ffmpeg);
        self.found = Some(wce_cinematic::movie_edit::find_ffmpeg().map(|p| {
            let (h264, h265) = crate::file_export::encoders(&p);
            (p, h264, h265)
        }));
    }

    /// The program, when found.
    pub fn path(&mut self, e: &Editor) -> Option<PathBuf> {
        if self.found.is_none() {
            self.refresh(e);
        }
        self.found.clone().flatten().map(|f| f.0)
    }

    /// Whether the ffmpeg found has `codec`.
    fn has(&self, codec: Codec) -> bool {
        self.found.as_ref().and_then(Option::as_ref).is_some_and(|f| if codec == Codec::H264 { f.1 } else { f.2 })
    }

    fn set(&mut self, e: &mut Editor, path: Option<PathBuf>) {
        e.update_tool_settings(SETTINGS, |s: &mut Settings| s.ffmpeg = path);
        self.error = None;
        self.refresh(e);
    }

    /// A download that ended: its program kept in the settings.
    fn poll(&mut self, e: &mut Editor) {
        let Some((_, rx)) = &self.download else { return };
        let Ok(result) = rx.try_recv() else { return };
        self.download = None;
        match result {
            Ok(p) => {
                self.set(e, Some(p.clone()));
                e.status(&format!("FFmpeg downloaded to {}", p.display()), false);
            }
            Err(err) => self.error = Some(err),
        }
    }

    fn start_download(&mut self, e: &Editor) {
        let dir = e.settings_ref().paths().data_dir().join("ffmpeg");
        let progress = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let p = progress.clone();
        std::thread::spawn(move || {
            let _ = tx.send(wce_updater::ffmpeg::latest().and_then(|asset| wce_updater::ffmpeg::install(&asset, &dir, &p)));
        });
        self.error = None;
        self.download = Some((progress, rx));
    }

    /// The section of Settings > Integrations.
    pub fn settings(&mut self, e: &mut Editor) {
        self.path(e);
        gui::separator_text("FFmpeg");
        self.ui(e, settings_window::label);
    }

    /// ffmpeg's rows: where it is and its codecs, or the download and the picker. `row` draws a row's label as the window's others are.
    fn ui(&mut self, e: &mut Editor, row: fn(&str)) {
        self.poll(e);
        let found = self.found.clone().flatten();
        row("FFmpeg");
        if let Some((progress, _)) = &self.download {
            let mb = |b: u64| b as f64 / 1_048_576.0;
            let (done, total) = (progress.done.load(Ordering::Relaxed), progress.total.load(Ordering::Relaxed));
            match progress.fraction() {
                Some(f) if f >= 1.0 => gui::progress_bar(1.0, -70.0, "Unpacking..."),
                Some(f) => gui::progress_bar(f, -70.0, &format!("{:.1} / {:.1} MB", mb(done), mb(total))),
                None => gui::progress_bar(0.0, -70.0, "Asking GitHub..."),
            }
            gui::same_line();
            if gui::button("Cancel##ffdl") {
                progress.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }
        match &found {
            Some((p, h264, h265)) => {
                let codecs: Vec<&str> = [(*h264, "H.264"), (*h265, "H.265")].into_iter().filter(|c| c.0).map(|c| c.1).collect();
                let (icon, colour) =
                    if codecs.is_empty() { (icons::TRIANGLE_ALERT, theme::warning()) } else { (icons::CIRCLE_CHECK, theme::success()) };
                gui::text_colored(
                    colour,
                    &format!("{icon}  {}", p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())),
                );
                if gui::is_item_hovered() {
                    let has =
                        if codecs.is_empty() { "neither H.264 nor H.265: pick another build".to_owned() } else { codecs.join(" and ") };
                    gui::set_tooltip(&format!("{}\nHas {has}", p.display()));
                }
            }
            None => {
                gui::text_colored(theme::warning(), &format!("{}  Not found", icons::TRIANGLE_ALERT));
                if gui::is_item_hovered() {
                    gui::set_tooltip("MP4 is made by ffmpeg, which the editor doesn't include: download it, or pick one you have");
                }
            }
        }
        gui::same_line();
        let downloadable = wce_updater::ffmpeg::platform().is_some();
        gui::begin_disabled(!downloadable);
        if gui::small_button(&format!("{}  Download##ffdl", icons::DOWNLOAD)) {
            self.start_download(e);
        }
        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(if downloadable {
                "Fetches the newest ffmpeg build (GPL, about 100 MB unpacked) from BtbN's FFmpeg-Builds on GitHub into the editor's data folder"
            } else {
                "No ffmpeg build to download for this system: install ffmpeg (e.g. with Homebrew) and pick it"
            });
        }
        gui::same_line();
        if gui::small_button(&format!("{}  Pick...##ffpick", icons::FOLDER_OPEN)) {
            let filters =
                if cfg!(windows) { [("ffmpeg".to_owned(), "ffmpeg.exe".to_owned())] } else { [("ffmpeg".to_owned(), "ffmpeg".to_owned())] };
            let start = found.as_ref().map(|f| f.0.clone()).unwrap_or_default();
            wce_editor::file_dialogs::ask_file(FFMPEG_PICK, false, &start, &filters);
        }
        // The picker answers in a later frame.
        if let Some(p) = wce_editor::file_dialogs::answer(FFMPEG_PICK) {
            self.set(e, Some(p));
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("Use an ffmpeg you already have (any recent build with libx264 or libx265)");
        }
        let chosen = e.tool_settings::<Settings>(SETTINGS).ffmpeg.is_some();
        if chosen {
            gui::same_line();
            if gui::small_button(&format!("{}##ffclear", icons::X)) {
                self.set(e, None);
            }
            if gui::is_item_hovered() {
                gui::set_tooltip("Forget this ffmpeg: use WCE_FFMPEG or the one on the PATH");
            }
        }
        if let Some(err) = &self.error {
            row("");
            gui::text_colored(theme::error(), &format!("{}  {err}", icons::TRIANGLE_ALERT));
        }
    }
}

/// The window and ffmpeg.
#[derive(Default)]
pub struct VideoExport {
    pub options: Option<Options>,
    pub ffmpeg: Ffmpeg,
}

impl VideoExport {
    /// Opens the window on `clip`, with the last export's format and each format's last choices.
    pub fn open(&mut self, e: &Editor, clip: &Clip) {
        let s: Settings = e.tool_settings(SETTINGS);
        let (mp4, ca_vp8) = (s.output(Format::Mp4), s.output(Format::CaVp8));
        let (blur, gore, burning) = (clip.motion_blur, clip.gore, clip.burning);
        let mut o = Options { clip: clip.id, blur, gore, burning, format: s.format, mp4, ca_vp8, custom: false };
        o.custom = !RESOLUTIONS.iter().any(|r| (r.1, r.2) == (o.out().width, o.out().height));
        self.options = Some(o);
        self.ffmpeg.refresh(e);
    }

    /// The window; Export asks for the file and, when the dialog answers, renders with the choices (`CinematicTool::render_video`; the
    /// choices kept for the next time).
    pub fn window(&mut self, e: &mut Editor, p: &Project) -> Option<()> {
        let o = self.options.as_mut()?;
        gui::set_next_window_size(v2(460.0, 0.0), gui::COND_APPEARING);
        let mut open = true;
        let mut go = false;
        if gui::begin("Render video###cin_video_export", Some(&mut open), gui::WINDOW_NO_COLLAPSE | gui::WINDOW_NO_DOCKING) {
            let clips: Vec<String> = p.clips.iter().map(|c| format!("{} ({:.1} s)", c.name, c.length)).collect();
            let refs: Vec<&str> = clips.iter().map(String::as_str).collect();
            let mut ci = p.clips.iter().position(|c| c.id == o.clip).unwrap_or(0) as i32;
            gui::row("Clip");
            gui::set_next_item_width(-1.0);
            if gui::combo("##vclip", &mut ci, &refs)
                && let Some(c) = p.clips.get(ci as usize)
            {
                (o.clip, o.blur, o.gore, o.burning) = (c.id, c.motion_blur, c.gore, c.burning);
            }
            gui::row("Format");
            gui::set_next_item_width(-1.0);
            if gui::begin_combo("##vformat", o.format.label()) {
                for f in Format::ALL {
                    if gui::selectable(f.label(), f == o.format, 0) {
                        o.format = f;
                        o.custom = !RESOLUTIONS.iter().any(|r| (r.1, r.2) == (o.out().width, o.out().height));
                    }
                    if gui::is_item_hovered() {
                        gui::set_tooltip(f.tip());
                    }
                }
                gui::end_combo();
            }
            let mut out = o.out().clone();
            match out.format {
                Format::Mp4 => {
                    self.ffmpeg.ui(e, gui::row);
                    gui::row("Codec");
                    gui::set_next_item_width(-1.0);
                    if gui::begin_combo("##vcodec", out.codec.label()) {
                        for c in Codec::ALL {
                            let usable = self.ffmpeg.has(c);
                            gui::begin_disabled(!usable);
                            if gui::selectable(c.label(), c == out.codec, 0) {
                                out.codec = c;
                            }
                            gui::end_disabled();
                            if gui::is_item_hovered_allow_disabled() {
                                gui::set_tooltip(if usable { c.tip() } else { "The ffmpeg found doesn't have this encoder" });
                            }
                        }
                        gui::end_combo();
                    }
                    gui::row("Quality");
                    gui::set_next_item_width(-1.0);
                    if gui::begin_combo("##vquality", out.quality.label()) {
                        for q in Quality::ALL {
                            if gui::selectable(q.label(), q == out.quality, 0) {
                                out.quality = q;
                            }
                            if gui::is_item_hovered() {
                                gui::set_tooltip(q.tip());
                            }
                        }
                        gui::end_combo();
                    }
                    if out.quality == Quality::Bitrate {
                        gui::row("Bitrate");
                        gui::set_next_item_width(-1.0);
                        gui::drag_float("##vmbps", &mut out.mbps, 0.1, 0.5, 200.0, "%.1f Mbit/s");
                        if gui::is_item_hovered() {
                            gui::set_tooltip("The video's average rate: 8 to 16 Mbit/s suits 1080p, 35 to 60 suits 4K");
                        }
                    }
                }
                Format::CaVp8 => {
                    gui::row("Write as");
                    gui::set_next_item_width(-1.0);
                    if gui::begin_combo("##vinto", out.vp8_into.label()) {
                        for v in [Vp8Into::Pack, Vp8Into::Files] {
                            if gui::selectable(v.label(), v == out.vp8_into, 0) {
                                out.vp8_into = v;
                            }
                            if gui::is_item_hovered() {
                                gui::set_tooltip(v.tip());
                            }
                        }
                        gui::end_combo();
                    }
                    gui::row("Quality");
                    gui::set_next_item_width(-1.0);
                    let qrefs: Vec<&str> = VP8_RATES.iter().map(|q| q.0).collect();
                    let mut qi = VP8_RATES.iter().position(|q| q.1 == out.vp8_kbps).unwrap_or(0) as i32;
                    if gui::combo("##vkbps", &mut qi, &qrefs) {
                        out.vp8_kbps = VP8_RATES[qi.clamp(0, VP8_RATES.len() as i32 - 1) as usize].1;
                    }
                    if gui::is_item_hovered() {
                        gui::set_tooltip("The video's rate: vanilla's movies run at about 5.5 Mbit/s, the community's at 20");
                    }
                }
            }
            gui::separator();
            gui::row("Size");
            gui::set_next_item_width(-1.0);
            let names: Vec<&str> = RESOLUTIONS.iter().map(|r| r.0).chain(["Custom"]).collect();
            let mut ri = if o.custom {
                RESOLUTIONS.len()
            } else {
                RESOLUTIONS.iter().position(|r| (r.1, r.2) == (out.width, out.height)).unwrap_or(RESOLUTIONS.len())
            } as i32;
            if gui::combo("##vres", &mut ri, &names) {
                match RESOLUTIONS.get(ri as usize) {
                    Some(r) => {
                        (out.width, out.height) = (r.1, r.2);
                        o.custom = false;
                    }
                    None => o.custom = true,
                }
            }
            if o.custom {
                let (mut w, mut h) = (out.width as i32, out.height as i32);
                gui::row("Width");
                gui::set_next_item_width(-1.0);
                if gui::drag_int_range("##vw", &mut w, 2.0, 16, 7680, "%d px") {
                    out.width = (w.clamp(16, 7680) as u32) & !1;
                }
                if gui::is_item_hovered() {
                    gui::set_tooltip("Drag, or double-click to type (rounded down to an even number)");
                }
                gui::row("Height");
                gui::set_next_item_width(-1.0);
                if gui::drag_int_range("##vh", &mut h, 2.0, 16, 4320, "%d px") {
                    out.height = (h.clamp(16, 4320) as u32) & !1;
                }
                if gui::is_item_hovered() {
                    gui::set_tooltip("Drag, or double-click to type (rounded down to an even number)");
                }
            }
            gui::row("Frame rate");
            gui::set_next_item_width(-1.0);
            let mut fi = FRAME_RATES.iter().position(|&f| f == out.fps).unwrap_or(2) as i32;
            let frefs: Vec<String> = FRAME_RATES
                .iter()
                .map(|&f| {
                    if f == crate::export::VANILLA_FPS { format!("{f} frames a second (vanilla)") } else { format!("{f} frames a second") }
                })
                .collect();
            let frefs: Vec<&str> = frefs.iter().map(String::as_str).collect();
            if gui::combo("##vfps", &mut fi, &frefs) {
                out.fps = FRAME_RATES[fi.clamp(0, FRAME_RATES.len() as i32 - 1) as usize];
            }
            gui::row("Motion blur");
            gui::checkbox("##vblur", &mut o.blur);
            if gui::is_item_hovered() {
                gui::set_tooltip("Four moments of a 180 degree shutter each frame (slower to render)");
            }
            gui::row("Blood & gore");
            gui::checkbox("##vgore", &mut o.gore);
            if gui::is_item_hovered() {
                gui::set_tooltip("Blood on the men, their sprays and the limbs their animations cut off");
            }
            gui::row("Burning");
            gui::checkbox("##vburning", &mut o.burning);
            if gui::is_item_hovered() {
                gui::set_tooltip("Men on fire, by their Burning keys or their animations");
            }
            gui::row("Sound");
            gui::checkbox("##vaudio", &mut out.audio);
            if gui::is_item_hovered() {
                gui::set_tooltip(match (out.format, out.vp8_into) {
                    (Format::Mp4, _) => "The clip's sounds mixed into the video",
                    (Format::CaVp8, Vp8Into::Pack) => "The clip's sounds mixed, as a sound event the movie plays",
                    (Format::CaVp8, Vp8Into::Files) => "The clip's sounds mixed into a .wem beside the movie",
                });
            }
            let pack = out.pack();
            gui::row("Subtitles");
            gui::checkbox("##vsubs", &mut out.subtitles);
            if gui::is_item_hovered() {
                gui::set_tooltip(if pack {
                    "The subtitle lines as the movie's subtitle rows and loc: the game draws them"
                } else {
                    "The subtitle lines drawn into the pictures, in the game's subtitle font"
                });
            }
            if out.subtitles {
                gui::same_line();
                gui::set_next_item_width(-1.0);
                let mut li = crate::scene_ui::LANGUAGES.iter().position(|l| *l == out.language).unwrap_or(0) as i32;
                if gui::combo("##vlang", &mut li, crate::scene_ui::LANGUAGES) {
                    out.language = crate::scene_ui::LANGUAGES[li.max(0) as usize].to_owned();
                }
            }
            if !pack {
                let shots = p.clip(o.clip).map_or(0, |c| wce_cinematic::eval::shots(c).len());
                gui::row("A file a shot");
                let mut per = out.per_shot && shots > 1;
                gui::begin_disabled(shots < 2);
                if gui::checkbox("##vpershot", &mut per) {
                    out.per_shot = per;
                }
                gui::end_disabled();
                if gui::is_item_hovered_allow_disabled() {
                    gui::set_tooltip(if shots < 2 {
                        "The clip is one shot (cut between cameras in the Camera Cuts to make more)"
                    } else {
                        "Each shot of the Camera Cuts a file of its own, numbered in order"
                    });
                }
                if per {
                    gui::row("Handles");
                    gui::set_next_item_width(-1.0);
                    let mut hnd = out.handles as i32;
                    if gui::drag_int_range("##vhandles", &mut hnd, 0.2, 0, 120, "%d frames") {
                        out.handles = hnd.max(0) as usize;
                    }
                    if gui::is_item_hovered() {
                        gui::set_tooltip("Frames more before and after each shot, through its own camera, for trimming in a video editor");
                    }
                }
            }
            gui::row("Fade");
            gui::checkbox("##vfade", &mut out.fade);
            if gui::is_item_hovered() {
                gui::set_tooltip("The Fade track laid over the pictures");
            }
            gui::row("Bars");
            gui::checkbox("##vbars", &mut out.bars);
            if gui::is_item_hovered() {
                gui::set_tooltip("The Letterbox track's cinematic bars laid over the pictures");
            }
            let seconds = p.clip(o.clip).map_or(0.0, |c| c.length);
            gui::text_disabled(&format!(
                "{:.0} frames of {} x {}, about {}",
                seconds * f64::from(out.fps),
                out.width,
                out.height,
                bytes_text(out.estimate(seconds))
            ));
            if gui::is_item_hovered() {
                gui::set_tooltip(match (out.format, out.quality) {
                    (Format::Mp4, Quality::Bitrate) | (Format::CaVp8, _) => "The rate times the length: close to what is written",
                    _ => "A guess: at a quality the size depends on the picture (busy, moving scenes take more)",
                });
            }
            *o.out_mut() = out;
            gui::separator();
            let ready = o.format != Format::Mp4 || self.ffmpeg.has(o.out().codec);
            gui::begin_disabled(!ready);
            if gui::button("Render...") {
                go = true;
            }
            gui::end_disabled();
            if gui::is_item_hovered_allow_disabled() {
                gui::set_tooltip(if ready {
                    "Pick the file, then render"
                } else {
                    "MP4 needs an ffmpeg with this codec: download one or pick it"
                });
            }
            gui::same_line();
            if gui::button("Cancel") {
                open = false;
            }
        }
        gui::end();
        if !go {
            if !open {
                self.options = None;
            }
            return None;
        }
        let o = self.options.take()?;
        e.update_tool_settings(SETTINGS, |s: &mut Settings| {
            s.format = o.format;
            s.mp4 = Some(o.mp4.clone());
            s.ca_vp8 = Some(o.ca_vp8.clone());
        });
        let out = o.out();
        let clip = p.clip(o.clip)?;
        let default = format!("{}_{}.{}", sanitize_key(&p.battle.key), sanitize_key(&clip.name), out.extension());
        let kind = match (out.format, out.vp8_into) {
            (Format::Mp4, _) => "MP4 video",
            (Format::CaVp8, Vp8Into::Pack) => "Mod pack",
            (Format::CaVp8, Vp8Into::Files) => "Game movie",
        };
        let filters = [(kind.to_owned(), format!("*.{}", out.extension()))];
        e.pick_export_file(&format!("cinematic_video_{}", out.extension()), &default, &filters, move |e, path| {
            e.with_tool::<CinematicTool, _>(|t, e| t.render_video(e, path, o));
        });
        Some(())
    }
}
