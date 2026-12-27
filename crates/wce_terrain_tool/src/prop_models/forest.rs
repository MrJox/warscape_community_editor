//! A campaign's forests in the view: the trees around the camera's target, each an entity of its own. A camera that moves on brings and
//! takes the trees between its two discs, an edit the trees it changed; the land that moved under them only stands them at their new
//! heights. All of them are gone over for what is said of all: the season, its snow, the fog of war, the farmland drawn at the start.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use wce_foundation::math::Float4x4;
use wce_scene::render_scene::{LayerId, MODEL_SNOW_SUFFIX, RenderScene};
use wce_terrain::LfRole;
use wce_terrain::forest::{Forest, Tree, TreeId};
use wce_terrain::paged::PagedU16;
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::{item_tree, tree_item};
use wce_terrain_io::attila::campaign_heights::TreeLift;
use wce_vfs::files::Files;

use super::{Filters, Stand, Standing, View, mesh, same, snow_zone};

/// A campaign's forest as the view looks for its trees: by square of the map.
pub struct CampaignTrees {
    pub forest: Arc<Forest>,

    /// The models' paths, as the forest's list has them.
    models: Vec<String>,

    /// The map's size in cells.
    size: (f32, f32),

    /// Cells a unit of the list (its models' too: the game's vertex shader puts a model's vertices at the list's position plus 0.4 times
    /// theirs, `rigidcampaignvegetation.hlsl`; the 0.4 is the model cache's), across.
    pub cells_per_unit: f32,

    /// The standing trees by square of BUCKET cells (x, y).
    buckets: HashMap<(i32, i32), Vec<TreeId>>,
}

/// How far the land has moved under the trees: being found, or in the document.
enum Lifting {
    Asked(Arc<OnceLock<Option<Arc<TreeLift>>>>, Moved),
    Known,
}

/// The side of a tree bucket (cells).
const BUCKET: f32 = 16.0;

impl CampaignTrees {
    /// The trees of a forest on a map `w` x `h` cells.
    pub fn new(forest: Arc<Forest>, w: u32, h: u32) -> Self {
        let none = Forest { bounds: forest.bounds, kinds: vec![] };
        let cells_per_unit = w as f32 / (forest.bounds[2] - forest.bounds[0]);
        let mut trees =
            Self { forest: Arc::new(none), models: vec![], size: (w as f32, h as f32), cells_per_unit, buckets: HashMap::new() };
        trees.follow(forest);
        trees
    }

    /// Takes in the forest after an edit: the trees that are not as they were.
    pub fn follow(&mut self, forest: Arc<Forest>) -> Vec<TreeId> {
        let was = std::mem::replace(&mut self.forest, forest);
        let now = self.forest.clone();
        let mut changed = vec![];
        for kind in 0..was.kinds.len().max(now.kinds.len()) {
            let of = |f: &Forest| f.kinds.get(kind).map(|k| k.trees.clone()).unwrap_or_default();
            let (a, b) = (of(&was), of(&now));
            if Arc::ptr_eq(&a, &b) {
                continue;
            }
            for tree in 0..a.len().max(b.len()) {
                let standing = |l: &[Tree]| l.get(tree).copied().filter(|t| !t.gone);
                let (old, new) = (standing(&a), standing(&b));
                if old == new {
                    continue;
                }
                let id = TreeId { kind: kind as u32, tree: tree as u32 };
                changed.push(id);
                if let Some(t) = old
                    && let Some(b) = self.buckets.get_mut(&bucket(self.cell(t.at)))
                {
                    b.retain(|x| *x != id);
                }
                if let Some(t) = new {
                    self.buckets.entry(bucket(self.cell(t.at))).or_default().push(id);
                }
            }
        }
        if self.models.len() != now.kinds.len() {
            self.models = now.kinds.iter().map(|k| k.model()).collect();
        }
        changed
    }

    /// A place of the list as the map's cell (x right, y down).
    pub fn cell(&self, at: [f32; 3]) -> (f32, f32) {
        let (u, v) = self.forest.across_down(at);
        ((u * f64::from(self.size.0)) as f32, (v * f64::from(self.size.1)) as f32)
    }

