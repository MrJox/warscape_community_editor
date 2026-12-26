//! Files dropped on the window from the system's file manager: what is said while they hover, and what becomes of them.

use std::path::{Path, PathBuf};

use super::DropAt;
use super::notice::{Action, Notice};
use crate::editor::Editor;
use crate::tool::UseAt;
use crate::{gui, icons, styled, theme};

#[derive(Default)]
pub(super) struct Drops {
    /// Where files hover, in the window's coordinates. What they are is only known once they are dropped.
    over: Option<(f32, f32)>,
    files: Vec<PathBuf>,
    dropped: Option<(Vec<PathBuf>, (f32, f32))>,
}

/// If a file is a sound the Audio tool reads.
fn is_sound(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["wav", "ogg", "wem"].iter().any(|s| e.eq_ignore_ascii_case(s)))
}

impl Editor {
    /// Files are dragged over a point of the window (the system's event).
    pub fn drop_over(&mut self, x: f32, y: f32) {
        self.imports.drops.over = Some((x, y));
    }

    /// One of the files dropped.
    pub fn drop_file(&mut self, path: PathBuf) {
        self.imports.drops.files.push(path);
    }

    /// The files left the window, or were all given ([`Self::drop_file`]): they are taken in the next frame.
    pub fn drop_end(&mut self) {
        let drops = &mut self.imports.drops;
        let at = drops.over.take().unwrap_or((-1.0, -1.0));
        let files = std::mem::take(&mut drops.files);
        if !files.is_empty() {
            drops.dropped = Some((files, at));
        }
    }

    /// A pixel of the 3D view as a point of the window.
    pub(super) fn window_point(&self, x: f32, y: f32) -> (f32, f32) {
        let (o, density) = (self.viewport.image_origin(), gui::io().DisplayFramebufferScale.x.max(1e-3));
        (o.x + x / density, o.y + y / density)
    }

    /// The pixel of the 3D view under a point of the window.
    fn view_pixel(&mut self, (x, y): (f32, f32)) -> Option<(i32, i32)> {
        let shown = self.panels.viewport && self.with_active_tool(|t, _| t.shows_viewport()).unwrap_or(false);
        let (o, density) = (self.viewport.image_origin(), gui::io().DisplayFramebufferScale.x.max(1e-3));
        let (x, y) = (((x - o.x) * density).floor() as i32, ((y - o.y) * density).floor() as i32);
        let inside = (0..self.viewport.width() as i32).contains(&x) && (0..self.viewport.height() as i32).contains(&y);
        (shown && inside).then_some((x, y))
    }

    /// Takes what was dropped since the last frame.
    pub(super) fn take_drops(&mut self) {
        let Some((files, at)) = self.imports.drops.dropped.take() else { return };
        if self.first_run {
            return;
        }

        // A dialog of something else is waiting for its answer.
        if self.file_dialog_open() || (gui::is_any_popup_open() && self.imports.dialog.is_none()) {
            return self.notify(Notice::error("Finish or close the open dialog first, then drop the files again."));
        }

        if let [sound] = &files[..]
            && is_sound(sound)
        {
            let sound = sound.clone();
            match self.with_active_tool(|t, e| t.take_dropped(e, &sound)).flatten() {
                Some(Ok(said)) => self.status(&said, false),
                Some(Err(why)) => self.notify(Notice::error(&why)),
                None => {
                    let text = "Sounds go in the Audio tool: select the one it replaces there, then drop it.";
                    self.notify(Notice::new(text, vec![], vec![Action::Tool("audio")]));
                }
            }

            return;
        }

        let ray = self.view_pixel(at).and_then(|(x, y)| self.viewport.ray(x, y));
        let doc = self.docs.active_id();
        let places = self.with_active_tool(|t, e| t.drop_hint(e)).flatten().is_some();
        let at = ray.filter(|_| places).map(|ray| {
            let place = self.with_active_tool(|t, e| t.drop_place(e, ray)).flatten();
            let near = place.as_ref().map(|p| p.folder.clone());
            let skeleton = place.as_ref().map(|p| p.skeleton.clone()).filter(|s| !s.is_empty());
            let at = place.and_then(|p| p.id).map_or(UseAt::Ray(ray.0, ray.1), UseAt::Place);
            DropAt { tool: self.active_tool_id().to_owned(), doc, at, near, skeleton }
        });
        self.import_files(files, at);
    }

    /// While files hover: where they would go, and what happens to them there.
    pub(super) fn draw_drop_overlay(&mut self) {
        let Some(at) = self.imports.drops.over else { return };
        let over_view = self.view_pixel(at).is_some();
        let own = self.with_active_tool(|t, e| (over_view || !t.shows_viewport()).then(|| t.drop_hint(e)).flatten()).flatten();
        let vp = gui::main_viewport();
        let density = gui::io().DisplayFramebufferScale.x.max(1e-3);
        let (min, size) = if own.is_some() && over_view {
            let size = gui::v2(self.viewport.width() as f32 / density, self.viewport.height() as f32 / density);
            (self.viewport.image_origin(), size)
        } else {
            (vp.Pos, vp.Size)
        };

        let dl = gui::foreground_draw_list();
        let accent = styled::accent();
        let max = gui::v2(min.x + size.x, min.y + size.y);
        dl.rect_filled(min, max, theme::u32([accent[0], accent[1], accent[2], 0.10]), 0.0);
        dl.rect(gui::v2(min.x + 1.5, min.y + 1.5), gui::v2(max.x - 1.5, max.y - 1.5), theme::u32(accent), 0.0, 3.0);

        let head = format!("{}  Drop to import", icons::DOWNLOAD);
        let sub = own.unwrap_or("Into the project: View > Imported assets lists it");
        let (h, s) = (gui::calc_text_size(&head), gui::calc_text_size(sub));
        let pad = 12.0;
        let card = gui::v2(h.x.max(s.x) + pad * 2.0, h.y + s.y + pad * 2.0 + 4.0);
        // Under the pointer's files, inside the window.
        let x = (at.0 + 24.0).min(vp.Pos.x + vp.Size.x - card.x - 8.0).max(vp.Pos.x + 8.0);
        let y = (at.1 + 28.0).min(vp.Pos.y + vp.Size.y - card.y - 8.0).max(vp.Pos.y + 8.0);
        let (c0, c1) = (gui::v2(x, y), gui::v2(x + card.x, y + card.y));
        dl.rect_filled(c0, c1, theme::u32(theme::palette_background()), 6.0);
        dl.rect(c0, c1, theme::u32(accent), 6.0, 1.0);
        dl.text(gui::v2(x + pad, y + pad), theme::u32(theme::text()), &head);
        dl.text(gui::v2(x + pad, y + pad + h.y + 4.0), theme::u32(theme::dim()), sub);
    }
}
