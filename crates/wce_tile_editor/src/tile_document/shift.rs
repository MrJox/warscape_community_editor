//! An edit that adds or removes elements renumbers the ones after them, and all that is kept by element with them; one that changes what a
//! part of the tile shows has that part's entities come and go. Publishing the tile again took half a second on a big one for one building:
//! the scene is told what changed instead, and only what came is built.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::Hash;

use wce_scene::render_scene::{EntityId, LayerId, RenderScene};

use super::{INSTANCE_BIT, Tile, elem_of, item_of};

/// The item a command says it touched when what it did is in `Tile::changes`.
pub(crate) const SHIFTED_ITEM: u64 = u64::MAX;

/// Sorted and joined spans (start, length).
pub(crate) fn merged_spans(mut spans: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    spans.sort_unstable();
    let mut out: Vec<(usize, usize)> = vec![];
    for (at, n) in spans {
        match out.last_mut() {
            Some(last) if last.0 + last.1 == at => last.1 += n,
            _ => out.push((at, n)),
        }
    }

    out
}

/// Elements that came or went: `spans` (start, length; sorted) in the numbers of the list with them in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ElementShift {
    pub spans: Vec<(usize, usize)>,
    pub came: bool,

    /// Elements before the spans that follow them too (the polygon of a point).
    pub touched: Vec<usize>,

    /// The index already follows (`Tile::patch_index`): how many types it had before, and the types of the elements that went.
    pub patched: Option<(usize, Vec<u16>)>,
}

/// What the scene has still to follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ViewChange {
    Shift(ElementShift),

    /// These elements are drawn differently (a building's key): their entities are made again.
    Remade(Vec<usize>),

    /// Which elements are shown or selectable may have changed (the index still says how it was).
    Shown,
}

/// The old numbers to the new ones.
pub(crate) struct ElementMap {
    to: Vec<Option<usize>>,

    /// The elements that came, in the new numbers.
    came: Vec<usize>,
}

impl ElementShift {
    /// The map of a list of `old_len` elements.
    pub(crate) fn map(&self, old_len: usize) -> ElementMap {
        let moved = self.spans.iter().map(|s| s.1).sum::<usize>();
        let full = if self.came { old_len + moved } else { old_len };
        let inside = |e: usize| {
            let i = self.spans.partition_point(|s| s.0 <= e);
            i != 0 && e < self.spans[i - 1].0 + self.spans[i - 1].1
        };

        if self.came {
            ElementMap { to: (0..full).filter(|&e| !inside(e)).map(Some).collect(), came: (0..full).filter(|&e| inside(e)).collect() }
        } else {
            let mut to = vec![None; full];
            for (new, old) in (0..full).filter(|&e| !inside(e)).enumerate() {
                to[old] = Some(new);
            }

            ElementMap { to, came: vec![] }
        }
    }
}

impl ElementMap {
    /// A map of these new numbers (by old number; `None`: it went or is made again), none coming.
    #[cfg(test)]
    pub(crate) fn from_targets(to: Vec<Option<usize>>) -> Self {
        Self { to, came: vec![] }
    }

    /// No element takes another number; `went` go, `came` come (the same number can do both: it is made again).
    fn same_numbers(len: usize, went: &[usize], came: Vec<usize>) -> Self {
        let mut to = (0..len).map(Some).collect::<Vec<_>>();
        for &e in went {
            to[e] = None;
        }

        Self { to, came }
    }

    /// The types (from `types`, by old number) of the elements that went.
    pub(crate) fn went(&self, types: &[u16]) -> Vec<u16> {
        (0..self.to.len()).filter(|&e| self.to[e].is_none()).filter_map(|e| types.get(e).copied()).collect()
    }

    /// The new number of an element, `None` when it went.
    pub(crate) fn map(&self, e: usize) -> Option<usize> {
        self.to.get(e).copied().flatten()
    }

    pub(crate) fn keys<V>(&self, kept: &mut HashMap<usize, V>) {
        *kept = std::mem::take(kept).into_iter().filter_map(|(k, v)| Some((self.map(k)?, v))).collect();
    }

    pub(crate) fn set(&self, kept: &mut HashSet<usize>) {
        *kept = kept.iter().filter_map(|&e| self.map(e)).collect();
    }

    pub(crate) fn sorted(&self, kept: &mut BTreeSet<usize>) {
        *kept = kept.iter().filter_map(|&e| self.map(e)).collect();
    }

    fn second<K: Eq + Hash, V>(&self, kept: &mut HashMap<(usize, K), V>) {
        *kept = std::mem::take(kept).into_iter().filter_map(|((e, k), v)| Some(((self.map(e)?, k), v))).collect();
    }
}

