//! Procedural walls in the document (docs/plans/procedural_walls.md, phase 1). A `WceWallSpline` is stored like the polygons (a `<points>`
//! list, `polygon_closed="0"`) with its own attributes (`wall_base`, `wall_tolerance`, `wall_flip`, its points' `sharp`), so the polygon
//! tools edit it; here its layout comes from the solver (`wce_walls::solver`), its ends attach to the fort buildings' ends, and the view
//! gets the lines to draw.
//!
//! Units: the solver works in scene units (the models' units); the document's world is scene / unit on every axis, and the height map's
//! metres are the scene's y.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use wce_foundation::math::{Double3, Double3x3, Float3};
use wce_scene::render_scene::{EntityId, MeshInstance, Overlay, Payload, RenderScene, overlay_colour};
use wce_tile::world_transform::{WorldTransform, euler_matrix};
use wce_walls::building::{BuildingFiles, folder};
use wce_walls::pieces::{Piece, PieceProbe, PieceWarp, StepFiles, make_piece_with, piece_probe, pieces};

use super::Tile;
use super::index::matrix_of;

pub use wce_walls::scene::{Anchor, WALL_SPLINE, WallLayout};
/// An end placed within this of a building's end is put on it (scene units).
pub const SNAP: f64 = 8.0;

/// How long a wall is left unchanged before its preview pieces are made again (an edit in the Inspector, a brush on the ground). While a
/// point is dragged there is no wait: a draft is made as soon as the one before it is done (`update_wall_previews`).
pub const PREVIEW_DELAY: Duration = Duration::from_millis(300);

/// Marks the signature of a wall's draft pieces (`Tile::levels_mark`): made while something is dragged, its meshes' nearest level of
/// detail alone and no logic file (no technology overlay), the full pieces made when the drag ends.
const DRAFT_MARK: u64 = 0x5bd1_e995_c2b2_ae35;

/// Tells the previews of two tiles apart in the generated files (`WallPreview::salt`).
static PREVIEWS: AtomicU64 = AtomicU64::new(1);

/// The pieces made for a wall as it was (`Tile::wall_signature`): where each model is drawn, and the keys of the files made for them.
#[derive(Clone)]
struct Made {
    /// Each model with whether the renderer picks its level of detail (a draft's pieces have the nearest alone).
    models: Vec<(wce_foundation::math::Float4x4, String, bool)>,
    keys: Vec<String>,

    /// Each piece's frame and building key (its logic file's), for the technology overlay.
    buildings: Vec<(wce_foundation::math::Float4x4, String)>,
}

/// The preview pieces: each wall's entities and the files made for them (in `wce_vfs::generated`, under keys of their own: a piece made
/// again gets a new one, so the model cache never shows an old one), the bases read once, the walls waiting to be remade. The pieces made
/// are kept by what they were made from (their signature): a wall whose layout, doors and ground are as they were takes them again (an
/// edit elsewhere, a republish of the tile) instead of being made again; and one piece by piece (`pieces`, by its probe): a wall made
/// again takes the pieces that came out the same (the stretches a dragged point leaves as they were) instead of making them.
pub(crate) struct WallPreview {
    bases: HashMap<String, Option<Arc<BuildingFiles>>>,

    /// The buildings' frame extents (`Tile::frame_extent`), read once.
    extents: std::cell::RefCell<HashMap<String, Option<(f64, f64)>>>,

    /// The fort pieces' ends from their logic files (`Tile::piece_ends`), read once.
    ends: std::cell::RefCell<HashMap<String, Vec<wce_walls::logic::PieceEnd>>>,

    /// The fort pieces' joints as the kit reads them (`Tile::anchor_joints`: `wce_walls::kit::joints`), read once.
    joints: std::cell::RefCell<HashMap<String, Vec<wce_walls::logic::PieceEnd>>>,
    pub(super) entities: HashMap<usize, Vec<EntityId>>,

    /// The signature of each wall's pieces on the scene, and the pieces made by signature.
    pub(super) shown_as: HashMap<usize, u64>,
    made: HashMap<u64, Made>,
    pending: HashMap<usize, Instant>,
    revision: u64,

    /// The walls whose pieces are being made, off the editor's thread (`jobs`): the newest request of each.
    jobs: HashMap<usize, WallJob>,

    /// How many times walls' pieces were made (not taken again): for the tests.
    made_count: u64,

    /// The kit walls' cultures (`wce_walls::kit::catalogue`) by base, and the buildings with a logic file, read once.
    pub(super) kits: HashMap<String, Option<Arc<wce_walls::kit::Catalogue>>>,
    pub(super) building_keys: Option<Arc<Vec<String>>>,

    /// Each kit wall's last layout (`Tile::kit_layout`): what `wall_info` reports.
    pub(super) kit_layouts: HashMap<usize, wce_walls::kit::KitLayout>,

    /// The tile's structure the kit walls' height layers were last swept against (`sweep_wall_ground`: a wall deleted takes its layer out).
    swept: u64,

    /// The walls whose pieces are made with every level and their collapses (`Tile::levels_mark`): those shown at a destruction level
    /// once (a preview of the intact meshes alone is quicker to make).
    pub(super) all_levels: HashSet<usize>,

    /// The job of the wall being remade, taken out while it is (`make_wall_pieces`): one making what is wanted again goes on instead of
    /// starting over (the walls are remade whenever the polygons are, which on a large tile came often enough that its pieces never were).
    parked: Option<(usize, WallJob)>,

    /// The pieces made and kept (in some `made`): their probes and models, by key. A wall made again takes the ones that match.
    pieces: HashMap<String, PieceEntry>,

    /// The walls shown as drafts (`DRAFT_MARK`): made in full when the drag ends.
    drafts: HashSet<usize>,

    /// This preview's own, in what its pieces are probed with: another tile's pieces (another tile's bases) are never taken for its.
    salt: u64,
}

impl Default for WallPreview {
    fn default() -> Self {
        Self {
            bases: HashMap::new(),
            extents: std::cell::RefCell::default(),
            ends: std::cell::RefCell::default(),
            joints: std::cell::RefCell::default(),
            entities: HashMap::new(),
            shown_as: HashMap::new(),
            made: HashMap::new(),
            pending: HashMap::new(),
            revision: 0,
            jobs: HashMap::new(),
            made_count: 0,
            kits: HashMap::new(),
            building_keys: None,
            kit_layouts: HashMap::new(),
            swept: 0,
            all_levels: HashSet::new(),
            parked: None,
            pieces: HashMap::new(),
            drafts: HashSet::new(),
            salt: PREVIEWS.fetch_add(1, Ordering::Relaxed),
        }
    }
}

