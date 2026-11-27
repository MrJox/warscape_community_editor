//! The sight points' views shaded on the ground (`wce_tile::sight`, docs/editor.md, "Sight points"), and the firing positions' check.
//!
//! A sight point without a unit shows what it sees (green: a man there is seen whole, amber: his head only, red: not at all; nothing past
//! its range). With a unit (`sight_unit`, one that shoots) it shows what the unit can shoot from there, within its projectile's range:
//! green where a shot lands and the man is seen, amber where only an arc lands there (he is not seen), red where nothing gets there. The
//! visible points' views are one, drawn as the polygon areas are (`cover.rs`): each colour's cells (single cells of another colour
//! folded in first) blurred a little and cut at a half by marching squares over the cover's lattice, the pieces filled and the edges
//! drawn as ribbons on the cover over the ground (over the roofs too while the polygons go over the buildings).
//!
//! The firing check (`TileDisplay::firing_unit`): every firing position of the shown buildings and walls (their formation lines that shoot,
//! `tech::FIRING_ACTIONS`), sampled every [`FIRING_STEP`] metres, with how much of the ground in front of it (within the range and
//! `wce_tile::sight::FIRING_ARC` of its facing) the unit reaches from there; drawn over the lines, green to red.
//!
//! What hides is taken from the tile as it is drawn: its heights, the building pieces' tops (`ModelTop`, as the polygons' covers use them)
//! and the trees drawn (the generated list and the static instances: a column over each one's footprint, from its model's bounds). The work
//! is done on a thread of its own: the grid of what hides is made again once the tile has been still for a moment after a change of it, the
//! views at once when only the sight points changed (a dragged point follows the mouse).

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use rayon::prelude::*;
use wce_foundation::math::{Float3, Float4x4};
use wce_foundation::wce_prof;
use wce_scene::model_top::ModelTop;
use wce_scene::render_scene::{EntityId, Overlay, Payload, RenderScene, overlay_colour};
use wce_tile::new_instances::{SIGHT_EYE, SIGHT_POINT, SIGHT_RANGE, SIGHT_TARGET, SIGHT_UNIT, sight_value};
use wce_tile::sight::{Counts, Grid, Observer, Projectile, Seen, combine, coverage, reach, viewshed};

use super::tech::FiringLine;
use super::{Job, JobPoll, TERRAIN, Tile};

/// About this many cells along the tile's longer side (no finer than a metre): 768 on an 8 x 8 tile, 1.33 m cells.
const CELLS: usize = 768;

/// How long the tile must stay as it is after a change before the grid of what hides is made again.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// How strong the areas' fill is, and their edges' ribbons and lines.
const FILL_ALPHA: f32 = 0.38;
const EDGE_ALPHA: f32 = 0.55;
const LINE_ALPHA: f32 = 0.8;

/// How far each colour's share of the cells is blurred (cells either way, twice) before its edge is cut at a half: how much its corners
/// round off.
const BLUR_CELLS: usize = 1;

/// A tree's column: this share of its model's width (the crown is not a box, and its edges let light through), from this far over its foot.
const CROWN_WIDTH: f32 = 0.7;
const CROWN_FOOT_M: f32 = 0.3;

/// A firing line is looked at every this many metres (once at least, at its middle).
pub const FIRING_STEP: f32 = 2.0;

/// Where a man on a firing line shoots from: this high over the line (ASSUMPTION: the line is at his feet, as the walls' walkways have them).
pub const FIRING_EYE: f32 = 1.7;

/// The men shot at on the ground: this tall.
const FIRING_TARGET: f32 = 1.8;

/// About this many cells along the range of the ground a firing position's check looks at (coarser past it).
const FIRING_CELLS: f32 = 40.0;

/// A firing position whose shooter has this much more over his head (metres) is under a roof (a tower's window, a gatehouse): the grid
/// of what hides has the roof's top there, so it can't say what he shoots at through his window.
pub const FIRING_ROOF_M: f32 = 1.0;

/// A firing position reaching at least this share of the ground in front of it is good, under the second poor (between: so-so).
pub const FIRING_GOOD: f32 = 0.75;
pub const FIRING_POOR: f32 = 0.4;

/// A visible sight point: its element, where and how it looks, and the unit it shoots as (its projectile, when the unit shoots).
#[derive(Clone, Debug, PartialEq)]
pub struct SightPoint {
    pub elem: usize,
    pub observer: Observer,
    pub unit: String,
    pub projectile: Option<Projectile>,
}

/// What a sight point sees (or its unit reaches), as the last views were worked out.
#[derive(Clone, Debug, PartialEq)]
pub struct SightView {
    pub point: SightPoint,
    pub counts: Counts,
}

