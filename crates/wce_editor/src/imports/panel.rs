//! The Imported assets panel: everything imported into the project, whether it is up to date, and what can be done with it.

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use wce_foundation::math::Float4x4;
use wce_import::settings::loose_path;
use wce_import::{Kind, State};
use wce_scene::render_scene::{MeshInstance, Payload};

use super::dialog::{kind_icon, kind_name};
use super::watch::Item;
use super::{Ask, By, imported_asset};
use crate::editor::Editor;
use crate::images::ImageRef;
use crate::thumbnails::{Thumbnails, cache_dir};
use crate::{gui, icons, pickers, styled, theme};

const TITLE: &str = "Imported assets";
const PICTURE: f32 = 36.0;

/// The kinds the filter has: those that can be imported.
const KINDS: [Kind; 5] = [Kind::Building, Kind::UnitPart, Kind::Prop, Kind::Texture, Kind::Ready];

#[derive(Default)]
pub(super) struct Panel {
    filter: String,
    kind: Option<Kind>,

    /// Only what isn't up to date.
    changed: bool,
    selected: BTreeSet<PathBuf>,
    thumbs: Thumbnails,
    pictures: Pictures,
}

/// The textures' pictures, read on a thread as they come into view.
#[derive(Default)]
struct Pictures {
    asked: HashSet<String>,
    thread: Option<(Sender<(String, PathBuf)>, Receiver<(String, u32, u32, Vec<u8>)>)>,
}

impl Pictures {
    fn get(&mut self, e: &mut Editor, id: &str, path: impl FnOnce() -> Option<PathBuf>) -> Option<ImageRef> {
        let key = format!("imported:{id}");
        let (ask, made) = self.thread.get_or_insert_with(|| {
            let (ask, asked) = channel::<(String, PathBuf)>();
            let (tell, made) = channel();
            std::thread::spawn(move || {
                for (key, path) in asked {
                    if let Some((w, h, rgba)) = std::fs::read(path).ok().and_then(|b| small_picture(&b))
                        && tell.send((key, w, h, rgba)).is_err()
                    {
                        break;
                    }
                }
            });
            (ask, made)
        });
        while let Ok((key, w, h, rgba)) = made.try_recv() {
            e.images.submit(&key, w, h, rgba);
        }

        if self.asked.insert(key.clone())
            && let Some(path) = path()
        {
            let _ = ask.send((key.clone(), path));
        }

        e.images.get(&key)
    }
}

/// A texture as a small opaque picture: the largest of its sizes that isn't over 128 pixels.
fn small_picture(dds: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let info = wce_formats::dds_decode::dds_info(dds);
    let mip = (0..info.mips).find(|m| (info.width.max(info.height) >> m) <= 128).unwrap_or(info.mips.saturating_sub(1));
    let mut image = wce_formats::dds_decode::dds_decode_mip(dds, mip).ok()?;
    image.px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    Some((image.w, image.h, image.px))
}

/// What the panel says of an import's state: a word, its colour, and what it means.
fn state_words(state: &State) -> (&'static str, [f32; 4], String) {
    let list = |files: &[String]| files.join(", ");
    if let Some(why) = &state.broken {
        ("Unreadable", theme::error(), why.clone())
    } else if !state.lost.is_empty() {
        ("Source gone", theme::warning(), format!("Neither the project nor the place it came from has {}.", list(&state.lost)))
    } else if !state.changed.is_empty() || !state.changed_originals.is_empty() {
        let files: Vec<String> = state.changed_originals.iter().chain(&state.changed).cloned().collect();
        ("Changed", theme::warning(), format!("{} changed since it was imported: reimport it.", list(&files)))
    } else if !state.missing.is_empty() {
        ("Incomplete", theme::warning(), format!("Game files are gone, reimport it: {}", list(&state.missing)))
    } else if !state.outdated.is_empty() {
        ("Outdated", theme::warning(), format!("Game files are older than the import, reimport it: {}", list(&state.outdated)))
    } else if !state.edited.is_empty() {
        ("Edited", theme::dim(), format!("Game files were edited after the import: {}", list(&state.edited)))
    } else {
        ("Up to date", theme::dim(), String::new())
    }
}

/// What the user did with something in the list.
enum Asked {
    Use,
    Reimport,
    Settings,
    Show,
    Delete,
}