/// A piece kept: what it is ([`PieceProbe`]), and its models' paths.
struct PieceEntry {
    probe: Arc<PieceProbe>,
    models: Vec<String>,
}

/// A piece a job gave: its key, where it goes, its probe, and its files when it was made (none when a piece kept, or one made before it
/// in the same job, is taken for it).
pub(super) struct MadePiece {
    key: String,
    piece: Piece,
    probe: Arc<PieceProbe>,
    files: Option<BuildingFiles>,
}

/// A wall's pieces being made: the job and what applying its result needs. Let go (a newer request took its place), it stops between
/// pieces (`cancel`); its result is `None` then.
struct WallJob {
    job: super::jobs::Job<Option<Vec<MadePiece>>>,
    signature: u64,
    caps: Vec<(String, wce_walls::pieces::Piece)>,
    own: HashMap<String, Arc<BuildingFiles>>,
    draft: bool,
    cancel: Arc<AtomicBool>,
}

impl Drop for WallJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl WallPreview {
    /// How many times walls' pieces were made, and how many sets of them are kept.
    pub fn stats(&self) -> (u64, usize) {
        (self.made_count, self.made.len())
    }

    /// The walls with pieces on the scene.
    pub(crate) fn shown_walls(&self) -> Vec<usize> {
        self.shown_as.keys().copied().collect()
    }

    /// A wall's pieces on the scene: each one's frame and building key.
    pub(crate) fn wall_buildings(&self, elem: usize) -> &[(wce_foundation::math::Float4x4, String)] {
        self.shown_as.get(&elem).and_then(|s| self.made.get(s)).map_or(&[], |m| m.buildings.as_slice())
    }

    /// The preview pieces' entities by wall element.
    pub(crate) fn entities_by_wall(&self) -> &HashMap<usize, Vec<EntityId>> {
        &self.entities
    }
}

/// How far from a wall's line the ground and buildings it is laid on reach (metres): its pieces' depth (the 8 m banks: 6), its height
/// layer's feather (4) and an attached end's building, with room to spare.
const WALL_GROUND_REACH: f64 = 30.0;

impl Tile {
    /// The walls' preview pieces: how many times they were made, and how many sets are kept (`WallPreview::stats`).
    pub fn wall_preview_stats(&self) -> (u64, usize) {
        self.wall_preview.stats()
    }

    pub fn is_wall(&self, elem: usize) -> bool {
        elem < self.tscene().doc().elements().len() && self.tscene().type_of(elem) == WALL_SPLINE
    }

    /// Whether the tile has a wall (what decides that terrain and building edits redraw the walls).
    /// Whether an export makes buildings for the tile (`wce_walls::export::lower_walls`): its walls' pieces, its roads' bridges.
    #[must_use]
    pub fn has_generated_buildings(&self) -> bool {
        self.has_walls() || self.has_road_bridges()
    }

    pub fn has_walls(&self) -> bool {
        // A combined project's variation as the scene views it (an export's is not the index's: `export_view`).
        if self.project.is_combined() {
            return !wce_walls::scene::all_walls(self.tscene()).is_empty();
        }

        if self.idx.valid {
            return self.idx.type_names.iter().any(|t| t == WALL_SPLINE);
        }

        !self.tscene().doc().elements_named(WALL_SPLINE).is_empty()
    }

    /// The x extent a wall attaches to on a building: its joints, else its logic file's box (`wce_walls::logic::joint_extent_x` on
    /// `<key>_tech.cs2.parsed`), else its model's bounds. Read once per key.
    fn frame_extent(&self, key: &str) -> Option<(f64, f64)> {
        if let Some(v) = self.wall_preview.extents.borrow().get(key) {
            return *v;
        }

        let logic = self.files.as_deref().and_then(|f| f.read(&format!("{}{key}_tech.cs2.parsed", folder(key))).ok());
        let from_logic =
            logic.and_then(|b| wce_walls::logic::joint_extent_x(&b).ok()).map(|(a, b)| (f64::from(a), f64::from(b))).filter(|(a, b)| b > a);
        let from_model =
            || self.building_model(key).filter(|m| m.ok && m.bmax.x > m.bmin.x).map(|m| (f64::from(m.bmin.x), f64::from(m.bmax.x)));
        let v = from_logic.or_else(from_model);

        // A model still loading is asked again later; a logic file's answer is kept.
        if from_logic.is_some() || self.building_model(key).is_some_and(|m| m.resolved) {
            self.wall_preview.extents.borrow_mut().insert(key.to_owned(), v);
        }

        v
    }

    /// A fort piece's ends (piece frame): from its logic file's end caps (`wce_walls::logic::ends`: the joints, the wall's direction there,
    /// the wall-walk's height), else the two ends of its frame's x extent at z = 0 (height 0, leaving along -x and +x).
    pub fn piece_ends(&self, key: &str) -> Vec<wce_walls::logic::PieceEnd> {
        if let Some(v) = self.wall_preview.ends.borrow().get(key) {
            return v.clone();
        }

        let logic = self.files.as_deref().and_then(|f| f.read(&format!("{}{key}_tech.cs2.parsed", folder(key))).ok());
        let from_caps = logic.as_deref().and_then(|b| wce_walls::logic::ends(b).ok()).filter(|e| !e.is_empty());
        let ends = from_caps.clone().unwrap_or_else(|| {
            self.frame_extent(key).map_or(vec![], |(lo, hi)| {
                vec![
                    wce_walls::logic::PieceEnd { at: [lo as f32, 0.0, 0.0], out: [-1.0, 0.0], side: [0.0, -1.0] },
                    wce_walls::logic::PieceEnd { at: [hi as f32, 0.0, 0.0], out: [1.0, 0.0], side: [0.0, -1.0] },
                ]
            })
        });

        // The fallback waits for the model's bounds; the caps' answer is kept.
        if from_caps.is_some() || logic.is_some() {
            self.wall_preview.ends.borrow_mut().insert(key.to_owned(), ends.clone());
        }

        ends
    }