/// A firing position looked at: where, which way, its element, and how many of the cells in front of it the unit reaches (of those looked
/// at).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FiringSample {
    pub at: Float3,
    pub along: Float3,
    pub facing: [f32; 2],
    pub elem: usize,
    pub hit: usize,
    pub all: usize,

    /// Under a roof ([`FIRING_ROOF_M`]): not looked at.
    pub covered: bool,
}

impl FiringSample {
    /// The share of the ground in front reached; none when there is no ground in front within the range (it faces off the tile) or it
    /// is under a roof.
    pub fn share(&self) -> Option<f32> {
        (self.all > 0 && !self.covered).then(|| self.hit as f32 / self.all as f32)
    }
}

/// The firing positions' check of a unit.
#[derive(Clone, Debug, Default)]
pub struct FiringCheck {
    pub unit: String,
    pub high_arc: bool,
    pub samples: Vec<FiringSample>,
}

impl FiringCheck {
    /// How many positions are good, so-so and poor ([`FIRING_GOOD`], [`FIRING_POOR`]), how many face no ground, and how many are under
    /// a roof.
    pub fn classes(&self) -> [usize; 5] {
        let mut out = [0; 5];
        for s in &self.samples {
            out[match s.share() {
                _ if s.covered => 4,
                Some(f) if f >= FIRING_GOOD => 0,
                Some(f) if f >= FIRING_POOR => 1,
                Some(_) => 2,
                None => 3,
            }] += 1;
        }

        out
    }
}

/// What the views were worked out from and what they gave.
struct Done {
    grid: Arc<Grid>,
    env: u64,
    observers: u64,
    firing_key: u64,
    areas: Arc<Overlay>,
    views: Vec<SightView>,
    firing: Option<Arc<FiringCheck>>,
    seconds: f64,
}

/// What hides, to be made into a grid on the job's thread.
struct Parts {
    cell: f32,
    nx: usize,
    nz: usize,
    ground: Vec<f32>,
    solids: Vec<(Arc<ModelTop>, Float4x4)>,
    crowns: Vec<[f32; 5]>,
}

impl Parts {
    fn grid(self) -> Grid {
        let ground = self.ground;
        let nx = self.nx;
        let mut g = Grid::new(0.0, 0.0, self.cell, self.nx, self.nz, &|x, z| {
            let (i, j) = ((x / self.cell) as usize, (z / self.cell) as usize);
            ground[j * nx + i]
        });
        for (top, world) in &self.solids {
            top.for_each_world_point(world, |p| g.raise(p.x, p.z, p.y));
        }

        for &[x, z, r, lo, hi] in &self.crowns {
            g.add_crown(x, z, r, lo, hi);
        }

        g
    }
}

/// The tile's sight views: the last ones worked out, the one running, and what the next one waits for.
#[derive(Default)]
pub(crate) struct SightState {
    done: Option<Done>,
    job: Option<Job<Done>>,

    /// The tree models' bounds (model space), asked for at the next [`Tile::poll_tree_bounds`]: `None` for a model without any.
    bounds: HashMap<String, Option<(Float3, Float3)>>,
    bounds_wanted: BTreeSet<String>,

    /// The units that shoot and their projectiles (`Tile::set_sight_missiles`, from the game's tables).
    missiles: Arc<HashMap<String, Projectile>>,

    /// What hides changed (its key) and since when.
    pending: Option<(u64, std::time::Instant)>,

    /// What the inputs were when the view shown was last found to be theirs (`Tile::update_sight`), and whether a view is shown.
    gate: Option<u64>,
    shown: bool,

    /// The firing check's lines drawn, and of which check.
    firing_entity: EntityId,
    firing_drawn: Option<usize>,

    /// The views' areas drawn, and of which views.
    areas_entity: EntityId,
    areas_drawn: Option<usize>,
}

impl Tile {
    /// The units that shoot, by key, with their projectiles: what a sight point's and the firing check's unit names.
    pub fn set_sight_missiles(&mut self, missiles: Arc<HashMap<String, Projectile>>) {
        self.sight.missiles = missiles;
    }

    /// The units that shoot, as given.
    pub fn sight_missiles(&self) -> Arc<HashMap<String, Projectile>> {
        self.sight.missiles.clone()
    }

    /// Whether the units' projectiles are known yet.
    pub fn sight_missiles_known(&self) -> bool {
        !self.sight.missiles.is_empty()
    }

    /// A unit's projectile, when it shoots (the high arc as the display says).
    pub fn sight_missile(&self, unit: &str) -> Option<Projectile> {
        self.sight.missiles.get(unit).map(|p| Projectile { high_arc: self.display.sight_high_arc, ..*p })
    }

