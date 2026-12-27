//! The Inspector of the selected node, below the settings of its slot (`slot_bar.rs`): a mesh's files, tints, decals, meta data and colour
//! mask; a group's or the root's meta data; a reference's file. For a slot, a group and a reference also the tints and decals of what is worn
//! there (`worn.rs`). The parts a slot could hold are in the Wardrobe (`wardrobe_panel.rs`).

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, styled, theme};
use wce_formats::variant_mesh::{Node, NodePath, Slot, Tint, VariantMesh};
use wce_render::unit_assembly::decals;
use wce_vfs::normalize;

use super::worn::Entry;
use super::{UnitTool, document, file_name, gesture, lods, number, other_attributes, thumbs};
use crate::document::Structural;

/// The attributes of a slot that its settings have.
const OF_SLOTS: [&str; 4] = ["name", "attach_point", "probability", "use_different_attach_point_parts"];

/// An edit of the tints: what, of which element, and the tint worn after it.
type TintEdit = (Structural, usize, Option<usize>);

/// The only word the game's files have in a `META_DATA`.
const FEMALE: &str = "female";

/// A tint's swatch, points.
const SWATCH: f32 = 28.0;

/// A tint as its attributes have it: to copy it to another mesh.
pub(super) fn tint_values(t: &Tint) -> [String; 4] {
    [t.red, t.green, t.blue, t.random_range].map(number)
}

/// Its colour, and the darkest and lightest a man may have of it (`random_range`: percent of its brightness either way).
fn shades(t: &Tint) -> [[f32; 4]; 3] {
    let of = |m: f32| [t.red * m, t.green * m, t.blue * m].map(|c| c.clamp(0.0, 1.0));
    [1.0, 1.0 - t.random_range / 100.0, 1.0 + t.random_range / 100.0].map(|m| {
        let [r, g, b] = of(m);
        [r, g, b, 1.0]
    })
}

impl UnitTool {
    /// The file and the node of it to open, when that is asked for.
    pub(super) fn inspect_mesh(&mut self, e: &mut Editor, path: &NodePath) -> Option<Entry> {
        let listings = {
            let l = self.listings(e);
            (l.models.clone(), l.textures.clone())
        };
        let tree = document(e)?.tree();
        let Some(Node::Mesh(mesh)) = tree.node(path) else { return None };
        let elem = mesh.element;
        let slot = match path.split_last().and_then(|(_, up)| tree.node(up)) {
            Some(Node::Slot(s)) => Some(s),
            _ => None,
        };
        let model = mesh.model.as_deref().map(str::trim).filter(|m| !m.is_empty());
        gui::separator_text(match (path.is_empty(), model) {
            (true, _) => "The file's root",
            (false, None) => "Group",
            (false, Some(_)) => "Mesh",
        });
        self.path_field(e, elem, "model", "The part's model (RMV2).", &listings.0, thumbs::Browse::Model, slot);
        if let Some(model) = model
            && lods::button()
        {
            e.open_lods(&[model.to_owned()]);
        }

        // What dresses a model says nothing of a group, unless its file has it all the same.
        let dressed = model.is_some()
            || !mesh.tints.is_empty()
            || mesh.masks.iter().any(Option::is_some)
            || [&mesh.decal_diffuse, &mesh.decal_normal, &mesh.imposter_model].iter().any(|v| v.is_some());
        if dressed {
            self.tints(e, path, mesh);
        }

        if dressed {
            self.decals(e, path, mesh, &listings.1, slot);
            Self::colour_mask(e, elem);
            gui::separator_text("Far model");
            self.path_field(e, elem, "imposter_model", "The model drawn far away.", &listings.0, thumbs::Browse::Model, slot);
        }

        self.meta_data(e, mesh);

        if let Some(d) = document(e) {
            other_attributes(d, elem, &["model", "decal_diffuse", "decal_normal", "imposter_model", "mask0", "mask1", "mask2", "mask3"]);
        }

        // A group has none of its own: those of what is worn in it.
        if dressed { None } else { self.inspect_worn(e, path) }
    }

