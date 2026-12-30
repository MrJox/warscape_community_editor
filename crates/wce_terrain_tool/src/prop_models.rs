//! A campaign map's props drawn as their models near the camera (the `.terry`'s `ECPropMesh` entities: `ECMesh model_path`; without a
//! `.terry`, the packs' `prop_marker.markers`), each with
//! the transform the export writes for it (`wce_terrain_io::attila::campaign::matrix`, the kit's `ECTransform`: its rotation and scale in
//! `.terry` units, so a model is scaled by 1 / the frame's unit into the view) at its marker's height; pickable (a click selects the prop).
//! The overlays stay (their crosses mark the props too far for a model).
//!
//! With them the campaign's forests, as the game draws them: `campaign_maps/<map>/display/trees/trees.campaign_tree_list` in the packs
//! (BOB's; the kit has no source for it): u32 version (3), f32 bounds x0 z0 x1 z1 (the map: x east, z north, 678.5 x 556.1 on Attila's
//! main map, not square to its cells), u32 models, per model a u16-length path and a u32 count of 15-byte trees (f32 x, y, z; u8 0 / 1,
//! u8 0 .. 5, u8 seasons). Mapped by the bounds, all but 6 of 17 576 sampled trees stand on land (`campaign_tree_fit`; by the 0.32 a cell
//! the `.terry` frame once took, a third in the sea or off the map). A tree stands at its y (the list's units, as a prop at its marker's
//! y; 2026-11-16: on the ground instead, the rocks and cliff pieces sunk into the hills by their markers floated over them). The last
//! byte is the seasons it shows in (spring 1, summer 2, autumn 4, winter 8): Attila's all 15; Rome 2's one list holds every season's
//! clumps (its `autum_*` sets 4, the summer ones 3, `winter_*` and `snow_*` 8, palms and acacias 15; drawn all at once, the summer
//! map showed autumn's and winter's trees among its own). ASSUMPTIONS: the second byte is the turn in sixths (its six values equally
//! common); the first byte (1 on 5582) is not read.
//!
//! Nothing here is drawn again because "something changed": the scene, the forest and the camera say what did (`MapDocument::scene_since`,
//! `CampaignTrees::follow`, the squares around the target), and only those items are looked at ([`Standing::follow`]). Props, effects,
//! trees and settlements each follow what concerns them, so a change to one costs the others nothing.

mod effects;
mod forest;
mod props;
mod settlements;

use std::collections::HashMap;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_foundation::id_hash::IdMap;
use wce_foundation::math::{Float3, Float4x4};
use wce_scene::render_scene::{
    CAMPAIGN_PROP_LAYER, DEFAULT_INSTANCE_PARAMS, DocumentId, EntityId, FactionColours, LayerId, MeshInstance, Payload, RenderScene,
    SourceRef,
};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::document::TerryFrame;
use wce_terrain_io::attila::shroud::CampaignShroud;
use wce_tile_editor::tile_document::context::Frame;

pub use forest::{CampaignTrees, TREE_SIZE};

use crate::outline::Outline;

/// Whether two are the same one (or none both).
fn same<T>(a: Option<&Arc<T>>, b: Option<&Arc<T>>) -> bool {
    a.map(Arc::as_ptr) == b.map(Arc::as_ptr)
}

/// A model as it is drawn on a campaign map.
pub fn mesh(model: String, faction_colours: Option<FactionColours>) -> Payload {
    let p = DEFAULT_INSTANCE_PARAMS;
    Payload::MeshInstance(MeshInstance {
        model,
        casts_shadow: true,
        lod: true,
        p4: [p[0], p[1], p[2], p[3]],
        p5: [p[4], p[5], p[6], p[7]],
        p6: [p[8], p[9], p[10], p[11]],
        p7: [p[12], p[13], p[14], p[15]],
        burning: false,
        faction_colours,
        cloth: None,
    })
}

/// What stands for an item in the scene, and the item a click on it selects (`u64::MAX`: none).
struct Stand {
    world: Float4x4,
    payload: Payload,
    item: u64,

    /// A click passes it by.
    locked: bool,
}

/// What stands in the scene of one kind of thing, by item.
#[derive(Default)]
struct Standing {
    drawn: IdMap<u64, EntityId>,
}