    /// The visible sight points, in the scene's order: a point with a unit that shoots looks as far as its projectile goes.
    pub fn sight_points(&self) -> Vec<SightPoint> {
        let sc = self.tscene();
        let value = |e: usize, attr: &str| sight_value(attr, sc.get(e, attr).as_deref());
        self.instances
            .iter()
            .copied()
            .filter(|&e| sc.type_of(e) == SIGHT_POINT && self.shown(e))
            .map(|e| {
                let p = self.world_position(e);
                let unit = sc.get(e, SIGHT_UNIT).unwrap_or_default().trim().to_owned();
                let projectile = self.sight_missile(&unit);
                let observer = Observer {
                    x: p.x,
                    z: p.z,
                    eye: value(e, SIGHT_EYE).max(0.0),
                    target: value(e, SIGHT_TARGET).max(0.0),
                    range: projectile.map_or_else(|| value(e, SIGHT_RANGE).max(0.0), |p| p.range),
                };
                SightPoint { elem: e, observer, unit, projectile }
            })
            .collect()
    }

    /// The views last worked out (none yet: still working, or no sight point), and how long they took (seconds).
    pub fn sight_views(&self) -> Option<(&[SightView], f64)> {
        self.sight.done.as_ref().map(|d| (d.views.as_slice(), d.seconds))
    }

    /// What `elem` (a sight point) sees, when the views worked out are of it as it is now.
    pub fn sight_view(&self, elem: usize) -> Option<SightView> {
        let now = self.sight_points().into_iter().find(|p| p.elem == elem)?;
        self.sight.done.as_ref()?.views.iter().find(|v| v.point == now).cloned()
    }

    /// The last firing check, when it is of the unit the display asks for.
    pub fn firing_check(&self) -> Option<Arc<FiringCheck>> {
        let f = self.sight.done.as_ref()?.firing.clone()?;
        (f.unit == self.display.firing_unit && f.high_arc == self.display.sight_high_arc).then_some(f)
    }

    /// The entity the views' areas are drawn as, while they are.
    pub fn sight_areas_entity(&self) -> Option<EntityId> {
        (self.sight.areas_entity != 0).then_some(self.sight.areas_entity)
    }

    /// Whether views are being worked out.
    pub fn sight_working(&self) -> bool {
        self.sight.job.is_some() || self.sight.pending.is_some()
    }

    /// Per frame: the tree models' bounds asked for by the sight views (`peek` says `None` while a model loads, `Some(None)` for one that
    /// failed).
    pub fn poll_tree_bounds(&mut self, peek: &dyn Fn(&str) -> Option<Option<(Float3, Float3)>>) {
        if self.sight.bounds_wanted.is_empty() {
            return;
        }

        let bounds = &mut self.sight.bounds;
        self.sight.bounds_wanted.retain(|path| match peek(path) {
            Some(b) => {
                bounds.insert(path.clone(), b);
                false
            }
            None => true,
        });
    }

    /// The drawn trees' columns (x, z, radius, foot, top; metres), and the models whose bounds are not known yet asked for.
    fn sight_crowns(&mut self, scene: &RenderScene) -> Vec<[f32; 5]> {
        let mut ids = self.trees.entities.clone().collect::<Vec<_>>();
        for &e in &self.instances {
            if self.first_entity.get(e).is_some_and(|&f| f != 0) && self.tscene().type_of(e) == "VEGETATION_INSTANCE" {
                ids.extend((0..u32::from(self.entity_count[e])).map(|k| self.first_entity[e] + k));
            }
        }

        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(en) = scene.find(id).filter(|en| scene.drawable(en)) else { continue };
            let Payload::MeshInstance(mi) = &en.payload else { continue };
            let Some(bounds) = self.sight.bounds.get(&mi.model) else {
                self.sight.bounds_wanted.insert(mi.model.clone());
                continue;
            };
            let Some((bmin, bmax)) = *bounds else { continue };
            let (mut lo, mut hi) = (Float3::new(f32::MAX, f32::MAX, f32::MAX), Float3::new(f32::MIN, f32::MIN, f32::MIN));
            for k in 0..8 {
                let c = Float3::new(
                    if k & 1 == 0 { bmin.x } else { bmax.x },
                    if k & 2 == 0 { bmin.y } else { bmax.y },
                    if k & 4 == 0 { bmin.z } else { bmax.z },
                );
                let p = en.world.transform_point(c);
                lo = Float3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = Float3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            }

            let radius = ((hi.x - lo.x) + (hi.z - lo.z)) * 0.25 * CROWN_WIDTH;
            out.push([(lo.x + hi.x) * 0.5, (lo.z + hi.z) * 0.5, radius, lo.y + CROWN_FOOT_M, hi.y]);
        }

