//! "Generate LODs..." wherever the Unit tool shows an asset: a right click on a part in the viewport, on a picture, on a row. The editor's LODs
//! window opens on the models of what was clicked, and the soldiers wear the one the window is on.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_editor::{icons, shortcuts, theme};
use wce_formats::variant_mesh::{Alternative, Node, NodePath, VariantMesh, VariantMeshFile};
use wce_render::skinned_geometry::ray_triangle;
use wce_render::unit_assembly::{SlotPin, assemble_with};
use wce_scene::render_scene::DocumentId;
use wce_vfs::normalize;

use super::thumbs::Thing;
use super::view::ISOLATE;
use super::{Action, UnitTool, document, file_name, hash_of};
use crate::document::Structural;

const TIP: &str = "The levels of detail of the model: what it has, and new ones made from it.";

/// How deep references are followed: a file may name itself.
const DEEPEST: usize = 8;

/// How many seeds are tried for one that picks a model.
const SEEDS: u64 = 200;

/// The item of a right-click menu. `any`: there is a model to make them for.
pub(super) fn menu_item(any: bool) -> bool {
    let clicked = gui::menu_item(&format!("{} Generate LODs...", icons::LAYERS), None, false, any);
    if gui::is_item_hovered_allow_disabled() {
        gui::set_tooltip(TIP);
    }

    clicked
}

pub(super) fn button() -> bool {
    let clicked = gui::small_button(&format!("{} Generate LODs...", icons::LAYERS));
    if gui::is_item_hovered() {
        gui::set_tooltip(TIP);
    }

    clicked
}

/// The menu of the item drawn last, of one entry.
pub(super) fn item_menu(id: &str) -> bool {
    let mut clicked = false;
    if gui::begin_popup_context_item(&format!("##lods{id}")) {
        clicked = menu_item(true);
        gui::end_popup();
    }

    clicked
}

/// The models of definitions, each once, in the files' order.
struct Found<'a> {
    read: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    models: Vec<String>,
    files: HashSet<String>,
}

impl Found<'_> {
    fn model(&mut self, path: &str) {
        let path = normalize(path);
        if path.ends_with(".rigid_model_v2") && !self.models.contains(&path) {
            self.models.push(path);
        }
    }

    fn mesh(&mut self, mesh: &VariantMesh, depth: usize) {
        if let Some(m) = &mesh.model {
            self.model(m);
        }

        for a in mesh.slots.iter().flat_map(|s| &s.alternatives) {
            self.alternative(a, depth);
        }
    }

    fn alternative(&mut self, a: &Alternative, depth: usize) {
        match a {
            Alternative::Mesh(m) => self.mesh(m, depth),
            Alternative::Reference { definition, .. } => self.definition(definition, depth + 1),
        }
    }

    fn definition(&mut self, path: &str, depth: usize) {
        let path = normalize(path);
        if depth > DEEPEST || !self.files.insert(path.clone()) {
            return;
        }

        if let Some(file) = (self.read)(&path).and_then(|b| VariantMeshFile::parse(b).ok()) {
            self.mesh(&file.root, depth);
        }
    }

    fn node(&mut self, node: &Node) {
        match node {
            Node::Mesh(m) => self.mesh(m, 0),
            Node::Slot(s) => s.alternatives.iter().for_each(|a| self.alternative(a, 0)),
            Node::Reference { definition, .. } => self.definition(definition, 1),
        }
    }
}

fn found(read: &dyn Fn(&str) -> Option<Vec<u8>>, look: impl FnOnce(&mut Found)) -> Vec<String> {
    let mut f = Found { read, models: vec![], files: HashSet::new() };
    look(&mut f);
    f.models
}

/// The alternatives below a mesh that are the model or lead to it.
fn paths_to(read: &dyn Fn(&str) -> Option<Vec<u8>>, mesh: &VariantMesh, model: &str) -> Vec<NodePath> {
    let mut out = vec![];
    if mesh.model.as_deref().is_some_and(|m| normalize(m) == model) {
        out.push(vec![]);
    }

    for (s, slot) in mesh.slots.iter().enumerate() {
        for (k, a) in slot.alternatives.iter().enumerate() {
            let below = match a {
                Alternative::Mesh(m) => paths_to(read, m, model),
                Alternative::Reference { .. } if found(read, |f| f.alternative(a, 0)).iter().any(|m| m == model) => vec![vec![]],
                Alternative::Reference { .. } => vec![],
            };
            out.extend(below.into_iter().map(|b| [vec![s, k], b].concat()));
        }
    }

    out
}

