//! Generated contents (docs/plans/shore_biomes.md, step 4): what the editor lays off its thread over regions of the tile (the biome
//! areas, the waters' shores), one part a region. Each part keeps the signature of what it was made from (the region's own inputs only),
//! so an edit remakes the parts it reaches and the others keep their items and their entities. A change is made once it stayed so for a
//! look (not at every frame of a drag), or at once when asked to wait (an export).

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use wce_foundation::math::{Float3, Float4x4};
use wce_scene::render_scene::{EntityId, RenderScene, SourceRef};

use super::Tile;
use super::biomes::BiomeItem;
use super::jobs::{Job, Poll};

/// The parts being made: what they are made into, the signature of the whole, and the regions (element, signature) it is for, in order.
struct PartsJob {
    job: Job<Vec<(u64, Vec<BiomeItem>)>>,
    signature: u64,
    order: Vec<(usize, u64)>,
}

/// An item in the scene: its entities (added in a row) and the tilt it stands at.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ShownItem {
    pub(super) ids: Range<EntityId>,
    pub(super) tilt: Float4x4,
}

/// An item no part has any more, still in the scene: what is the same in a part made since takes its entities over.
struct GoneItem {
    key: u64,
    place: Place,
    shown: ShownItem,
}

/// Where an item stands, from above.
type Place = [u64; 2];

/// One region's contents: the signature of what they were made from, its element, its items and them in the scene (one each, or none
/// before they are shown).
pub(crate) struct Part {
    pub(crate) signature: u64,
    pub(crate) elem: usize,
    pub(crate) items: Vec<BiomeItem>,
    entities: Vec<ShownItem>,
    shown: bool,
    /// Just made, never shown: what is new in it was placed by an edit.
    fresh: bool,
}

impl Part {
    /// Its items' entities, to be taken over or out of the scene.
    fn leave(&mut self, gone: &mut Vec<GoneItem>) {
        gone.extend(self.items.iter().zip(self.entities.drain(..)).map(|(i, shown)| GoneItem { key: i.key, place: i.place(), shown }));
    }

    /// Its entities become `source`'s.
    fn give_to(&self, scene: &mut RenderScene, source: SourceRef) {
        for id in self.entities.iter().flat_map(|e| e.ids.clone()) {
            if let Some(en) = scene.find_mut(id) {
                en.source = source;
            }
        }
    }
}

/// The parts of one kind of region (`what`, for the log), as made: the parts, the entities of parts gone (to take out of the scene), the
/// job under way, the signature of what was made and of what was last looked at.
#[derive(Default)]
pub(crate) struct Parts {
    what: &'static str,
    parts: Vec<Part>,
    gone: Vec<GoneItem>,
    job: Option<PartsJob>,
    made: u64,
    seen: u64,

    /// A stroke is being painted: what changed is made at once, not when it stayed so for a look.
    pub(crate) live: bool,
}

/// The element a sea coast's part stands for (it has none: docs/plans/shore_biomes.md, step 7). Its items' entities are the terrain's
/// (a click on one selects nothing of the tile's), and renumbering the elements leaves it.
pub(crate) const COAST_ELEM: usize = usize::MAX;

/// The element a new biome area being painted stands for until the stroke ends (`biome_paint.rs`), as [`COAST_ELEM`].
pub(crate) const LIVE_ELEM: usize = usize::MAX - 1;

/// What a job's closure is given: the regions to make (element, signature), those whose parts are not kept.
pub(crate) type Missing = Vec<(usize, u64)>;

impl Parts {
    pub(crate) fn new(what: &'static str) -> Self {
        Self { what, ..Self::default() }
    }

    /// The regions now (`order`: element and signature, in order): the parts kept, the others made by the job `start` spawns (for the
    /// missing ones), once the change stayed so for a look; `wait`: now, waiting. Whether the parts are those of `order` now.
    pub(crate) fn refresh(
        &mut self,
        order: Vec<(usize, u64)>,
        wait: bool,
        start: impl FnOnce(Missing) -> Job<Vec<(u64, Vec<BiomeItem>)>>,
    ) -> bool {
        let signature = Self::signature_of(&order);
        let empty = order.is_empty();
        self.inner_refresh(order, wait, start);
        self.job.is_none() && (if empty { self.parts.is_empty() } else { self.made == signature })
    }

    /// The signature of the regions' order (elements and signatures).
    fn signature_of(order: &[(usize, u64)]) -> u64 {
        let mut signature = 0xcbf2_9ce4_8422_2325u64;
        for &(e, s) in order {
            for v in [e as u64, s] {
                signature = (signature ^ v).wrapping_mul(0x0100_0000_01b3);
            }
        }

        signature
    }

