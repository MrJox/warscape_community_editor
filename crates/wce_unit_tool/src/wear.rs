//! Imported parts worn by the unit: a model dropped on the soldier joins the choices of the slot under the cursor (else the selected one)
//! and is shown; without a slot, or when the game keeps such models for another, the user chooses from the unit's slots, the likeliest
//! first.

use wce_editor::editor::Editor;
use wce_editor::tool::{DropPlace, ImportedAsset, ProjectUses, UseAt};
use wce_formats::variant_mesh::{Alternative, Node, NodePath, Slot, VariantMesh, VariantMeshFile};
use wce_foundation::math::Float3;
use wce_render::unit_assembly::SlotPin;
use wce_vfs::normalize;

use super::{UnitTool, document, file_name};
use crate::document::Structural;
use crate::slot_kinds::{Field, within};

/// Before the id of a slot that the cursor or the selection told, not a choice from the list: another may be meant.
const TOLD: &str = "told ";

/// The slot a node is, or is a choice of.
fn slot_of(node: &[usize]) -> Option<NodePath> {
    (!node.is_empty()).then(|| node[..node.len() - usize::from(node.len().is_multiple_of(2))].to_vec())
}

/// Every slot of a definition with its name, after those of the slots it is in; not the one that all others are in, as in the game's own.
fn slots(file: &VariantMeshFile) -> Vec<(NodePath, String)> {
    fn walk(mesh: &VariantMesh, path: &NodePath, name: &str, out: &mut Vec<(NodePath, String)>) {
        for (i, slot) in mesh.slots.iter().enumerate() {
            let mut at = path.clone();
            at.push(i);
            let own = if slot.name.trim().is_empty() { "(no name)" } else { slot.name.trim() };
            let name = if name.is_empty() { own.to_owned() } else { format!("{name} > {own}") };
            let same = out.iter().filter(|(_, n)| *n == name || n.starts_with(&format!("{name} ("))).count();
            out.push((at.clone(), if same > 0 { format!("{name} ({})", same + 1) } else { name.clone() }));
            for (k, a) in slot.alternatives.iter().enumerate() {
                if let Alternative::Mesh(m) = a {
                    let all = path.is_empty() && mesh.slots.len() == 1;
                    walk(m, &[&at[..], &[k]].concat(), if all { "" } else { &name }, out);
                }
            }
        }
    }

    let mut out = vec![];
    walk(&file.root, &vec![], "", &mut out);
    out
}

/// A slot in an id: its place, and its name so that a place that is another slot's by then is not taken for it.
fn id_of(path: &[usize], slot: &Slot) -> String {
    let path: Vec<String> = path.iter().map(ToString::to_string).collect();
    format!("{} {}", path.join("/"), slot.name)
}

/// If what is in a slot hangs from a bone or a point: its own, or one of a slot it is in.
fn hangs(file: &VariantMeshFile, slot: &[usize]) -> bool {
    let point = |s: &Slot| s.attach_point.as_deref().is_some_and(|p| !p.trim().is_empty());
    (1..=slot.len()).step_by(2).any(|k| matches!(file.node(&slot[..k]), Some(Node::Slot(s)) if point(s)))
}

/// If a slot is called what a folder is: `helmet` and `helmets`, `weapon_1` and `weapons`.
fn called(slot: &str, folder: &str) -> bool {
    let plain = |s: &str| s.to_lowercase().trim_end_matches(|c: char| c.is_ascii_digit() || c == '_').trim_end_matches('s').to_owned();
    let slot = plain(slot);
    !slot.is_empty() && folder.split('/').any(|f| plain(f) == slot)
}

impl UnitTool {
    /// The id of the slot under a ray of the camera, or else of the selected one.
    fn slot_there(&mut self, e: &mut Editor, (origin, along): (Float3, Float3)) -> Option<NodePath> {
        let under = self.pick_ray(e, origin, along).and_then(|(node, _)| slot_of(&node));
        under.or_else(|| slot_of(self.selected.as_ref()?))
    }

    /// If a slot takes the models of the folder that one is in.
    fn takes(&self, slot: &Slot, model: &str) -> bool {
        let folders = match &self.kinds {
            Some(k) => k.folders(slot, Field::Part),
            None => crate::slot_kinds::SlotKinds::default().folders(slot, Field::Part),
        };
        folders.is_some_and(|f| within(model, &f))
    }