impl Tile {
    /// These elements are to be made again: with what is waiting (several items of one edit), one change.
    pub(crate) fn note_remade(&mut self, elems: &[usize]) {
        match self.changes.last_mut() {
            Some(ViewChange::Remade(list)) => list.extend_from_slice(elems),
            _ => self.changes.push(ViewChange::Remade(elems.to_vec())),
        }
    }

    /// All that is kept by element takes the new numbers. `same_elements`: they are all still there (what went is only hidden), so what
    /// was set on them stays.
    fn renumber(&mut self, scene: &mut RenderScene, layer: LayerId, map: &ElementMap, new_len: usize, same_elements: bool) {
        scene.renumber_sources(layer, |item| match elem_of(item) {
            Some(e) => map.map(e).map(item_of),
            None => Some(item),
        });

        let (mut first, mut count) = (vec![0; new_len], vec![0; new_len]);
        for e in 0..self.first_entity.len() {
            if let Some(n) = map.map(e) {
                (first[n], count[n]) = (self.first_entity[e], self.entity_count[e]);
            }
        }

        (self.first_entity, self.entity_count) = (first, count);
        map.keys(&mut self.outline_entity);
        if !same_elements {
            map.second(&mut self.piece_props);
            map.second(&mut self.drafts);
            self.stage_snapped =
                std::mem::take(&mut self.stage_snapped).into_iter().filter_map(|(e, a, b)| Some((map.map(e)?, a, b))).collect();
            self.piece_pending = self.piece_pending.iter().filter_map(|&(e, k)| Some((map.map(e)?, k))).collect();
        }

        map.keys(self.siege_buildings.get_mut());
        self.covers_shifted(map);
        self.columns_shifted(map);
        self.tech_shifted(map);
        self.walls_shifted(map);
        self.generated_shifted(map);
        // The biome areas' and the shores' contents: their entities are by their region (dropped when it is made again).
        self.biome_parts.shifted(map);
        self.shore_parts.shifted(map);
        self.fire_shifted(map);
    }

    /// What the index said was shown against what it says now: the elements that went and came, and the ones to lock or unlock.
    fn shown_map(&self, state: &[u8]) -> (ElementMap, Vec<usize>) {
        let (mut went, mut came, mut locks) = (vec![], vec![], vec![]);
        for e in (0..state.len()).filter(|&e| self.idx.kind[e] & INSTANCE_BIT != 0) {
            let (before, now) = (state[e], self.idx.state[e]);
            match (before & 1 != 0, now & 1 != 0) {
                (true, false) => went.push(e),
                (false, true) => came.push(e),
                (true, true) if before != now => locks.push(e),
                _ => {}
            }
        }

        (ElementMap::same_numbers(state.len(), &went, came), locks)
    }

