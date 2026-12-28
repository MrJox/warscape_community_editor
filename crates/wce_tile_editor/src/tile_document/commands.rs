//! The commands of a tile document. They edit the [`Tile`]; their names are made when they are pushed (the C++ code read the element's name when
//! the history panel asked, after later structural edits had possibly moved the indices).
//!
//! Undo puts the attribute texts an edit replaced back as they were (writing the old numbers again could give other text than the file's,
//! and the text splices of earlier structural commands must still fit the text).

use std::any::Any;
use std::collections::HashMap;
use wce_formats::tile_entry::{TileLink, TileLinkTarget};

use wce_editor_core::command::Command;
use wce_formats::xml_doc::XmlSplice;
use wce_foundation::math::Double3;

use super::shift::{ElementShift, Renumbering, SHIFTED_ITEM, Step, ViewChange};
use super::{BrushKind, BrushSettings, Follow, TERRAIN, Tile, item_of};

/// The moves of several elements in one step (the gizmo's drag of a selection): one entry, merging with the next steps of its gesture.
pub(crate) struct TedMovesCommand {
    pub gesture: u64,
    pub moves: Vec<TedMoveCommand>,
}

impl Command<Tile> for TedMovesCommand {
    fn name(&self) -> String {
        match &self.moves[..] {
            [one] => one.name.clone(),
            all => format!("Move {} items", all.len()),
        }
    }

    fn apply(&mut self, t: &mut Tile) {
        for m in &mut self.moves {
            m.apply(t);
        }
    }

    fn revert(&mut self, t: &mut Tile) {
        for m in self.moves.iter_mut().rev() {
            m.revert(t);
        }
    }

    fn merge_key(&self) -> u64 {
        if self.gesture != 0 { self.gesture ^ 0x4d4f_5645_5300 } else { 0 }
    }

    fn merge_from(&mut self, next: &dyn Command<Tile>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>() else { return false };
        for nm in &n.moves {
            match self.moves.iter_mut().find(|m| m.elem == nm.elem) {
                Some(m) => {
                    m.merge_from(nm);
                }

                None => self.moves.push(nm.clone()),
            }
        }

        true
    }

    fn dirty_items(&self) -> Vec<u64> {
        let mut items = self.moves.iter().flat_map(TedMoveCommand::dirty_items).collect::<Vec<_>>();
        items.sort_unstable();
        items.dedup();
        items
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A move and / or rotation of one element (local position and euler angles); the steps of one gesture merge.
#[derive(Clone)]
pub(crate) struct TedMoveCommand {
    pub name: String,
    pub elem: usize,
    pub old_pos: Option<Double3>,
    pub new_pos: Option<Double3>,
    pub old_euler: Option<Double3>,
    pub new_euler: Option<Double3>,
    pub old_pos_text: Option<String>,
    pub old_euler_text: Option<String>,
    pub gesture: u64,

    /// A layer or group: everything below it moved, these instances are published again (with it, so that there is always one).
    pub below: Option<Vec<u64>>,

    /// What is on the landscape below a moved layer or group, put on the terrain where it went: each one's position as it was before
    /// (its text, and the value), for the undo.
    pub grounded: Vec<(usize, Option<String>, Double3)>,
}

impl TedMoveCommand {
    fn set(&mut self, t: &mut Tile, p: Option<Double3>, e: Option<Double3>) {
        if let Some(p) = p {
            t.project.scene.set_position(self.elem, p);
        }

        if let Some(e) = e {
            t.project.scene.set_euler(self.elem, e);
        }

        if self.below.is_some() {
            self.ground_below(t);
        }

        // What asks for the world position before the next republish sees the move.
        self.moved(t);
    }

    /// Puts what is on the landscape below the moved layer or group on the terrain where it is now: it kept its height in the group, and
    /// floated or sank by the ground's difference.
    fn ground_below(&mut self, t: &mut Tile) {
        let unit = t.unit();
        let inside = t.instances_below(&[self.elem]).into_iter().filter(|&e| e != self.elem && t.on_the_terrain(e)).collect::<Vec<_>>();
        for e in inside {
            let w = wce_tile::world_transform::world_transform(t.tscene(), e).position;
            let (x, z) = ((w.x / unit) as f32, (w.z / unit) as f32);
            let local = t.local_for_world_y(e, f64::from(t.landscape_y(e, x, z)));
            let Some(old) = t.tscene().position(e) else { continue };
            if !self.grounded.iter().any(|g| g.0 == e) {
                self.grounded.push((e, t.tscene().get(e, "position"), old));
            }

            t.project.scene.set_position(e, local);
        }
    }

    fn moved(&self, t: &mut Tile) {
        if self.below.is_some() {
            t.index_subtree_moved(self.elem);
        } else {
            t.index_edited(self.elem);
        }
    }
}

impl Command<Tile> for TedMoveCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        self.set(t, self.new_pos, self.new_euler);
    }