        out
    }

    /// The building pieces drawn (their tops), whether or not the polygons go over them.
    fn sight_solids(&mut self, scene: &RenderScene) -> Vec<(Arc<ModelTop>, Float4x4)> {
        self.building_solids(scene).into_iter().map(|s| (s.top, s.world)).collect()
    }

    /// Per frame (the tool's update): the views and the firing check worked out again when the sight points, the check's unit or what
    /// hides changed, the views' picture laid over the ground and the check drawn over the firing lines; taken off when nothing is to show.
    pub fn update_sight(&mut self, scene: &mut RenderScene) {
        wce_prof!("tile.sight");
        self.finish_sight_job();

        // Nothing moved that could change what is seen (the history, the heights, the scene's entities and their visibility, the tops and
        // bounds known, the units known): the picture stays as it is, without looking at every building and tree again.
        let mut g = std::hash::DefaultHasher::new();
        let heights = self.project.height.as_ref().map(wce_tile::height_field::HeightField::version);
        (self.history_version, heights, scene.overlay_revision(), self.tops.len(), self.sight.bounds.len()).hash(&mut g);
        let d = &self.display;
        (d.show_sight, &d.firing_unit, d.sight_high_arc, self.stroke_open, Arc::as_ptr(&self.sight.missiles) as usize).hash(&mut g);
        d.polygon_over_buildings.hash(&mut g);
        let gate = g.finish();
        if self.sight.gate == Some(gate) && self.sight.job.is_none() && self.sight.pending.is_none() {
            self.show_sight_results(scene);
            return;
        }

        // Looked at again next frame until a view of this is shown.
        self.sight.gate = None;
        let points = if self.display.show_sight { self.sight_points() } else { vec![] };
        let firing_unit = self.display.firing_unit.clone();
        let firing_p = self.sight_missile(&firing_unit);
        let lines = if firing_p.is_some() { self.firing_lines() } else { vec![] };
        self.sight.shown = !points.is_empty();
        if points.is_empty() && firing_p.is_none() {
            self.sight.pending = None;
            self.sight.gate = Some(gate);
            self.hide_sight(scene);
            return;
        }

        // What it sees from where (an edit of a point), what the firing check looks at, and what hides (the tile's heights, buildings and
        // trees as drawn).
        let mut h = std::hash::DefaultHasher::new();
        for p in &points {
            let o = p.observer;
            (p.elem, o.x.to_bits(), o.z.to_bits(), o.eye.to_bits(), o.target.to_bits(), o.range.to_bits(), &p.unit).hash(&mut h);
            p.projectile.map(projectile_bits).hash(&mut h);
        }

        let observers_key = h.finish();
        let mut h = std::hash::DefaultHasher::new();
        (&firing_unit, firing_p.map(projectile_bits)).hash(&mut h);
        for l in &lines {
            [l.a.x, l.a.y, l.a.z, l.b.x, l.b.y, l.b.z, l.facing[0], l.facing[1]].map(f32::to_bits).hash(&mut h);
        }

        let firing_key = h.finish();
        let solids = self.sight_solids(scene);
        let crowns = self.sight_crowns(scene);
        let over = self.cover_solids(scene);
        let mut h = std::hash::DefaultHasher::new();
        (heights, self.display.polygon_over_buildings).hash(&mut h);
        (self.extent_x().to_bits(), self.extent_z().to_bits()).hash(&mut h);
        for (top, world) in &solids {
            (Arc::as_ptr(top) as usize).hash(&mut h);
            world.m.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
        }

        crowns.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
        let env = h.finish();

        self.show_sight_results(scene);
        if self.sight.job.is_some() || self.stroke_open {
            return;
        }

        let done = self.sight.done.as_ref();
        if done.is_some_and(|d| d.env == env && d.observers == observers_key && d.firing_key == firing_key) {
            self.sight.pending = None;
            self.sight.gate = Some(gate);
            return;
        }

        // What hides changed: once it has been still for a moment (the first time at once).
        let grid = done.filter(|d| d.env == env).map(|d| d.grid.clone());
        if grid.is_none() && done.is_some() {
            let now = std::time::Instant::now();
            match self.sight.pending {
                Some((key, since)) if key == env && now - since >= SETTLE => {}
                Some((key, _)) if key == env => return,
                _ => {
                    self.sight.pending = Some((env, now));
                    return;
                }
            }
        }

        self.sight.pending = None;
        let parts = grid.is_none().then(|| {
            let cell = Grid::cell_for((self.extent_x(), self.extent_z()), CELLS);
            let (nx, nz) =
                ((self.extent_x() as f32 / cell).ceil().max(1.0) as usize, (self.extent_z() as f32 / cell).ceil().max(1.0) as usize);
            let ground = (0..nz)
                .flat_map(|j| (0..nx).map(move |i| (i, j)))
                .map(|(i, j)| self.terrain_height((i as f32 + 0.5) * cell, (j as f32 + 0.5) * cell))
                .collect();
            Parts { cell, nx, nz, ground, solids, crowns }
        });

        let extent = [self.extent_x() as f32, self.extent_z() as f32];
        self.sight.job = Some(Job::spawn("sight", move || {
            let started = std::time::Instant::now();
            let grid = grid.unwrap_or_else(|| Arc::new(parts.expect("the parts of a new grid").grid()));
            let mut seen = vec![Seen::Out as u8; grid.nx * grid.nz];
            let views = points
                .into_iter()
                .map(|point| {
                    let (one, counts) = match &point.projectile {
                        Some(p) => reach(&grid, &point.observer, p),
                        None => viewshed(&grid, &point.observer),
                    };
                    combine(&mut seen, &one);
                    SightView { point, counts }
                })
                .collect();
            let areas = Arc::new(draw_areas(&grid, &seen, extent, &over));
            let firing = firing_p
                .map(|p| Arc::new(FiringCheck { unit: firing_unit, high_arc: p.high_arc, samples: firing_samples(&grid, &lines, &p) }));
            Done { grid, env, observers: observers_key, firing_key, areas, views, firing, seconds: started.elapsed().as_secs_f64() }
        }));
    }

    /// The job that ended: its views are the ones shown.
    fn finish_sight_job(&mut self) {
        let Some(job) = self.sight.job.as_ref() else { return };
        match job.poll() {
            JobPoll::Running => {}
            JobPoll::Done(done) => {
                self.sight.job = None;
                self.sight.done = Some(done);
            }

            JobPoll::Failed => {
                self.sight.job = None;
                wce_foundation::log::warn("line of sight: the job stopped");
            }
        }
    }

    /// The layer was cleared (a publish): the firing check's lines went with it, drawn again at the next [`Tile::update_sight`].
    pub(crate) fn sight_layer_cleared(&mut self) {
        self.sight.firing_entity = 0;
        self.sight.firing_drawn = None;
        self.sight.areas_entity = 0;
        self.sight.areas_drawn = None;
    }

    /// The sight views' areas and the firing check taken off (another tool is in front): back at the next [`Tile::update_sight`].
    pub fn hide_sight(&mut self, scene: &mut RenderScene) {
        self.show_areas(scene, None);
        self.show_firing(scene, None);
    }

    /// The last views' areas over the ground and the firing check over the lines (each drawn again only when it changed).
    fn show_sight_results(&mut self, scene: &mut RenderScene) {
        let check = self.firing_check();
        self.show_firing(scene, check.as_deref());
        let areas = self.sight.done.as_ref().filter(|_| self.sight.shown).map(|d| d.areas.clone());
        self.show_areas(scene, areas.as_deref());
    }

    /// The views' areas as an overlay entity of the tile's layer (none: taken off).
    fn show_areas(&mut self, scene: &mut RenderScene, areas: Option<&Overlay>) {
        let ptr = areas.map(|a| std::ptr::from_ref(a) as usize);
        if self.sight.areas_drawn == ptr && (areas.is_none() || self.sight.areas_entity != 0) {
            return;
        }

        if self.sight.areas_entity != 0 {
            scene.remove(self.sight.areas_entity);
            self.sight.areas_entity = 0;
        }

        self.sight.areas_drawn = ptr;
        if let Some(a) = areas.filter(|a| !a.triangles.is_empty() || !a.lines.is_empty()) {
            self.sight.areas_entity = scene.add(self.layer, Float4x4::IDENTITY, Payload::Overlay(a.clone()), self.source(TERRAIN));
        }
    }

    /// The firing check drawn over its lines (none: taken off): each position's stretch of its line in its colour, with a tick the way its
    /// men face.
    fn show_firing(&mut self, scene: &mut RenderScene, check: Option<&FiringCheck>) {
        let ptr = check.map(|c| std::ptr::from_ref(c) as usize);
        if self.sight.firing_drawn == ptr && (check.is_none() || self.sight.firing_entity != 0) {
            return;
        }

        if self.sight.firing_entity != 0 {
            scene.remove(self.sight.firing_entity);
            self.sight.firing_entity = 0;
        }

        self.sight.firing_drawn = ptr;
        let Some(check) = check else { return };
        let mut o = Overlay { pickable: false, ..Default::default() };
        let lift = Float3::new(0.0, 0.4, 0.0);
        for s in &check.samples {
            let rgb = match s.share() {
                _ if s.covered => [0.35, 0.55, 1.0],
                Some(f) if f >= FIRING_GOOD => [0.25, 0.9, 0.35],
                Some(f) if f >= FIRING_POOR => [1.0, 0.75, 0.15],
                Some(_) => [0.95, 0.15, 0.1],
                None => [0.6, 0.6, 0.6],
            };
            let c = overlay_colour(rgb[0], rgb[1], rgb[2], 1.0);
            let (a, b) = (s.at - s.along + lift, s.at + s.along + lift);
            o.line(a, b, c);
            let l = s.facing[0].hypot(s.facing[1]).max(1e-6);
            o.line(s.at + lift, s.at + lift + Float3::new(s.facing[0] / l, 0.0, s.facing[1] / l), c);
        }

        if !o.lines.is_empty() {
            self.sight.firing_entity = scene.add(self.layer, Float4x4::IDENTITY, Payload::Overlay(o), self.source(TERRAIN));
        }
    }
}