    /// Piece-to-piece snapping (Phase 5g of docs/plans/tile_ted_parity.md; wce's; reviewed 2026-10-31 against the logic files): where a fort
    /// piece (a wall, tower, corner, joiner, gateway, stepped bastion) goes when it is moved to `at` (world metres) near another one's end.
    /// The ends are the pieces' end caps (`piece_ends`): the piece turns about the vertical so that the wall leaves its end straight into
    /// the other's (corners and angled joiners included), and its joint goes onto the other's, the wall-walks' heights too (a stepped
    /// bastion's high end takes the next piece 10 m up). The pair of ends nearest, within `reach` metres. The position (scene units) and
    /// the world rotation; `None` when no end is near or `elem` is no fort piece.
    pub fn snap_piece(&self, elem: usize, at: Float3, reach: f32) -> Option<WorldTransform> {
        let sc = self.tscene();
        let key = sc.get(elem, "key")?;
        if !key.to_lowercase().contains("_fort_") {
            return None;
        }

        let own_ends = self.piece_ends(&key);
        let u = self.unit();
        let own = wce_tile::world_transform::world_transform(sc, elem);
        let p = Double3::new(f64::from(at.x) * u, own.position.y, f64::from(at.z) * u);
        let heading = |x: f64, z: f64| x.atan2(z);
        let mut best: Option<(f64, WorldTransform)> = None;
        for other in sc.find_all("BUILDING_INSTANCE").into_iter().filter(|&o| o != elem && self.shown(o)) {
            let Some(other_key) =
                sc.get(other, "key").filter(|k| k.to_lowercase().contains("_fort_") && !k.to_lowercase().starts_with("wce_"))
            else {
                continue;
            };
            let ow = wce_tile::world_transform::world_transform(sc, other);
            for t in self.piece_ends(&other_key) {
                let t_at = ow.position + ow.rotation * Double3::new(f64::from(t.at[0]), f64::from(t.at[1]), f64::from(t.at[2]));
                let t_out = ow.rotation * Double3::new(f64::from(t.out[0]), 0.0, f64::from(t.out[1]));
                let t_side = ow.rotation * Double3::new(f64::from(t.side[0]), 0.0, f64::from(t.side[1]));
                for e in &own_ends {
                    // The end as it is now (under the cursor, the piece's turn kept): how near it is.
                    let now = p + own.rotation * Double3::new(f64::from(e.at[0]), 0.0, f64::from(e.at[2]));
                    let dist = (now.x - t_at.x).hypot(now.z - t_at.z) / u;
                    if dist > f64::from(reach) || best.as_ref().is_some_and(|b| dist >= b.0) {
                        continue;
                    }

                    // The turn that points the end's way against the other's, then the joints together.
                    let yaw = heading(-t_out.x, -t_out.z) - heading(f64::from(e.out[0]), f64::from(e.out[1]));
                    let rotation = Double3x3::rotation_y(yaw);

                    // The outer faces on the same side (a corner does not join head to head, turned inside out).
                    let side = rotation * Double3::new(f64::from(e.side[0]), 0.0, f64::from(e.side[1]));
                    if side.x * t_side.x + side.z * t_side.z < 0.0 {
                        continue;
                    }

                    let position = t_at - rotation * Double3::new(f64::from(e.at[0]), f64::from(e.at[1]), f64::from(e.at[2]));
                    best = Some((dist, WorldTransform { position, rotation }));
                }
            }
        }

        best.map(|b| b.1)
    }

    /// The ends of the fort buildings (`wce_walls::scene::anchors`), their frames from [`Tile::frame_extent`], a corner's from its
    /// joints ([`Tile::anchor_joints`]).
    pub fn wall_anchors(&self) -> Vec<Anchor> {
        wce_walls::scene::anchors(self.tscene(), &|k| self.frame_extent(k), &|k| self.anchor_joints(k), &|e| {
            self.shown_scale(e).map(f64::from)
        })
    }

    /// A fort piece's joints as the kit reads them (`wce_walls::kit::joints`: its end caps, else its walk's ends), read once; empty
    /// without its logic file.
    pub fn anchor_joints(&self, key: &str) -> Vec<wce_walls::logic::PieceEnd> {
        if let Some(v) = self.wall_preview.joints.borrow().get(key) {
            return v.clone();
        }

        let Some(logic) = self.files.as_deref().and_then(|f| f.read(&format!("{}{key}_tech.cs2.parsed", folder(key))).ok()) else {
            return vec![];
        };
        let joints = wce_walls::kit::joints(&logic);
        self.wall_preview.joints.borrow_mut().insert(key.to_owned(), joints.clone());
        joints
    }

    /// The wall's layout (`wce_walls::scene::layout`), `None` for an element that is not a wall or has fewer than 2 points.
    pub fn wall_layout(&self, elem: usize) -> Option<WallLayout> {
        let u = self.unit();
        let ground = |x: f64, z: f64| self.project.height_at(x / u, z / u);
        wce_walls::scene::layout(self.tscene(), elem, &self.wall_anchors(), &ground)
    }