    fn cell_of(&self, id: TreeId) -> (f32, f32) {
        self.forest.tree(id).map_or((f32::NAN, f32::NAN), |t| self.cell(t.at))
    }

    /// The trees within `r` cells of a cell.
    pub fn near(&self, cx: f32, cy: f32, r: f32) -> impl Iterator<Item = TreeId> + '_ {
        let ((b0, c0), (b1, c1)) = (bucket((cx - r, cy - r)), bucket((cx + r, cy + r)));
        let ids = (c0..=c1).flat_map(move |by| (b0..=b1).map(move |bx| (bx, by))).filter_map(|b| self.buckets.get(&b)).flatten().copied();
        ids.filter(move |&id| {
            let t = self.cell_of(id);
            (t.0 - cx).hypot(t.1 - cy) <= r
        })
    }

    /// The trees on some cells (x0, y0, x1, y1, end exclusive).
    fn within(&self, [x0, y0, x1, y1]: [i32; 4]) -> impl Iterator<Item = TreeId> + '_ {
        let ((b0, c0), (b1, c1)) = (bucket((x0 as f32, y0 as f32)), bucket((x1 as f32, y1 as f32)));
        let ids = (c0..=c1).flat_map(move |y| (b0..=b1).map(move |x| (x, y))).filter_map(|b| self.buckets.get(&b)).flatten().copied();
        ids.filter(move |&id| {
            let t = self.cell_of(id);
            t.0 >= x0 as f32 && t.0 < x1 as f32 && t.1 >= y0 as f32 && t.1 < y1 as f32
        })
    }

    /// The trees within `r` cells of `at` and further than `r` from `not` (a disc's that its neighbour leaves out: what a move of the disc
    /// brings in, or with the two swapped what it leaves). The buckets wholly inside the other disc are not looked into.
    fn near_not(&self, at: (f32, f32), not: (f32, f32), r: f32) -> impl Iterator<Item = TreeId> + '_ {
        let ((b0, c0), (b1, c1)) = (bucket((at.0 - r, at.1 - r)), bucket((at.0 + r, at.1 + r)));
        let inside = move |x: f32, y: f32| (x - not.0).hypot(y - not.1) <= r;
        (c0..=c1)
            .flat_map(move |by| (b0..=b1).map(move |bx| (bx, by)))
            .filter(move |&(bx, by)| {
                let (x0, y0, x1, y1) = (bx as f32 * BUCKET, by as f32 * BUCKET, (bx + 1) as f32 * BUCKET, (by + 1) as f32 * BUCKET);
                !(inside(x0, y0) && inside(x1, y0) && inside(x0, y1) && inside(x1, y1))
            })
            .filter_map(|b| self.buckets.get(&b))
            .flatten()
            .copied()
            .filter(move |&id| {
                let t = self.cell_of(id);
                (t.0 - at.0).hypot(t.1 - at.1) <= r && !inside(t.0, t.1)
            })
    }

    /// Whether farmland hides a tree: a removable one on a farmed hex cell (`CAMPAIGN_TREE_DISPLAY::update_all_trees_hidden_state`:
    /// each farmland area's explored cells, `toggle_tree`: the removable trees whose position is in the cell).
    fn hidden_by(&self, id: TreeId, farms: &Farms) -> bool {
        self.forest
            .tree(id)
            .filter(|t| t.removable != 0)
            .is_some_and(|t| farms.roads.hex.grid.cell_at(f64::from(t.at[0]), f64::from(t.at[2])).is_some_and(|c| farms.cells.contains(&c)))
    }
}

fn bucket(cell: (f32, f32)) -> (i32, i32) {
    ((cell.0 / BUCKET).floor() as i32, (cell.1 / BUCKET).floor() as i32)
}

/// The farmland drawn at a campaign's start (`MapDocument::view_roads` with `roads_at_start`): its hex cells.
struct Farms {
    roads: Arc<wce_terrain_io::attila::roads::CampaignRoads>,
    cells: HashSet<(u32, u32)>,
}

/// The world's units a unit of a tree's model (the game's shader's).
pub const TREE_SIZE: f32 = 0.4;