    fn revert(&mut self, t: &mut Tile) {
        let sc = &mut t.project.scene;
        if let Some(p) = self.old_pos {
            match &self.old_pos_text {
                Some(text) => sc.set_attr(self.elem, "position", text),
                None => sc.set_position(self.elem, p),
            }
        }

        if let Some(e) = self.old_euler {
            match &self.old_euler_text {
                Some(text) => sc.set_attr(self.elem, "orientation", text),
                None => sc.set_euler(self.elem, e),
            }
        }

        for (e, text, p) in &self.grounded {
            match text {
                Some(text) => sc.set_attr(*e, "position", text),
                None => sc.set_position(*e, *p),
            }
        }

        self.moved(t);
    }

    fn merge_key(&self) -> u64 {
        if self.gesture != 0 { self.gesture ^ ((self.elem as u64) << 20) } else { 0 }
    }

    fn merge_from(&mut self, next: &dyn Command<Tile>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>().filter(|n| n.elem == self.elem) else { return false };
        if n.new_pos.is_some() {
            self.new_pos = n.new_pos;
        }

        if n.new_euler.is_some() {
            self.new_euler = n.new_euler;
        }

        if self.old_pos.is_none() {
            self.old_pos = n.old_pos;
            self.old_pos_text = n.old_pos_text.clone();
        }

        if self.old_euler.is_none() {
            self.old_euler = n.old_euler;
            self.old_euler_text = n.old_euler_text.clone();
        }

        // The first step's heights are the ones from before the drag.
        for g in &n.grounded {
            if !self.grounded.iter().any(|h| h.0 == g.0) {
                self.grounded.push(g.clone());
            }
        }

        true
    }

