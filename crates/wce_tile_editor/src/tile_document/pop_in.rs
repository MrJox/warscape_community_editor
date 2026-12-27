//! Plants placed while editing pop in: they grow from almost nothing to a bit over their size, then settle at it. Only what the editor shows
//! for a moment: nothing of it is in the tile, and an entity ends exactly as it was added.

use super::Tile;
use wce_foundation::math::{Float3, Float4x4};
use wce_scene::render_scene::{EntityId, MeshInstance, Payload, RenderScene};

/// How long a plant takes to reach its size, and the longest one waits before it starts (they do not all move as one), in seconds.
const GROW: f64 = 0.38;
const STAGGER: f64 = 0.14;

/// How small a plant starts.
const SEED_SCALE: f32 = 0.04;

/// What the next change the scene follows brings, of an edit that places plants.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placed {
    /// Plants nothing showed yet (a click): they pop in.
    New,
    /// The plants of a brush stroke, which its preview showed: those still growing there go on from where they are.
    Painted,
}

/// A plant's entity growing: as it will be, as it was last drawn, and when it started (at the first look after it was added).
struct Growing {
    id: EntityId,
    foot: Float3,
    end: Float4x4,
    drawn: Float4x4,
    /// A tree's untilted rows (POSITION5..7), which scale with its matrix.
    rows: Option<[[f32; 4]; 3]>,
    delay: f64,
    born: Option<f64>,
}

#[derive(Default)]
pub(crate) struct PopIn {
    growing: Vec<Growing>,
    pub(crate) placed: Option<Placed>,
}

/// The scale at `t` (0 to 1 over the growth): past 1 by a tenth about two thirds in, then back to it.
fn scale_at(t: f64) -> f32 {
    if t >= 1.0 {
        return 1.0;
    }

    let u = t.max(0.0) - 1.0;
    let over = 1.701_58;
    ((1.0 + (over + 1.0) * u * u * u + over * u * u) as f32).max(SEED_SCALE)
}

/// `m` scaled by `s` about `foot`.
fn scaled(m: &Float4x4, foot: Float3, s: f32) -> Float4x4 {
    let mut out = *m;
    for (row, f) in out.m.iter_mut().zip([foot.x, foot.y, foot.z]) {
        for v in &mut row[..3] {
            *v *= s;
        }

        row[3] = f + (row[3] - f) * s;
    }

    out
}

/// A delay of its own for a plant at a place.
fn delay_at(foot: Float3) -> f64 {
    let h = (u64::from(foot.x.to_bits()) << 32 | u64::from(foot.z.to_bits())).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (h >> 40) as f64 / f64::from(1u32 << 24) * STAGGER
}

impl PopIn {
    /// The entities `ids`, just added at their size, grow to it from now on, about `foot`. `tree`: they carry their untilted matrix in
    /// POSITION5..7.
    pub(crate) fn start(&mut self, scene: &mut RenderScene, ids: std::ops::Range<EntityId>, foot: Float3, tree: bool) {
        self.grow(scene, ids, foot, tree, None);
    }

    /// As [`Self::start`] for one that takes another's place (a painted tree its preview's): only if that one is still growing, from the
    /// same moment.
    pub(crate) fn go_on(&mut self, scene: &mut RenderScene, ids: std::ops::Range<EntityId>, foot: Float3, tree: bool) {
        if let Some((born, delay)) = self.growing.iter().find(|g| g.is_at(foot)).map(|g| (g.born, g.delay)) {
            self.grow(scene, ids, foot, tree, Some((born, delay)));
        }
    }

    /// Whether a plant grows at `at`.
    pub(crate) fn growing_at(&self, at: Float3) -> bool {
        self.growing.iter().any(|g| g.is_at(at))
    }

    fn grow(
        &mut self,
        scene: &mut RenderScene,
        ids: std::ops::Range<EntityId>,
        foot: Float3,
        tree: bool,
        since: Option<(Option<f64>, f64)>,
    ) {
        let (born, delay) = since.unwrap_or((None, delay_at(foot)));
        for id in ids {
            let Some(e) = scene.find(id) else { continue };
            let Payload::MeshInstance(MeshInstance { p5, p6, p7, .. }) = &e.payload else { continue };
            let (end, rows) = (e.world, tree.then_some([*p5, *p6, *p7]));
            let mut g = Growing { id, foot, end, drawn: end, rows, delay, born };
            g.draw(scene, SEED_SCALE);
            self.growing.push(g);
        }
    }