/// How far from the camera's target the forests are drawn (world units): the game draws its campaign trees over the whole view, as
/// far as its land goes in it (RenderDoc, the G-buffer's `rigidcampaignvegetation` instances: 236 units from the eye in capture A, 236
/// in C, 186 in F; about 21 000 trees in each; no count or distance cap found), where the props' radius (96 cells, 64 units on
/// `main_attila_map`) left the distant land without its forests (capture F's far ground plain and darker). All around the target, not
/// only ahead: the trees ahead taken by the view's sector (eight of them) came and went by the tens of thousands each time a turning
/// camera crossed into the next, a 40 - 90 ms frame every 45 degrees; the whole circle costs nothing a steady frame shows.
pub const TREE_REACH: f32 = 240.0;

/// Where the land moved: the first time anywhere, then under its edits (x0, y0, x1, y1 in the map's cells, end exclusive).
#[derive(Default)]
struct Moved {
    anywhere: bool,
    cells: Vec<[i32; 4]>,
}

impl Moved {
    fn add(&mut self, o: Self) {
        self.anywhere |= o.anywhere;
        self.cells.extend(o.cells);
    }
}

/// How far from an edit of the land the trees' heights feel it (cells: they are read between the samples of a coarser land).
const FELT: i32 = 2;

/// The shown campaign's trees and those of them drawn.
#[derive(Default)]
pub struct Trees {
    /// The document's, as they were at a revision of its forest (none: the map has no list).
    known: Option<(u64, Option<CampaignTrees>)>,

    /// The land's move under them, being made on a worker, and whether it moved on since.
    lift: Option<Lifting>,
    land_moved: Option<Moved>,

    /// Where the trees are to be stood on the land as it was found.
    risen: Moved,

    /// The farmland that hides the removable ones.
    farms: Option<Farms>,
    pub standing: Standing,

    /// The disc drawn (centre cell, radius in cells), and what was said of all of them.
    disc: Option<(f32, f32, f32)>,
    of: Option<Filters>,
}

/// The trees of a map drawn from one place.
struct Drawing<'a> {
    trees: &'a CampaignTrees,
    v: &'a View<'a>,
    farms: Option<&'a Farms>,

    /// The camera's cell and how far from it they are drawn (cells).
    at: (f32, f32),
    reach: f32,

    /// The frame's units a unit of the list, and the matrix's scale.
    unit: f32,
    size: f32,
}

impl Drawing<'_> {
    /// Whether a tree is drawn: near, of the season, where the faction has explored (the game's world: the `.terry`'s with z stretched,
    /// from the south-west corner), not under the farmland drawn.
    fn wanted(&self, id: TreeId, t: &Tree) -> bool {
        let (x, y) = self.trees.cell(t.at);
        let seen = || {
            self.v.filters.sight.as_deref().is_none_or(|s| {
                let (fx, fz) = self.v.frame.from_map.apply(f64::from(x), f64::from(y));
                let (gx, gz) = self.v.tf.from_frame(fx, fz);
                s.explored(gx, gz * self.v.tf.z_stretch)
            })
        };
        (x - self.at.0).hypot(y - self.at.1) <= self.reach
            && u32::from(t.seasons) & self.v.filters.season != 0
            && seen()
            && self.farms.is_none_or(|f| !self.trees.hidden_by(id, f))
    }

    /// Drawn by the game's `rigidcampaignvegetation` (the renderer's `MeshKind::CampaignVegetation`): its instance is the list's
    /// position (plus 0.4 x the mesh's pivot, the draw set's) and the turn, its vertices 0.4 of the world's units a model unit, as the
    /// game's (RenderDoc, capture A: docs/re/terry.md "Forests"). The matrix's scale is that, for the culling's bounds; its turn about y
    /// is what the draw set reads as the angle (the list's byte times 60 degrees).
    fn world(&self, t: &Tree) -> Float4x4 {
        let (x, y) = self.trees.cell(t.at);
        // At the list's own height, as the props at their markers'; on the land as it is now, where it was edited.
        let height = t.at[1] + self.v.d.lift_at(&self.trees.forest, t.at) as f32;
        let (fx, fz) = self.v.frame.from_map.apply(f64::from(x), f64::from(y));
        let (s, c) = (f32::from(t.turn) * std::f32::consts::FRAC_PI_3).sin_cos();
        let size = self.size;
        let mut world = Float4x4::IDENTITY;
        world.m[0] = [c * size, 0.0, s * size, fx as f32];
        world.m[1] = [0.0, size, 0.0, height * self.unit];
        world.m[2] = [-s * size, 0.0, c * size, fz as f32];
        world
    }

    fn stand(&self, item: u64) -> Option<Stand> {
        let id = item_tree(item)?;
        let t = self.trees.forest.tree(id).filter(|t| !t.gone && self.v.outline.shows(item) && self.wanted(id, t))?;
        // A tree in deep snow takes its model's snow diffuse (`CAMPAIGN_TREE_DISPLAY::season_change`, the season's mask 0xC4 or 0xFF at
        // it; `RIGID_MESH_CAMPAIGN_VEGETATION_V5::set_instance_batch_changes`): filed under its `#snow` model.
        let (w, h) = (f64::from(self.v.frame.map.width.max(1)), f64::from(self.v.frame.map.height.max(1)));
        let (x, y) = self.trees.cell(t.at);
        let snowy = self.v.snow.is_some_and(|g| snow_zone(g.at_fraction(f64::from(x) / w, f64::from(y) / h)));
        let model = &self.trees.models[id.kind as usize];
        let model = if snowy { format!("{model}{MODEL_SNOW_SUFFIX}") } else { model.clone() };
        Some(Stand { world: self.world(t), payload: mesh(model, None), item, locked: self.v.outline.locks(item) })
    }
}