impl Standing {
    fn keys(&self) -> impl Iterator<Item = u64> + '_ {
        self.drawn.keys().copied()
    }

    fn has(&self, key: u64) -> bool {
        self.drawn.contains_key(&key)
    }

    fn len(&self) -> usize {
        self.drawn.len()
    }

    /// The scene's layer is gone, and they with it.
    fn clear(&mut self) {
        self.drawn.clear();
    }

    /// Looks at some of the items again: each comes, goes, moves or changes as `stand` now has it (none: it does not stand). The others are
    /// not touched.
    fn follow(
        &mut self,
        scene: &mut RenderScene,
        layer: LayerId,
        doc: DocumentId,
        mut keys: Vec<u64>,
        stand: impl Fn(u64) -> Option<Stand>,
    ) {
        // In an order of its own: what is drawn does not hang on how it was found.
        keys.sort_unstable();
        keys.dedup();
        let (mut gone, mut come) = (vec![], vec![]);
        for key in keys {
            let was = self.drawn.get(&key).copied();
            let Some(now) = stand(key) else {
                gone.extend(was);
                self.drawn.remove(&key);
                continue;
            };
            if let Some(ent) = was {
                let there = scene.find(ent).map(|e| (e.world, e.payload == now.payload));
                if let Some((world, true)) = there {
                    if world != now.world {
                        move_to(scene, ent, now.world);
                    }
                    lock(scene, ent, now.locked);
                    continue;
                }
                gone.push(ent);
            }
            come.push((key, now));
        }
        // In one pass (the scene moves its list at each).
        scene.remove_ids(&gone);
        for (key, now) in come {
            let ent = scene.add(layer, now.world, now.payload, SourceRef { doc, item: now.item });
            lock(scene, ent, now.locked);
            self.drawn.insert(key, ent);
        }
    }

    /// Stands those of some items that are drawn where they now are, when that is all that can have changed.
    fn stand_again(&self, scene: &mut RenderScene, keys: Vec<u64>, world: impl Fn(u64) -> Option<Float4x4>) {
        for (key, ent) in keys.iter().filter_map(|k| Some((k, self.drawn.get(k)?))) {
            if let Some(now) = world(*key)
                && scene.find(*ent).is_some_and(|e| e.world != now)
            {
                move_to(scene, *ent, now);
            }
        }
    }
}

fn lock(scene: &mut RenderScene, ent: EntityId, locked: bool) {
    if let Some(e) = scene.find_mut(ent) {
        e.locked = locked;
    }
}

/// Moves one in the scene. An effect takes its particles along: made again, it would start again beside what is left of it.
pub fn move_to(scene: &mut RenderScene, ent: EntityId, world: Float4x4) {
    if scene.find(ent).is_some_and(|e| matches!(e.payload, Payload::VfxEmitter(_))) {
        scene.carry_emitter(ent, world);
    } else {
        scene.update_world(ent, world);
    }
}

/// The drawn ground at a frame point (the LF and the tiles' own heights), and whether the tiles there are in memory
/// (`MapView::ground_so_far`).
type Ground<'a> = &'a dyn Fn(f64, f64) -> (f32, bool);

/// What decides for all the items whether and how they are drawn, besides where the camera is.
#[derive(Clone)]
struct Filters {
    /// How far from the camera's target the props and settlements are drawn (cells).
    radius: f64,

    /// The view's season as a bit of the items' seasons.
    season: u32,

    /// The season's snow mask (its path).
    snow: Option<String>,

    /// With the fog of war on, the faction's shroud: nothing where it has not explored.
    sight: Option<Arc<CampaignShroud>>,
}

impl PartialEq for Filters {
    fn eq(&self, o: &Self) -> bool {
        self.radius == o.radius && self.season == o.season && self.snow == o.snow && same(self.sight.as_ref(), o.sight.as_ref())
    }
}

/// What a kind of thing was last gone over for: the square the camera's target was in, and the filters.
#[derive(Clone, PartialEq)]
struct Seen {
    square: (i64, i64),
    filters: Filters,
}