    /// A mesh's decals: their files, and those of a texture array to pick from.
    pub(super) fn decals(&mut self, e: &mut Editor, path: &NodePath, mesh: &VariantMesh, textures: &[String], slot: Option<&Slot>) {
        gui::separator_text("Decal");
        let diffuse = "A decal's colours: a texture, or a .texture_array of them (one picked per soldier).";
        self.path_field(e, mesh.element, "decal_diffuse", diffuse, textures, thumbs::Browse::Texture, slot);
        let normal = "The decal's normals: a texture, or a .texture_array.";
        self.path_field(e, mesh.element, "decal_normal", normal, textures, thumbs::Browse::Texture, slot);
        match self.pick_decal(e, mesh, self.pins.decals.get(path).copied()) {
            Some(Some(k)) => _ = self.pins.decals.insert(path.clone(), k),
            Some(None) => _ = self.pins.decals.remove(path),
            None => {}
        }
    }

    /// Which of the faction's colours each channel of the model's colour mask takes.
    fn colour_mask(e: &mut Editor, elem: usize) {
        let Some(d) = document(e) else { return };
        gui::separator_text("Colour mask");
        for k in 0..4 {
            let name = format!("mask{k}");
            let value = d.xml().get(elem, &name);
            let mut current = match value.as_deref().map(str::trim) {
                Some("0") => 1,
                Some("1") => 2,
                Some("2") => 3,
                Some("3") => 4,
                _ => 0,
            };
            let labels = ["channel's own", "primary (0)", "secondary (1)", "uniform (2)", "fourth (3)"];
            let r = styled::row(&name, &format!("The faction colour that channel {k} of the colour mask takes."));
            gui::set_next_item_width(r.width);
            if gui::combo(&format!("##{name}"), &mut current, &labels) {
                if current == 0 {
                    d.remove_value(elem, &name);
                } else {
                    d.set_value(elem, &name, &(current - 1).to_string(), 0);
                }
            }
        }
    }

    /// The tints a soldier's part may have: swatches, the one clicked worn by the soldiers and edited below them.
    pub(super) fn tints(&mut self, e: &mut Editor, path: &NodePath, mesh: &VariantMesh) {
        let some = !mesh.tints.is_empty();
        let copied = self.copied_tints.len();
        let paste = format!("Add the {copied} copied tints.");
        let buttons = [
            (icons::PLUS, "tintadd", "Add a tint, like the last or the chosen one.", true),
            (icons::COPY, "tintcopy", "Copy all of them, for another mesh.", some),
            (icons::CLIPBOARD, "tintpaste", paste.as_str(), copied > 0),
        ];
        let clicked = styled::section("Tints", &buttons);
        let chosen = self.pins.tints.get(path).copied().filter(|t| *t < mesh.tints.len());
        let mut edit: Option<TintEdit> = None;
        match clicked {
            Some(0) => {
                edit = Some(match chosen.or(mesh.tints.len().checked_sub(1)) {
                    Some(like) => (Structural::Duplicate, mesh.tints[like].element, Some(like + 1)),
                    None => (Structural::AddTint, mesh.element, Some(0)),
                });
            }
            Some(1) => self.copied_tints = mesh.tints.iter().map(tint_values).collect(),
            Some(2) => edit = Some((Structural::AddTints(self.copied_tints.clone()), mesh.element, chosen)),
            _ => {}
        }

        let (picked, changed) = Self::swatches(&mesh.tints, chosen, true);
        edit = edit.or(changed);
        match picked {
            Some(Some(t)) => _ = self.pins.tints.insert(path.clone(), t),
            Some(None) => _ = self.pins.tints.remove(path),
            None => {}
        }

        // The chosen one; a single one is it without a click.
        if let Some(t) = chosen.or((mesh.tints.len() == 1).then_some(0)) {
            let tint = &mesh.tints[t];
            if self.edit_tint(e, tint) {
                edit = Some((Structural::Remove, tint.element, None));
            }
        }

        if let Some((op, at, show)) = edit
            && let Some(d) = document(e)
        {
            match d.structural(&op, at) {
                Ok(_) => {
                    match show {
                        Some(t) => self.pins.tints.insert(path.clone(), t),
                        None => self.pins.tints.remove(path),
                    };
                }
                Err(error) => e.status(&error, true),
            }
        }
    }