    fn inner_refresh(&mut self, order: Vec<(usize, u64)>, wait: bool, start: impl FnOnce(Missing) -> Job<Vec<(u64, Vec<BiomeItem>)>>) {
        self.take(wait);
        if order.is_empty() {
            for mut p in std::mem::take(&mut self.parts) {
                p.leave(&mut self.gone);
            }

            self.job = None;
            self.made = 0;
            return;
        }

        let signature = Self::signature_of(&order);
        if signature == self.made {
            return;
        }

        if signature != self.seen && !wait && !self.live {
            self.seen = signature;
            return;
        }

        if self.job.as_ref().is_some_and(|j| j.signature == signature) {
            if wait {
                self.take(true);
            }

            return;
        }

        self.seen = signature;
        let missing = order.iter().filter(|(_, s)| !self.parts.iter().any(|p| p.signature == *s)).copied().collect::<Vec<_>>();
        if missing.is_empty() {
            // Only regions gone, or moved in the scene's order: nothing to make.
            self.job = None;
            self.settle(&order, vec![], signature);
            return;
        }

        self.job = Some(PartsJob { job: start(missing), signature, order });
        if wait {
            self.take(true);
        }
    }

    /// The job's parts, if it is done (`wait`: waiting for it).
    pub(crate) fn take(&mut self, wait: bool) {
        let Some(j) = &self.job else { return };
        let made = match if wait { j.job.wait() } else { j.job.poll() } {
            Poll::Running => return,
            Poll::Done(m) => Some(m),
            Poll::Failed => None,
        };

        let j = self.job.take().expect("a job");
        let Some(made) = made else {
            wce_foundation::log::warn(format!("{}: they could not be made", self.what));
            return;
        };

        self.settle(&j.order, made, j.signature);
    }

    /// The parts as `order` has them: each region's kept part when its signature is unchanged (its element renumbered if it moved in the
    /// scene), else the one just `made`; the parts of regions gone leave, their entities with them.
    fn settle(&mut self, order: &[(usize, u64)], mut made: Vec<(u64, Vec<BiomeItem>)>, signature: u64) {
        let mut old = std::mem::take(&mut self.parts);
        let mut parts = Vec::with_capacity(order.len());
        let mut complete = true;
        for &(elem, sig) in order {
            if let Some(i) = old.iter().position(|p| p.signature == sig) {
                let mut p = old.swap_remove(i);
                if p.elem != elem {
                    // Its items name the region (a click on one selects it): its entities take the new number.
                    p.elem = elem;
                    for item in &mut p.items {
                        item.area = elem;
                    }

                    p.shown = false;
                }

                parts.push(p);
            } else if let Some(i) = made.iter().position(|(s, _)| *s == sig) {
                let (_, items) = made.swap_remove(i);
                parts.push(Part { signature: sig, elem, items, entities: vec![], shown: false, fresh: true });
            } else {
                complete = false;
            }
        }

        for mut p in old {
            p.leave(&mut self.gone);
        }

        self.parts = parts;
        // A region neither kept nor made (it should not happen) is made at the next look.
        self.made = if complete { signature } else { 0 };
    }

    /// Before the scene follows a renumbering (`map`): the entities of the parts whose region goes or is made again are `nobody`'s for
    /// now, so that they do not go with the region's (they are its source, so that a click on one selects the region).
    pub(crate) fn hold(&self, scene: &mut RenderScene, map: &super::shift::ElementMap, nobody: SourceRef) {
        for p in self.parts.iter().filter(|p| p.elem < LIVE_ELEM && map.map(p.elem).is_none()) {
            p.give_to(scene, nobody);
        }
    }

    /// The tile's elements took new numbers or were made again (`map`, as the scene's entities followed it: `Tile::renumber`). A part
    /// whose region was made again (or went) gives its entities back to it at the next look (if the region went, the next refresh takes
    /// the part away). A part whose region moved takes its new number, its entities kept (the scene renumbered them).
    pub(crate) fn shifted(&mut self, map: &super::shift::ElementMap) {
        for p in self.parts.iter_mut().filter(|p| p.elem < LIVE_ELEM) {
            match map.map(p.elem) {
                None => p.shown = false,
                Some(n) if n != p.elem => {
                    p.elem = n;
                    for item in &mut p.items {
                        item.area = n;
                    }
                }
                Some(_) => {}
            }
        }
    }