    /// The scene follows the one change waiting (`Tile::changes`): the entities of what stays stay, what went goes, what came is added.
    pub(crate) fn publish_change(&mut self, scene: &mut RenderScene, layer: LayerId) {
        wce_foundation::wce_prof!("tile.publish_change");
        let new_len = self.tscene().doc().elements().len();
        let old_len = self.first_entity.len();
        let fits = match self.changes.first() {
            Some(ViewChange::Shift(s)) => {
                let moved = s.spans.iter().map(|s| s.1).sum::<usize>();
                if s.came { old_len + moved == new_len } else { old_len == new_len + moved }
            }

            Some(_) => old_len == new_len,
            None => false,
        };

        // The index as it was before the change, or already after it.
        let patched = match self.changes.first() {
            Some(ViewChange::Shift(s)) => s.patched.clone(),
            _ => None,
        };

        let indexed = if patched.is_some() { new_len } else { old_len };
        if !fits || self.pieces_collapsing() || self.idx.type_.len() != indexed {
            self.rebuild_items(true);
            self.publish_items(scene, layer, true);
            return;
        }

        let change = self.changes.remove(0);
        self.changes.clear();

        // How it was, and how it is now. A patched index only added types after those it had.
        let names = self.idx.type_names[..patched.as_ref().map_or(self.idx.type_names.len(), |p| p.0)].to_vec();
        let (types, state) = (self.idx.type_.clone(), self.idx.state.clone());
        let dirty = std::mem::take(&mut self.dirty_type);

        // A shift's elements are in the index already (`Tile::patch_index`), or it is built again (not valid).
        self.rebuild_tables(!matches!(change, ViewChange::Shift(_)));

        let (map, locks) = match &change {
            ViewChange::Shift(s) => (s.map(old_len), vec![]),
            ViewChange::Remade(list) => (ElementMap::same_numbers(old_len, list, list.clone()), vec![]),
            ViewChange::Shown => self.shown_map(&state),
        };

        self.renumber(scene, layer, &map, new_len, change == ViewChange::Shown);

        // The type numbers, which the marker overlays are kept by: a type that came (the first of it placed) or went (its last one
        // deleted) numbers the others again.
        let retyped = self.idx.type_names != names;
        let new_type = |t: usize| if retyped { self.idx.type_names.iter().position(|n| *n == names[t]) } else { Some(t) };
        let new_types = (0..names.len()).map(new_type).collect::<Vec<_>>();
        if retyped {
            if dirty.len() != names.len() || self.batch_entity.len() > names.len() {
                self.columns_changed();
                self.tech.dirty = true;
                self.markers_dirty = true;
                self.polygons_dirty = true;
                self.publish_items(scene, layer, true);
                return;
            }

            let mut batches = vec![0; self.idx.type_names.len()];
            for (t, &id) in self.batch_entity.iter().enumerate() {
                match new_types[t] {
                    Some(n) => batches[n] = id,
                    None if id != 0 => {
                        scene.remove(id);
                    }

                    None => {}
                }
            }

            // Those of the types that came are added by the next update_view, with the markers drawn again. Nothing else is kept by
            // type number.
            self.batch_entity = batches;
            self.markers_dirty = true;
        } else {
            self.dirty_type = dirty;
        }

        self.edits_seen = self.edits_seen.wrapping_add(1);
        self.last_highlight = None;
        self.last_mask = None;
        self.meshed_for = (vec![], u64::MAX);
        self.links_dirty = true;

        let building = names.iter().position(|t| t == "BUILDING_INSTANCE");
        let river = names.iter().position(|t| t == "SplineRiverInstance");
        let hide_buildings = self.display.hidden_types.contains("BUILDING_INSTANCE");
        let mut buildings = false;
        let went_types = match &patched {
            Some((_, went)) => went.iter().map(|&t| t as usize).collect::<BTreeSet<_>>(),
            None => (0..old_len).filter(|&e| map.map(e).is_none()).map(|e| types[e] as usize).collect(),
        };
        for t in went_types {
            if let Some(n) = new_types[t] {
                self.dirty_type[n] = 1;
            }

            self.water_dirty |= Some(t) == river;
            if Some(t) == building {
                buildings = true;
                self.columns.dirty = true;
                self.tech.dirty = true;
            }
        }

        // What came is numbered as the types are now.
        let building = self.idx.type_names.iter().position(|t| t == "BUILDING_INSTANCE");
        let river = self.idx.type_names.iter().position(|t| t == "SplineRiverInstance");
        for &e in &map.came {
            if !self.is_instance(e) {
                continue;
            }

            self.add_item_entities(scene, layer, e);
            let t = self.idx.type_[e] as usize;
            if self.markers.slot[e].is_some() {
                self.dirty_type[t] = 1;
            }

            self.water_dirty |= Some(t) == river;
            if self.is_wall(e) {
                self.wall_changed(e);
            }

            if Some(t) == building {
                buildings = true;
                self.building_moved(e);
                self.columns_element_changed(e);
                self.tech_element_changed(e);
                if hide_buildings {
                    let first = self.first_entity[e];
                    for id in first..first + EntityId::from(self.entity_count[e]) {
                        if let Some(en) = scene.find_mut(id) {
                            en.visible = false;
                        }
                    }
                }
            }
        }

        for e in locks {
            let (first, locked) = (self.first_entity[e], !self.selectable(e));
            for id in (0..EntityId::from(self.entity_count[e])).filter(|_| first != 0).map(|k| first + k) {
                if let Some(en) = scene.find_mut(id) {
                    en.locked = locked;
                }
            }
        }

        if let ViewChange::Shift(s) = &change {
            for &e in &s.touched {
                self.refresh_item(scene, e);
            }
        }

        // A building is what a wall's end is attached to.
        self.polygons_dirty |= buildings && self.has_walls();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_follow() {
        let came = ElementShift { spans: vec![(2, 2), (6, 1)], came: true, touched: vec![], patched: None }.map(5);
        assert_eq!((0..5).map(|e| came.map(e)).collect::<Vec<_>>(), [Some(0), Some(1), Some(4), Some(5), Some(7)]);
        assert_eq!(came.came, [2, 3, 6]);

        let went = ElementShift { spans: vec![(2, 2), (6, 1)], came: false, touched: vec![], patched: None }.map(8);
        assert_eq!((0..8).map(|e| went.map(e)).collect::<Vec<_>>(), [Some(0), Some(1), None, None, Some(2), Some(3), None, Some(4)]);
    }

    #[test]
    fn spans_join() {
        assert_eq!(merged_spans(vec![(5, 1), (2, 3), (9, 2)]), [(2, 4), (9, 2)]);
    }

    #[test]
    fn an_element_made_again_keeps_its_number() {
        let map = ElementMap::same_numbers(4, &[1], vec![1]);
        assert_eq!((0..4).map(|e| map.map(e)).collect::<Vec<_>>(), [Some(0), None, Some(2), Some(3)]);
        assert_eq!(map.came, [1]);
    }
}