/// How much of the way to two nodes is the same.
fn shared(a: &NodePath, b: &NodePath) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// The model first, then the others.
fn with_first(first: String, others: Vec<String>) -> Vec<String> {
    let mut all = vec![first];
    for m in others {
        if !all.contains(&m) {
            all.push(m);
        }
    }

    all
}

/// The right-click menu of the viewport: the node under the cursor (the open definition's), its model, then the others worn with it.
#[derive(Default)]
pub(super) struct PartMenu {
    node: Option<NodePath>,
    models: Vec<String>,
    open: bool,

    /// The model of the LODs window the soldiers were last dressed for.
    shown: Option<String>,

    /// The definition the LODs window last looked at.
    doc: DocumentId,
}

impl UnitTool {
    /// The models of a node of the open definition: its own first, then those below it.
    pub(super) fn models_of_node(e: &mut Editor, path: &NodePath) -> Vec<String> {
        let Some(vfs) = e.vfs().cloned() else { return vec![] };
        let Some(tree) = document(e).map(|d| d.tree()) else { return vec![] };
        let read = |p: &str| vfs.read(p).ok();
        tree.node(path).map(|n| found(&read, |f| f.node(&n))).unwrap_or_default()
    }

    /// The models a picture shows.
    pub(super) fn models_of(e: &mut Editor, thing: &Thing) -> Vec<String> {
        match thing {
            Thing::Model(p) => vec![normalize(p)],
            Thing::Texture(_) => vec![],
            Thing::Definition(p) | Thing::Shown(p) => Self::models_of_definition(e, p),
            Thing::Unit { .. } => vec![],
        }
    }

    /// The models of a definition of the packs, those of the files it references included.
    pub(super) fn models_of_definition(e: &Editor, path: &str) -> Vec<String> {
        let Some(vfs) = e.vfs() else { return vec![] };
        found(&|p: &str| vfs.read(p).ok(), |f| f.definition(path, 0))
    }

    /// The model under a pixel of the viewport, whatever wears it, and its node when it is the open definition's; then the models worn with
    /// it.
    fn models_at(&mut self, e: &Editor, event: &wce_editor::tool::ViewportEvent) -> Option<(Option<NodePath>, Vec<String>)> {
        if self.ship.on {
            let node = self.ship_pick(e, event.x, event.y, event.hit_source)?;
            let parts = &self.ship.model.as_ref()?.parts;
            let model = parts.iter().find(|p| p.node.as_ref() == Some(&node))?.model.clone();
            let others = parts.iter().map(|p| p.model.clone()).collect();
            return Some((Some(node), with_first(model, others)));
        }

        let (origin, dir) = e.viewport.ray(event.x, event.y)?;
        let mut best: Option<(f32, usize, usize)> = None;
        let posed = std::mem::take(&mut self.posed);
        for (i, p) in posed.iter().enumerate() {
            for (k, part) in p.instance.parts.iter().enumerate() {
                let Some(g) = self.geometry_of(e, &part.model) else { continue };
                for t in g.triangles(part, &p.world, &p.instance.palette, &p.instance.bones) {
                    if let Some(d) = ray_triangle(origin, dir, &t)
                        && best.is_none_or(|(b, ..)| d < b)
                    {
                        best = Some((d, i, k));
                    }
                }
            }
        }

        let at = best.map(|(_, i, k)| {
            let p = &posed[i];
            let others = posed.iter().filter(|o| o.soldier == p.soldier).flat_map(|o| o.instance.parts.iter()).map(|o| o.model.clone());
            (self.node_of(p, k), with_first(p.instance.parts[k].model.clone(), others.collect()))
        });
        self.posed = posed;
        at
    }