    /// Where a wall's end goes when it is put at `world` (the document's world): on the nearest fort building end within [`SNAP`], else
    /// where it is.
    pub fn snap_wall_end(&self, world: Float3) -> Float3 {
        let u = self.unit();
        let (x, z) = (f64::from(world.x) * u, f64::from(world.z) * u);
        let best = self
            .wall_anchors()
            .into_iter()
            .map(|a| ((a.at[0] - x).hypot(a.at[2] - z), a))
            .filter(|(d, _)| *d <= SNAP)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((_, a)) => Float3::new((a.at[0] / u) as f32, world.y, (a.at[2] / u) as f32),
            None => world,
        }
    }

    /// Which pieces of a wall are door sections, and the doors skipped (`wce_walls::scene::doors`; a building's radius from its model).
    pub fn wall_doors(&self, layout: &WallLayout, all: &[wce_walls::pieces::Piece]) -> (Vec<usize>, Vec<String>) {
        let ps = all.iter().copied().filter(|p| !p.rigid).collect::<Vec<_>>();
        let u = self.unit();
        let ground = |x: f64, z: f64| self.project.height_at(x / u, z / u);
        let radius = |k: &str| {
            self.building_model(k).filter(|m| m.ok).map_or(4.0, |m| {
                let e = m.bmax - m.bmin;
                0.5 * f64::from(e.x.max(e.z))
            })
        };
        wce_walls::scene::doors(self.tscene(), layout, &ps, &ground, &radius)
    }

    /// A wall's game pieces as laid now (key, frame): a kit wall's last layout, a procedural wall's towers, bastions and caps.
    pub(crate) fn wall_game_pieces(&self, elem: usize) -> Vec<(String, wce_walls::pieces::Piece)> {
        if !self.is_wall(elem) {
            return vec![];
        }

        if !wce_walls::scene::is_procedural(self.tscene(), elem) {
            return self.wall_preview.kit_layouts.get(&elem).map_or_else(Vec::new, |l| {
                l.placed
                    .iter()
                    .map(|p| {
                        (
                            p.key.clone(),
                            wce_walls::pieces::Piece { s: (0.0, 0.0), origin: p.origin, yaw: p.yaw, scale: 1.0, base: None, rigid: true },
                        )
                    })
                    .collect()
            });
        }

        let Some(l) = self.wall_layout(elem) else { return vec![] };
        let rigid = pieces(&l.plan, l.profile).into_iter().filter(|p| p.rigid).filter_map(|p| p.base.map(|k| (k.to_owned(), p)));
        rigid.chain(wce_walls::pieces::cap_instances(&l.plan, l.profile).into_iter().map(|(k, p)| (k.to_owned(), p))).collect()
    }

    /// A wall's towers' capture locations (`wce_walls::towers`), as an export or Bake walls makes them.
    pub fn wall_tower_captures(&self, elem: usize) -> Vec<wce_walls::towers::TowerCapture> {
        let placed = self.wall_game_pieces(elem);
        if placed.is_empty() {
            return vec![];
        }

        let key = wce_walls::scene::wall_key(self.tscene(), elem).unwrap_or_else(|| format!("e{elem}"));
        let read = |k: &str| self.files.as_deref().and_then(|f| f.read(&format!("{}{k}_tech.cs2.parsed", folder(k))).ok());
        wce_walls::towers::tower_captures(&key, &placed, &read)
    }

    /// The ground changed over a rectangle of the height map's samples (`HeightField::touched_rect`: a stroke): the walls near it are laid
    /// again, as near a moved building, instead of every wall of the tile at each frame of a stroke.
    pub(crate) fn ground_changed(&mut self, rect: (u32, u32, u32, u32)) {
        let p = &self.project;
        let world = |x: u32, y: u32| [(f64::from(x) * p.mpp_x() - p.border_m()) as f32, (f64::from(y) * p.mpp_z() - p.border_m()) as f32];
        let (lo, hi) = (world(rect.0.saturating_sub(1), rect.1.saturating_sub(1)), world(rect.2 + 1, rect.3 + 1));
        self.walls_near_changed(lo, hi);
    }

    /// A wall's height layer wrote the height map over a rectangle of samples ([`Tile::layers_rect`]).
    pub(crate) fn layers_written(&mut self, r: (u32, u32, u32, u32)) {
        self.layers_rect = Some(self.layers_rect.map_or(r, |c| (c.0.min(r.0), c.1.min(r.1), c.2.max(r.2), c.3.max(r.3))));
    }

    /// The walls whose points come within [`WALL_GROUND_REACH`] of a rectangle (world x, z) are laid again (their height layers and
    /// ends follow the ground and the buildings there).
    pub(crate) fn walls_near_changed(&mut self, lo: [f32; 2], hi: [f32; 2]) {
        let u = self.unit();
        let r = WALL_GROUND_REACH as f32;
        let near = wce_walls::scene::all_walls(self.tscene())
            .into_iter()
            .filter(|&e| {
                let (pts, _) = wce_walls::scene::wall_points(self.tscene(), e);
                let w = pts.iter().map(|q| [(q[0] / u) as f32, (q[1] / u) as f32]).collect::<Vec<_>>();
                let a = w.iter().fold([f32::MAX; 2], |m, q| [m[0].min(q[0]), m[1].min(q[1])]);
                let b = w.iter().fold([f32::MIN; 2], |m, q| [m[0].max(q[0]), m[1].max(q[1])]);
                !w.is_empty() && a[0] - r <= hi[0] && b[0] + r >= lo[0] && a[1] - r <= hi[1] && b[1] + r >= lo[1]
            })
            .collect::<Vec<_>>();
        for e in near {
            self.wall_changed(e);
        }
    }

    /// The lines of a wall's layout (the document's world): the outer foot on the ground (orange), the walkway (yellow), the step sections
    /// (red uprights at their ends), the corners (magenta uprights), the attached ends (green crosses).
    pub(crate) fn wall_overlay(&self, elem: usize, o: &mut Overlay) {
        let u = self.unit();
        let w = |x: f64, y: f64, z: f64| Float3::new((x / u) as f32, (y / u) as f32, (z / u) as f32);
        let (foot, walk, step, corner, end) = (
            overlay_colour(1.0, 0.55, 0.1, 1.0),
            overlay_colour(1.0, 0.9, 0.2, 1.0),
            overlay_colour(1.0, 0.2, 0.2, 1.0),
            overlay_colour(1.0, 0.3, 1.0, 1.0),
            overlay_colour(0.3, 1.0, 0.3, 1.0),
        );

        // A kit wall: the same lines through its pieces' joints as laid (its foot on the level its layer puts the ground at), its stretches
        // straight from end to end.
        if self.is_wall(elem) && !wce_walls::scene::is_procedural(self.tscene(), elem) {
            let Some(l) = self.wall_preview.kit_layouts.get(&elem) else { return };
            let upright = |o: &mut Overlay, p: [f64; 2], level: f64, rgba: u32| {
                o.line(w(p[0], level, p[1]), w(p[0], level + l.walk + 2.0, p[1]), rgba)
            };
            for p in l.placed.iter().filter(|p| p.joints[0] != p.joints[1]) {
                let (a, b) = (p.joints[0], p.joints[1]);
                o.line(w(a[0], p.levels[0] + 0.2, a[1]), w(b[0], p.levels[1] + 0.2, b[1]), foot);
                o.line(w(a[0], p.levels[0] + l.walk, a[1]), w(b[0], p.levels[1] + l.walk, b[1]), walk);
                if p.role == wce_walls::kit::Role::Step {
                    upright(o, a, p.levels[0], step);
                    upright(o, b, p.levels[1], step);
                }
            }

            for st in &l.stretches {
                o.line(w(st.from[0], st.from_level + l.walk, st.from[1]), w(st.to[0], st.to_level + l.walk, st.to[1]), walk);
            }

            self.tower_capture_lines(elem, o);

            let ends = [l.placed.first().map(|p| (p.joints[0], p.levels[0])), l.placed.last().map(|p| (p.joints[1], p.levels[1]))];
            for (k, e) in ends.into_iter().enumerate() {
                if let (Some(_), Some((p, level))) = (l.attached[k], e) {
                    let r = 2.0;
                    o.line(w(p[0] - r, level + l.walk + 0.3, p[1]), w(p[0] + r, level + l.walk + 0.3, p[1]), end);
                    o.line(w(p[0], level + l.walk + 0.3, p[1] - r), w(p[0], level + l.walk + 0.3, p[1] + r), end);
                    upright(o, p, level, end);
                }
            }

            return;
        }

        let Some(l) = self.wall_layout(elem) else { return };

        let s = &l.plan.samples;
        for p in s.windows(2) {
            let (a, b) = (p[0], p[1]);
            o.line(w(a.foot[0], a.ground + 0.2, a.foot[1]), w(b.foot[0], b.ground + 0.2, b.foot[1]), foot);
            o.line(
                w(a.centre[0], a.level + l.profile.walkway, a.centre[1]),
                w(b.centre[0], b.level + l.profile.walkway, b.centre[1]),
                walk,
            );
        }

        let at = |d: f64| s.iter().min_by(|a, b| (a.s - d).abs().total_cmp(&(b.s - d).abs())).copied();
        let upright = |o: &mut Overlay, d: f64, rgba: u32| {
            if let Some(sm) = at(d) {
                o.line(w(sm.centre[0], sm.level, sm.centre[1]), w(sm.centre[0], sm.level + l.profile.walkway + 2.0, sm.centre[1]), rgba);
            }
        };

        for st in &l.plan.steps {
            upright(o, st.s.0, step);
            upright(o, st.s.1, step);
        }

        for &(d, _) in &l.plan.corners {
            upright(o, d, corner);
        }

        self.tower_capture_lines(elem, o);
        for a in l.ends.iter().flatten() {
            let r = 2.0;
            o.line(w(a.at[0] - r, a.at[1] + 0.3, a.at[2]), w(a.at[0] + r, a.at[1] + 0.3, a.at[2]), end);
            o.line(w(a.at[0], a.at[1] + 0.3, a.at[2] - r), w(a.at[0], a.at[1] + 0.3, a.at[2] + r), end);
            o.line(w(a.at[0], a.at[1], a.at[2]), w(a.at[0], a.at[1] + l.profile.walkway + 2.0, a.at[2]), end);
        }
    }
}

