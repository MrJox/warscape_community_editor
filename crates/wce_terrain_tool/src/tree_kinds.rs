//! The kinds of a campaign map's trees (its `tree_database.xml`): the one the Tiles page paints with, on the Trees layer, is edited in the
//! Inspector. An edit takes the kind's trees and its colour in the image along (`MapDocument::edit_tree_kind`).

use std::collections::BTreeMap;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, styled};
use wce_scene::render_scene::DocumentId;
use wce_terrain::LayerRole;
use wce_terrain::trees_image::{KindEdit, TreeColour, usual_snow};
use wce_terrain_editor::MapDocument;

use super::TerrainTool;
use crate::rows;

const QUESTION: &str = "Delete a kind of tree";

#[derive(Default)]
pub struct TreeKinds {
    /// The colour being chosen for a kind, until it is let go.
    colour: Option<(usize, [f32; 3])>,

    /// The kind whose deletion is asked about, whether the question opens now, and the kind its trees would be turned into.
    asked: Option<usize>,
    opens: bool,
    into: i32,

    /// The kind painted with, by place and colour: an undo gives it another colour.
    current: Option<(usize, [u8; 3])>,

    /// How many hexes and trees are of a kind: for which document, state of its trees and kind.
    used: Option<((DocumentId, u64, usize), (usize, usize))>,
}

fn rgba(c: [u8; 3]) -> [u8; 4] {
    [c[0], c[1], c[2], 255]
}

/// A folder's name for the panels.
fn folder_name(folder: &str) -> String {
    folder.rsplit('/').next().unwrap_or(folder).replace('_', " ")
}

fn counted(n: usize, one: &str, more: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {more}") }
}

/// A row to choose a folder of tree models: those the game has, with how many they have, and `now` whether it has or not.
fn folder_row(label: &str, tip: &str, now: &str, folders: &BTreeMap<String, usize>) -> Option<String> {
    styled::row(label, tip);
    gui::set_next_item_width(-1.0);
    let mut picked = None;
    if gui::begin_combo(&format!("##{label}"), &folder_name(now)) {
        for (folder, n) in folders {
            if gui::selectable(&format!("{}  ({n})##{folder}", folder_name(folder)), folder == now, 0) {
                picked = Some(folder.clone());
            }
            if gui::is_item_hovered() {
                gui::set_tooltip(&format!("{folder}\n{}", counted(*n, "model", "models")));
            }
        }
        gui::end_combo();
    } else if gui::is_item_hovered() {
        let there = folders.get(now).map_or_else(|| "the game has no models in it".to_owned(), |n| counted(*n, "model", "models"));
        gui::set_tooltip(&format!("{tip}\n{now}: {there}"));
    }
    picked.filter(|p| p != now)
}