    /// A right click in the viewport: the part under the cursor is selected, and its menu opens.
    pub(super) fn part_clicked(&mut self, e: &Editor, event: &wce_editor::tool::ViewportEvent) -> bool {
        let Some((node, models)) = self.models_at(e, event) else { return false };
        if node.is_some() {
            self.selected.clone_from(&node);
        }

        self.part_menu.node = node;

        self.part_menu.models = models;
        self.part_menu.open = true;
        true
    }

    pub(super) fn draw_part_menu(&mut self, e: &mut Editor) {
        if std::mem::take(&mut self.part_menu.open) {
            gui::open_popup("unit_part");
        }

        if !gui::begin_popup("unit_part") {
            return;
        }

        if let Some(first) = self.part_menu.models.first() {
            gui::text_colored(theme::dim(), file_name(first));
        }

        gui::separator();
        let node = self.part_menu.node.clone();
        let tree = document(e).map(|d| d.tree());
        let there = node.and_then(|path| Some((tree.as_ref()?.node(&path)?, path)));
        if let Some((node, path)) = &there {
            self.view_items(path);
            let slot = if path.len() % 2 == 1 { &path[..] } else { &path[..path.len().saturating_sub(1)] };
            if let Some(Node::Slot(s)) = tree.as_ref().and_then(|t| t.node(slot)) {
                if gui::menu_item(&format!("{} Hide", icons::EYE_OFF), None, false, true) {
                    self.queued.push(Action::Pin(slot.to_vec(), Some(SlotPin::Off)));
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(&format!("The slot {} shows nothing here; the file stays as it is.", s.name));
                }
            }

            if let Node::Reference { definition, .. } = node
                && gui::menu_item(&format!("{} Open its definition", icons::FOLDER_OPEN), None, false, true)
            {
                self.queued.push(Action::Enter(normalize(definition)));
            }
        }

        let hidden = self.pins.slots.values().filter(|p| **p == SlotPin::Off).count();
        if hidden > 0 && gui::menu_item(&format!("{} Show the {hidden} hidden", icons::EYE), None, false, true) {
            self.pins.slots.retain(|_, p| *p != SlotPin::Off);
        }

        gui::separator();
        if menu_item(!self.part_menu.models.is_empty()) {
            e.open_lods(&self.part_menu.models);
        }

        if let Some((node, path)) = &there
            && !path.is_empty()
        {
            gui::separator();
            if gui::menu_item(&format!("{} Delete", icons::TRASH_2), None, false, true) {
                self.queued.push(Action::Edit(Structural::Remove, node.element()));
            }
        }

        gui::end_popup();
    }

    /// Whether only the parts of this node are shown.
    pub(super) fn isolated(&self, path: &NodePath) -> bool {
        self.isolate && self.selected.as_ref() == Some(path)
    }

    /// What a node's menus do with the view of it.
    pub(super) fn view_items(&mut self, path: &NodePath) {
        let key = |id: &str| shortcuts::label(id);
        if gui::menu_item(&format!("{} Show only this", icons::SCAN_EYE), key(ISOLATE).as_deref(), self.isolated(path), true) {
            self.queued.push(Action::Isolate(path.clone()));
        }

        if gui::menu_item(&format!("{} Look at it", icons::FOCUS), key("focus").as_deref(), false, true) {
            self.queued.push(Action::Frame(path.clone()));
        }
    }

    /// The open LODs window goes on to the part selected, what is worn of it first; to all of a definition opened with nothing selected.
    pub(super) fn follow_with_lods(&mut self, e: &mut Editor) {
        let Some(version) = document(e).map(|d| d.version()) else { return };
        let opened = self.part_menu.doc != self.doc;
        let node = self.selected.clone().or_else(|| opened.then(Vec::new));
        self.part_menu.doc = self.doc;
        e.follow_lods(hash_of(&(self.doc, &self.selected)), version, |e| {
            let mut models = node.map(|n| Self::models_of_node(e, &n)).unwrap_or_default();
            let men = self.posed.iter().flat_map(|p| p.instance.parts.iter().map(|q| &q.model));
            let ship = self.ship.model.iter().filter(|_| self.ship.on).flat_map(|m| m.parts.iter().map(|p| &p.model));
            let worn: HashSet<String> = men.chain(ship).map(|m| normalize(m)).collect();
            models.sort_by_key(|m| !worn.contains(m));
            models
        });
    }