    /// The tints as swatches, as many a line as fit: the one worn from now on (`None`: any), and an edit of the open file's `own`.
    pub(super) fn swatches(tints: &[Tint], chosen: Option<usize>, own: bool) -> (Option<Option<usize>>, Option<TintEdit>) {
        let (mut picked, mut edit) = (None, None);
        if tints.is_empty() {
            return (picked, edit);
        }

        let edge = gui::cursor_screen_pos().x + gui::content_region_avail().x;
        if styled::toggle_button("tintany", "Any", chosen.is_none(), 44.0, "Each man has one of them, as in the game.") {
            picked = Some(None);
        }

        for (t, tint) in tints.iter().enumerate() {
            gui::same_line();
            if gui::cursor_screen_pos().x + SWATCH > edge {
                gui::new_line();
            }

            gui::push_id_int(t as i32);
            let at = gui::cursor_screen_pos();
            let pressed = gui::invisible_button("##tint", gui::v2(SWATCH, gui::frame_height()), 0);
            let (hovered, max) = (gui::is_item_hovered(), gui::v2(at.x + SWATCH, at.y + gui::frame_height()));
            let dl = gui::window_draw_list();
            dl.rect_filled(at, max, theme::u32(shades(tint)[0]), 3.0);
            let frame = if chosen == Some(t) {
                styled::accent()
            } else if hovered {
                theme::text()
            } else {
                theme::mix(styled::frame_bg(), theme::text(), 0.2)
            };
            dl.rect(at, max, theme::u32(frame), 3.0, if chosen == Some(t) { 2.5 } else { 1.0 });
            if hovered {
                let does = if chosen == Some(t) { "Click: any of them again" } else { "Click: the men wear it" };
                let more = if own { "\nRight click: duplicate, remove" } else { "" };
                gui::set_tooltip(&format!(
                    "Tint {}: {} {} {}, \u{b1}{} %\n{does}{more}",
                    t + 1,
                    number(tint.red),
                    number(tint.green),
                    number(tint.blue),
                    number(tint.random_range)
                ));
            }

            if own && gui::begin_popup_context_item("##tintmenu") {
                if gui::menu_item(&format!("{} Duplicate", icons::COPY), None, false, true) {
                    edit = Some((Structural::Duplicate, tint.element, Some(t + 1)));
                }

                if gui::menu_item(&format!("{} Remove", icons::TRASH_2), None, false, true) {
                    edit = Some((Structural::Remove, tint.element, None));
                }

                gui::end_popup();
            }

            gui::pop_id();
            if pressed && chosen == Some(t) {
                picked = Some(None);
            } else if pressed {
                picked = Some(Some(t));
            }
        }

        (picked, edit)
    }

    /// A tint's colour and how far a man's may be from it; whether it is to be removed.
    fn edit_tint(&mut self, e: &mut Editor, tint: &Tint) -> bool {
        let Some(d) = document(e) else { return false };
        let elem = tint.element;
        let r = styled::row("Colour", "Multiplies the model's own colours where its mask has it.");
        let mut rgb = [tint.red, tint.green, tint.blue];
        gui::set_next_item_width(r.width);
        if gui::color_edit3("##tintrgb", &mut rgb, 0) {
            for (c, name) in ["red", "green", "blue"].iter().enumerate() {
                d.set_value(elem, name, &number(rgb[c]), gesture(elem, "rgb"));
            }
        }

        if gui::is_item_deactivated_after_edit() {
            d.break_merge();
        }

        let r = styled::row("Varies by", "How much darker or lighter a man's may be, in percent of its brightness (random_range).");
        let space = gui::item_spacing().x;
        let bar = 2.0 * SWATCH;
        gui::set_next_item_width(r.width - bar - gui::button_width(icons::TRASH_2) - 2.0 * space);
        let mut range = tint.random_range;
        if gui::drag_float("##tintrange", &mut range, 0.1, 0.0, 100.0, "\u{b1} %.2f %%") {
            d.set_value(elem, "random_range", &number(range), gesture(elem, "random_range"));
        }

        if gui::is_item_deactivated_after_edit() {
            d.break_merge();
        }

        // Its darkest and its lightest.
        gui::same_line();
        let at = gui::cursor_screen_pos();
        let h = gui::frame_height();
        gui::dummy(gui::v2(bar, h));
        let dl = gui::window_draw_list();
        let [_, dark, light] = shades(tint);
        dl.rect_filled(at, gui::v2(at.x + bar * 0.5, at.y + h), theme::u32(dark), 0.0);
        dl.rect_filled(gui::v2(at.x + bar * 0.5, at.y), gui::v2(at.x + bar, at.y + h), theme::u32(light), 0.0);
        if gui::is_item_hovered() {
            gui::set_tooltip("The darkest and the lightest it comes.");
        }

        gui::same_line();
        styled::icon_button(icons::TRASH_2, "tintremove", "Remove this tint.")
    }