/// A look at the map.
struct View<'a> {
    doc: DocumentId,
    d: &'a MapDocument,
    frame: &'a Frame,
    tf: TerryFrame,

    /// The camera's target, in the view and in the `.terry`'s units (x, z).
    target: Float3,
    at: (f64, f64),
    filters: Filters,
    snow: Option<&'a SnowGrid>,

    /// What the Scene panel hides and locks.
    outline: &'a Outline,
}

impl<'a> View<'a> {
    fn new(
        d: &'a MapDocument,
        doc: DocumentId,
        frame: &'a Frame,
        target: Float3,
        filters: Filters,
        snow: Option<&'a SnowGrid>,
        outline: &'a Outline,
    ) -> Self {
        let tf = d.terry_frame;
        let at = tf.from_frame(f64::from(target.x), f64::from(target.z));
        Self { doc, d, frame, tf, target, at, filters, snow, outline }
    }

    /// Things are gone over again when the target is in another square, a quarter of the props' radius wide.
    fn seen(&self) -> Seen {
        let side = (self.filters.radius / 4.0).max(1.0) * self.tf.cell;
        Seen { square: ((self.at.0 / side).floor() as i64, (self.at.1 / side).floor() as i64), filters: self.filters.clone() }
    }

    /// Whether the faction has explored a `.terry` point (the game's world has its z stretched).
    fn explored(&self, x: f64, z: f64) -> bool {
        self.filters.sight.as_deref().is_none_or(|s| s.explored(x, z * self.tf.z_stretch))
    }

    /// A marker's transform in the view, at its own height.
    fn world(&self, at: [f64; 3], matrix: &[f32; 16]) -> Float4x4 {
        let k = (1.0 / self.tf.unit) as f32;
        let (x, z) = self.tf.to_frame(at[0], at[2]);
        let mut world = Float4x4::IDENTITY;
        for row in 0..3 {
            for col in 0..3 {
                // The marker's row `col` is the transform's column `col`.
                world.m[row][col] = matrix[col * 4 + row] * k;
            }
        }
        (world.m[0][3], world.m[1][3], world.m[2][3]) = (x as f32, (at[1] / self.tf.unit) as f32, z as f32);
        world
    }
}

/// A campaign snow mask (`snow_mask_*.dds`: L8, row 0 the map's north edge) for the placed effects' snow zone.
struct SnowGrid {
    width: usize,
    height: usize,
    values: Vec<u8>,
}

impl SnowGrid {
    /// An uncompressed 8-bit DDS (the masks' format); None for another.
    fn parse(b: &[u8]) -> Option<Self> {
        let u32_at = |o: usize| b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
        if b.get(..4)? != b"DDS " || u32_at(88)? != 8 {
            return None;
        }

        let (height, width) = (u32_at(12)? as usize, u32_at(16)? as usize);
        let values = b.get(128..128 + width * height)?.to_vec();
        Some(Self { width, height, values })
    }

    /// The mask at a `.terry` point (x east, z north from the map's south-west corner) over a map `size` wide: the weather node's reading
    /// (row from the north; RenderDoc: only the flipped reading fits the captures' snow and rain spots).
    fn at(&self, x: f64, z: f64, size: f64) -> u8 {
        let cell = size / self.width as f64;
        let col = (x / cell).floor();
        let row = self.height as f64 - 1.0 - (z / cell).floor();
        if col < 0.0 || row < 0.0 || col >= self.width as f64 || row >= self.height as f64 {
            return 0;
        }

        self.values[row as usize * self.width + col as usize]
    }

    /// The value at a point given as fractions of the map (u east, v south from the north edge), rounded to the nearest pixel as a tree's
    /// display position is (`CAMPAIGN_VIEW::has_deep_snow_at_display_position`).
    fn at_fraction(&self, u: f64, v: f64) -> u8 {
        let col = ((u * self.width as f64).round().max(0.0) as usize).min(self.width - 1);
        let row = ((v * self.height as f64).round().max(0.0) as usize).min(self.height - 1);
        self.values[row * self.width + col]
    }
}

/// A placed effect (and a prop) is in the snow zone where the season's mask is one of these values exactly
/// (`CAMPAIGN_TERRAIN_VFX::change_season`, `CAMPAIGN_PROP_DISPLAY::season_change`, `CAMPAIGN_VIEW::has_deep_snow_at_display_position`).
fn snow_zone(v: u8) -> bool {
    v == 0xC4 || v == 0xFF
}

