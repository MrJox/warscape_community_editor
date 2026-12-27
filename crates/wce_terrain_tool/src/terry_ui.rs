//! The Entities page of a campaign map: its props, effects and lighting areas, listed, placed and changed. The trees' half is `trees`.

use std::collections::{HashMap, HashSet};

use wce_editor::editor::Editor;
use wce_editor::pickers::{Filters, Item, matches};
use wce_editor::{gui, icons, styled};
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_terrain::terry::{EntityKind, TerryEntity, TerryProject};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::{item_tree, tree_item};

use crate::armies_ui::{LIST_HEIGHT, picker};
use crate::rows;
use crate::terry_view::{Mode, SEASONS, TerryView};
use crate::trees::{Chance, selected_trees};

const MODES: [(Mode, &str, &str); 4] = [
    (Mode::Select, "Select", "A click picks one, the gizmo moves, turns and scales it"),
    (Mode::NewProp, "Prop", "A click puts a model there"),
    (Mode::NewVfx, "Effect", "A click puts an effect there: smoke, fire, birds"),
    (Mode::NewEnvironmentVolume, "Lighting", "A click makes an area with a lighting of its own there"),
];

/// Where the game keeps its campaign maps' models, and its effects.
const MODELS: &str = "rigidmodels/campaign/";
const EFFECTS: &str = "vfx/";

/// An entity as the list shows it, and what it is of: its model, effect or lighting.
struct Listed {
    id: u64,
    label: String,
    kind: usize,
    value: String,
}

impl Listed {
    fn read(p: &TerryProject, x: &TerryEntity) -> Self {
        let (kind, value) = match p.kind(x) {
            EntityKind::Prop(m) => (1, m),
            EntityKind::Vfx(v) => (2, v),
            EntityKind::EnvironmentVolume(l) => (3, l),
            _ => (0, String::new()),
        };
        let icon = [icons::BOX, icons::BOX, icons::SPARKLES, icons::SUN][kind];
        Self { id: x.id, label: format!("{icon}  {}", x.name), kind, value }
    }
}

/// Values and how many have each, and them the most used first.
#[derive(Default)]
struct Used {
    count: HashMap<String, usize>,
    names: Vec<String>,
    stale: bool,
}

impl Used {
    fn sort(&mut self) {
        if std::mem::take(&mut self.stale) {
            let mut v: Vec<(&String, usize)> = self.count.iter().map(|(k, n)| (k, *n)).collect();
            v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
            self.names = v.into_iter().map(|x| x.0.clone()).collect();
        }
    }
}

/// The entities of a scene as the list has them, in the scene's order, and the values its creations offer; both follow its edits.
struct Known {
    doc: DocumentId,
    revision: u64,
    rows: Vec<Listed>,

    /// The models, effects and lightings.
    used: [Used; 3],

    /// The rows the list shows, for a kind and a search; none: to be looked for.
    found: Option<(i32, String, Vec<u32>)>,
}

impl Known {
    fn read(doc: DocumentId, revision: u64, p: &TerryProject) -> Self {
        let mut k = Self { doc, revision, rows: vec![], used: Default::default(), found: None };
        k.rows = p.entities.iter().map(|x| Listed::read(p, x)).collect();
        for r in &k.rows {
            count(&mut k.used, r, true);
        }
        k
    }

    /// Takes in the entities an edit touched. False: the rows are not the scene's (read them again).
    fn follow(&mut self, p: &TerryProject, changed: &HashSet<u64>) -> bool {
        if changed.iter().any(|&id| p.entity(id).is_none()) {
            let used = &mut self.used;
            self.rows.retain(|r| {
                let stays = !changed.contains(&r.id) || p.entity(r.id).is_some();
                if !stays {
                    count(used, r, false);
                }
                stays
            });
            self.found = None;
        }
        // In the scene's order, so that each finds those before it in place.
        let mut there: Vec<(usize, &TerryEntity)> = changed.iter().filter_map(|&id| Some((p.place_of(id)?, p.entity(id)?))).collect();
        there.sort_unstable_by_key(|x| x.0);
        for (at, x) in there {
            let now = Listed::read(p, x);
            if let Some(was) = self.rows.get_mut(at).filter(|r| r.id == x.id) {
                if was.label != now.label || was.kind != now.kind {
                    self.found = None;
                }
                if was.kind != now.kind || was.value != now.value {
                    count(&mut self.used, was, false);
                    count(&mut self.used, &now, true);
                }
                *was = now;
            } else {
                if at > self.rows.len() {
                    return false;
                }
                count(&mut self.used, &now, true);
                self.rows.insert(at, now);
                self.found = None;
            }
        }
        self.rows.len() == p.entities.len()
    }