/// A projectile's numbers as bits, to hash.
fn projectile_bits(p: Projectile) -> ([u32; 5], bool) {
    ([p.range, p.min_range, p.max_elevation, p.velocity, p.gravity].map(f32::to_bits), p.high_arc)
}

/// The firing lines' positions (every [`FIRING_STEP`] along each) and what the unit reaches from each, in parallel.
fn firing_samples(g: &Grid, lines: &[FiringLine], p: &Projectile) -> Vec<FiringSample> {
    let stride = ((p.range / g.cell) / FIRING_CELLS).ceil().max(1.0) as usize;
    let mut at = vec![];
    for l in lines {
        let d = l.b - l.a;
        let len = d.x.hypot(d.z).max(d.y.abs());
        let n = (len / FIRING_STEP).ceil().max(1.0) as usize;
        let along = d * (0.5 / n as f32);
        for k in 0..n {
            let t = (k as f32 + 0.5) / n as f32;
            at.push(FiringSample { at: l.a + d * t, along, facing: l.facing, elem: l.elem, hit: 0, all: 0, covered: false });
        }
    }

    at.par_iter_mut().for_each(|s| {
        let from = [s.at.x, s.at.y + FIRING_EYE, s.at.z];
        s.covered = g.surface(s.at.x, s.at.z) > from[1] + FIRING_ROOF_M;
        if !s.covered {
            (s.hit, s.all) = coverage(g, from, s.facing, FIRING_TARGET, p, stride);
        }
    });
    at
}

