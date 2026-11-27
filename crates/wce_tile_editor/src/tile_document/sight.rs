//! The sight points' views shaded on the ground (`wce_tile::sight`, docs/editor.md, "Sight points"), and the firing positions' check.
//!
//! A sight point without a unit shows what it sees (green: a man there is seen whole, amber: his head only, red: not at all; nothing past
//! its range). With a unit (`sight_unit`, one that shoots) it shows what the unit can shoot from there, within its projectile's range:
//! green where a shot lands and the man is seen, amber where only an arc lands there (he is not seen), red where nothing gets there. The
//! visible points' views are one picture, laid over the scene as its ground overlay.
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
use std::sync::atomic::{AtomicU64, Ordering};

use rayon::prelude::*;
use wce_foundation::math::{Float3, Float4x4};
use wce_foundation::wce_prof;
use wce_scene::model_top::ModelTop;
use wce_scene::render_scene::{EntityId, GroundOverlay, Overlay, Payload, RenderScene, overlay_colour};
use wce_tile::new_instances::{SIGHT_EYE, SIGHT_POINT, SIGHT_RANGE, SIGHT_TARGET, SIGHT_UNIT, sight_value};
use wce_tile::sight::{Counts, Grid, Observer, Projectile, Seen, combine, coverage, reach, viewshed};

use super::tech::FiringLine;
use super::{Job, JobPoll, TERRAIN, Tile};

/// About this many cells along the tile's longer side (no finer than a metre): 768 on an 8 x 8 tile, 1.33 m cells.
const CELLS: usize = 768;

/// How long the tile must stay as it is after a change before the grid of what hides is made again.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// How strong the shading is.
const OPACITY: f32 = 0.45;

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

/// The pictures' ids (the renderer keeps one texture per id).
static PICTURES: AtomicU64 = AtomicU64::new(1);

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
    picture: Arc<Vec<u8>>,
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
    picture_id: u64,

    /// What the inputs were when the view shown was last found to be theirs (`Tile::update_sight`), and whether a view is shown.
    gate: Option<u64>,
    shown: bool,

    /// The firing check's lines drawn, and of which check.
    firing_entity: EntityId,
    firing_drawn: Option<usize>,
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
            self.show_firing(scene, None);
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
        let mut h = std::hash::DefaultHasher::new();
        heights.hash(&mut h);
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
            let picture = Arc::new(seen.iter().flat_map(|&v| colour(Seen::of(v))).collect());
            let firing = firing_p
                .map(|p| Arc::new(FiringCheck { unit: firing_unit, high_arc: p.high_arc, samples: firing_samples(&grid, &lines, &p) }));
            Done { grid, env, observers: observers_key, firing_key, picture, views, firing, seconds: started.elapsed().as_secs_f64() }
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
                self.sight.picture_id = PICTURES.fetch_add(1, Ordering::Relaxed);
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
    }

    /// The sight views' picture taken off the ground (another tool is in front): back at the next [`Tile::update_sight`].
    pub fn hide_sight(&self, scene: &mut RenderScene) {
        if scene.ground_overlay().is_some_and(|o| o.layer == self.layer) {
            scene.set_ground_overlay(None);
        }
    }

    /// The last views' picture over the ground (the scene keeps it while it is the same) and the firing check over the lines.
    fn show_sight_results(&mut self, scene: &mut RenderScene) {
        let check = self.firing_check();
        self.show_firing(scene, check.as_deref());
        let Some(d) = self.sight.done.as_ref().filter(|_| self.sight.shown) else {
            self.hide_sight(scene);
            return;
        };

        let g = &d.grid;
        let k = 1.0 / g.cell;
        scene.set_ground_overlay(Some(GroundOverlay {
            to_texel: [[k, 0.0, -g.x0 * k], [0.0, k, -g.z0 * k]],
            w: g.nx as u32,
            h: g.nz as u32,
            rgba: d.picture.clone(),
            id: self.sight.picture_id,
            opacity: OPACITY,
            layer: self.layer,
        }));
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

/// A cell's colour in the picture.
fn colour(s: Seen) -> [u8; 4] {
    match s {
        Seen::Whole => [60, 220, 90, 255],
        Seen::Partly => [255, 190, 40, 255],
        Seen::Hidden => [220, 40, 30, 255],
        Seen::Out => [0, 0, 0, 0],
    }
}