    pub(super) fn wear_place(&mut self, e: &mut Editor, ray: (Float3, Float3)) -> Option<DropPlace> {
        let tree = document(e).filter(|_| !self.ship.on)?.tree();
        let there = self.slot_there(e, ray);
        let skeleton = self.skeleton();
        let Some((path, Node::Slot(slot))) = there.and_then(|p| Some((p.clone(), tree.node(&p)?))) else {
            return Some(DropPlace { skeleton, ..DropPlace::default() });
        };
        let folder = self.kinds.clone().unwrap_or_default().home(slot).unwrap_or_default();
        Some(DropPlace { id: Some(format!("{TOLD}{}", id_of(&path, slot))), folder, skeleton })
    }

    /// The unit's slots, the likeliest for a model first: those that the game has such models in, the selected one, the ones that hang from
    /// a bone or don't as the model needs, the ones that have others of its folder, the ones called as it is.
    pub(super) fn wear_places(&self, e: &mut Editor, asset: &ImportedAsset) -> Vec<(String, String)> {
        let (Some(model), Some(d)) = (&asset.model, document(e)) else { return vec![] };
        let tree = d.tree();
        let selected = self.selected.as_ref().and_then(|s| slot_of(s));
        let folder = crate::slot_kinds::folder(model);
        let mut found = vec![];
        let own = |a: &Alternative| matches!(a, Alternative::Mesh(m) if m.model.as_deref().is_some_and(|m| crate::slot_kinds::folder(m) == folder));
        for (path, name) in slots(&tree) {
            let Some(Node::Slot(slot)) = tree.node(&path) else { continue };
            let fits = asset.skinned.is_none_or(|skinned| skinned != hangs(&tree, &path));
            let has = slot.alternatives.iter().any(own);
            let rank = (!self.takes(slot, model), selected.as_ref() != Some(&path), !fits, !has, !called(&slot.name, &folder));
            found.push((rank, id_of(&path, slot), name));
        }

        found.sort_by_key(|f| f.0);
        found.into_iter().map(|(_, id, name)| (id, name)).collect()
    }

    /// Adds a model to a slot's choices (or finds it there), selects it and has the soldiers wear it.
    pub(super) fn wear(&mut self, e: &mut Editor, asset: &ImportedAsset, at: &UseAt) -> Result<String, String> {
        const CHOOSE: &str = "choose which slot of the unit it goes in";
        let model = normalize(asset.model.as_deref().ok_or("only models for units are worn")?);
        let d = document(e).filter(|_| !self.ship.on).ok_or("open a unit first")?;
        let tree = d.tree();
        if slots(&tree).is_empty() {
            return Err("the unit has no slots: add one in the Structure panel".to_owned());
        }

        let UseAt::Place(id) = at else { return Err(CHOOSE.to_owned()) };
        let (told, id) = id.strip_prefix(TOLD).map_or((false, id.as_str()), |id| (true, id));
        let path: NodePath = id.split(' ').next().unwrap_or_default().split('/').filter_map(|k| k.parse().ok()).collect();
        let Some(Node::Slot(slot)) = tree.node(&path).filter(|n| matches!(n, Node::Slot(s) if id_of(&path, s) == id)) else {
            return Err(CHOOSE.to_owned());
        };
        let elsewhere = |(p, _): &(NodePath, String)| matches!(tree.node(p), Some(Node::Slot(s)) if self.takes(s, &model));
        if told && !self.takes(slot, &model) && slots(&tree).iter().any(elsewhere) {
            return Err(format!("the game has none like it in {}: {CHOOSE}", slot.name));
        }

        let same = |a: &Alternative| matches!(a, Alternative::Mesh(m) if m.model.as_deref().is_some_and(|m| normalize(m) == model));
        let choice = match slot.alternatives.iter().position(same) {
            Some(k) => k,
            None => {
                d.structural(&Structural::AddMesh(model.clone()), slot.element)?;
                slot.alternatives.len()
            }
        };

        // The slots above show the way to it.
        for k in (0..path.len()).step_by(2) {
            let shown = path.get(k + 1).copied().unwrap_or(choice);
            self.pins.slots.insert(path[..=k].to_vec(), SlotPin::Alternative(shown));
        }

        self.selected = Some([&path[..], &[choice]].concat());
        let loose = asset.skinned == Some(false) && !hangs(&tree, &path);
        let hint = if loose { ". It has no bones, and the slot hangs from none: give the slot an attach_point" } else { "" };
        Ok(format!("{} is one of the models of {} now{hint}", file_name(&model), slot.name))
    }

