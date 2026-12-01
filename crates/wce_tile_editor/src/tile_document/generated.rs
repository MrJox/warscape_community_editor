//! Generated contents (docs/plans/shore_biomes.md, step 4): what the editor lays off its thread over regions of the tile (the biome
//! areas, the waters' shores), one part a region. Each part keeps the signature of what it was made from (the region's own inputs only),
//! so an edit remakes the parts it reaches and the others keep their items and their entities. A change is made once it stayed so for a
//! look (not at every frame of a drag), or at once when asked to wait (an export).

use wce_scene::render_scene::{EntityId, RenderScene};

use super::Tile;
use super::biomes::BiomeItem;
use super::jobs::{Job, Poll};

/// The parts being made: what they are made into, the signature of the whole, and the regions (element, signature) it is for, in order.
struct PartsJob {
    job: Job<Vec<(u64, Vec<BiomeItem>)>>,
    signature: u64,
    order: Vec<(usize, u64)>,
}

/// One region's contents: the signature of what they were made from, its element, its items and their entities.
pub(crate) struct Part {
    pub(crate) signature: u64,
    pub(crate) elem: usize,
    pub(crate) items: Vec<BiomeItem>,
    entities: Vec<EntityId>,
    shown: bool,
}

/// The parts of one kind of region (`what`, for the log), as made: the parts, the entities of parts gone (to take out of the scene), the
/// job under way, the signature of what was made and of what was last looked at.
#[derive(Default)]
pub(crate) struct Parts {
    what: &'static str,
    parts: Vec<Part>,
    gone: Vec<EntityId>,
    job: Option<PartsJob>,
    made: u64,
    seen: u64,
}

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
                self.gone.append(&mut p.entities);
            }

            self.job = None;
            self.made = 0;
            return;
        }

        let signature = Self::signature_of(&order);
        if signature == self.made {
            return;
        }

        if signature != self.seen && !wait {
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
            wce_foundation::log::warn(&format!("{}: they could not be made", self.what));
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
                    // Its items name the region (a click on one selects it): shown again with the new number.
                    p.elem = elem;
                    for item in &mut p.items {
                        item.area = elem;
                    }

                    self.gone.append(&mut p.entities);
                    p.shown = false;
                }

                parts.push(p);
            } else if let Some(i) = made.iter().position(|(s, _)| *s == sig) {
                let (_, items) = made.swap_remove(i);
                parts.push(Part { signature: sig, elem, items, entities: vec![], shown: false });
            } else {
                complete = false;
            }
        }

        for mut p in old {
            self.gone.append(&mut p.entities);
        }

        self.parts = parts;
        // A region neither kept nor made (it should not happen) is made at the next look.
        self.made = if complete { signature } else { 0 };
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
    /// The parts in the viewport: those made again (or renumbered) only, the others' entities stay (locked: they are the regions', not
    /// tile.ted's). `parts`: the tile's field, taken out for the call.
    pub(super) fn show_parts(&self, parts: &mut Parts, scene: &mut RenderScene) {
        for id in std::mem::take(&mut parts.gone) {
            scene.remove(id);
        }

        for p in parts.parts.iter_mut().filter(|p| !p.shown) {
            p.shown = true;
            p.entities = self.show_items(scene, &p.items);
        }
    }
}