/// A markers group key's text.
fn group_key(key: &[wce_formats::markers::KeyPart]) -> String {
    use wce_formats::markers::KeyPart;
    key.iter()
        .find_map(|k| match k {
            KeyPart::Wide(w) => Some(String::from_utf16_lossy(w)),
            KeyPart::Narrow(n) => Some(String::from_utf8_lossy(n).into_owned()),
            KeyPart::U32(_) => None,
        })
        .unwrap_or_default()
}

/// The layers: the static props' own (the renderer draws them by the game's reach from the eye), the trees', and what is not picked.
#[derive(Clone, Copy)]
struct Layers {
    props: LayerId,
    trees: LayerId,
    rest: LayerId,
}

impl Layers {
    fn all(self) -> [LayerId; 3] {
        [self.props, self.trees, self.rest]
    }
}

/// A model's clip, once looked for (none: it has none, or it does not load).
type Clip = Option<Arc<wce_render::animated_prop::AnimatedProp>>;

pub struct PropModels {
    pub on: bool,

    /// Props within this many cells of the camera's target get their model.
    pub radius_cells: f64,

    /// The painted trees are drawn.
    pub forest_shown: bool,

    /// With the fog of war on, the faction's shroud: no tree where it has not explored (RenderDoc: Rome 2's captures of unexplored land
    /// only, E, G, L2 and M, draw no tree; A, C, F1, S and W, over explored land, 500 to 1 400).
    pub sight: Option<Arc<CampaignShroud>>,

    /// The view's season as a bit of the items' `seasons` (spring 1, summer 2, autumn 4, winter 8; the tool sets it).
    pub season_bit: u32,

    /// The document they are of.
    doc: Option<DocumentId>,
    layers: Option<Layers>,
    props: props::Props,
    effects: effects::Effects,
    trees: forest::Trees,
    settlements: settlements::Cityscape,

    /// The scene's snow mask (its path) read; none: no mask (nothing in the snow zone).
    snow: Option<(String, Option<SnowGrid>)>,

    /// Each moving model's clip, and the moving props' entities.
    clips: HashMap<String, Clip>,
    animated_drawn: IdMap<u64, EntityId>,
}

impl Default for PropModels {
    fn default() -> Self {
        Self {
            on: true,
            radius_cells: 96.0,
            forest_shown: true,
            sight: None,
            season_bit: 2,
            doc: None,
            layers: None,
            props: Default::default(),
            effects: Default::default(),
            trees: Default::default(),
            settlements: settlements::Cityscape::new(),
            snow: None,
            clips: HashMap::new(),
            animated_drawn: IdMap::default(),
        }
    }
}

impl PropModels {
    /// The start changed: its settlements are read again at the next update.
    pub fn forget_start(&mut self) {
        self.settlements.ask(true);
    }

    /// The start was made again: its settlements are read beside the ones drawn, which stay until then.
    pub fn follow_start(&mut self) {
        self.settlements.ask(false);
    }

