//! The Weather files panel's thumbnails (docs/tools/weather.md): the .environment files it lists, each drawn on the editor's scene
//! from the camera of when the thumbnails were first shown or refreshed; a click opens one. One thumbnail is drawn per frame by a
//! preview renderer of its own (`preview.rs`): its temporal state starts over for each, and a few frames a quarter of a second apart let
//! the exposure settle and the precipitation fall.

use std::collections::VecDeque;

use wce_editor::editor::Editor;
use wce_editor::{gui, styled, theme};
use wce_formats::xml_doc::XmlDoc;
use wce_scene::camera::Camera;
use wce_scene::environment::{is_component_format, read_environment};

/// How many files the thumbnails show at most (the panel's search and battle conditions narrow them).
pub(crate) const MAX: usize = 60;

/// A thumbnail's size as drawn (points; shown at the panel's size, scaled) and the frames that settle it.
pub(crate) const THUMB: (f32, f32) = (224.0, 126.0);
const FRAMES: u32 = 16;
const STEP_S: f32 = 0.25;

#[derive(Default)]
pub(crate) struct Gallery {
    /// The thumbnails are shown (the panel's grid view): they are drawn, one a frame.
    pub(crate) open: bool,
    preview: crate::preview::Preview,

    /// The camera the thumbnails are drawn from, and the round they belong to (a refresh starts a new one).
    camera: Option<Camera>,
    round: u64,
    queue: VecDeque<String>,
    queued: Vec<String>,
    made: Vec<String>,
}

fn key(round: u64, file: &str) -> String {
    format!("weather_gallery/{round}/{file}")
}

impl Gallery {
    /// Starts over from the current camera (the old thumbnails are dropped).
    pub(crate) fn refresh(&mut self, e: &mut Editor) {
        for k in self.made.drain(..) {
            e.images.forget(&k);
        }

        self.round += 1;
        self.camera = Some(e.viewport.camera());
        self.queue.clear();
        self.queued.clear();
    }

    /// Draws the next thumbnail waiting, if the gallery is open.
    pub(crate) fn update(&mut self, e: &mut Editor) {
        let now = e.clock.time();
        if !self.open {
            self.preview.drop_if_idle(now);
            return;
        }

        let (Some(camera), Some(file)) = (self.camera, self.queue.pop_front()) else {
            self.preview.drop_if_idle(now);
            return;
        };

        let doc = e.vfs().and_then(|v| v.read(&file).ok()).and_then(|b| XmlDoc::parse(b).ok());
        let Some(env) = doc.filter(|d| !is_component_format(d)).map(|d| read_environment(&d)) else { return };

        let density = gui::io().DisplayFramebufferScale.x.max(1.0);
        let px = ((THUMB.0 * density) as u32, (THUMB.1 * density) as u32);
        if !self.preview.render(e, env, camera, px, FRAMES, STEP_S, true) {
            return;
        }

        if let Some(rgba) = self.preview.target.read_rgba8(e.device(), e.context()) {
            let k = key(self.round, &file);
            e.images.submit(&k, px.0, px.1, rgba);
            self.made.push(k);
        }
    }

    /// The thumbnails of `files` (the Weather files panel's listing, its .environment files: the first `MAX`), `width` points wide each
    /// (drawn at `THUMB` and scaled), as many to a row as fit; the file clicked. Starts from the current camera the first time.
    pub(crate) fn draw_grid(&mut self, e: &mut Editor, files: &[String], width: f32) -> Option<String> {
        if self.camera.is_none() {
            self.refresh(e);
        }

        let size = gui::v2(width, width * THUMB.1 / THUMB.0);
        let gap = gui::item_spacing().x;
        let per_row = ((gui::content_region_avail().x + gap) / (size.x + gap)).floor().max(1.0) as usize;
        let mut picked = None;
        for (i, file) in files.iter().filter(|f| f.ends_with(".environment")).take(MAX).enumerate() {
            if i % per_row != 0 {
                gui::same_line();
            }

            gui::begin_group();
            match e.images.get(&key(self.round, file)) {
                Some(img) => {
                    if gui::invisible_button(&format!("##g{i}"), size, gui::BUTTON_LEFT) {
                        picked = Some(file.clone());
                    }

                    let (lo, hi) = gui::item_rect();
                    let dl = gui::window_draw_list();
                    dl.image(img.id, lo, hi, gui::v2(0.0, 0.0), gui::v2(1.0, 1.0), gui::col32(255, 255, 255, 255));
                    if gui::is_item_hovered() {
                        dl.rect(lo, hi, theme::u32(styled::accent()), 2.0, 2.0);
                    }
                }

                None => {
                    if !self.queued.contains(file) {
                        self.queued.push(file.clone());
                        self.queue.push_back(file.clone());
                    }

                    gui::dummy(size);
                    let (lo, hi) = gui::item_rect();
                    gui::window_draw_list().rect(lo, hi, theme::u32(theme::mix(styled::frame_bg(), theme::text(), 0.2)), 2.0, 1.0);
                }
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(&format!("{file}\nClick: open it"));
            }

            let name = file.rsplit('/').next().unwrap_or(file).trim_end_matches(".environment");
            gui::push_text_wrap_pos(gui::cursor_pos_x() + size.x);
            gui::text_disabled(name);
            gui::pop_text_wrap_pos();
            gui::end_group();
        }

        picked
    }
}
