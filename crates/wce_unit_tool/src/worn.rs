//! What is worn at the selected slot, group or reference: the tints and decals of its meshes, in the Inspector. Those of the open file are
//! edited there; most parts are in files of their own, whose tints and decals are tried on there, and edited in that file, one click away.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, styled, theme};
use wce_formats::variant_mesh::{Node, NodePath, VariantMeshFile};
use wce_render::unit_assembly::AssembledUnit;

use super::{UnitTool, document, file_name};

/// A definition to open, and the node of it to select.
pub(super) type Entry = (String, Option<NodePath>);

/// With more parts than these at a node, one of them is to be picked first.
const MOST: usize = 6;

/// A mesh worn by the first soldier.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct WornPart {
    /// The open definition's node: the mesh, or the reference that leads to it.
    node: NodePath,

    /// The definition that has the mesh, and its path in there.
    origin: (String, NodePath),
}

/// The parts at a node: those that are its own alternatives, else all below it. One on several points is there once.
fn parts_at<'a>(parts: &'a [WornPart], path: &NodePath) -> Vec<&'a WornPart> {
    let own = |p: &&WornPart| p.node.len() <= path.len() + 1;
    let mut all: Vec<&WornPart> = vec![];
    for p in parts.iter().filter(|p| p.node.starts_with(path)) {
        if !all.contains(&p) {
            all.push(p);
        }
    }

    if all.iter().any(own) {
        all.retain(own);
    }

    all
}

impl UnitTool {
    /// Remembers what the first soldier, or the ship, wears of the open definition.
    pub(super) fn keep_worn(&mut self, unit: &AssembledUnit) {
        self.worn_files.clear();
        self.worn_parts = unit.parts.iter().filter_map(|p| Some(WornPart { node: p.node.clone()?, origin: p.origin.clone() })).collect();
    }

    fn worn_file(&mut self, e: &Editor, path: &str) -> Option<Arc<VariantMeshFile>> {
        if !self.worn_files.contains_key(path) {
            let file = e.vfs().and_then(|v| v.read(path).ok()).and_then(|b| VariantMeshFile::parse(b).ok()).map(Arc::new);
            self.worn_files.insert(path.to_owned(), file);
        }

        self.worn_files.get(path).cloned().flatten()
    }

    /// The tints and decals of what is worn at a node; the file to open when that is asked for.
    pub(super) fn inspect_worn(&mut self, e: &mut Editor, path: &NodePath) -> Option<Entry> {
        let d = document(e)?;
        let (tree, open) = (d.tree(), d.source().vfs_path.clone());
        let parts: Vec<WornPart> = parts_at(&self.worn_parts, path).into_iter().cloned().collect();
        if parts.is_empty() || parts.len() > MOST {
            gui::separator_text("Tints and decals");
            let said = if parts.is_empty() { "Nothing is worn here now." } else { "Pick one of the parts below it." };
            gui::text_colored(theme::dim(), said);
            return None;
        }

        let mut enter = None;
        for (k, part) in parts.iter().enumerate() {
            gui::push_id_int(k as i32);
            if let Some(Node::Mesh(mesh)) = tree.node(&part.node) {
                self.worn_title(mesh.model.as_deref());
                let slot = match part.node.split_last().and_then(|(_, up)| tree.node(up)) {
                    Some(Node::Slot(s)) => Some(s),
                    _ => None,
                };
                let textures = self.listings(e).textures.clone();
                self.tints(e, &part.node, mesh);
                self.decals(e, &part.node, mesh, &textures, slot);
            } else if !part.origin.0.is_empty() && part.origin.0 != open {
                if self.inspect_elsewhere(e, part) {
                    enter = Some((part.origin.0.clone(), Some(part.origin.1.clone())));
                }
            } else {
                gui::separator_text("Tints and decals");
                gui::text_colored(theme::dim(), "Keep the tried part to change them.");
            }

            gui::pop_id();
        }

        enter
    }

    fn worn_title(&self, model: Option<&str>) {
        let name = file_name(model.unwrap_or_default());
        gui::separator_text(name.split_once('.').map_or(name, |(n, _)| n));
        if gui::is_item_hovered() {
            gui::set_tooltip(model.unwrap_or_default());
        }
    }

    /// A mesh of another file: its tints and decals to try on; whether to open that file.
    fn inspect_elsewhere(&mut self, e: &mut Editor, part: &WornPart) -> bool {
        let Some(file) = self.worn_file(e, &part.origin.0) else { return false };
        let Some(Node::Mesh(mesh)) = file.node(&part.origin.1) else { return false };
        self.worn_title(mesh.model.as_deref());
        if mesh.tints.is_empty() {
            styled::row("Tints", "");
            gui::text_colored(theme::dim(), "none");
        } else {
            styled::section("Tints", &[]);
            let chosen = self.pins.tints_in.get(&part.origin).copied().filter(|t| *t < mesh.tints.len());
            match Self::swatches(&mesh.tints, chosen, false).0 {
                Some(Some(t)) => _ = self.pins.tints_in.insert(part.origin.clone(), t),
                Some(None) => _ = self.pins.tints_in.remove(&part.origin),
                None => {}
            }
        }

        let decal = mesh.decal_diffuse.as_deref().map(str::trim).filter(|d| !d.is_empty());
        let r = styled::row("Decal", decal.unwrap_or_default());
        gui::align_text_to_frame_padding();
        match decal {
            Some(d) => gui::text(&super::thumbs::fit_middle(file_name(d), r.width)),
            None => gui::text_colored(theme::dim(), "none"),
        }

        match self.pick_decal(e, mesh, self.pins.decals_in.get(&part.origin).copied()) {
            Some(Some(k)) => _ = self.pins.decals_in.insert(part.origin.clone(), k),
            Some(None) => _ = self.pins.decals_in.remove(&part.origin),
            None => {}
        }

        let name = file_name(&part.origin.0).trim_end_matches(".variantmeshdefinition");
        let width = gui::content_region_avail().x;
        let label = super::thumbs::fit_middle(&format!("{}  Edit in {name}", icons::PENCIL), width - 16.0);
        let tip = format!("{}\nOpens it at this mesh. Everything that wears it changes with it.", part.origin.0);
        styled::wide_button(&format!("{label}##edit"), width, true, &tip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_has_its_own_parts_and_a_group_those_below_it() {
        let part = |node: &[usize], file: &str| WornPart { node: node.to_vec(), origin: (file.to_owned(), vec![]) };
        let all = [part(&[0, 0], ""), part(&[0, 0, 1, 0], "hair"), part(&[0, 0, 1, 0], "hair"), part(&[2, 0, 0, 1], "belt")];
        let files = |path: &[usize]| parts_at(&all, &path.to_vec()).iter().map(|p| p.origin.0.clone()).collect::<Vec<_>>();
        assert_eq!(files(&[0]), [""], "the body, not what hangs from it");
        assert_eq!(files(&[0, 0, 1]), ["hair"], "once, however many points it is on");
        assert_eq!(files(&[2]), ["belt"], "a group's");
        assert_eq!(files(&[1]), Vec::<String>::new());
    }
}