    /// The rows of a kind (0: all) that match a search.
    fn find(&mut self, kind: i32, filter: &str) {
        if self.found.as_ref().is_some_and(|f| f.0 == kind && f.1 == filter) {
            return;
        }
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let wanted = |r: &Listed| (kind == 0 || r.kind == kind as usize) && (words.is_empty() || matches(&r.label, &words));
        let rows = self.rows.iter().enumerate().filter(|(_, r)| wanted(r)).map(|(i, _)| i as u32).collect();
        self.found = Some((kind, filter.to_owned(), rows));
    }
}

fn count(used: &mut [Used; 3], r: &Listed, more: bool) {
    let Some(used) = r.kind.checked_sub(1).and_then(|k| used.get_mut(k)).filter(|_| !r.value.is_empty()) else { return };
    let n = used.count.entry(r.value.clone()).or_default();
    *n = if more { *n + 1 } else { n.saturating_sub(1) };
    if *n == 0 {
        used.count.remove(&r.value);
    }
    used.stale = true;
}

/// What the page keeps between frames.
#[derive(Default)]
pub struct UiState {
    filters: Filters,
    filter: String,

    /// Which entities are listed: 0 all, else a kind of [`KINDS`].
    kind: i32,
    known: Option<Known>,

    /// The game's campaign models and effects, by the packs they were listed from.
    game: Option<(u64, Vec<String>, Vec<String>)>,
    chance: Chance,

    /// An item the camera goes to, and whether the picked ones are to be put on the ground.
    pub look_at: Option<u64>,
    pub put_down: bool,
}

const KINDS: [&str; 4] = ["Everything", "Props", "Effects", "Lighting"];

impl UiState {
    pub fn chance(&mut self) -> f64 {
        self.chance.next()
    }

    fn know(&mut self, e: &Editor, doc: DocumentId, d: &MapDocument, p: &TerryProject) {
        let revision = d.terry_revision.now();
        let followed = self.known.as_mut().filter(|k| k.doc == doc).is_some_and(|k| {
            // Moving them changes neither their names nor what they are.
            let known = k.revision == revision || d.scene_since(k.revision).is_some_and(|c| k.follow(p, &c.changed));
            k.revision = revision;
            known
        });
        if !followed {
            self.known = Some(Known::read(doc, revision, p));
        }
        if let Some(k) = &mut self.known {
            k.used.iter_mut().for_each(Used::sort);
        }
        if let Some(files) = e.files()
            && self.game.as_ref().is_none_or(|g| g.0 != files.mount_id())
        {
            let effect = |v: &String| v.strip_prefix(EFFECTS)?.strip_suffix(".xml").map(str::to_owned);
            let effects = files.list(EFFECTS, "xml").iter().filter_map(effect).collect();
            self.game = Some((files.mount_id(), files.list(MODELS, "rigid_model_v2"), effects));
        }
    }

    /// A value picked among those the map has and the game's.
    fn pick(&mut self, id: &str, label: &str, tip: &str, value: &mut String, of: usize) {
        let empty = vec![];
        let used = self.known.as_ref().map_or(&empty, |k| &k.used[of].names);
        if value.is_empty()
            && let Some(first) = used.first()
        {
            value.clone_from(first);
        }
        let row = styled::row(label, tip);
        let game = self.game.as_ref().map_or(&empty, |g| [&g.1, &g.2, &empty][of]);
        let items = || {
            let key = |v: &str| v.to_lowercase().replace('\\', "/");
            let own: std::collections::HashSet<String> = used.iter().map(|v| key(v)).collect();
            let of_game = game.iter().filter(|v| !own.contains(&key(v)));
            let named = |v: &String, on: &str| Item { key: v.clone(), name: format!("{}{on}", short(v)) };
            used.iter().map(|v| named(v, "  (on the map)")).chain(of_game.map(|v| named(v, ""))).collect()
        };
        if let Some(v) = picker(&mut self.filters, id, &short(value), items, row.width) {
            *value = v;
        }
    }
}

/// A model's path without what all of them have.
fn short(v: &str) -> String {
    let v = v.replace('\\', "/");
    let at = v.to_lowercase().find("campaign/").map_or(0, |i| i + "campaign/".len());
    v[at..].trim_end_matches(".rigid_model_v2").to_owned()
}

impl TerryView {
    pub(crate) fn draw_campaign(&mut self, e: &mut Editor, doc: DocumentId) {
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return };
        let Some(p) = d.project() else { return };
        self.ui.know(e, doc, d, p);
        let width = gui::content_region_avail().x;
        let (names, tips) = (MODES.map(|m| m.1), MODES.map(|m| m.2));
        let at = MODES.iter().position(|m| m.0 == self.mode);
        if at.is_none() {
            self.mode = Mode::Select;
        }
        if let Some(i) = styled::segmented_tips("scene_modes", &names, &tips, at, width) {
            self.mode = MODES[i].0;
        }

