//! The sight points' view shaded on the ground (`wce_tile::sight`, docs/editor.md, "Sight points"): the views of the visible
//! `WceSightPoint`s as one, laid over the scene as its ground overlay (green: a man there is seen whole, amber: his head only, red: not at
//! all; nothing past the range).
//!
//! What hides is taken from the tile as it is drawn: its heights, the building pieces' tops (`ModelTop`, as the polygons' covers use them)
//! and the trees drawn (the generated list and the static instances: a column over each one's footprint, from its model's bounds). The work
//! is done on a thread of its own: the grid of what hides is made again once the tile has been still for a moment after a change of it, the
//! views at once when only the sight points changed (a dragged point follows the mouse).

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use wce_foundation::math::{Float3, Float4x4};
use wce_foundation::wce_prof;
use wce_scene::model_top::ModelTop;
use wce_scene::render_scene::{GroundOverlay, Payload, RenderScene};
use wce_tile::new_instances::{SIGHT_EYE, SIGHT_POINT, SIGHT_RANGE, SIGHT_TARGET, sight_value};
use wce_tile::sight::{Counts, Grid, Observer, Seen, combine, viewshed};

use super::{Job, JobPoll, Tile};

/// About this many cells along the tile's longer side (no finer than a metre): 768 on an 8 x 8 tile, 1.33 m cells.
const CELLS: usize = 768;

/// How long the tile must stay as it is after a change before the grid of what hides is made again.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// How strong the shading is.
const OPACITY: f32 = 0.45;

/// A tree's column: this share of its model's width (the crown is not a box, and its edges let light through), from this far over its foot.
const CROWN_WIDTH: f32 = 0.7;
const CROWN_FOOT_M: f32 = 0.3;

/// The pictures' ids (the renderer keeps one texture per id).
static PICTURES: AtomicU64 = AtomicU64::new(1);

/// What a sight point sees, as the last views were worked out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SightView {
    pub elem: usize,
    pub observer: Observer,
    pub counts: Counts,
}

/// What the views were worked out from and what they gave.
struct Done {
    grid: Arc<Grid>,
    env: u64,
    observers: u64,
    picture: Arc<Vec<u8>>,
    views: Vec<SightView>,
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

    /// What hides changed (its key) and since when.
    pending: Option<(u64, std::time::Instant)>,
    picture_id: u64,

    /// What the inputs were when the view shown was last found to be theirs (`Tile::update_sight`), and whether a view is shown.
    gate: Option<u64>,
    shown: bool,
}

impl Tile {
    /// The visible sight points (element, observer), in the scene's order.
    pub fn sight_observers(&self) -> Vec<(usize, Observer)> {
        let sc = self.tscene();
        let value = |e: usize, attr: &str| sight_value(attr, sc.get(e, attr).as_deref());
        self.instances
            .iter()
            .copied()
            .filter(|&e| sc.type_of(e) == SIGHT_POINT && self.shown(e))
            .map(|e| {
                let p = self.world_position(e);
                let observer = Observer {
                    x: p.x,
                    z: p.z,
                    eye: value(e, SIGHT_EYE).max(0.0),
                    target: value(e, SIGHT_TARGET).max(0.0),
                    range: value(e, SIGHT_RANGE).max(0.0),
                };
                (e, observer)
            })
            .collect()
    }

    /// The views last worked out (none yet: still working, or no sight point), and how long they took (seconds).
    pub fn sight_views(&self) -> Option<(&[SightView], f64)> {
        self.sight.done.as_ref().map(|d| (d.views.as_slice(), d.seconds))
    }

    /// What `elem` (a sight point) sees, when the views worked out are of it where it is now.
    pub fn sight_view(&self, elem: usize) -> Option<SightView> {
        let (_, now) = self.sight_observers().into_iter().find(|(e, _)| *e == elem)?;
        self.sight.done.as_ref()?.views.iter().find(|v| v.elem == elem && v.observer == now).copied()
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

    /// Per frame (the tool's update): the views worked out again when the sight points or what hides changed, and their picture laid over
    /// the ground; taken off when no sight point is shown or the view is off.
    pub fn update_sight(&mut self, scene: &mut RenderScene) {
        wce_prof!("tile.sight");
        self.finish_sight_job();

        // Nothing moved that could change what is seen (the history, the heights, the scene's entities and their visibility, the tops and
        // bounds known): the picture stays as it is, without looking at every building and tree again.
        let mut g = std::hash::DefaultHasher::new();
        let heights = self.project.height.as_ref().map(wce_tile::height_field::HeightField::version);
        (self.history_version, heights, scene.overlay_revision(), self.tops.len(), self.sight.bounds.len()).hash(&mut g);
        (self.display.show_sight, self.stroke_open).hash(&mut g);
        let gate = g.finish();
        if self.sight.gate == Some(gate) && self.sight.job.is_none() && self.sight.pending.is_none() {
            if self.sight.shown {
                self.show_sight_picture(scene);
            }

            return;
        }

        // Looked at again next frame until a view of this is shown.
        self.sight.gate = None;
        let observers = if self.display.show_sight { self.sight_observers() } else { vec![] };
        self.sight.shown = !observers.is_empty();
        if observers.is_empty() {
            self.sight.pending = None;
            self.sight.gate = Some(gate);
            self.hide_sight(scene);
            return;
        }

        // What it sees from where (an edit of a point), and what hides (the tile's heights, buildings and trees as drawn).
        let mut h = std::hash::DefaultHasher::new();
        for (e, o) in &observers {
            (e, o.x.to_bits(), o.z.to_bits(), o.eye.to_bits(), o.target.to_bits(), o.range.to_bits()).hash(&mut h);
        }

        let observers_key = h.finish();
        let solids = self.sight_solids(scene);
        let crowns = self.sight_crowns(scene);
        let mut h = std::hash::DefaultHasher::new();
        self.project.height.as_ref().map(wce_tile::height_field::HeightField::version).hash(&mut h);
        (self.extent_x().to_bits(), self.extent_z().to_bits()).hash(&mut h);
        for (top, world) in &solids {
            (Arc::as_ptr(top) as usize).hash(&mut h);
            world.m.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
        }

        crowns.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
        let env = h.finish();

        self.show_sight_picture(scene);
        if self.sight.job.is_some() || self.stroke_open {
            return;
        }

        let done = self.sight.done.as_ref();
        if done.is_some_and(|d| d.env == env && d.observers == observers_key) {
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
            let views = observers
                .iter()
                .map(|&(elem, observer)| {
                    let (one, counts) = viewshed(&grid, &observer);
                    combine(&mut seen, &one);
                    SightView { elem, observer, counts }
                })
                .collect();
            let picture = Arc::new(seen.iter().flat_map(|&v| colour(Seen::of(v))).collect());
            Done { grid, env, observers: observers_key, picture, views, seconds: started.elapsed().as_secs_f64() }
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

    /// The sight views' picture taken off the ground (another tool is in front): back at the next [`Tile::update_sight`].
    pub fn hide_sight(&self, scene: &mut RenderScene) {
        if scene.ground_overlay().is_some_and(|o| o.layer == self.layer) {
            scene.set_ground_overlay(None);
        }
    }

    /// The last views' picture over the ground (the scene keeps it while it is the same).
    fn show_sight_picture(&self, scene: &mut RenderScene) {
        let Some(d) = self.sight.done.as_ref() else { return };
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