impl Panel {
    fn picture(&mut self, e: &mut Editor, item: &Item) -> Option<ImageRef> {
        let file = item.file.as_ref()?;
        match file.kind {
            Kind::Building => {
                let dir = cache_dir(e);
                if self.thumbs.dir != dir {
                    self.thumbs = Thumbnails::default();
                    self.thumbs.dir = dir;
                }

                // Its standing pieces. Another import of it has other hashes, and another picture.
                let pieces: Vec<_> = file.outputs.iter().filter(|o| o.file.ends_with("_destruct01.rigid_model_v2")).collect();
                let hashes: String = pieces.iter().map(|o| o.hash.as_str()).collect();
                let id = format!("imported|{}|{}", item.name, wce_import::hash(hashes.as_bytes()));
                if let Some(image) = self.thumbs.get(e, &id) {
                    return Some(image);
                }

                if !self.thumbs.known(&id) {
                    let mesh = |model: &String| Payload::MeshInstance(MeshInstance { model: model.clone(), ..Default::default() });
                    self.thumbs.request(&id, pieces.iter().map(|o| (Float4x4::IDENTITY, mesh(&o.file))).collect(), false);
                }

                None
            }

            _ => {
                let output = file.outputs.iter().find(|o| o.file.ends_with(".dds"))?;
                let project = e.import_project();
                self.pictures.get(e, &output.hash, || loose_path(&project, &output.file).ok())
            }
        }
    }

    /// The lines the filters leave.
    fn shown(&self, items: &[Arc<Item>]) -> Vec<Arc<Item>> {
        let words: Vec<String> = self.filter.split_whitespace().map(str::to_lowercase).collect();
        let kind = |i: &Item| self.kind.is_none() || i.file.as_ref().map(|f| f.kind) == self.kind;
        let left = |i: &&Arc<Item>| kind(i) && (!self.changed || !i.state.up_to_date()) && pickers::matches(&i.name, &words);
        items.iter().filter(left).cloned().collect()
    }

    fn draw_filters(&mut self, e: &mut Editor, items: &[Arc<Item>]) {
        if gui::button(&format!("{}  Import...", icons::DOWNLOAD)) {
            e.ask_import();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "Models (CS2) and textures (TGA), or files the game reads as they are. Dropping them on the window does the same.",
            );
        }