    /// Waits up to `max` for the settlements' read (scripts: `terrain_settle`). False: still reading.
    pub fn wait_cities(&self, max: std::time::Duration) -> bool {
        let Some(cell) = self.settlements.reading() else { return true };
        let t0 = std::time::Instant::now();
        while cell.get().is_none() {
            if t0.elapsed() >= max {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        true
    }

    /// The land's heights were edited on these cells (x0, y0, x1, y1, end exclusive): the trees and the buildings there follow.
    pub fn land_moved(&mut self, cells: [i32; 4]) {
        self.trees.land_moved(cells);
        self.settlements.ground_changed(cells);
    }

    /// The tiles on these cells are others: the buildings there stand on them.
    pub fn tiles_changed(&mut self, cells: [i32; 4]) {
        self.settlements.ground_changed(cells);
    }

    /// Finds, on a worker, how far the land of the document has moved since its trees were read. `wait`: until it is known.
    pub fn follow_land(&mut self, e: &mut Editor, doc: DocumentId, wait: bool) {
        self.of(e, doc);
        if let Some(d) = e.docs.find_as_mut::<MapDocument>(doc) {
            self.trees.follow_land(d, wait);
        }
    }

    pub fn trees(&self, doc: DocumentId) -> Option<&CampaignTrees> {
        self.trees.known().filter(|_| self.doc == Some(doc))
    }

    pub fn tree_count(&self) -> usize {
        self.trees.standing.len()
    }

    /// Another document's: nothing of the one before is kept.
    fn of(&mut self, e: &mut Editor, doc: DocumentId) {
        if self.doc != Some(doc) {
            self.clear(e);
            let was = std::mem::take(self);
            *self = Self {
                on: was.on,
                radius_cells: was.radius_cells,
                forest_shown: was.forest_shown,
                sight: was.sight,
                season_bit: was.season_bit,
                doc: Some(doc),
                clips: was.clips,
                ..Default::default()
            };
        }
    }

    fn filters(&self) -> Filters {
        Filters {
            radius: self.radius_cells,
            season: self.season_bit,
            snow: self.snow.as_ref().map(|s| s.0.clone()),
            sight: self.sight.clone(),
        }
    }

    /// `ground`: what the settlements' buildings stand on; `loaded`: the view's tiles in memory (each brings its ground); `outline`: what is
    /// hidden and locked.
    pub fn update(&mut self, e: &mut Editor, doc: DocumentId, frame: Option<Arc<Frame>>, ground: Ground, loaded: usize, outline: &Outline) {
        self.of(e, doc);
        let Some(frame) = frame.filter(|_| self.on) else { return self.clear(e) };
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return self.clear(e) };
        // Battle maps: their props come with the tiles. A map without a `.terry` (Rome 2's built campaign maps) still has its settlements,
        // forests, and its packs' markers.
        if !d.terry_frame.y_from_lf {
            return self.clear(e);
        }
        // Without a `.terry` there is nothing of the document's to pick.
        let props_locked = d.project().is_none();
        if self.settlements.take_asked() {
            let cell = settlements::read_settlements(e, d);
            self.settlements.read(cell);
        }

        // The season's snow mask (the scene's), which decides the effects' snow zone and the trees' snow.
        let files = e.files();
        let mask = e.scene.campaign_snow.as_ref().map(|s| &s.mask);
        if self.snow.as_ref().map(|s| &s.0) != mask {
            self.snow = mask.map(|m| {
                let grid = files.as_ref().and_then(|f| f.read(m).ok()).and_then(|b| SnowGrid::parse(&b));
                (m.clone(), grid)
            });
        }

        if self.layers.is_none_or(|l| l.all().iter().any(|&l| e.scene.layer(l).is_none())) {
            self.clear(e);
            self.layers = Some(Layers {
                props: e.scene.add_layer(doc, CAMPAIGN_PROP_LAYER),
                trees: e.scene.add_layer(doc, "campaign trees"),
                rest: e.scene.add_layer(doc, "campaign settlements and effects"),
            });
        }
        let Some(layers) = self.layers else { return };
        // The painted trees are as the ground: a click goes through them. The rest is not locked: a click on a building does not reach what is behind it.
        for (id, locked) in [(layers.props, props_locked), (layers.trees, true), (layers.rest, false)] {
            if let Some(l) = e.scene.layer_mut(id) {
                l.locked = locked;
            }
        }
        e.scene.set_layer_visible(layers.trees, self.forest_shown);

        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return };
        let snow = self.snow.as_ref().and_then(|s| s.1.as_ref());
        let v = View::new(d, doc, &frame, e.viewport.camera().target, self.filters(), snow, outline);
        self.props.update(&v, files.as_ref(), &mut e.scene, layers.props);
        self.effects.update(&v, files.as_deref(), &mut e.scene, layers.rest);
        self.trees.update(&v, files.as_deref(), &mut e.scene, layers.trees);
        self.settlements.update(&v, ground, loaded, &mut e.scene, layers.rest);
    }