    /// Per frame, at `now` (seconds): each growing plant at its size of the moment.
    pub(crate) fn advance(&mut self, scene: &mut RenderScene, now: f64) {
        if self.growing.is_empty() {
            return;
        }

        wce_foundation::wce_prof!("tile.pop_in");
        let mut last = None;
        self.growing.retain_mut(|g| {
            let t = (now - *g.born.get_or_insert(now) - g.delay) / GROW;
            match scene.find(g.id).map(|e| e.world == g.drawn) {
                // Something else moved it: it is the other's now.
                Some(false) => return false,
                Some(true) => {
                    g.draw(scene, scale_at(t));
                    last = Some((g.id, g.drawn));
                }
                // Gone (a stroke's preview): what takes its place goes on from its start.
                None => {}
            }

            t < 1.0
        });

        // The sizes changed quietly: what is made once from the scene (the baked shadows) follows when they are all grown.
        if let (true, Some((id, world))) = (self.growing.is_empty(), last) {
            scene.update_world(id, world);
        }
    }
}

impl Tile {
    /// Per frame: the plants popping in, at `now` (the editor's clock, seconds).
    pub fn update_pop_in(&mut self, scene: &mut RenderScene, now: f64) {
        self.pop_in.advance(scene, now);
    }

    /// A plant of tile.ted an edit just placed (another element: nothing).
    pub(super) fn pop_in_element(&mut self, scene: &mut RenderScene, elem: usize, placed: Placed) {
        let (first, count) = (self.first_entity[elem], self.entity_count[elem]);
        if count == 0 || self.tscene().type_of(elem) != "VEGETATION_INSTANCE" {
            return;
        }

        let (ids, foot) = (first..first + EntityId::from(count), self.world_position(elem));
        match placed {
            Placed::New => self.pop_in.start(scene, ids, foot, true),
            Placed::Painted => self.pop_in.go_on(scene, ids, foot, true),
        }
    }
}

impl Growing {
    fn is_at(&self, p: Float3) -> bool {
        (self.foot.x - p.x).abs() < 0.01 && (self.foot.z - p.z).abs() < 0.01
    }

    fn draw(&mut self, scene: &mut RenderScene, s: f32) {
        // Exactly as it was added at the end.
        let at = |m: &Float4x4| if s == 1.0 { *m } else { scaled(m, self.foot, s) };
        let world = at(&self.end);
        let rows = self.rows.map(|r| if s == 1.0 { r } else { r.map(|[a, b, c, d]| [a * s, b * s, c * s, d]) });
        scene.update_size(self.id, world, rows);
        self.drawn = world;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wce_scene::render_scene::{DocumentId, SourceRef};

    #[test]
    fn a_plant_grows_past_its_size_and_ends_exactly_as_it_was_added() {
        let mut scene = RenderScene::default();
        let layer = scene.add_layer(DocumentId::default(), "test");
        let mut world = Float4x4::IDENTITY;
        (world.m[0][3], world.m[1][3], world.m[2][3], world.m[1][1]) = (10.3, 2.7, -4.1, 1.37);
        let mi = MeshInstance { p5: world.m[0], p6: world.m[1], p7: world.m[2], ..Default::default() };
        let id = scene.add(layer, world, Payload::MeshInstance(mi.clone()), SourceRef::default());
        let mut pop = PopIn::default();
        pop.start(&mut scene, id..id + 1, Float3::new(10.3, 2.7, -4.1), true);
        let height = |s: &RenderScene| s.find(id).unwrap().world.m[1][1];
        assert!(height(&scene) < 0.1, "small at once");
        let mut most = 0.0f32;
        for k in 0..60 {
            pop.advance(&mut scene, 5.0 + f64::from(k) / 60.0);
            most = most.max(height(&scene));
        }

        assert!(most > 1.37 * 1.05 && most < 1.37 * 1.15, "{most}");
        let e = scene.find(id).unwrap();
        assert!(e.world == world && matches!(&e.payload, Payload::MeshInstance(m) if *m == mi) && pop.growing.is_empty());
    }
}