/// The frame's units a unit of the list.
fn unit(v: &View, trees: &CampaignTrees) -> f32 {
    let (a, b) = (v.frame.from_map.apply(0.0, 0.0), v.frame.from_map.apply(1.0, 0.0));
    trees.cells_per_unit * (b.0 - a.0).hypot(b.1 - a.1) as f32
}

impl Trees {
    pub fn known(&self) -> Option<&CampaignTrees> {
        self.known.as_ref()?.1.as_ref()
    }

    /// The land's heights were edited on these cells.
    pub fn land_moved(&mut self, cells: [i32; 4]) {
        self.land_moved.get_or_insert_default().cells.push(cells);
    }

    /// Finds, on a worker, how far the land of the document has moved since its trees were read. `wait`: until it is known.
    pub fn follow_land(&mut self, d: &mut MapDocument, wait: bool) {
        loop {
            if self.lift.is_none() || self.land_moved.is_some() && matches!(self.lift, Some(Lifting::Known)) {
                let first = self.lift.is_none();
                let mut moved = self.land_moved.take().unwrap_or_default();
                moved.anywhere |= first;
                let land = d.lf_field(LfRole::Land).map(|f| PagedU16::from_grid(f.grid().clone()));
                let Some(((file, land), built)) = d.forest_file().zip(land).zip(d.model().map(|m| m.built)) else {
                    self.lift = Some(Lifting::Known);
                    return;
                };
                let cell = Arc::new(OnceLock::new());
                let out = cell.clone();
                std::thread::spawn(move || {
                    let _ = out.set(file.lift(&land, built).map(Arc::new));
                });
                self.lift = Some(Lifting::Asked(cell, moved));
            }
            let Some(Lifting::Asked(cell, moved)) = &mut self.lift else { return };
            let known = if wait { Some(cell.wait()) } else { cell.get() };
            let Some(known) = known.cloned() else { return };
            d.forest_lift = known;
            self.risen.add(std::mem::take(moved));
            self.lift = Some(Lifting::Known);
            if self.land_moved.is_none() {
                return;
            }
        }
    }