    /// The props that move, posed for the editor's clock: their clips loaded as they come (once a model), each at a phase of its own.
    pub fn pose_animated(&mut self, e: &mut Editor, doc: DocumentId, outline: &Outline) {
        let Some(layer) = self.layers.map(|l| l.rest).filter(|&l| e.scene.layer(l).is_some()) else { return };
        // A map without a `.terry` has no items: its packs' markers.
        let items = e.docs.find_as::<MapDocument>(doc).is_some_and(|d| d.project().is_some());
        let animated = &self.props.animated;
        let gone: Vec<EntityId> = self.animated_drawn.extract_if(|k, _| !animated.contains_key(k)).map(|(_, ent)| ent).collect();
        e.scene.remove_ids(&gone);
        if animated.is_empty() {
            return;
        }
        wce_foundation::wce_prof!("props.pose");
        let files = e.files();
        let read = |p: &str| files.as_ref().and_then(|f| f.read(p).ok()).map(|b| b.to_vec());
        let time = e.clock.time() as f32;
        for (key, (world, model)) in animated {
            if !self.clips.contains_key(model) {
                let clip = wce_render::animated_prop::AnimatedProp::load(&read, model).map(Arc::new);
                self.clips.insert(model.clone(), clip);
            }
            let Some(clip) = self.clips.get(model).and_then(Option::as_ref) else {
                if let Some(ent) = self.animated_drawn.remove(key) {
                    e.scene.remove(ent);
                }
                continue;
            };
            let ent = *self.animated_drawn.entry(*key).or_insert_with(|| {
                let item = if items { *key } else { u64::MAX };
                e.scene.add(layer, Float4x4::IDENTITY, Payload::CameraRig(Default::default()), SourceRef { doc, item })
            });
            lock(&mut e.scene, ent, outline.locks(*key));
            // Not in step: a phase from the key.
            let phase = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32 / (1u64 << 24) as f32 * clip.duration();
            e.scene.update_pose(ent, *world, clip.pose(time + phase, true));
        }
    }

    /// What is drawn, in words, as of the last frame (`terrain_props`).
    pub fn report(&self, e: &Editor, frame: &Frame, outline: &Outline) -> String {
        let doc = self.doc.unwrap_or_default();
        let look = e.docs.find_as::<MapDocument>(doc).map(|d| {
            let snow = self.snow.as_ref().and_then(|s| s.1.as_ref());
            View::new(d, doc, frame, e.viewport.camera().target, self.filters(), snow, outline)
        });
        let (names, nearest) = look.as_ref().map(|v| self.effects.drawn(v)).unwrap_or_default();
        // The trees' own heights against the ground they are stood on (the list's units): their median and spread.
        let heights = look.as_ref().map(|v| self.trees.heights(v)).unwrap_or_default();
        let spread = |mut v: Vec<f32>| {
            v.sort_by(f32::total_cmp);
            [0.1, 0.5, 0.9].map(|f| v.get(((v.len() as f32 * f) as usize).min(v.len().saturating_sub(1))).copied().unwrap_or(0.0))
        };
        let over = spread(heights.iter().map(|(y, g)| g - y).collect());
        let times = spread(heights.iter().filter(|(y, _)| y.abs() > 0.05).map(|(y, g)| g / y).collect());
        format!(
            "prop models {}: {} props ({} moving), {} trees (to {} world units around the target), {} settlement buildings within {} cells, \
             {} placed effects {names:?} (the nearest: {nearest:?}) (as of the last frame); ground - tree y (list units) 10/50/90 %: \
             {:.3} {:.3} {:.3}; ground / tree y: {:.3} {:.3} {:.3}",
            if self.on { "on" } else { "off" },
            self.props.standing.len(),
            self.animated_drawn.len(),
            self.tree_count(),
            forest::TREE_REACH,
            self.settlements.standing.len(),
            self.radius_cells,
            self.effects.standing.len(),
            over[0],
            over[1],
            over[2],
            times[0],
            times[1],
            times[2],
        )
    }

    /// Nothing drawn; what was read stays.
    pub fn clear(&mut self, e: &mut Editor) {
        for l in self.layers.take().into_iter().flat_map(Layers::all) {
            if e.scene.layer(l).is_some() {
                e.scene.remove_layer(l);
            }
        }
        self.props.clear();
        self.effects.clear();
        self.trees.clear();
        self.settlements.clear();
        self.animated_drawn.clear();
    }
}