    /// What the open definition uses, saved or not.
    pub(super) fn uses_of_document(e: &mut Editor) -> Option<ProjectUses> {
        fn walk(mesh: &VariantMesh, out: &mut Vec<String>) {
            let decal = |d: &String| if d.to_lowercase().ends_with(".dds") { d.clone() } else { format!("{d}.dds") };
            out.extend(mesh.model.iter().chain(&mesh.imposter_model).cloned());
            out.extend(mesh.decal_diffuse.iter().chain(&mesh.decal_normal).map(decal));
            for a in mesh.slots.iter().flat_map(|s| &s.alternatives) {
                match a {
                    Alternative::Mesh(m) => walk(m, out),
                    Alternative::Reference { definition, .. } => out.push(definition.clone()),
                }
            }
        }

        let d = document(e)?;
        let (tree, name) = (d.tree(), file_name(&d.source().vfs_path).to_owned());
        Some(Box::new(move || {
            let mut out = vec![];
            walk(&tree.root, &mut out);
            out.into_iter().map(|path| (path, name.clone())).collect()
        }))
    }

    /// Files of the loose folders changed: the models, pictures and lists made of them are made again.
    pub(super) fn forget_files(&mut self, e: &mut Editor, paths: &[String]) {
        self.forget_clips(e, paths);
        for card in paths.iter().filter(|p| p.starts_with("ui/units/icons/")) {
            wce_editor::unit_cards::Cards::forget(&mut e.images, card);
        }

        let ours: Vec<&String> = paths.iter().filter(|p| p.starts_with("variantmeshes/")).collect();
        if ours.is_empty() {
            return;
        }

        self.card_files_changed();
        for path in &ours {
            self.geometry.remove(*path);
            for name in [path.as_str(), path.trim_end_matches(".dds")] {
                e.images.forget(&format!("unit|texture|{name}"));
            }
        }

        self.relink(e, &ours);
        self.pics.files_changed();
        self.listings = None;
        self.problems_for = None;
        self.parts_key = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_named_with_those_they_are_in() {
        let text = r#"<VARIANT_MESH><SLOT name="shield"><VARIANT_MESH><SLOT name="boss"/></VARIANT_MESH></SLOT><SLOT name="helmet"/><SLOT name="helmet" attach_point="crest"/></VARIANT_MESH>"#;
        let file = VariantMeshFile::parse(text.as_bytes().to_vec()).unwrap();
        let names: Vec<(NodePath, String)> = slots(&file);
        let expected: [(&[usize], &str); 4] = [(&[0], "shield"), (&[0, 0, 0], "shield > boss"), (&[1], "helmet"), (&[2], "helmet (2)")];
        assert_eq!(names, expected.map(|(p, n)| (p.to_vec(), n.to_owned())));
        assert!(!hangs(&file, &[0]) && hangs(&file, &[2]));

        let text = r#"<VARIANT_MESH><SLOT name="base"><VARIANT_MESH><SLOT name="shield" attach_point="weapon_03"><VARIANT_MESH><SLOT name="shields"/></VARIANT_MESH></SLOT></VARIANT_MESH></SLOT></VARIANT_MESH>"#;
        let file = VariantMeshFile::parse(text.as_bytes().to_vec()).unwrap();
        let names: Vec<String> = slots(&file).into_iter().map(|s| s.1).collect();
        assert_eq!(names, ["base", "shield", "shield > shields"]);
        assert!(hangs(&file, &[0, 0, 0, 0, 0]) && !hangs(&file, &[0]), "from the slot it is in");
        assert_eq!((slot_of(&[]), slot_of(&[1]), slot_of(&[0, 0])), (None, Some(vec![1]), Some(vec![0])));
    }

    #[test]
    fn a_slot_is_called_as_a_folder() {
        assert!(called("helmet", "man/helmets") && called("weapon_1", "man/weapons") && called("Shields", "man/shield"));
        assert!(!called("body", "man/helmets") && !called("_1", "man/x"));
    }
}