/// A colour's areas' colour.
fn colour(s: Seen) -> [f32; 3] {
    match s {
        Seen::Whole => [0.24, 0.86, 0.35],
        Seen::Partly => [1.0, 0.75, 0.16],
        Seen::Hidden => [0.86, 0.16, 0.12],
        Seen::Out => [0.0, 0.0, 0.0],
    }
}

/// The cells' colours with each single cell (or speck) unlike most of the eight around it folded into them: the areas follow what is
/// seen, not the noise of rays grazing the ground.
fn majority(g: &Grid, seen: &[u8]) -> Vec<u8> {
    let (w, h) = (g.nx, g.nz);
    let mut out = seen.to_vec();
    for j in 0..h {
        for i in 0..w {
            let mut n = [0u8; 4];
            for dj in -1isize..=1 {
                for di in -1isize..=1 {
                    let (a, b) = (i as isize + di, j as isize + dj);
                    if a >= 0 && b >= 0 && (a as usize) < w && (b as usize) < h {
                        n[usize::from(seen[b as usize * w + a as usize].min(3))] += 1;
                    }
                }
            }

            let own = usize::from(seen[j * w + i].min(3));
            let (best, count) = n.iter().enumerate().max_by_key(|&(k, &c)| (c, k == own)).map_or((own, 0), |(k, &c)| (k, c));
            if best != own && count >= 5 {
                out[j * w + i] = best as u8;
            }
        }
    }

    out
}

/// One colour's share of each cell (1 its own, 0 another's), blurred: two box blurs [`BLUR_CELLS`] cells either way, so its edge rounds
/// off its corners.
fn smooth_field(g: &Grid, cells: &[u8], seen_as: Seen) -> Vec<f32> {
    let (w, h) = (g.nx, g.nz);
    let mut f: Vec<f32> = cells.iter().map(|&v| if v == seen_as as u8 { 1.0 } else { 0.0 }).collect();
    let mut tmp = vec![0.0f32; w * h];
    let r = BLUR_CELLS as isize;
    for _ in 0..2 {
        box_pass(&f, &mut tmp, w, h, r, true);
        box_pass(&tmp, &mut f, w, h, r, false);
    }

    f
}

/// A box blur of `r` cells either way along x (or z), the edges clamped.
fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: isize, along_x: bool) {
    let n = (2 * r + 1) as f32;
    for j in 0..h {
        for i in 0..w {
            let mut s = 0.0;
            for d in -r..=r {
                let (a, b) = if along_x {
                    ((i as isize + d).clamp(0, w as isize - 1) as usize, j)
                } else {
                    (i, (j as isize + d).clamp(0, h as isize - 1) as usize)
                };
                s += src[b * w + a];
            }

            dst[j * w + i] = s / n;
        }
    }
}