        let selected: Vec<u64> = selected_entities(e, doc).into_iter().filter(|&id| p.entity(id).is_some()).collect();
        let first = selected.first().and_then(|&id| p.entity(id));
        match self.mode {
            Mode::NewProp => {
                let tip = "The game's campaign models, those the map has first";
                self.ui.pick("prop_model", "Model", tip, &mut self.new.model, 0);
                rows::float("Size", "Times the model's own", &mut self.new.scale, 0.01, 10.0, "%.2f");
                rows::switch("Turned by chance", "Off: as the model is made", &mut self.new.any_turn);
                if let Some(x) = first
                    && let EntityKind::Prop(m) = p.kind(x)
                    && styled::wide_button("As the selected one", width, true, "Its model and its size")
                {
                    let size = p.component(x, "ECTransform").and_then(|c| p.doc.get(c, "scale"));
                    let size = size.and_then(|v| v.split_whitespace().next()?.parse().ok());
                    (self.new.model, self.new.scale) = (m, size.unwrap_or(1.0));
                }
                gui::text_wrapped("Click the ground to put it there.");
            }
            Mode::NewVfx => {
                let tip = "The game's effects, those the map has first";
                self.ui.pick("prop_effect", "Effect", tip, &mut self.new.vfx, 1);
                gui::text_wrapped("Click the ground to put it there.");
            }
            Mode::NewEnvironmentVolume => {
                self.ui.pick("prop_lighting", "Lighting", "Those the map has", &mut self.new.lighting, 2);
                rows::float("Whole within", "Where the lighting is all its own", &mut self.new.radii[0], 0.0, 400.0, "%.0f");
                rows::float("Fades until", "Where it has gone (0: it is the whole map's)", &mut self.new.radii[1], 0.0, 400.0, "%.0f");
                gui::text_wrapped("Click the ground to put it there.");
            }
            _ if selected.is_empty() => {
                gui::text_wrapped("Click a prop on the map or in the list to select it. The Inspector has its model, size and seasons.");
            }
            _ => {}
        }

        if !selected.is_empty() {
            self.draw_selected(e, doc, &selected);
        }
        self.draw_list(e, doc);

        gui::separator_text("Shown");
        let mut k = self.season as i32;
        let seasons = ["every season", SEASONS[0], SEASONS[1], SEASONS[2], SEASONS[3]];
        if rows::choice("Marks of", "The marks of what stands in the season; the models are the view's season's", &mut k, &seasons) {
            self.season = k.clamp(0, 4) as usize;
        }
        rows::switch("Marks", "A mark on the ground for each near the camera", &mut self.show[3]);
    }

    fn draw_selected(&mut self, e: &mut Editor, doc: DocumentId, selected: &[u64]) {
        let n = selected.len();
        gui::separator_text(&if n == 1 { "The selected one".to_owned() } else { format!("The {n} selected") });
        let half = (gui::content_region_avail().x - gui::item_spacing().x) / 2.0;
        self.ui.put_down |=
            styled::wide_button(&format!("{}  To the ground", icons::ARROW_DOWN_TO_LINE), half, true, "Stands it on the ground under it");
        gui::same_line();
        if styled::wide_button(&format!("{}  Look at it", icons::CROSSHAIR), half, true, "Brings the camera to it") {
            self.ui.look_at = selected.first().copied();
        }
        if styled::wide_button(&format!("{}  Duplicate", icons::COPY), half, true, "A copy, a cell to the east") {
            let said = duplicate_selected(e, doc);
            crate::armies::Armies::say(e, said);
        }
        gui::same_line();
        if styled::wide_button(&format!("{}  Delete", icons::TRASH_2), half, true, "Takes it away") {
            let said = delete_selected(e, doc);
            crate::armies::Armies::say(e, said);
        }
    }

    fn draw_list(&mut self, e: &mut Editor, doc: DocumentId) {
        gui::separator_text("On the map");
        rows::choice("List", "What the list has", &mut self.ui.kind, &KINDS);
        gui::set_next_item_width(-1.0);
        gui::input_text("##scene_filter", Some("type to search"), &mut self.ui.filter, 128, 0);
        let Some(known) = &mut self.ui.known else { return };
        known.find(self.ui.kind, &self.ui.filter);
        let Some((.., found)) = &known.found else { return };
        let mut picked = None;
        if gui::begin_child("scene_list", gui::v2(0.0, LIST_HEIGHT), 1, 0) {
            if found.is_empty() {
                gui::text_disabled("Nothing matches");
            }
            gui::clipped(found.len(), |k| {
                let r = &known.rows[found[k] as usize];
                let on = e.selection.contains(SourceRef { doc, item: r.id });
                if gui::selectable(&format!("{}##{:x}", r.label, r.id), on, 0) {
                    picked = Some(r.id);
                }
            });
        }
        gui::end_child();
        gui::text_disabled(&format!("{} of {}", found.len(), known.rows.len()));
        if let Some(id) = picked {
            select(e, doc, &[id]);
            self.ui.look_at = Some(id);
        }
    }
}

