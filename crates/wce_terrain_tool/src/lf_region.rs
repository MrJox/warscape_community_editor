//! The Terrain panel and command registry share one exact land-LF region transfer path.

use super::*;
use std::path::Path;
use wce_terrain::lf_region::LfRegion;

pub(super) struct Panel {
    /// Its window is shown.
    pub(super) open: bool,
    samples: [i32; 4],
    path: PathBuf,
}

impl Default for Panel {
    fn default() -> Self {
        Self { open: false, samples: [0, 0, 64, 64], path: PathBuf::from("land_lf_region.png") }
    }
}

impl Panel {
    fn remember_success(&mut self, path: &Path) {
        self.path = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_owned();
    }
}

fn region(values: &[String]) -> Result<(LfRegion, PathBuf), String> {
    if values.len() != 5 {
        return Err("usage: terrain_lf_region_<export|import> <x> <y> <width> <height> <png>".into());
    }
    let n: Result<Vec<u32>, _> = values[..4].iter().map(|s| s.parse::<u32>()).collect();
    let n = n.map_err(|_| "Region coordinates and dimensions must be unsigned whole sample counts")?;
    Ok((LfRegion { x: n[0], y: n[1], width: n[2], height: n[3] }, PathBuf::from(&values[4])))
}

impl TerrainTool {
    fn lf_region_busy(&self, editor_gesture: bool) -> bool {
        editor_gesture
            || self.painting.is_some()
            || self.cells.stroke_open()
            || self.cells.dragging.is_some()
            || self.explicit.placing
            || self.terry.claims_left_button()
            || self.trees.painting()
            || self.placements.claims()
            || self.worker.is_some()
            || self.refill.busy()
            || self.export.is_some()
    }

    fn transfer_lf_region(&mut self, e: &mut Editor, region: LfRegion, path: Option<&Path>, import: bool) -> Result<String, String> {
        if self.lf_region_busy(e.open_gesture().is_some()) {
            return Err("Finish the current Terrain operation before transferring an LF region".into());
        }
        let d = e.docs.find_as_mut::<MapDocument>(self.shown).ok_or("No map shown")?;
        let changed =
            if import { d.import_lf_region_file(region, path, self.mirror.clone())? } else { d.export_lf_region_file(region, path)? };
        Ok(if path.is_none() {
            "LF region transfer cancelled".into()
        } else if import && !changed {
            "Land LF region already matches; history unchanged".into()
        } else {
            format!(
                "{} land LF region at ({}, {}), {} x {} samples, top row first",
                if import { "Imported" } else { "Exported" },
                region.x,
                region.y,
                region.width,
                region.height
            )
        })
    }

    /// Map > Heights as a picture.
    pub(super) fn draw_lf_region_window(&mut self, e: &mut Editor) {
        if !self.lf_region.open {
            return;
        }
        let mut open = true;
        gui::set_next_window_size(gui::v2(380.0, 0.0), gui::COND_APPEARING);
        if gui::begin("Heights as a picture", Some(&mut open), gui::WINDOW_NO_DOCKING) {
            self.draw_lf_region(e);
        }
        gui::end();
        self.lf_region.open = open;
    }

    fn draw_lf_region(&mut self, e: &mut Editor) {
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else {
            return;
        };
        let Ok(field) = d.land_region_field() else {
            gui::text_disabled("This map has no land heights.");
            return;
        };
        let tip = format!(
            "The land's heights are {} x {} samples, x to the right, y down from the top row. A PNG of them is 16-bit grayscale, the values as \
             they are, at most 1,048,576 samples.",
            field.width(),
            field.height()
        );
        for (label, value) in ["Left", "Top", "Width", "Height"].into_iter().zip(&mut self.lf_region.samples) {
            styled::row(label, &tip);
            gui::set_next_item_width(-1.0);
            gui::input_int(&format!("##lf_region_{label}"), value);
        }
        let n = self.lf_region.samples.map(u32::try_from);
        let selected = match n {
            [Ok(x), Ok(y), Ok(width), Ok(height)] => Some(LfRegion { x, y, width, height }),
            _ => None,
        };
        let error = selected.map_or_else(|| Some("Use non-negative file sample coordinates".into()), |r| r.validate(field.as_ref()).err());
        let can_import = d.lf_region_import_supported();
        let native = d.model().is_none_or(|m| m.built);
        drop(field);
        if let Some(error) = &error {
            gui::text_wrapped(error);
        }
        if native {
            gui::text_wrapped("A map with only its built files: its heights can be written to a PNG, not read from one.");
        }
        let busy = self.lf_region_busy(e.open_gesture().is_some());
        gui::begin_disabled(error.is_some() || busy);
        let export = gui::button("Write a new PNG...");
        gui::begin_disabled(!can_import);
        let import = gui::button("Read a PNG over it...");
        gui::end_disabled();
        gui::end_disabled();
        if (export || import)
            && let Some(region) = selected
        {
            // The dialog answers in a later frame (`wce_editor::file_dialogs`); a cancel does nothing.
            let filters = [("16-bit grayscale PNG".into(), "*.png".into())];
            e.file_dialog(export, &self.lf_region.path, &filters, move |e, path| {
                e.with_tool::<TerrainTool, _>(|t, e| match t.transfer_lf_region(e, region, Some(&path), import) {
                    Ok(message) => {
                        t.lf_region.remember_success(&path);
                        e.status(&message, false);
                    }
                    Err(error) => e.status(&error, true),
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lf_region_repeat_dialog_starts_in_the_parent_without_suggesting_an_existing_file() {
        let mut panel = Panel::default();
        let directory = std::env::temp_dir();
        panel.remember_success(&directory.join("previous.png"));
        let (start, name) = wce_editor::steam_detect::dialog_start(&panel.path);
        assert_eq!(start, Some(directory));
        assert!(name.is_empty());
    }

    #[test]
    fn lf_region_busy_includes_cell_drags_placement_and_terry_operations() {
        let mut tool = TerrainTool::default();
        assert!(!tool.lf_region_busy(false));
        assert!(tool.lf_region_busy(true));
        tool.cells.dragging = Some([0, 0, 1, 1]);
        assert!(tool.lf_region_busy(false));
        tool.cells.dragging = None;
        tool.explicit.placing = true;
        assert!(tool.lf_region_busy(false));
        tool.explicit.placing = false;
        tool.terry.mode = crate::terry_view::Mode::EditPoints;
        assert!(tool.lf_region_busy(false));
        tool.terry.mode = crate::terry_view::Mode::Select;
        tool.placements.mode = crate::placements::Mode::Place;
        assert!(tool.lf_region_busy(false));
    }
}

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    for (name, import) in [("terrain_lf_region_export", false), ("terrain_lf_region_import", true)] {
        c.add(
            name,
            &format!("{name} <x> <y> <width> <height> <png>"),
            "Exact 16-bit land LF region PNG, file samples top row first; import requires raw/kit, export creates a new file",
            move |e, args| {
                let (region, path) = match region(args) {
                    Ok(value) => value,
                    Err(error) => return CommandResult::fail(error),
                };
                with_terrain(e, |t, e| match t.transfer_lf_region(e, region, Some(&path), import) {
                    Ok(message) => CommandResult::success(message),
                    Err(error) => CommandResult::fail(error),
                })
            },
        );
    }
}