        gui::same_line();
        let changed: Vec<PathBuf> = items.iter().filter(|i| i.state.stale()).map(|i| i.settings.clone()).collect();
        gui::begin_disabled(changed.is_empty());
        let label = if changed.is_empty() { "Reimport changed".to_owned() } else { format!("Reimport changed ({})", changed.len()) };
        if gui::button(&format!("{}  {label}###reimport_changed", icons::REFRESH_CW)) {
            e.import_again(changed, Ask::IfNeeded, By::User);
        }

        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("Imports again whatever changed since, with the settings it has.");
        }

        gui::same_line();
        gui::set_next_item_width(180.0);
        gui::input_text("##imported_filter", Some("filter"), &mut self.filter, 128, 0);
        gui::same_line();
        gui::set_next_item_width(130.0);
        if gui::begin_combo("##imported_kind", self.kind.map_or("Everything", kind_name)) {
            if gui::selectable("Everything", self.kind.is_none(), 0) {
                self.kind = None;
            }

            for k in KINDS {
                if gui::selectable(kind_name(k), self.kind == Some(k), 0) {
                    self.kind = Some(k);
                }
            }

            gui::end_combo();
        }

        gui::same_line();
        gui::checkbox("Only changed", &mut self.changed);
        if gui::is_item_hovered() {
            gui::set_tooltip("Only what is not up to date.");
        }
    }

    fn draw_line(&mut self, e: &mut Editor, item: &Item, uses: Option<&'static str>) -> Option<Asked> {
        let mut asked = None;
        let file_name = item.name.rsplit('/').next().unwrap_or_default();
        let kind = item.file.as_ref().map(|f| f.kind);
        gui::table_next_row();
        gui::table_next_column();
        let at = gui::cursor_screen_pos();
        let selected = self.selected.contains(&item.settings);
        if gui::selectable_sized("##line", selected, gui::SELECTABLE_LINE, gui::v2(0.0, PICTURE)) {
            if !gui::io().KeyCtrl {
                self.selected.clear();
            }

            if !self.selected.remove(&item.settings) {
                self.selected.insert(item.settings.clone());
            }

            if gui::is_mouse_double_clicked(0) {
                asked = Some(if uses.is_some() { Asked::Use } else { Asked::Settings });
            }
        }

        if gui::is_item_hovered() {
            let mut lines = vec![item.name.clone()];
            if let Some(f) = &item.file {
                lines.extend(f.outputs.iter().take(12).map(|o| format!("  {}", o.file)));
                if f.outputs.len() > 12 {
                    lines.push(format!("  and {} more", f.outputs.len() - 12));
                }
            }

            gui::set_tooltip(&lines.join("\n"));
        }

        if gui::begin_popup_context_item("##line_menu") {
            if !self.selected.contains(&item.settings) {
                self.selected = BTreeSet::from([item.settings.clone()]);
            }

            if let Some(word) = uses
                && gui::menu_item(word, None, false, true)
            {
                asked = Some(Asked::Use);
            }

            for (icon, label, what) in [
                (icons::REFRESH_CW, "Reimport", Asked::Reimport),
                (icons::SETTINGS, "Settings...", Asked::Settings),
                (icons::FOLDER_OPEN, "Show the source", Asked::Show),
            ] {
                if gui::menu_item(&format!("{icon}  {label}"), None, false, true) {
                    asked = Some(what);
                }
            }

            gui::separator();
            if gui::menu_item(&format!("{}  Delete", icons::TRASH_2), None, false, true) {
                asked = Some(Asked::Delete);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Its game files and the project's copy of its source go. The file it was imported from stays.");
            }

            gui::end_popup();
        }

        // The picture and the name, over the line.
        let dl = gui::window_draw_list();
        match self.picture(e, item) {
            Some(image) => {
                let scale = PICTURE / image.w.max(image.h).max(1) as f32;
                let (w, h) = (image.w as f32 * scale, image.h as f32 * scale);
                let min = gui::v2(at.x + (PICTURE - w) * 0.5, at.y + (PICTURE - h) * 0.5);
                dl.image(image.id, min, gui::v2(min.x + w, min.y + h), gui::v2(0.0, 0.0), gui::v2(1.0, 1.0), u32::MAX);
            }

            None => {
                let icon = kind_icon(kind);
                let size = gui::calc_text_size(icon);
                let min = gui::v2(at.x + (PICTURE - size.x) * 0.5, at.y + (PICTURE - size.y) * 0.5);
                dl.text(min, theme::u32(theme::dim()), icon);
            }
        }

        let middle = at.y + (PICTURE - gui::text_line_height()) * 0.5;
        dl.text(gui::v2(at.x + PICTURE + 8.0, middle), theme::u32(theme::text()), file_name);

        let down = (PICTURE - gui::text_line_height()) * 0.5;
        let lower = |by: f32| {
            let p = gui::cursor_screen_pos();
            gui::set_cursor_screen_pos(gui::v2(p.x, p.y + by));
        };
        gui::table_next_column();
        lower(down);
        gui::text_colored(theme::dim(), kind.map_or("", kind_name));
        gui::table_next_column();
        lower(down);
        let (word, colour, why) = state_words(&item.state);
        gui::text_colored(colour, word);
        if !why.is_empty() && gui::is_item_hovered() {
            gui::set_tooltip(&why);
        }

        gui::table_next_column();
        if let Some(by) = e.imports.users.of(&item.name)
            && let Some(first) = by.first()
        {
            lower(down);
            let more = if by.len() > 1 { format!(" +{}", by.len() - 1) } else { String::new() };
            // A tile by its set's name, a prefab or a model by its own: the tooltip has the whole.
            let short = first.strip_prefix("battle/").or_else(|| first.strip_prefix("campaign/")).unwrap_or(first);
            let short = if short == first { first.rsplit('/').next().unwrap_or(first) } else { short.rsplit('/').nth(1).unwrap_or(short) };
            gui::text_colored(theme::dim(), &format!("{short}{more}"));
            if gui::is_item_hovered() {
                gui::set_tooltip(&by.iter().take(20).cloned().collect::<Vec<_>>().join("\n"));
            }
        }

        gui::table_next_column();
        lower((PICTURE - gui::frame_height()) * 0.5);
        if let Some(word) = uses {
            if gui::small_button(&format!("{word}##use")) {
                asked = Some(Asked::Use);
            }

            gui::same_line();
        }

        if item.state.stale() {
            if styled::icon_button(icons::REFRESH_CW, "reimport", "Import it again, with the settings it has.") {
                asked = Some(Asked::Reimport);
            }

            gui::same_line();
        }

        if styled::icon_button(icons::SETTINGS, "settings", "What it was imported with: change it and import it again.") {
            asked = Some(Asked::Settings);
        }

        asked
    }
}

/// Shows a file in the system's file manager.
pub(super) fn show_file(path: &std::path::Path) {
    if let Some(folder) = path.parent() {
        crate::settings_window::open_folder(folder);
    }
}

/// If a saved layout has no place for the panel: it doesn't know it, or has it in a dock that isn't there (another tool's).
pub(crate) fn has_no_place(layout: &str) -> bool {
    let Some((_, section)) = layout.split_once(&format!("[Window][{TITLE}]")) else { return true };
    let section = section.split("\n[").next().unwrap_or_default();
    let dock = section.lines().find_map(|l| l.strip_prefix("DockId=")).and_then(|d| d.split(',').next());
    dock.is_some_and(|d| !layout.contains(&format!(" ID={}", d.trim())))
}