/// A field (one value a cell, at the cells' centres) at (x, z), bilinear.
fn field_at(g: &Grid, f: &[f32], x: f32, z: f32) -> f32 {
    let fx = ((x - g.x0) / g.cell - 0.5).clamp(0.0, (g.nx - 1) as f32);
    let fz = ((z - g.z0) / g.cell - 0.5).clamp(0.0, (g.nz - 1) as f32);
    let (i, j) = ((fx as usize).min(g.nx.saturating_sub(2)), (fz as usize).min(g.nz.saturating_sub(2)));
    let (u, v) = (fx - i as f32, fz - j as f32);
    let at = |a: usize, b: usize| f[b.min(g.nz - 1) * g.nx + a.min(g.nx - 1)];
    (at(i, j) * (1.0 - u) + at(i + 1, j) * u) * (1.0 - v) + (at(i, j + 1) * (1.0 - u) + at(i + 1, j + 1) * u) * v
}

/// What marching squares gives of a field over a lattice of nodes (`nx` x `nz`, `step` metres apart from the origin): the pieces of each
/// lattice cell inside the field's half (where it is over 0.5), and its edge as polylines (closed loops, or open where they leave the
/// lattice).
#[derive(Clone, Debug, Default)]
struct Iso {
    pieces: Vec<Vec<[f32; 2]>>,
    lines: Vec<(Vec<[f32; 2]>, bool)>,
}

/// The lattice's edges: (0, i, j) from node (i, j) to (i + 1, j), (1, i, j) to (i, j + 1).
type EdgeKey = (u8, usize, usize);

fn iso(values: &[f32], nx: usize, nz: usize, step: f32) -> Iso {
    let mut out = Iso::default();
    let v = |i: usize, j: usize| values[j * nx + i];
    let p = |i: usize, j: usize| [i as f32 * step, j as f32 * step];
    let cross = |a: [f32; 2], b: [f32; 2], va: f32, vb: f32| {
        let t = ((0.5 - va) / (vb - va)).clamp(0.0, 1.0);
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    };
    let mut links: HashMap<EdgeKey, Vec<EdgeKey>> = HashMap::new();
    let mut at: HashMap<EdgeKey, [f32; 2]> = HashMap::new();
    for j in 0..nz.saturating_sub(1) {
        for i in 0..nx.saturating_sub(1) {
            // The corners counter-clockwise from (i, j) and the edges after each.
            let corners = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            let edges: [EdgeKey; 4] = [(0, i, j), (1, i + 1, j), (0, i, j + 1), (1, i, j)];
            let inside = corners.map(|(a, b)| v(a, b) > 0.5);
            if inside.iter().all(|&s| !s) {
                continue;
            }

            let mut piece = Vec::with_capacity(6);
            let mut crossings = vec![];
            for k in 0..4 {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                if inside[k] {
                    piece.push(p(a.0, a.1));
                }

                if inside[k] != inside[(k + 1) % 4] {
                    let c = cross(p(a.0, a.1), p(b.0, b.1), v(a.0, a.1), v(b.0, b.1));
                    piece.push(c);
                    at.insert(edges[k], c);
                    crossings.push(edges[k]);
                }
            }

            out.pieces.push(piece);

            // Two crossings: one segment; four (a saddle): the cell's centre says which pairs go together.
            let pairs: Vec<(EdgeKey, EdgeKey)> = match crossings.len() {
                2 => vec![(crossings[0], crossings[1])],
                4 => {
                    let centre = (v(i, j) + v(i + 1, j) + v(i + 1, j + 1) + v(i, j + 1)) * 0.25 > 0.5;
                    if centre == inside[0] {
                        vec![(crossings[0], crossings[3]), (crossings[1], crossings[2])]
                    } else {
                        vec![(crossings[0], crossings[1]), (crossings[2], crossings[3])]
                    }
                }

                _ => vec![],
            };
            for (a, b) in pairs {
                links.entry(a).or_default().push(b);
                links.entry(b).or_default().push(a);
            }
        }
    }

    // The segments chained: from an end (a lattice border) first, then the loops.
    let mut starts: Vec<EdgeKey> = links.iter().filter(|(_, l)| l.len() == 1).map(|(k, _)| *k).collect();
    starts.sort_unstable();
    let mut rest: Vec<EdgeKey> = links.keys().copied().collect();
    rest.sort_unstable();
    for s in starts.into_iter().chain(rest) {
        if links.get(&s).is_none_or(Vec::is_empty) {
            continue;
        }

        let mut line = vec![at[&s]];
        let mut cur = s;
        let closed = loop {
            let Some(next) = links.get_mut(&cur).and_then(Vec::pop) else { break false };
            if let Some(back) = links.get_mut(&next)
                && let Some(k) = back.iter().position(|&e| e == cur)
            {
                back.swap_remove(k);
            }

            if next == s {
                break true;
            }

            line.push(at[&next]);
            cur = next;
        };
        if line.len() >= 2 {
            out.lines.push((line, closed));
        }
    }

    out
}