    /// The words of a mesh, a group or the root: written when the field is left.
    fn meta_data(&mut self, e: &mut Editor, mesh: &VariantMesh) {
        let tip = "Add a word for the game about this part. Its files have only 'female', on groups of women's parts.";
        let mut edit = styled::section("Meta data", &[(icons::PLUS, "metaadd", tip, true)])
            .map(|_| (Structural::AddMeta(FEMALE.to_owned()), mesh.element));
        for (word, &elem) in mesh.meta_data.iter().zip(&mesh.meta_elements) {
            let mut text = self.meta_typed.as_ref().filter(|(at, _)| *at == elem).map_or_else(|| word.clone(), |(_, t)| t.clone());
            gui::set_next_item_width(-gui::button_width(icons::TRASH_2) - gui::item_spacing().x);
            if gui::input_text(&format!("##meta{elem}"), Some("a word"), &mut text, 128, 0) {
                self.meta_typed = Some((elem, text.clone()));
            }

            if gui::is_item_deactivated_after_edit() {
                self.meta_typed = None;
                edit = Some((Structural::SetMeta(text.trim().to_owned()), elem));
            }

            gui::same_line();
            if styled::icon_button(icons::TRASH_2, &format!("metaremove{elem}"), "Remove it.") {
                edit = Some((Structural::Remove, elem));
            }
        }

        if let Some((op, elem)) = edit
            && let Some(d) = document(e)
            && let Err(error) = d.structural(&op, elem)
        {
            e.status(&error, true);
        }
    }

    /// The decals of a texture array, one of them shown whatever the seed picks: what is picked now, `None` for any.
    pub(super) fn pick_decal(&mut self, e: &mut Editor, mesh: &VariantMesh, pinned: Option<usize>) -> Option<Option<usize>> {
        let name = mesh.decal_diffuse.as_deref().filter(|n| !n.trim().is_empty())?;
        let vfs = e.vfs().cloned()?;
        let all = decals(&|p: &str| vfs.read(p).ok(), name);
        if all.len() < 2 {
            return None;
        }

        let mut picked = None;
        if styled::toggle_button("decalany", "Any", pinned.is_none(), 44.0, "Each man has one of them, as in the game.") {
            picked = Some(None);
        }

        let cells: Vec<(thumbs::Thing, String, bool)> =
            all.iter().enumerate().map(|(k, t)| (thumbs::Thing::Texture(t.clone()), file_name(t).to_owned(), pinned == Some(k))).collect();
        if let Some(thumbs::Picked::Click(k)) = self.grid(e, &cells, "decal") {
            picked = Some((pinned != Some(k)).then_some(k));
        }

        picked
    }

    /// Below a slot's settings: its attributes that aren't known, and what is worn in it.
    pub(super) fn inspect_slot(&mut self, e: &mut Editor, path: &NodePath) -> Option<Entry> {
        let d = document(e)?;
        let elem = d.tree().node(path).map(|n| n.element())?;
        other_attributes(d, elem, &OF_SLOTS);
        self.inspect_worn(e, path)
    }

    /// A reference's file and what is worn of it.
    pub(super) fn inspect_reference(&mut self, e: &mut Editor, path: &NodePath) -> Option<Entry> {
        let definitions = self.listings(e).definitions.clone();
        let tree = document(e)?.tree();
        let Some(Node::Reference { element, definition }) = tree.node(path) else { return None };
        let slot = match path.split_last().and_then(|(_, up)| tree.node(up)) {
            Some(Node::Slot(s)) => Some(s),
            _ => None,
        };
        gui::separator_text("Reference");
        self.path_field(e, element, "definition", "The definition used whole here.", &definitions, thumbs::Browse::Definition, slot);
        let file = normalize(definition);
        let open = styled::wide_button(
            &format!("{}  Open it", icons::FOLDER_OPEN),
            gui::content_region_avail().x,
            !file.is_empty(),
            "Edit that definition, on the same unit; the path above the tree leads back.",
        );
        let inside = self.inspect_worn(e, path);
        if open { Some((file, None)) } else { inside }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tint_varies_by_a_percentage_of_its_brightness() {
        let tint = Tint { red: 0.5, green: 1.0, blue: 0.0, random_range: 10.0, element: 0 };
        let [own, dark, light] = shades(&tint);
        assert_eq!(own, [0.5, 1.0, 0.0, 1.0]);
        assert!((dark[0] - 0.45).abs() < 1e-6 && (light[0] - 0.55).abs() < 1e-6 && light[1] == 1.0);
        assert_eq!(tint_values(&tint), ["0.5", "1.0", "0.0", "10.0"]);
    }
}