pub(crate) fn draw(e: &mut Editor) {
    e.imports.watch.on = true;
    let dock = std::mem::take(&mut e.imports.dock);
    if dock != 0 && std::mem::take(&mut e.imports.no_place) {
        gui::set_next_window_dock_id(dock, gui::COND_ALWAYS);
    }

    gui::set_next_window_size(gui::v2(720.0, 320.0), gui::COND_FIRST_USE_EVER);
    if !gui::begin(TITLE, Some(&mut e.panels.imports), 0) {
        gui::end();
        return;
    }

    e.look_for_users();
    let mut p = std::mem::take(&mut e.imports.panel);
    let items = e.imports.watch.items.clone();
    p.draw_filters(e, &items);
    let shown = p.shown(&items);
    let mut asked = None;
    if items.is_empty() {
        gui::text_disabled("Nothing is imported yet. Drop models (CS2) or textures (TGA) on the window.");
        if e.blender_addon_offered() {
            if gui::small_button(&format!("{}  Making models in Blender?", icons::BOX)) {
                e.ask_blender_addon();
            }

            if gui::is_item_hovered() {
                gui::set_tooltip("Installs the add-on that exports them as CS2");
            }
        }
    } else if shown.is_empty() {
        gui::text_disabled("None of them fits the filter.");
    } else if gui::begin_table("##imported", 5, gui::TABLE_SCROLL_Y | gui::TABLE_ROW_BG | gui::TABLE_RESIZABLE, gui::v2(0.0, 0.0)) {
        gui::table_setup_scroll_freeze(0, 1);
        gui::table_setup_column("Name", gui::COLUMN_WIDTH_STRETCH, 1.0);
        gui::table_setup_column("Kind", gui::COLUMN_WIDTH_FIXED, 90.0);
        gui::table_setup_column("State", gui::COLUMN_WIDTH_FIXED, 90.0);
        gui::table_setup_column("Used by", gui::COLUMN_WIDTH_FIXED, 150.0);
        gui::table_setup_column("", gui::COLUMN_WIDTH_FIXED, 130.0);
        gui::table_headers_row();
        gui::clipped(shown.len(), |k| {
            let item = &shown[k];
            let asset = item.file.as_ref().map(|f| imported_asset(&item.settings, f.kind, &f.target));
            let uses = asset.as_ref().and_then(|a| e.import_use(a));
            gui::push_id(&item.name);
            if let Some(what) = p.draw_line(e, item, uses) {
                asked = Some((what, item.clone(), asset));
            }

            gui::pop_id();
        });
        gui::end_table();
    }

    p.thumbs.update(e);
    let selected: Vec<PathBuf> = items.iter().filter(|i| p.selected.contains(&i.settings)).map(|i| i.settings.clone()).collect();
    e.imports.panel = p;
    gui::end();

    let Some((what, item, asset)) = asked else { return };

    // On one of several selected, it is for all of them.
    let these = if selected.contains(&item.settings) { selected } else { vec![item.settings.clone()] };
    match (what, asset) {
        (Asked::Use, Some(asset)) => {
            e.use_or_ask(asset);
        }

        (Asked::Use, None) => {}
        (Asked::Reimport, _) => e.import_again(these, Ask::IfNeeded, By::User),
        (Asked::Settings, _) => e.import_again(these, Ask::Always, By::User),
        (Asked::Delete, _) => e.ask_delete(these),
        (Asked::Show, _) => {
            let project = e.import_project();
            let originals = project.machine().originals.remove(&item.name).unwrap_or_default();
            let original = originals.into_values().map(|o| o.path).find(|p| p.is_file());
            show_file(&original.unwrap_or_else(|| item.settings.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::has_no_place;

    #[test]
    fn a_layout_without_a_place_for_the_panel() {
        let docking = "\n[Docking][Data]\nDockSpace ID=0x01 Window=0x1\n  DockNode ID=0x00000003 Parent=0x01\n";
        let layout = |window: &str| format!("[Window][Log]\nDockId=0x00000003,1\n\n{window}{docking}");
        assert!(has_no_place(""));
        assert!(has_no_place(&layout("")));
        assert!(has_no_place(&layout("[Window][Imported assets]\nPos=1,2\nDockId=0x00000009,0\n")), "another tool's dock");
        assert!(!has_no_place(&layout("[Window][Imported assets]\nPos=1,2\nDockId=0x00000003,2\n")));
        assert!(!has_no_place(&layout("[Window][Imported assets]\nPos=1,2\n")), "the user has it floating");
    }
}