    /// The scene was cleared: every part shown again.
    pub(crate) fn cleared(&mut self) {
        self.gone.clear();
        for p in &mut self.parts {
            p.entities.clear();
            p.shown = false;
        }
    }

    /// The items, in the regions' order.
    pub(crate) fn items(&self) -> impl Iterator<Item = &BiomeItem> {
        self.parts.iter().flat_map(|p| &p.items)
    }

    /// Each part's element and signature.
    pub(crate) fn made(&self) -> Vec<(usize, u64)> {
        self.parts.iter().map(|p| (p.elem, p.signature)).collect()
    }

    /// Whether a job is under way.
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }
}

impl Tile {
    /// The parts in the viewport (locked: they are the regions', not tile.ted's). Only what differs from what is there changes: an item of
    /// a part made again that was there already keeps its entities, so a stroke on a large wood costs what it adds and takes away. What an
    /// edit places where nothing stood pops in. `parts`: the tile's field, taken out for the call.
    pub(super) fn show_parts(&mut self, parts: &mut Parts, scene: &mut RenderScene) {
        let gone = std::mem::take(&mut parts.gone);
        if gone.is_empty() && parts.parts.iter().all(|p| p.shown) {
            return;
        }

        // Where something stood: what comes back there (the ground under it moved, its region's biome changed) is not placed.
        let placed = self.history_version != 0 || self.biome_live.is_some();
        let stood = if placed { gone.iter().map(|g| g.place).collect::<HashSet<_>>() } else { HashSet::new() };
        let mut there: HashMap<u64, Vec<ShownItem>> = HashMap::with_capacity(gone.len());
        for g in gone {
            there.entry(g.key).or_default().push(g.shown);
        }

        for p in parts.parts.iter_mut().filter(|p| !p.shown) {
            p.shown = true;
            let fresh = std::mem::take(&mut p.fresh);
            let source = self.source(if p.elem >= LIVE_ELEM { super::TERRAIN } else { super::item_of(p.elem) });
            if p.entities.len() != p.items.len() {
                p.entities.clear();
                for item in &p.items {
                    let tilt = self.item_tilt(item);
                    let same = there.get_mut(&item.key).and_then(|l| l.iter().position(|s| s.tilt == tilt).map(|at| l.swap_remove(at)));
                    let shown = same.unwrap_or_else(|| {
                        let ids = self.show_item(scene, item, &tilt, source);
                        if fresh && placed {
                            let [x, y, z] = item.position.map(|v| (v / self.unit()) as f32);
                            let foot = Float3::new(x, y + self.context_lift(x, z), z);
                            if stood.contains(&item.place()) {
                                // Another size of one still growing (the brush goes over its edge): it goes on.
                                self.pop_in.go_on(scene, ids.clone(), foot, item.is_plant());
                            } else {
                                self.pop_in.start(scene, ids.clone(), foot, item.is_plant());
                            }
                        }

                        ShownItem { ids, tilt }
                    });
                    p.entities.push(shown);
                }
            }

            p.give_to(scene, source);
        }

        // In one go: each removal goes over the scene.
        scene.remove_ranges(&there.into_values().flatten().map(|s| s.ids).collect::<Vec<_>>());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile_document::shift::ElementMap;

    fn there() -> ShownItem {
        ShownItem { ids: 10..12, tilt: Float4x4::IDENTITY }
    }

    fn part(elem: usize, signature: u64) -> Part {
        let item = BiomeItem::new(elem, b"<x/>".to_vec(), [0.0; 3]);
        Part { signature, elem, items: vec![item], entities: vec![there()], shown: true, fresh: false }
    }

    #[test]
    fn a_part_whose_region_was_made_again_is_shown_again_and_one_that_moved_follows() {
        let mut parts = Parts::new("test");
        parts.parts = vec![part(2, 1), part(5, 2), part(7, 3)];
        // Element 2 made again (went and came), 5 unchanged, 7 now 6.
        let map = ElementMap::from_targets(vec![Some(0), Some(1), None, Some(3), Some(4), Some(5), None, Some(6)]);
        parts.shifted(&map);
        let p = &parts.parts;
        assert!(!p[0].shown && p[0].entities == [there()] && p[0].elem == 2, "made again: shown again");
        assert!(p[1].shown && p[1].entities == [there()] && p[1].elem == 5, "untouched");
        assert!(p[2].shown && p[2].entities == [there()] && p[2].elem == 6 && p[2].items[0].area == 6, "renumbered, kept");
    }
}