/// The scene's entities picked in a document, its trees left out.
pub fn selected_entities(e: &Editor, doc: DocumentId) -> Vec<u64> {
    e.selection.items().iter().filter(|s| s.doc == doc && item_tree(s.item).is_none()).map(|s| s.item).collect()
}

pub fn select(e: &mut Editor, doc: DocumentId, items: &[u64]) {
    e.selection.clear();
    for &item in items {
        e.selection.add(SourceRef { doc, item });
    }
}

/// Deletes what is picked, entities or trees.
///
/// # Errors
///
/// They can't be deleted.
pub fn delete_selected(e: &mut Editor, doc: DocumentId) -> Result<String, String> {
    let (trees, ids) = (selected_trees(e, doc), selected_entities(e, doc));
    let mut n = 0;
    if !trees.is_empty() {
        n += e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?.delete_trees(&trees)?;
    }
    if !ids.is_empty() {
        crate::terry_view::delete(e, doc, &ids)?;
        n += ids.len();
    }
    e.selection.clear();
    Ok(format!("{n} deleted"))
}

/// Copies what is picked, a cell to the east, and picks the copies.
///
/// # Errors
///
/// They can't be copied.
pub fn duplicate_selected(e: &mut Editor, doc: DocumentId) -> Result<String, String> {
    let (trees, ids) = (selected_trees(e, doc), selected_entities(e, doc));
    let copies: Vec<u64> = if trees.is_empty() {
        crate::terry_view::duplicate(e, doc, &ids)?
    } else {
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.copy_trees(&trees, d.terry_frame.cell as f32)?.into_iter().map(tree_item).collect()
    };
    select(e, doc, &copies);
    Ok(format!("{} copied", copies.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(id: u64, model: &str) -> String {
        let parts = format!("<ECMesh model_path=\"{model}\"/><ECPropMesh/><ECTransform position=\"1 2 3\"/>");
        format!("<entity id=\"{id:x}\" name=\"e{id}\"><components>{parts}</components><children/></entity>")
    }

    fn follows(k: &mut Known, p: &TerryProject, touched: &[u64], what: &str) {
        assert!(k.follow(p, &touched.iter().copied().collect()), "{what}");
        let mut fresh = Known::read(1, 0, p);
        let rows = |k: &Known| k.rows.iter().map(|r| (r.id, r.label.clone(), r.kind, r.value.clone())).collect::<Vec<_>>();
        assert_eq!(rows(k), rows(&fresh), "{what}");
        for (a, b) in k.used.iter_mut().zip(&mut fresh.used) {
            a.sort();
            b.sort();
            assert_eq!(a.names, b.names, "{what}");
        }
        k.find(1, "e1");
        fresh.find(1, "e1");
        assert_eq!(k.found, fresh.found, "{what}");
    }

    /// The rows, the names and what a search finds, as they are kept, are those a fresh read makes, whatever the edit.
    #[test]
    fn the_list_follows_every_edit() {
        let models = ["a", "b", "b", "c", "c", "c"];
        let all: String = models.iter().enumerate().map(|(i, m)| entity(i as u64 + 10, m)).collect();
        let xml = format!("<project version=\"3\"><scene version=\"10\">{all}</scene></project>");
        let mut p = TerryProject::parse(xml.into_bytes()).unwrap();
        let mut k = Known::read(1, 0, &p);
        assert_eq!(k.rows.len(), 6);
        follows(&mut k, &p, &[], "as read");
        assert_eq!(k.used[0].names, ["c", "b", "a"]);

        p.take_touched();
        let gone = p.remove_entities(&[11, 14]).unwrap();
        let touched = p.take_touched();
        follows(&mut k, &p, &touched, "deleted");
        assert_eq!(k.rows.len(), 4);
        p.undo(&gone, &touched);
        follows(&mut k, &p, &touched, "undone");
        p.redo(&gone, &touched);
        follows(&mut k, &p, &touched, "redone");
        p.undo(&gone, &touched);
        follows(&mut k, &p, &touched, "undone again");

        let come = p.insert_entities(&format!("{}{}", entity(100, "z"), entity(101, "a"))).unwrap();
        let touched = p.take_touched();
        follows(&mut k, &p, &touched, "added");
        p.undo(&come, &touched);
        follows(&mut k, &p, &touched, "adding undone");

        p.set_attr(12, "ECMesh", "model_path", "a");
        follows(&mut k, &p, &[12], "another model");
        assert_eq!(k.used[0].names, ["c", "a", "b"]);
    }
}