/// The views' areas drawn as the polygon areas are, on a cover over the tile's ground (`extent`, metres) and `over` (the buildings the
/// polygons go over, when they do): each colour's blurred share of the cells cut against the strongest other colour's by marching squares
/// over the cover's lattice, the pieces filled at the cover's height and the edges as its ribbons.
fn draw_areas(g: &Grid, seen: &[u8], extent: [f32; 2], over: &[super::cover::Solid]) -> Overlay {
    let mut o = Overlay { pickable: false, ..Default::default() };
    if !seen.iter().any(|&v| v != Seen::Out as u8) {
        return o;
    }

    let ground = |x: f32, z: f32| g.ground_at(x, z);
    let cover = super::cover::Cover::build([0.0, 0.0], extent, &ground, over);
    let step = cover.cell();
    let (nx, nz) = ((extent[0] / step).ceil() as usize + 1, (extent[1] / step).ceil() as usize + 1);
    let cells = majority(g, seen);
    let on = |q: [f32; 2]| Float3::new(q[0], cover.fill_height(q[0], q[1]), q[1]);

    // Each colour's blurred share at the lattice's nodes (nothing seen too), and each one cut against the strongest of the others: where
    // two meet, at a half; where three meet, no gap is left between them.
    let all = [Seen::Out, Seen::Hidden, Seen::Partly, Seen::Whole];
    let shares: Vec<Vec<f32>> = all
        .iter()
        .map(|&s| {
            let f = smooth_field(g, &cells, s);
            (0..nz).flat_map(|j| (0..nx).map(move |i| (i, j))).map(|(i, j)| field_at(g, &f, i as f32 * step, j as f32 * step)).collect()
        })
        .collect();
    for (k, &seen_as) in all.iter().enumerate().skip(1) {
        if !cells.contains(&(seen_as as u8)) {
            continue;
        }

        let values: Vec<f32> = (0..nx * nz)
            .map(|n| {
                let others = (0..all.len()).filter(|&o| o != k).map(|o| shares[o][n]).fold(0.0f32, f32::max);
                0.5 + 0.5 * (shares[k][n] - others)
            })
            .collect();
        let shape = iso(&values, nx, nz, step);
        let [r, gr, b] = colour(seen_as);
        let fill = overlay_colour(r, gr, b, FILL_ALPHA);
        for piece in &shape.pieces {
            for k in 1..piece.len().saturating_sub(1) {
                o.triangle(on(piece[0]), on(piece[k]), on(piece[k + 1]), fill);
            }
        }

        let edge = super::cover::EdgeColours::new(overlay_colour(r, gr, b, EDGE_ALPHA), overlay_colour(r, gr, b, LINE_ALPHA), [r, gr, b]);
        for (line, closed) in &shape.lines {
            let pts: Vec<Float3> = line.iter().map(|q| Float3::new(q[0], 0.0, q[1])).collect();
            cover.edges(&pts, *closed, false, edge, &mut o);
        }
    }

    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(piece: &[[f32; 2]]) -> f32 {
        (0..piece.len())
            .map(|k| piece[k][0] * piece[(k + 1) % piece.len()][1] - piece[(k + 1) % piece.len()][0] * piece[k][1])
            .sum::<f32>()
            .abs()
            * 0.5
    }

    #[test]
    fn a_hidden_square_in_a_seen_field_is_one_rounded_area_and_a_speck_folds_in() {
        let g = Grid::new(0.0, 0.0, 1.0, 40, 40, &|_, _| 0.0);
        let mut seen = vec![Seen::Whole as u8; 40 * 40];
        for j in 10..30 {
            for i in 10..30 {
                seen[j * 40 + i] = Seen::Hidden as u8;
            }
        }

        seen[5 * 40 + 5] = Seen::Partly as u8;
        let cells = majority(&g, &seen);
        assert!(!cells.contains(&(Seen::Partly as u8)), "the speck is folded in");

        let f = smooth_field(&g, &cells, Seen::Hidden);
        let values: Vec<f32> =
            (0..41).flat_map(|j| (0..41).map(move |i| (i, j))).map(|(i, j)| field_at(&g, &f, i as f32, j as f32)).collect();
        let shape = iso(&values, 41, 41, 1.0);
        let total: f32 = shape.pieces.iter().map(|p| area(p)).sum();
        assert!((total - 400.0).abs() < 30.0, "about the square: {total}");
        assert_eq!(shape.lines.len(), 1, "one edge");
        let (line, closed) = &shape.lines[0];
        assert!(*closed && line.len() > 40, "a closed loop, its corners rounded: {} points", line.len());
        assert!((area(line) - total).abs() < 1.0, "the edge goes round the fill");
    }
}