impl Tile {
    /// A wall's towers' capture locations (cyan rectangles over the walk behind each tower), with an upright at each one's middle.
    fn tower_capture_lines(&self, elem: usize, o: &mut Overlay) {
        let u = self.unit();
        let w = |x: f64, y: f64, z: f64| Float3::new((x / u) as f32, (y / u) as f32, (z / u) as f32);
        let colour = overlay_colour(0.3, 0.85, 1.0, 1.0);
        for c in self.wall_tower_captures(elem) {
            let y = c.at[1] + 0.3;
            for k in 0..c.ring.len() {
                let (a, b) = (c.ring[k], c.ring[(k + 1) % c.ring.len()]);
                o.line(w(a[0], y, a[1]), w(b[0], y, b[1]), colour);
            }

            o.line(w(c.at[0], y, c.at[2]), w(c.at[0], y + 6.0, c.at[2]), colour);
        }
    }

    /// The wall changed (or its ground, or what it is attached to): its preview pieces are made again once it has been left alone for
    /// [`PREVIEW_DELAY`].
    pub(crate) fn wall_changed(&mut self, elem: usize) {
        self.wall_preview.pending.insert(elem, Instant::now());
    }

    /// The elements were renumbered: what is kept by wall follows.
    pub(crate) fn walls_shifted(&mut self, map: &super::shift::ElementMap) {
        map.keys(&mut self.wall_preview.entities);
        map.keys(&mut self.wall_preview.shown_as);
        map.keys(&mut self.wall_preview.pending);
        map.keys(&mut self.wall_preview.jobs);
        map.keys(&mut self.wall_preview.kit_layouts);
        map.set(&mut self.wall_preview.all_levels);
    }

    /// A wall's signature with whether its pieces are made with every level (from the first time its `destruction_preview` is above 0
    /// on): its pieces of the intact level alone are not those.
    pub(super) fn levels_mark(&mut self, elem: usize, signature: u64) -> u64 {
        if self.destruction_preview(elem) > 0 {
            self.wall_preview.all_levels.insert(elem);
        }

        if self.wall_preview.all_levels.contains(&elem) { signature ^ 0x9e37_79b9_7f4a_7c15 } else { signature }
    }

    /// The signature a wall's pieces are made under (`full`: `levels_mark`'s), given the one it shows (`before`): a draft's
    /// (`DRAFT_MARK`) while something is dragged and the wall changed. A wall that did not change keeps its pieces whatever is dragged:
    /// the walls near an edit are laid again with it (its ground, a polygon's refresh), and every one was made again as a draft, then in
    /// full when the drag ended (user, 2026-12-07: the walls 250 m around the one edited were remade).
    pub(super) fn draft_mark(&self, full: u64, before: Option<u64>) -> u64 {
        if self.drag_open && before != Some(full) { full ^ DRAFT_MARK } else { full }
    }

    /// Every wall's preview is made again (the layer was cleared, or the ground changed).
    pub(crate) fn walls_changed(&mut self) {
        let walls =
            (0..self.tscene().doc().elements().len()).filter(|&e| self.is_wall(e) && self.tscene().in_variation(e)).collect::<Vec<_>>();
        let now = Instant::now();
        for e in walls {
            self.wall_preview.pending.insert(e, now);
        }
    }

    /// The preview entities are gone with the layer (and the walls' indices may have moved): every wall's preview is put back (its pieces
    /// made again only when what they are made from changed).
    pub(crate) fn wall_preview_cleared(&mut self) {
        self.wall_preview.entities.clear();
        self.wall_preview.shown_as.clear();
        self.wall_preview.pending.clear();
        self.wall_preview.jobs.clear();
        self.wall_preview.kit_layouts.clear();
        self.walls_changed();
    }

    /// What a wall's pieces are made from: its layout (the points, the levels on the ground, the ends and what they are attached to), its
    /// door sections, and the ground across its band (the pieces' feet are stretched down to it).
    pub(super) fn wall_signature(&self, layout: &WallLayout, doors: &[usize]) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{layout:?}").hash(&mut h);
        doors.hash(&mut h);
        let u = self.unit();
        for sm in &layout.plan.samples {
            let across = [-sm.dir[1], sm.dir[0]];
            for k in -4..=4 {
                let d = f64::from(k) * 5.0;
                let ground = self.project.height_at((sm.centre[0] + across[0] * d) / u, (sm.centre[1] + across[1] * d) / u);
                ((ground * 1000.0).round() as i64).hash(&mut h);
            }
        }