impl TerrainTool {
    /// The shown map's document while its trees' image is what is painted.
    fn kinds_document<'a>(&self, e: &'a Editor) -> Option<&'a MapDocument> {
        let d = e.docs.find_as::<MapDocument>(self.shown).filter(|_| self.cells.on)?;
        d.model()?.layers.get(self.cells.layer).filter(|(r, _)| *r == LayerRole::Trees)?;
        Some(d)
    }

    /// The folders of tree models there are, and how many each has.
    fn tree_folders(&mut self, e: &Editor) -> BTreeMap<String, usize> {
        let forest = e.docs.find_as::<MapDocument>(self.shown).and_then(|d| d.forest()).cloned();
        let mut out = BTreeMap::new();
        for m in forest.map(|f| self.trees.known_models(e, &f)).unwrap_or_default() {
            if let Some((folder, _)) = m.rsplit_once('/') {
                *out.entry(folder.to_owned()).or_default() += 1;
            }
        }
        out
    }

    /// The kind painted with keeps being it when its colour changes (an edit, undo, redo).
    pub(super) fn follow_tree_kinds(&mut self, e: &mut Editor) {
        if std::mem::take(&mut self.cells.new_kind) {
            let said = self.add_tree_kind(e, None);
            crate::armies::Armies::say(e, said);
        }
        let Some(kinds) = self.kinds_document(e).and_then(|d| d.tree_colours()).cloned() else {
            self.tree_kinds.current = None;
            return;
        };
        let now = [self.cells.colour[0], self.cells.colour[1], self.cells.colour[2]];
        if let Some(k) = kinds.iter().position(|k| k.colour == now) {
            self.tree_kinds.current = Some((k, now));
        } else if let Some((k, was)) = self.tree_kinds.current.take()
            && was == now
            && let Some(kind) = kinds.get(k)
        {
            self.cells.colour = rgba(kind.colour);
            self.tree_kinds.current = Some((k, kind.colour));
        }
    }

    /// A new kind, like the one painted with unless a folder is said: it is painted with from now on.
    pub(super) fn add_tree_kind(&mut self, e: &mut Editor, folder: Option<&str>) -> Result<String, String> {
        let folders = self.tree_folders(e);
        let d = e.docs.find_as_mut::<MapDocument>(self.shown).ok_or("no map shown")?;
        let kinds = d.tree_colours().ok_or("this map has no image of its trees")?;
        let like = kinds.iter().find(|k| k.colour == self.cells.colour[..3]).map(|k| (k.folders[0].0.clone(), k.removable));
        let (folder, removable) = match folder {
            Some(f) => (f.to_owned(), false),
            None => like.or_else(|| Some((folders.keys().next()?.clone(), false))).ok_or("the game has no tree models")?,
        };
        let k = d.add_tree_kind(&folder, removable)?;
        self.cells.colour = rgba(d.tree_colours().ok_or("no kinds")?[k].colour);
        self.cells.kind_shown = true;
        e.pending_focus = Some("Inspector".to_owned());
        Ok(format!("a new kind of tree: choose its models and its colour in the Inspector ({})", folder_name(&folder)))
    }

    /// Edits a kind, and says what it did.
    pub(super) fn edit_tree_kind(&mut self, e: &mut Editor, k: usize, edit: KindEdit) -> Result<String, String> {
        let forest = e.docs.find_as::<MapDocument>(self.shown).and_then(|d| d.forest()).ok_or("this map has no trees")?.clone();
        let known = self.trees.known_models(e, &forest);
        let mut models: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let chance = &mut self.trees.chance;
        let mut pick = |folder: &str| {
            let of = models.entry(folder.to_owned()).or_insert_with(|| crate::trees::models_in(&known, folder));
            of.get((chance.next() * of.len() as f64) as usize).cloned()
        };
        let d = e.docs.find_as_mut::<MapDocument>(self.shown).ok_or("no map shown")?;
        let kinds = d.tree_colours().ok_or("this map has no image of its trees")?.clone();
        let name = kinds.get(k).ok_or("no such kind")?.name();
        let (said, colour) = match &edit {
            KindEdit::To(new) => ("changed", Some(new.colour)),
            KindEdit::Into(other) => ("deleted", kinds.get(*other).map(|k| k.colour)),
            KindEdit::Remove => ("deleted", None),
        };
        let trees = d.edit_tree_kind(k, edit, &mut pick)?;
        if self.cells.colour[..3] == kinds[k].colour {
            let next = d.tree_colours().and_then(|k| k.first()).map(|k| k.colour);
            self.cells.colour = colour.or(next).map_or(self.cells.colour, rgba);
            self.tree_kinds.current = None;
        }
        let with = if trees == 0 { String::new() } else { format!(", with {}", counted(trees, "tree", "trees")) };
        Ok(format!("{name}: {said}{with}"))
    }

    fn kind_used(&mut self, e: &Editor, k: usize) -> (usize, usize) {
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return (0, 0) };
        let key = (self.shown, d.forest_revision(), k);
        match self.tree_kinds.used {
            Some((of, n)) if of == key => n,
            _ => {
                let n = d.tree_kind_use(k);
                self.tree_kinds.used = Some((key, n));
                n
            }
        }
    }

    /// The Inspector of the kind painted with. Whether there is one.
    pub(super) fn inspect_tree_kind(&mut self, e: &mut Editor) -> bool {
        if !self.cells.kind_shown {
            return false;
        }
        let Some(kinds) = self.kinds_document(e).and_then(|d| d.tree_colours()).cloned() else { return false };
        let colour = [self.cells.colour[0], self.cells.colour[1], self.cells.colour[2]];
        let Some(k) = kinds.iter().position(|k| k.colour == colour) else { return false };
        let kind = &kinds[k];
        let (hexes, trees) = self.kind_used(e, k);
        let title = format!("{}  {}", icons::TREE_PINE, kind.name());
        if styled::inspector_header(&title, "A kind of tree, of the map's tree_database.xml") {
            self.cells.kind_shown = false;
        }
        gui::text_disabled(&format!("{} painted, {}", counted(hexes, "hex", "hexes"), counted(trees, "tree", "trees")));

        let mut new: Option<TreeColour> = None;
        styled::row("Colour", "Its colour in trees.png: what is painted with it takes the new one");
        gui::set_next_item_width(-1.0);
        let mut chosen = match self.tree_kinds.colour {
            Some((of, c)) if of == k => c,
            _ => kind.colour.map(|v| f32::from(v) / 255.0),
        };
        if gui::color_edit3("##tree kind colour", &mut chosen, 0) {
            self.tree_kinds.colour = Some((k, chosen));
        }
        // (The whole image is painted again: once, when the colour is let go.)
        if let Some((of, c)) = self.tree_kinds.colour
            && !gui::is_mouse_down(0)
            && !gui::io().WantTextInput
        {
            self.tree_kinds.colour = None;
            let c = c.map(|v| (v * 255.0).round() as u8);
            if of == k && c != kind.colour {
                new = Some(TreeColour { colour: c, ..kind.clone() });
            }
        }

        let folders = self.tree_folders(e);
        if let [(folder, seasons)] = &kind.folders[..] {
            let tip = "The folder its trees' models are taken from, any of them as often as the others";
            if let Some(f) = folder_row("Models", tip, folder, &folders) {
                // The snow's follows while it is the usual one.
                let snow = if kind.snow == usual_snow(folder) { usual_snow(&f) } else { kind.snow.clone() };
                new = Some(TreeColour { folders: vec![(f, *seasons)], snow, ..kind.clone() });
            }
        } else {
            gui::text_wrapped("It has other models in other seasons: they stay as the file has them.");
        }
        if let Some(snow) = folder_row("Snow", "The file's folder for snow: the map's trees don't show it", &kind.snow, &folders) {
            new = Some(TreeColour { snow, ..kind.clone() });
        }
        let mut removable = kind.removable;
        if rows::switch("Farmland clears them", "They go where a region's farmland spreads, as the game's light woods do", &mut removable) {
            new = Some(TreeColour { removable, ..kind.clone() });
        }

        gui::spacing();
        let half = (gui::content_region_avail().x - gui::item_spacing().x) / 2.0;
        if styled::wide_button(&format!("{}  Duplicate", icons::COPY), half, true, "Another kind like it, with a colour of its own") {
            let said = self.add_tree_kind(e, None);
            crate::armies::Armies::say(e, said);
        }
        gui::same_line();
        if styled::wide_button(&format!("{}  Delete", icons::TRASH_2), half, true, "Takes the kind out; asks what becomes of its trees") {
            if (hexes, trees) == (0, 0) {
                let said = self.edit_tree_kind(e, k, KindEdit::Remove);
                crate::armies::Armies::say(e, said);
            } else {
                (self.tree_kinds.asked, self.tree_kinds.opens, self.tree_kinds.into) = (Some(k), true, 0);
            }
        }
        if let Some(new) = new {
            let said = self.edit_tree_kind(e, k, KindEdit::To(new));
            crate::armies::Armies::say(e, said);
        }
        true
    }

    /// What becomes of a deleted kind's trees.
    pub(super) fn draw_kind_question(&mut self, e: &mut Editor) {
        if std::mem::take(&mut self.tree_kinds.opens) {
            gui::open_popup(QUESTION);
        }
        if !gui::begin_popup_modal(QUESTION, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }
        let kinds = e.docs.find_as::<MapDocument>(self.shown).and_then(|d| d.tree_colours()).cloned();
        let Some((k, kinds)) = self.tree_kinds.asked.zip(kinds).filter(|(k, kinds)| *k < kinds.len()) else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        let (hexes, trees) = self.kind_used(e, k);
        let count = format!("{} painted, {}", counted(hexes, "hex", "hexes"), counted(trees, "tree", "trees"));
        gui::text(&format!("{} is on the map: {count}.", kinds[k].name()));
        gui::text("What becomes of them?");
        gui::separator();
        let mut edit = None;
        let others: Vec<usize> = (0..kinds.len()).filter(|i| *i != k).collect();
        if !others.is_empty() {
            let names: Vec<String> = others.iter().map(|&i| kinds[i].name()).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            self.tree_kinds.into = self.tree_kinds.into.clamp(0, names.len() as i32 - 1);
            gui::set_next_item_width(280.0);
            gui::combo("##into", &mut self.tree_kinds.into, &names);
            gui::same_line();
            if gui::button(&format!("{}  Turn them into it", icons::REFRESH_CW)) {
                edit = Some(KindEdit::Into(others[self.tree_kinds.into as usize]));
            }
            if gui::is_item_hovered() {
                gui::set_tooltip("They stay where they are, with models of that kind.");
            }
        }
        if gui::button(&format!("{}  Remove them", icons::TRASH_2)) {
            edit = Some(KindEdit::Remove);
        }
        if gui::is_item_hovered() {
            gui::set_tooltip("The trees go with the kind.");
        }
        gui::same_line();
        let cancel = gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, false);
        if edit.is_some() || cancel {
            self.tree_kinds.asked = None;
            gui::close_current_popup();
        }
        gui::end_popup();
        if let Some(edit) = edit {
            let said = self.edit_tree_kind(e, k, edit);
            crate::armies::Armies::say(e, said);
        }
    }
}