    /// The document's forest, its edits followed tree by tree (or the game's, of a map that is only looked at): the items they changed.
    fn follow(&mut self, v: &View, files: Option<&dyn Files>) -> Vec<u64> {
        let revision = v.d.forest_revision();
        match &mut self.known {
            Some((known, _)) if *known == revision => vec![],
            Some((known, trees)) => {
                *known = revision;
                let Some((trees, forest)) = trees.as_mut().zip(v.d.forest()) else { return vec![] };
                trees.follow(forest.clone()).into_iter().map(tree_item).collect()
            }
            None => {
                wce_foundation::wce_prof!("props.tree_list");
                let (_, name) = crate::tool::map_kind(&v.d.name);
                let path = wce_terrain_io::attila::campaign_heights::tree_list(name);
                let game = || Forest::parse(&files?.read(&path).ok()?).ok().map(Arc::new);
                let forest = v.d.forest().cloned().or_else(game);
                self.known = Some((revision, forest.map(|f| CampaignTrees::new(f, v.frame.map.width, v.frame.map.height))));
                vec![]
            }
        }
    }

    pub fn update(&mut self, v: &View, files: Option<&dyn Files>, scene: &mut RenderScene, layer: LayerId) {
        wce_foundation::wce_prof!("props.trees");
        let mut ids = self.follow(v, files);
        ids.extend(&v.outline.touched_trees);
        let roads = v.d.view_roads.as_ref().filter(|_| v.d.roads_at_start);
        let farmed = !same(roads, self.farms.as_ref().map(|f| &f.roads));
        if farmed {
            self.farms = roads.map(|r| Farms { cells: r.farms.iter().map(|(c, _)| *c).collect(), roads: r.clone() });
        }
        let Some((_, Some(trees))) = &self.known else { return };

        let (cx, cy) = v.frame.cell_of(f64::from(v.target.x), f64::from(v.target.z));
        let reach = (TREE_REACH * trees.cells_per_unit).max(v.filters.radius as f32);
        // Where the drawn disc is, until the camera is a part of the props' radius off it.
        let was = self.disc.filter(|d| d.2 == reach);
        let step = (v.filters.radius as f32 / 4.0).max(1.0);
        let at = was.map(|d| (d.0, d.1)).filter(|d| (d.0 - cx as f32).hypot(d.1 - cy as f32) < step).unwrap_or((cx as f32, cy as f32));
        let k =
            Drawing { trees, v, farms: self.farms.as_ref(), at, reach, unit: unit(v, trees), size: TREE_SIZE / scene.game_units.max(1e-9) };

        match was.filter(|_| !farmed && self.of.as_ref() == Some(&v.filters)) {
            Some((x, y, _)) if (x, y) == at => {}
            Some((x, y, _)) => {
                ids.extend(trees.near_not(at, (x, y), reach).map(tree_item));
                ids.extend(trees.near_not((x, y), at, reach).map(tree_item));
            }
            None => {
                ids.extend(trees.near(at.0, at.1, reach).map(tree_item));
                ids.extend(self.standing.keys());
            }
        }
        self.standing.follow(scene, layer, v.doc, ids, |item| k.stand(item));
        // Those drawn before the land under them was known.
        let risen = std::mem::take(&mut self.risen);
        let again: Vec<u64> = if risen.anywhere {
            self.standing.keys().collect()
        } else {
            risen
                .cells
                .iter()
                .flat_map(|&[x0, y0, x1, y1]| trees.within([x0 - FELT, y0 - FELT, x1 + FELT, y1 + FELT]))
                .map(tree_item)
                .collect()
        };
        self.standing.stand_again(scene, again, |item| Some(k.world(trees.forest.tree(item_tree(item)?)?)));
        self.disc = Some((at.0, at.1, reach));
        self.of = Some(v.filters.clone());
    }

    pub fn clear(&mut self) {
        self.standing.clear();
        (self.disc, self.of) = (None, None);
    }

    /// Per tree within the props' radius: the file's y and the ground's height in the list's units (the view's over the frame's a unit).
    pub fn heights(&self, v: &View) -> Vec<(f32, f32)> {
        let Some(trees) = self.known() else { return vec![] };
        let (cx, cy) = v.frame.cell_of(f64::from(v.target.x), f64::from(v.target.z));
        let unit = unit(v, trees);
        let near = trees.near(cx as f32, cy as f32, v.filters.radius as f32).filter_map(|i| trees.forest.tree(i));
        near.map(|t| {
            let (x, y) = trees.cell(t.at);
            let (fx, fz) = v.frame.from_map.apply(f64::from(x), f64::from(y));
            (t.at[1], v.frame.lift(fx, fz) / unit)
        })
        .collect()
    }
}