        h.finish()
    }

    /// The pieces made under signatures no wall shows any more go, and the files of those no other set kept has (a piece taken again is
    /// in several).
    pub(super) fn drop_unused_wall_pieces(&mut self) {
        let wp = &mut self.wall_preview;
        let unused = wp.made.keys().filter(|s| !wp.shown_as.values().any(|v| v == *s)).copied().collect::<Vec<_>>();
        let gone = unused.into_iter().flat_map(|sig| wp.made.remove(&sig).map(|m| m.keys).unwrap_or_default()).collect::<HashSet<_>>();
        if gone.is_empty() {
            return;
        }

        let kept = wp.made.values().flat_map(|m| m.keys.iter()).collect::<HashSet<_>>();
        let gone = gone.into_iter().filter(|k| !kept.contains(k)).collect::<Vec<_>>();
        for key in gone {
            self.wall_preview.pieces.remove(&key);
            wce_vfs::generated::remove_prefix(&folder(&key));
            self.tech_forget(&key);
        }
    }

    /// Per frame: puts the pieces made off the editor's thread on the scene, and makes again the previews of the walls left alone long
    /// enough.
    pub(crate) fn update_wall_previews(&mut self, scene: &mut RenderScene) {
        self.take_wall_jobs(scene);
        if self.wall_preview.swept != self.structure_version && !self.stroke_open {
            self.wall_preview.swept = self.structure_version;
            self.sweep_wall_ground();
        }

        // The drag is over: the drafts made in full, at once.
        let now = Instant::now();
        if !self.drag_open && !self.wall_preview.drafts.is_empty() {
            let at = now.checked_sub(PREVIEW_DELAY).unwrap_or(now);
            for e in std::mem::take(&mut self.wall_preview.drafts) {
                self.wall_preview.pending.insert(e, at);
            }
        }

        if self.wall_preview.pending.is_empty() || self.stroke_open {
            return;
        }

        // While dragging, no wait: a wall's next draft as soon as the one being made is done (the layout dragged on meanwhile is taken
        // then).
        let (drag, delay) = if self.drag_open { (true, Duration::ZERO) } else { (false, PREVIEW_DELAY) };
        let wp = &self.wall_preview;
        let due = wp
            .pending
            .iter()
            .filter(|(e, t)| now.duration_since(**t) >= delay && !(drag && wp.jobs.contains_key(e)))
            .map(|(e, _)| *e)
            .collect::<Vec<_>>();
        for e in due {
            self.wall_preview.pending.remove(&e);
            self.make_wall_preview(scene, e);
        }
    }

    /// The base wall's files, read once.
    pub(super) fn wall_base(&mut self, key: &str) -> Option<Arc<BuildingFiles>> {
        if let Some(b) = self.wall_preview.bases.get(key) {
            return b.clone();
        }

        let read = self.files.as_deref().and_then(|f| match BuildingFiles::read_files(f, key) {
            Ok(b) => Some(Arc::new(b)),
            Err(err) => {
                wce_foundation::log::warn(format!("wall preview: base {key}: {err}"));
                None
            }
        });
        self.wall_preview.bases.insert(key.to_owned(), read.clone());
        read
    }

    /// The wall's preview pieces: its old ones removed, a piece per stretch of the layout made from the base (its intact meshes) and
    /// drawn where it goes. A hidden wall (or one that is no longer a wall) has none.
    fn make_wall_preview(&mut self, scene: &mut RenderScene, elem: usize) {
        let before = self.wall_preview.shown_as.get(&elem).copied();
        self.make_wall_pieces(scene, elem);
        // Other pieces: the technology overlay draws theirs.
        if self.wall_preview.shown_as.get(&elem).copied() != before {
            self.tech_wall_changed(elem);
        }
    }

    fn make_wall_pieces(&mut self, scene: &mut RenderScene, elem: usize) {
        // What was being made for it is wanted only if it is made again the same (`spawn_wall_job`).
        self.wall_preview.parked = self.wall_preview.jobs.remove(&elem).map(|j| (elem, j));
        self.make_wall_pieces_now(scene, elem);
        self.wall_preview.parked = None;
    }

    fn make_wall_pieces_now(&mut self, scene: &mut RenderScene, elem: usize) {
        self.wall_preview.kit_layouts.remove(&elem);

        // A wall of kit pieces (*Procedural* off): laid with the game's own pieces (kit_walls.rs).
        if self.is_wall(elem) && !wce_walls::scene::is_procedural(self.tscene(), elem) {
            self.make_kit_wall_pieces(scene, elem);
            return;
        }

        // A procedural one has no height layer: a kit wall's it was goes (rule 4).
        self.sweep_wall_ground();

        let before = self.wall_preview.shown_as.remove(&elem);
        let ids = self.wall_preview.entities.remove(&elem).unwrap_or_default();
        let layout = self.wall_layout(elem).filter(|_| self.is_wall(elem) && self.shown(elem));
        let signature = layout.as_ref().map(|l| {
            let ps = pieces(&l.plan, l.profile).into_iter().filter(|p| !p.rigid).collect::<Vec<_>>();
            self.wall_signature(l, &self.wall_doors(l, &ps).0)
        });
        let signature = signature.map(|s| self.levels_mark(elem, s)).map(|s| self.draft_mark(s, before));

        // As it was: its pieces stay where they are (at its destruction level, `sync_generated`).
        if let Some(sig) = signature.filter(|s| Some(s) == before.as_ref() && !ids.is_empty()) {
            self.wall_preview.entities.insert(elem, ids);
            self.wall_preview.shown_as.insert(elem, sig);
            self.sync_generated(scene, elem);
            return;
        }

        let (Some(layout), Some(signature)) = (layout, signature) else {
            self.forget_generated(scene, elem);
            for id in ids {
                scene.remove(id);
            }

            self.drop_unused_wall_pieces();
            return;
        };

        // Made before (an edit elsewhere, the tile published again, an undo): the same pieces again.
        if self.show_made_wall_pieces(scene, elem, signature, &ids) {
            return;
        }

        // The old pieces stay on the scene until the new ones are made.
        self.wall_preview.entities.insert(elem, ids);
        if let Some(b) = before {
            self.wall_preview.shown_as.insert(elem, b);
        }

        let doors = self.wall_doors(&layout, &pieces(&layout.plan, layout.profile)).0;
        self.spawn_wall_job(elem, signature, layout.profile, vec![(layout.plan, doors)], vec![]);
    }

    /// A wall's pieces made off the editor's thread (`take_wall_jobs` puts them on the scene under `signature`): those of each plan (with
    /// its door sections, by index among its warped pieces), made from the profile's base and warped; the game's pieces placed as they are
    /// (the plans' caps, towers and bastions, and `rigid`: a kit wall's pieces) drawn whole.
    pub(super) fn spawn_wall_job(
        &mut self,
        elem: usize,
        signature: u64,
        profile: &'static wce_walls::profile::Profile,
        plans: Vec<(wce_walls::solver::Plan, Vec<usize>)>,
        rigid: Vec<(String, wce_walls::pieces::Piece)>,
    ) {
        // Already being made.
        if let Some((e, job)) = self.wall_preview.parked.take()
            && e == elem
            && job.signature == signature
        {
            self.wall_preview.jobs.insert(elem, job);
            return;
        }

        let Some(base) = self.wall_base(profile.key) else { return };
        let (up, down) = (self.wall_base(profile.step_up), self.wall_base(profile.step_down));
        let door = (!profile.door.is_empty()).then(|| self.wall_base(profile.door)).flatten();

        // Per plan, the pieces warped; the pieces made from another building (whole steps), and the game's pieces placed as they are (caps,
        // towers, bastions).
        let mut caps = rigid;
        let mut jobs = vec![];
        for (plan, doors) in plans {
            let (whole, ps): (Vec<_>, Vec<_>) = pieces(&plan, profile).into_iter().partition(|p| p.rigid);
            caps.extend(wce_walls::pieces::cap_instances(&plan, profile).into_iter().map(|(k, p)| (k.to_owned(), p)));
            caps.extend(whole.into_iter().filter_map(|p| p.base.map(|k| (k.to_owned(), p))));
            jobs.push((plan, doors, ps));
        }

        let mut own: HashMap<String, Arc<BuildingFiles>> = HashMap::new();
        for k in jobs
            .iter()
            .flat_map(|j| j.2.iter().filter_map(|p| p.base))
            .chain(caps.iter().map(|c| c.0.as_str()))
            .map(str::to_owned)
            .collect::<Vec<_>>()
        {
            if !own.contains_key(&k)
                && let Some(b) = self.wall_base(&k)
            {
                own.insert(k, b);
            }
        }

        let u = self.unit();
        let ground = super::jobs::Ground::of(&self.project);
        // A draft while something is dragged: the intact meshes' nearest level of detail, no logic file. Else every level and the
        // collapses once the wall was shown destroyed; its intact meshes alone until then.
        let draft = self.drag_open;
        let only_level = (draft || !self.wall_preview.all_levels.contains(&elem)).then_some(1);
        if draft {
            self.wall_preview.drafts.insert(elem);
        }

        self.wall_preview.revision += 1;
        let revision = self.wall_preview.revision;
        let salt = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (self.wall_preview.salt, only_level, draft).hash(&mut h);
            h.finish()
        };

        // The pieces kept, which a piece that comes out the same is taken from.
        let known = self.wall_preview.pieces.iter().map(|(k, e)| (e.probe.clone(), k.clone())).collect::<Vec<_>>();
        let cancel = Arc::new(AtomicBool::new(false));

        // The pieces, off the editor's thread, each on a thread of the pool: each probed, and the base's meshes (and logic) warped for
        // those no piece kept (or made before it) stands for.
        let (job_own, job_door, job_cancel) = (own.clone(), door.clone(), cancel.clone());
        let job = super::jobs::spawn("wall pieces", move || {
            use rayon::prelude::*;

            wce_foundation::wce_prof!("tile.wall_pieces");
            let ground = |x: f64, z: f64| ground.height_at(x / u, z / u);
            let steps = StepFiles { up: up.as_deref(), down: down.as_deref() };
            let stopped = || job_cancel.load(Ordering::Relaxed);
            let tasks = jobs
                .iter()
                .enumerate()
                .flat_map(|(k, (plan, doors, ps))| ps.iter().enumerate().map(move |(i, &piece)| (k, i, plan, doors, piece)))
                .collect::<Vec<_>>();
            // What a piece is made from: its own building, a door section, or the wall's base.
            let from = |piece: &Piece, doors: &[usize], i: usize| -> (&str, &BuildingFiles) {
                match (piece.base.and_then(|b| job_own.get(b).map(|f| (b, f.as_ref()))), &job_door) {
                    (Some((b, f)), _) => (b, f),
                    (None, Some(d)) if doors.contains(&i) => (profile.door, d.as_ref()),
                    _ => (profile.key, base.as_ref()),
                }
            };

            let probes = tasks
                .par_iter()
                .map(|&(_, i, plan, doors, piece)| {
                    (!stopped())
                        .then(|| Arc::new(piece_probe(&PieceWarp::new(plan, profile, piece, &ground), from(&piece, doors, i).0, salt)))
                })
                .collect::<Option<Vec<_>>>()?;

            // Each piece's key: a kept one's (or one made earlier here) when it matches, else a new one to make.
            let mut fresh: Vec<(Arc<PieceProbe>, String)> = vec![];
            let mut keys = Vec::with_capacity(tasks.len());
            for (&(k, i, ..), probe) in tasks.iter().zip(&probes) {
                if let Some((_, key)) = known.iter().chain(&fresh).find(|(p, _)| p.matches(probe)) {
                    keys.push((key.clone(), false));
                    continue;
                }

                let key =
                    if k == 0 { format!("wce_preview_{elem}_{revision}_{i}") } else { format!("wce_preview_{elem}_{revision}_{k}_{i}") };
                fresh.push((probe.clone(), key.clone()));
                keys.push((key, true));
            }

            let made = tasks
                .par_iter()
                .zip(&keys)
                .map(|(&(_, i, plan, doors, piece), (key, new))| {
                    if !new {
                        return Some(None);
                    }

                    if stopped() {
                        return None;
                    }

                    // One call per piece made (the others were taken from those kept): `profile` counts them.
                    wce_foundation::wce_prof!("tile.wall_piece_made");
                    let warp = PieceWarp::new(plan, profile, piece, &ground);
                    match make_piece_with(from(&piece, doors, i).1, key, &warp, steps, !draft, only_level, draft.then_some(1)) {
                        Ok(files) => Some(Some(files)),
                        Err(err) => {
                            wce_foundation::log::warn(format!("wall preview: piece {i}: {err}"));
                            Some(None)
                        }
                    }
                })
                .collect::<Option<Vec<_>>>()?;

            // A piece that could not be made leaves out the others that were to take it.
            let failed =
                keys.iter().zip(&made).filter(|((_, new), f)| *new && f.is_none()).map(|((k, _), _)| k.clone()).collect::<HashSet<_>>();
            Some(
                tasks
                    .iter()
                    .zip(keys)
                    .zip(probes)
                    .zip(made)
                    .filter(|(((_, (key, _)), _), _)| !failed.contains(key))
                    .map(|(((t, (key, _)), probe), files)| MadePiece { key, piece: t.4, probe, files })
                    .collect(),
            )
        });

        self.wall_preview.jobs.insert(elem, WallJob { job, signature, caps, own, draft, cancel });
    }

    /// The walls' pieces made off the editor's thread, put on the scene in place of the old ones.
    fn take_wall_jobs(&mut self, scene: &mut RenderScene) {
        let done = self
            .wall_preview
            .jobs
            .iter()
            .filter_map(|(&e, j)| match j.job.poll() {
                super::jobs::Poll::Running => None,
                super::jobs::Poll::Done(made) => Some((e, made)),
                super::jobs::Poll::Failed => Some((e, None)),
            })
            .collect::<Vec<_>>();
        for (elem, made) in done {
            let Some(job) = self.wall_preview.jobs.remove(&elem) else { continue };
            let Some(made) = made else {
                wce_foundation::log::warn(format!("wall preview: wall {elem}: its pieces could not be made"));
                continue;
            };

            // A kept piece it took was let go meanwhile (another wall's set dropped): made again, without it.
            if made.iter().any(|m| {
                m.files.is_none()
                    && !self.wall_preview.pieces.contains_key(&m.key)
                    && !made.iter().any(|n| n.key == m.key && n.files.is_some())
            }) {
                let now = Instant::now();
                self.wall_preview.pending.insert(elem, now.checked_sub(PREVIEW_DELAY).unwrap_or(now));
                continue;
            }

            let before = self.wall_preview.shown_as.get(&elem).copied();
            for id in self.wall_preview.entities.remove(&elem).unwrap_or_default() {
                scene.remove(id);
            }

            self.show_wall_pieces(scene, elem, job.signature, made, &job.caps, &job.own, job.draft);
            if Some(job.signature) != before {
                self.tech_wall_changed(elem);
            }
        }
    }

    /// The pieces made before under `signature` (an edit elsewhere, the tile published again, an undo) put on the scene again for a wall,
    /// in place of its entities `old`; false (nothing done) when none were.
    pub(super) fn show_made_wall_pieces(&mut self, scene: &mut RenderScene, elem: usize, signature: u64, old: &[EntityId]) -> bool {
        let Some(made) = self.wall_preview.made.get(&signature).cloned() else { return false };
        for &id in old {
            scene.remove(id);
        }

        let source = self.source(super::item_of(elem));
        let mut generated = vec![];
        let ids = made
            .models
            .into_iter()
            .map(|(world, model, lod)| {
                let world = self.on_context_lf(world);
                let id = scene.add(
                    self.layer,
                    world,
                    Payload::MeshInstance(MeshInstance { model: model.clone(), lod, ..Default::default() }),
                    source,
                );
                generated.push((id, world, model));
                id
            })
            .collect();
        self.wall_preview.entities.insert(elem, ids);
        self.show_generated(scene, elem, generated);
        self.wall_preview.shown_as.insert(elem, signature);
        self.drop_unused_wall_pieces();
        true
    }

    /// A wall's pieces put on the scene, and kept by their signature: those made (their files published, or a kept piece's taken), and
    /// its caps as they are. A draft's pieces have their nearest level of detail alone: the renderer is not to pick one.
    #[allow(clippy::too_many_arguments)] // What a job gave and how it was made; a struct for one call would only rename them.
    pub(super) fn show_wall_pieces(
        &mut self,
        scene: &mut RenderScene,
        elem: usize,
        signature: u64,
        made: Vec<MadePiece>,
        caps: &[(String, wce_walls::pieces::Piece)],
        own: &HashMap<String, Arc<BuildingFiles>>,
        draft: bool,
    ) {
        let u = self.unit();
        let source = self.source(super::item_of(elem));
        let mut ids = vec![];
        let mut keys = vec![];
        let mut models = vec![];
        let mut buildings = vec![];
        for MadePiece { key, piece, probe, files } in made {
            let wt = WorldTransform {
                position: Double3::new(piece.origin[0], piece.origin[1], piece.origin[2]),
                rotation: euler_matrix(Double3::new(-piece.yaw, 0.0, 0.0)),
            };
            let world = matrix_of(&wt, u, Some(Double3::new(1.0 / u, 1.0 / u, 1.0 / u)));
            if let Some(files) = files {
                let mut paths = vec![];
                for (path, bytes) in files.into_pack_files() {
                    if path.ends_with(".rigid_model_v2") {
                        paths.push(path.clone());
                    }

                    wce_vfs::generated::put(&path, bytes);
                }

                self.wall_preview.pieces.insert(key.clone(), PieceEntry { probe, models: paths });
            }

            let paths = self.wall_preview.pieces.get(&key).map(|e| e.models.clone()).unwrap_or_default();
            for model in paths {
                ids.push(scene.add(
                    self.layer,
                    self.on_context_lf(world),
                    Payload::MeshInstance(MeshInstance { model: model.clone(), lod: !draft, ..Default::default() }),
                    source,
                ));
                models.push((world, model, !draft));
            }

            buildings.push((world, key.clone()));
            keys.push(key);
        }

        // The caps as they are: their intact meshes from the game's files.
        for (key, piece) in caps {
            let (key, piece) = (key.as_str(), *piece);
            let Some(files) = own.get(key) else { continue };
            let wt = WorldTransform {
                position: Double3::new(piece.origin[0], piece.origin[1], piece.origin[2]),
                rotation: euler_matrix(Double3::new(-piece.yaw, 0.0, 0.0)),
            };
            let world = matrix_of(&wt, u, Some(Double3::new(1.0 / u, 1.0 / u, 1.0 / u)));
            buildings.push((world, key.to_owned()));
            for name in files.files.keys().filter(|n| wce_walls::building::is_piece_mesh(n) && wce_walls::pieces::level_of(n) == 1) {
                let model = format!("{}{name}", folder(key));
                ids.push(scene.add(
                    self.layer,
                    self.on_context_lf(world),
                    Payload::MeshInstance(MeshInstance { model: model.clone(), lod: true, ..Default::default() }),
                    source,
                ));
                models.push((world, model, true));
            }
        }

        // At its destruction level (collapse.rs): the models drawn are the entities', one for one.
        let generated = ids.iter().zip(&models).map(|(&id, (world, model, _))| (id, self.on_context_lf(*world), model.clone())).collect();
        self.show_generated(scene, elem, generated);
        self.wall_preview.entities.insert(elem, ids);
        self.wall_preview.shown_as.insert(elem, signature);
        self.wall_preview.made.insert(signature, Made { models, keys, buildings });
        self.wall_preview.made_count += 1;
        self.drop_unused_wall_pieces();
    }
}