    fn dirty_items(&self) -> Vec<u64> {
        self.below.clone().unwrap_or_else(|| vec![item_of(self.elem)])
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A move of one polygon point; the steps of one gesture merge.
pub(crate) struct TedPointCommand {
    pub elem: usize,
    pub index: usize,
    pub before: Double3,
    pub after: Double3,

    /// The point's position text and the polygon's area text (an edit recomputes the area, which need not be what the file had).
    pub before_text: Option<String>,
    pub area_text: Option<String>,
    pub gesture: u64,
}

impl Command<Tile> for TedPointCommand {
    fn name(&self) -> String {
        format!("Move polygon point {}", self.index)
    }

    fn apply(&mut self, t: &mut Tile) {
        let _ = t.project.scene.set_polygon_point(self.elem, self.index, self.after);
    }

    fn revert(&mut self, t: &mut Tile) {
        let sc = &mut t.project.scene;
        let Some(text) = &self.before_text else {
            let _ = sc.set_polygon_point(self.elem, self.index, self.before);
            return;
        };

        let point = sc.polygon_points(self.elem)[self.index];
        sc.set_attr(point, "position", text);
        if let Some(area) = &self.area_text {
            sc.set_attr(self.elem, "area", area);
        }
    }

    fn merge_key(&self) -> u64 {
        if self.gesture != 0 { self.gesture ^ ((self.elem as u64) << 20) ^ ((self.index as u64) << 44) } else { 0 }
    }

    fn merge_from(&mut self, next: &dyn Command<Tile>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>().filter(|n| n.elem == self.elem && n.index == self.index) else { return false };
        self.after = n.after;
        true
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![item_of(self.elem)]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A [`TedPointAttrsCommand`] step's text for an attribute the point does not have: put back, the attribute an edit added is taken away
/// (written empty, the point's text came out longer than it was, and the undo entries before it misplaced their text).
pub(crate) const ABSENT: &str = "\u{1}absent";

/// Attributes of points of one polygon or spline (a spline point's position and handles, its width ...); the steps of one gesture merge.
pub(crate) struct TedPointAttrsCommand {
    pub name: String,
    pub elem: usize,

    /// (point index, attribute, text before, text after)
    pub steps: Vec<(usize, String, String, String)>,
    pub gesture: u64,
}

impl TedPointAttrsCommand {
    fn put(&self, t: &mut Tile, after: bool) {
        let sc = &mut t.project.scene;
        let points = sc.polygon_points(self.elem);
        for (i, attr, old, new) in &self.steps {
            if let Some(&p) = points.get(*i) {
                let value = if after { new } else { old };
                if value == ABSENT {
                    sc.remove_added_attr(p, attr);
                } else {
                    sc.set_attr(p, attr, value);
                }
            }
        }
    }
}

impl Command<Tile> for TedPointAttrsCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        self.put(t, true);
    }

    fn revert(&mut self, t: &mut Tile) {
        self.put(t, false);
    }

    fn merge_key(&self) -> u64 {
        if self.gesture != 0 { self.gesture ^ ((self.elem as u64) << 20) } else { 0 }
    }

    fn merge_from(&mut self, next: &dyn Command<Tile>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>().filter(|n| n.elem == self.elem && n.steps.len() == self.steps.len()) else {
            return false;
        };
        if n.steps.iter().zip(&self.steps).any(|(a, b)| a.0 != b.0 || a.1 != b.1) {
            return false;
        }

        for (mine, theirs) in self.steps.iter_mut().zip(&n.steps) {
            mine.3.clone_from(&theirs.3);
        }

        true
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![item_of(self.elem)]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A structural edit changes element indices; its undo record is the list of text splices it made (a few hundred bytes, not a copy of the
/// document). The scene already holds the result when the command is pushed.
pub(crate) struct TedSpliceCommand {
    pub name: String,
    pub record: Vec<XmlSplice>,
    pub sel_before: Vec<u64>,
    pub sel_after: Vec<u64>,
    pub first: bool,
    pub effect: SpliceEffect,

    /// A tile-wide setting (*Has sea*): doing and undoing it leave the selection as it is (no hint), where an edit of items selects them.
    pub keep_selection: bool,
}

/// What a splice edit did to the elements, which says how little has to follow it.
pub(crate) enum SpliceEffect {
    /// Not known: the index and the scene are built again.
    Structure,

    /// Only attributes of these elements: no element moved in the list. `tree`: the Scene panel's tree shows them (a name).
    Touched { elems: Vec<usize>, tree: bool },

    /// Attributes of these elements that change how they are drawn: their entities are made again.
    Remade(Vec<usize>),

    /// These spans of the list with them in (start, length) were added: removed when `added` is false. `touched` follow (shift.rs).
    Shift { spans: Vec<(usize, usize)>, added: bool, touched: Vec<usize> },

    /// Elements moved in the list by these steps (shift.rs), done: a move to a layer, a group made or taken apart, an area painted.
    /// `touched` (in the list after) follow what came or went below them.
    Renumber { steps: Vec<Step>, touched: Vec<usize> },

    /// Which elements are shown or selectable may have changed (flags, export types): as a layer's eye.
    Shown,
}

impl TedSpliceCommand {
    fn changed(&self, t: &mut Tile, forward: bool) {
        match &self.effect {
            SpliceEffect::Touched { elems, tree } => {
                for &e in elems {
                    if !t.is_instance(e) {
                        continue;
                    }

                    t.index_edited(e);
                    t.index_attr_edited(e);
                }

                t.structure_version += u64::from(*tree);
                return;
            }

            SpliceEffect::Remade(elems) => t.note_remade(elems),
            SpliceEffect::Shift { spans, added, touched } => {
                // The index follows the elements that came or went (built again only when it cannot).
                let mut shift = ElementShift { spans: spans.clone(), came: *added == forward, touched: touched.clone(), patched: None };
                let patched = t.patch_index(&mut shift);
                t.changes.push(ViewChange::Shift(shift));
                if patched {
                    t.structure_version += 1;
                    return;
                }
            }
            SpliceEffect::Renumber { steps, touched } => {
                // The index follows (built again only when it cannot). Undone, the touched elements take their numbers from before.
                let mut r = if forward {
                    Renumbering { steps: steps.clone(), touched: touched.clone(), patched: None }
                } else {
                    let done =
                        Renumbering { steps: steps.clone(), touched: vec![], patched: None }.apply(t.tscene().doc().elements().len());
                    let back = |n: usize| done.as_ref().and_then(|d| d.to.iter().position(|&to| to == Some(n)));
                    Renumbering {
                        steps: Renumbering::inverse(steps),
                        touched: touched.iter().filter_map(|&n| back(n)).collect(),
                        patched: None,
                    }
                };

                let patched = t.patch_index_renumbered(&mut r);
                t.changes.push(ViewChange::Renumber(r));
                if patched {
                    t.structure_version += 1;
                    return;
                }
            }
            SpliceEffect::Shown => t.changes.push(ViewChange::Shown),
            SpliceEffect::Structure => t.piece_props.clear(),
        }

        t.idx.valid = false;
        t.structure_version += 1;
    }
}

impl Command<Tile> for TedSpliceCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        if self.first {
            self.first = false;
        } else {
            let _ = t.project.scene.apply(&self.record);
        }

        self.changed(t, true);
        if !self.keep_selection {
            t.hint = Some(self.sel_after.clone());
        }
    }

    fn revert(&mut self, t: &mut Tile) {
        wce_foundation::wce_prof!("tile.splice_revert");
        let _ = t.project.scene.unapply(&self.record);
        self.changed(t, false);
        if !self.keep_selection {
            t.hint = Some(self.sel_before.clone());
        }
    }

    fn dirty_items(&self) -> Vec<u64> {
        match &self.effect {
            SpliceEffect::Structure => vec![],
            SpliceEffect::Touched { elems, .. } => elems.iter().map(|&e| item_of(e)).collect(),
            SpliceEffect::Remade(_) | SpliceEffect::Shift { .. } | SpliceEffect::Renumber { .. } | SpliceEffect::Shown => {
                vec![SHIFTED_ITEM]
            }
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One property of the Property Editor: the attribute texts of one element (the property and its twin) are replaced, undo puts the old bytes
/// back. The steps of one drag of a slider merge.
#[derive(Clone)]
pub(crate) struct TedAttrCommand {
    pub name: String,
    pub elem: usize,

    /// (attribute, text before, text after)
    pub steps: Vec<(String, String, String)>,
    pub gesture: u64,

    /// The edit changes what is drawn from the element index (a building's key): the index and the models are rebuilt.
    pub rebuild: bool,
}

impl TedAttrCommand {
    fn put(&self, t: &mut Tile, after: bool) {
        for (attr, old, new) in &self.steps {
            let text = if after { new } else { old };
            t.project.scene.set_attr(self.elem, attr, text);
            t.sync_pieces(self.elem, attr, text);
        }

        if self.rebuild {
            t.note_remade(&[self.elem]);
            t.idx.valid = false;
            t.structure_version += 1;
        } else if self.steps.iter().any(|s| s.0 == "position" || s.0 == wce_tile::project_files::GROUND_OFFSET_ATTR) {
            t.index_edited(self.elem);
        } else {
            t.index_attr_edited(self.elem);
        }
    }
}

impl Command<Tile> for TedAttrCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        self.put(t, true);
    }

    fn revert(&mut self, t: &mut Tile) {
        self.put(t, false);
    }

    fn merge_key(&self) -> u64 {
        if self.gesture != 0 { self.gesture ^ ((self.elem as u64) << 20) } else { 0 }
    }

    fn merge_from(&mut self, next: &dyn Command<Tile>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>().filter(|n| n.elem == self.elem && n.steps.len() == self.steps.len()) else {
            return false;
        };
        if n.steps.iter().zip(&self.steps).any(|(a, b)| a.0 != b.0) {
            return false;
        }

        for (mine, theirs) in self.steps.iter_mut().zip(&n.steps) {
            mine.2.clone_from(&theirs.2);
        }

        true
    }

    fn dirty_items(&self) -> Vec<u64> {
        if self.rebuild { vec![SHIFTED_ITEM] } else { vec![item_of(self.elem)] }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One property of several elements at once (the Inspector with several items selected): each element's [`TedAttrCommand`] in one undo
/// entry. The steps of one drag merge.
pub(crate) struct TedAttrsCommand {
    pub name: String,
    pub edits: Vec<TedAttrCommand>,
    pub gesture: u64,
}

impl Command<Tile> for TedAttrsCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        for e in &self.edits {
            e.put(t, true);
        }
    }

    fn revert(&mut self, t: &mut Tile) {
        for e in self.edits.iter().rev() {
            e.put(t, false);
        }
    }

    fn merge_key(&self) -> u64 {
        self.gesture
    }

    fn merge_from(&mut self, next: &dyn Command<Tile>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>() else { return false };

        // A step of a drag may leave out an item whose value did not change this time (at the end of its range), or bring in a new one.
        let same_attrs = |a: &TedAttrCommand, b: &TedAttrCommand| {
            a.steps.len() == b.steps.len() && a.steps.iter().zip(&b.steps).all(|(x, y)| x.0 == y.0)
        };
        if n.edits.iter().any(|t| self.edits.iter().any(|m| m.elem == t.elem && !same_attrs(m, t))) {
            return false;
        }

        for theirs in &n.edits {
            match self.edits.iter_mut().find(|m| m.elem == theirs.elem) {
                Some(mine) => {
                    for (m, t) in mine.steps.iter_mut().zip(&theirs.steps) {
                        m.2.clone_from(&t.2);
                    }
                }

                None => self.edits.push(theirs.clone()),
            }
        }

        true
    }

    fn dirty_items(&self) -> Vec<u64> {
        if self.edits.iter().any(|e| e.rebuild) { vec![SHIFTED_ITEM] } else { self.edits.iter().map(|e| item_of(e.elem)).collect() }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The eye / cursor of one or more layers or instances: the flags text is replaced, so undo restores the original bytes. Visibility changes what
/// is drawn below the element: the scene follows the difference (shift.rs).
pub(crate) struct TedFlagCommand {
    pub name: String,
    pub elems: Vec<usize>,
    pub old: Vec<Option<String>>,
    pub new: Vec<Option<String>>,
}

impl TedFlagCommand {
    fn put(elems: &[usize], v: &[Option<String>], t: &mut Tile) {
        for (&e, value) in elems.iter().zip(v) {
            if let Some(value) = value {
                t.project.scene.set_attr(e, "flags", value);
            }
        }

        t.changes.push(ViewChange::Shown);
        t.idx.valid = false;
        t.structure_version += 1;
    }
}

impl Command<Tile> for TedFlagCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        Self::put(&self.elems, &self.new, t);
    }

    fn revert(&mut self, t: &mut Tile) {
        Self::put(&self.elems, &self.old, t);
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![SHIFTED_ITEM]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One instance of a placement edit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlacementItem {
    pub elem: usize,
    pub mode_old: Option<String>,
    pub mode_new: Option<String>,
    pub pos_old: Option<Double3>,
    pub pos_new: Option<Double3>,
    pub idx_old: u8,
    pub idx_new: u8,

    /// Undo puts these bytes back.
    pub pos_old_text: Option<String>,
}

/// Placement edits of several instances at once: surface_mode and the local position of each (a landscape instance is snapped to the terrain
/// when it becomes one). Undo puts the old attribute texts back.
pub(crate) struct TedPlacementCommand {
    pub name: String,
    pub items: Vec<PlacementItem>,
}

impl TedPlacementCommand {
    fn put(&self, t: &mut Tile, forward: bool) {
        for i in &self.items {
            let (mode, pos) = if forward { (&i.mode_new, i.pos_new) } else { (&i.mode_old, i.pos_old) };
            if let Some(mode) = mode {
                t.project.scene.set_attr(i.elem, "surface_mode", mode);
            }

            match (pos, &i.pos_old_text) {
                (Some(_), Some(text)) if !forward => t.project.scene.set_attr(i.elem, "position", text),
                (Some(pos), _) => t.project.scene.set_position(i.elem, pos),
                _ => {}
            }

            if t.idx.valid && i.elem < t.idx.mode.len() {
                t.idx.mode[i.elem] = if forward { i.idx_new } else { i.idx_old };
            }

            if pos.is_some() {
                t.index_edited(i.elem);
            }
        }
    }
}

impl Command<Tile> for TedPlacementCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        self.put(t, true);
    }

    fn revert(&mut self, t: &mut Tile) {
        self.put(t, false);
    }

    fn dirty_items(&self) -> Vec<u64> {
        self.items.iter().map(|i| item_of(i.elem)).collect()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One brush step; the steps of a stroke merge into one entry. The first step runs when pushed; undo and redo use the height field's own
/// records (`HeightField::end_edit` stores them, so a stroke is closed before it can be undone). The landscape instances under the brush move
/// with the terrain: the command keeps their local positions before the stroke and after its last step.
///
/// A stroke that changed no sample leaves no record in its field (Flatten on flat ground, a channel painted where it is full): the entry
/// then must not take back or put again the field's record, which is another stroke's. `before_top` is the field's last record before the
/// stroke; whether the stroke left one of its own is known once the stroke is closed, at the first undo (`recorded`).
pub(crate) struct BrushStepCommand {
    pub kind: BrushKind,
    pub x: f32,
    pub z: f32,
    pub settings: BrushSettings,
    pub dt: f32,
    pub stroke: u64,
    pub first: bool,
    pub moved: Vec<Follow>,
    pub where_: HashMap<usize, usize>,
    pub before_top: u64,
    pub recorded: Option<bool>,
}

/// The serial of the last record of the field a brush edits (`top_id`), 0 with none.
fn field_top(t: &Tile, kind: BrushKind) -> u64 {
    match kind {
        BrushKind::Paint(_) => t.project.blend.as_ref().map_or(0, wce_tile::blend_field::BlendField::top_id),
        BrushKind::Ground(_) => t.project.ground.as_ref().map_or(0, wce_tile::ground_type_field::GroundTypeField::top_id),
        _ => t.project.height.as_ref().map_or(0, wce_tile::height_field::HeightField::top_id),
    }
}

impl Command<Tile> for BrushStepCommand {
    fn name(&self) -> String {
        let n = match self.kind {
            BrushKind::Raise => "Raise",
            BrushKind::Lower => "Lower",
            BrushKind::Smooth => "Smooth",
            BrushKind::Flatten => "Flatten",
            BrushKind::Level => "Level",
            BrushKind::Noise => "Noise",
            BrushKind::Stamp => "Stamp",
            BrushKind::Terrace => "Terrace",
            BrushKind::Pinch => "Pinch",
            BrushKind::Paint(_) => return "Paint ground".to_owned(),
            BrushKind::Ground(_) => return "Paint ground types".to_owned(),
        };

        format!("Terrain {n}")
    }

    fn apply(&mut self, t: &mut Tile) {
        if self.first {
            self.first = false;
            self.before_top = field_top(t, self.kind);
            t.apply_brush_following(self.kind, self.x, self.z, &self.settings, self.dt, &mut self.moved);
        } else {
            t.end_stroke_edit();
            match self.kind {
                _ if self.recorded != Some(true) => {}
                BrushKind::Paint(_) => {
                    if let Some(b) = &mut t.project.blend {
                        b.redo();
                    }
                }

                BrushKind::Ground(_) => {
                    if let Some(g) = &mut t.project.ground {
                        g.redo();
                    }
                }

                _ => {
                    if let Some(h) = &mut t.project.height {
                        h.redo();
                    }
                }
            }

            t.put_positions(&self.moved, true);
        }
    }

    fn revert(&mut self, t: &mut Tile) {
        t.end_stroke_edit();
        let recorded = *self.recorded.get_or_insert_with(|| field_top(t, self.kind) != self.before_top);
        match self.kind {
            _ if !recorded => {}
            BrushKind::Paint(_) => {
                if let Some(b) = &mut t.project.blend {
                    b.undo();
                }
            }

            BrushKind::Ground(_) => {
                if let Some(g) = &mut t.project.ground {
                    g.undo();
                }
            }

            _ => {
                if let Some(h) = &mut t.project.height {
                    h.undo();
                }
            }
        }

        t.put_positions(&self.moved, false);
    }

    fn merge_key(&self) -> u64 {
        self.stroke
    }

    fn merge_from(&mut self, next: &dyn Command<Tile>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>() else { return false };
        if self.where_.len() != self.moved.len() {
            for (i, f) in self.moved.iter().enumerate() {
                self.where_.insert(f.elem, i);
            }
        }

        for f in &n.moved {
            match self.where_.get(&f.elem) {
                Some(&i) => self.moved[i].after = f.after,
                None => {
                    self.where_.insert(f.elem, self.moved.len());
                    self.moved.push(f.clone());
                }
            }
        }

        true
    }

    fn dirty_items(&self) -> Vec<u64> {
        std::iter::once(TERRAIN).chain(self.moved.iter().flat_map(|f| f.items.iter().copied())).collect()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One of the entry's four texture groups (the blend map's groups) set to another of the game's; the ground's material is made again.
pub(crate) struct TextureGroupCommand {
    pub slot: usize,
    pub before: String,
    pub after: String,
}

impl TextureGroupCommand {
    fn put(&self, t: &mut Tile, name: &str) {
        if let Some(entry) = t.project.entry.as_mut() {
            entry.set_texture_group(self.slot, name);
        }

        t.material_base = None;
        t.skin = None;
    }
}

impl Command<Tile> for TextureGroupCommand {
    fn name(&self) -> String {
        format!("Texture group {}: {}", wce_formats::tile_entry::TileEntry::TEXTURE_GROUP_SLOTS[self.slot], self.after)
    }

    fn apply(&mut self, t: &mut Tile) {
        self.put(t, &self.after.clone());
    }

    fn revert(&mut self, t: &mut Tile) {
        self.put(t, &self.before.clone());
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![TERRAIN]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// An edit of an attribute of the tile's database entry (Tile properties): of its `<TILE>` element, or of its variation (`variation`).
pub(crate) struct EntryAttrCommand {
    pub variation: Option<usize>,
    pub attr: String,

    /// `None`: the entry did not have the attribute; undo takes it away again (an empty value would stay in the file).
    pub before: Option<String>,
    pub after: String,
    pub gesture: u64,

    /// The tile's normal strength before the first apply (`normal_strength` only): what undo puts back when the attribute was not there.
    pub strength_before: Option<f64>,
}

impl EntryAttrCommand {
    fn put(&mut self, t: &mut Tile, value: Option<&str>) {
        if let Some(entry) = t.project.entry.as_mut() {
            match (self.variation, value) {
                (Some(v), Some(value)) => entry.set_variation_attr(v, &self.attr, value),
                (None, Some(value)) => entry.set_tile_attr(&self.attr, value),
                (Some(v), None) => entry.remove_added_variation_attr(v, &self.attr),
                (None, None) => entry.remove_added_tile_attr(&self.attr),
            };
        }

        if self.attr == "normal_strength" {
            let before = *self.strength_before.get_or_insert(t.project.info.normal_strength);
            t.project.info.normal_strength = value.and_then(|v| v.trim().parse().ok()).unwrap_or(before);
            t.material_base = None;
            t.skin = None;
        }

        t.links_dirty = true;
    }
}

impl Command<Tile> for EntryAttrCommand {
    fn name(&self) -> String {
        format!("Tile property {}: {}", self.attr, self.after)
    }

    fn apply(&mut self, t: &mut Tile) {
        let after = self.after.clone();
        self.put(t, Some(&after));
    }

    fn revert(&mut self, t: &mut Tile) {
        let before = self.before.clone();
        self.put(t, before.as_deref());
    }

    fn merge_key(&self) -> u64 {
        if self.gesture != 0 { self.gesture ^ 0x5052_4f50_0000_0000 } else { 0 }
    }

    fn merge_from(&mut self, next: &dyn Command<Tile>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>().filter(|n| n.attr == self.attr && n.variation == self.variation) else {
            return false;
        };
        self.after = n.after.clone();
        true
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![TERRAIN]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// An edit of the tile's links (its database entry's `TILE_LINK_TARGETS` and `TILE_LINKS`): both lists before and after.
pub(crate) struct LinksCommand {
    pub name: String,
    pub before: (Vec<TileLinkTarget>, Vec<TileLink>),
    pub after: (Vec<TileLinkTarget>, Vec<TileLink>),

    /// The steps of one field's edit (typing a number) merge.
    pub gesture: u64,
}

impl LinksCommand {
    fn put(t: &mut Tile, v: &(Vec<TileLinkTarget>, Vec<TileLink>)) {
        if let Some(entry) = t.project.entry.as_mut()
            && let Err(err) = entry.set_links(&v.0, &v.1)
        {
            wce_foundation::log::warn(format!("tile links: {err}"));
        }

        t.links_dirty = true;
    }
}

impl Command<Tile> for LinksCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        Self::put(t, &self.after);
    }

    fn merge_key(&self) -> u64 {
        if self.gesture != 0 { self.gesture ^ 0x4c49_4e4b_0000_0000 } else { 0 }
    }

    fn merge_from(&mut self, next: &dyn Command<Tile>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>() else { return false };
        self.after = n.after.clone();
        true
    }

    fn revert(&mut self, t: &mut Tile) {
        Self::put(t, &self.before);
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![TERRAIN]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A whole-map edit of the ground type map (the water ground types painted from the depth): undo and redo use the field's own records,
/// as the brush strokes do; the edit is made before the command is pushed.
pub(crate) struct GroundFillCommand {
    pub name: String,
    pub first: bool,
}

impl Command<Tile> for GroundFillCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        if std::mem::take(&mut self.first) {
            return;
        }

        if let Some(g) = &mut t.project.ground {
            g.redo();
        }
    }

    fn revert(&mut self, t: &mut Tile) {
        if let Some(g) = &mut t.project.ground {
            g.undo();
        }
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![TERRAIN]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A whole-map edit of the blend map (the whole tile painted): undo and redo use the field's own records, as the brush strokes do; the edit
/// is made before the command is pushed.
pub(crate) struct BlendFillCommand {
    pub name: String,
    pub first: bool,
}

impl Command<Tile> for BlendFillCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        if std::mem::take(&mut self.first) {
            return;
        }

        t.end_stroke_edit();
        if let Some(b) = &mut t.project.blend {
            b.redo();
        }
    }

    fn revert(&mut self, t: &mut Tile) {
        t.end_stroke_edit();
        if let Some(b) = &mut t.project.blend {
            b.undo();
        }
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![TERRAIN]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A whole-map edit of the heights (a height map imported): undo and redo use the height field's records; the landscape instances moved
/// with the ground go back and forth with them. The edit is made before the command is pushed.
pub(crate) struct HeightFillCommand {
    pub name: String,
    pub first: bool,
    pub moved: Vec<Follow>,
}

impl Command<Tile> for HeightFillCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, t: &mut Tile) {
        if std::mem::take(&mut self.first) {
            return;
        }

        t.end_stroke_edit();
        if let Some(h) = &mut t.project.height {
            h.redo();
        }

        t.put_positions(&self.moved, true);
    }

    fn revert(&mut self, t: &mut Tile) {
        t.end_stroke_edit();
        if let Some(h) = &mut t.project.height {
            h.undo();
        }

        t.put_positions(&self.moved, false);
    }

    fn dirty_items(&self) -> Vec<u64> {
        std::iter::once(TERRAIN).chain(self.moved.iter().flat_map(|f| f.items.iter().copied())).collect()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