    /// The soldiers wear the model the LODs window is on, once each time it is on another: there would be nothing to look at.
    pub(super) fn wear_lods_model(&mut self, e: &mut Editor) {
        let model = e.lods_model().map(str::to_owned);
        if model == self.part_menu.shown {
            return;
        }

        let Some(m) = model else {
            self.part_menu.shown = None;
            return;
        };

        // The soldiers aren't there yet (the definition was just opened).
        if !self.ship.on && self.posed.is_empty() {
            return;
        }

        self.part_menu.shown = Some(m.clone());
        if self.ship.on || self.posed.iter().any(|p| p.instance.parts.iter().any(|q| normalize(&q.model) == m)) {
            return;
        }

        let Some(vfs) = e.vfs().cloned() else { return };
        let Some(tree) = document(e).map(|d| d.tree()) else { return };
        let files: RefCell<HashMap<String, Option<Vec<u8>>>> = RefCell::default();
        let read = |p: &str| files.borrow_mut().entry(p.to_owned()).or_insert_with(|| vfs.read(p).ok()).clone();

        // Where it is nearest to the selection, else to what is worn.
        let worn: Vec<NodePath> = self.posed.iter().flat_map(|p| (0..p.sources.len()).filter_map(|k| self.node_of(p, k))).collect();
        let near =
            |p: &NodePath| (self.selected.as_ref().map_or(0, |s| shared(p, s)), worn.iter().map(|w| shared(p, w)).max().unwrap_or(0));
        let Some(path) = paths_to(&read, &tree.root, &m).into_iter().rev().max_by_key(near) else { return };
        for k in (0..path.len()).step_by(2) {
            // A part of the wardrobe on trial there would hide it.
            self.pins.tries.remove(&path[..=k]);
            self.pins.slots.insert(path[..=k].to_vec(), SlotPin::Alternative(path[k + 1]));
        }

        // A referenced file has alternatives of its own, which only the seed picks.
        let pins = self.effective_pins();
        let wears = |seed: u64| assemble_with(&read, &tree, seed, &pins).parts.iter().any(|p| normalize(&p.model) == m);
        if let Some(seed) = (0..SEEDS).map(|k| self.seed.wrapping_add(k)).find(|s| wears(*s)) {
            self.seed = seed;
        }
    }
}

#[cfg(test)]
mod tests {
    use wce_formats::variant_mesh::VariantMeshFile;

    use super::{found, paths_to};

    const MAN: &str = r#"<VARIANT_MESH><SLOT name="head"><VARIANT_MESH model="A/One.rigid_model_v2"/><VARIANT_MESH model="a/two.rigid_model_v2">
        <SLOT name="crest"><VARIANT_MESH_REFERENCE definition="crests.variantmeshdefinition"/></SLOT></VARIANT_MESH></SLOT></VARIANT_MESH>"#;
    const CRESTS: &str = r#"<VARIANT_MESH><SLOT name="c"><VARIANT_MESH model="a/crest.rigid_model_v2"/>
        <VARIANT_MESH model="a/one.rigid_model_v2"/><VARIANT_MESH_REFERENCE definition="crests.variantmeshdefinition"/></SLOT></VARIANT_MESH>"#;

    #[test]
    fn models_are_found_through_references_once_each_and_the_way_to_them() {
        let read = |p: &str| (p == "crests.variantmeshdefinition").then(|| CRESTS.as_bytes().to_vec());
        let man = VariantMeshFile::parse(MAN.as_bytes().to_vec()).unwrap();
        let all = found(&read, |f| f.mesh(&man.root, 0));
        assert_eq!(all, ["a/one.rigid_model_v2", "a/two.rigid_model_v2", "a/crest.rigid_model_v2"]);
        assert_eq!(paths_to(&read, &man.root, "a/one.rigid_model_v2"), [vec![0, 0], vec![0, 1, 0, 0]]);
        assert_eq!(paths_to(&read, &man.root, "a/crest.rigid_model_v2"), [vec![0, 1, 0, 0]]);
        assert!(paths_to(&read, &man.root, "a/none.rigid_model_v2").is_empty());
    }
}
