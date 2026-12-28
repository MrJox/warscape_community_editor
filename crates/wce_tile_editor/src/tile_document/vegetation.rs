//! The tile's procedural trees: generated as BOB would (`wce_tile::vegetation`) for the terrain look's climate, from the tile's seeds,
//! height map, saved blend map, exclusion polygons and static trees and the Assembly Kit's vegetation parameters, and drawn with the static
//! VEGETATION_INSTANCEs. The packed tile's lists (`<list>.tree_list.bin`, BOB's from before) are not drawn: their generated trees came from
//! seeds a decompiled tile does not have. A generated list holds the static trees too (those inside an exclusion polygon, hidden ones
//! included), so a list tree standing where a static instance stands is skipped.
//!
//! How the game places a list tree (empire.retail.dll FUN_10429b80, docs/re/vegetation.md): at the stored x and z, with the stored height
//! when the tree is freeform and on the terrain otherwise, scaled by the scale byte / 127, turned by a random yaw. The yaw comes from the
//! MSVC rand LCG seeded with 0x49710ae3 at the start of every list (of every worker's share of it, so the game's yaws depend on its thread
//! count; this is the one-worker sequence). Every tree is tilted to the terrain: its up axis goes along the terrain normal measured 0.5 m around it.
//! The static VEGETATION_INSTANCEs are list trees in the game, so they are drawn tilted too, and with the model the list's climate
//! converts their key to (`per_climate_tree_conversions.xml`, as BOB writes them into the list).
//!
//! When the trees can't be generated (no kit vegetation parameters, as Rome 2's; a tile outside a kit's raw_data; no seeds), the packed list
//! of the climate is drawn instead, as shipped. The trees are generated again when what the generator reads changes (the heights, the
//! painting, the seeds, the exclusion polygons: `follow_vegetation_inputs`). A change of the trees placed by hand does not generate them
//! again: the generator does not read them. One outside the exclusion polygons changes nothing of the list (it is drawn by itself); one in
//! a polygon is added to the list by BOB, so the list is made again from the kept generator's map (`relist_trees`) with the static trees
//! added as BOB adds them: the list's unstable sort then orders the trees of every model differently, which turns nearly all of them. The packed lists are also read to convert a decompiled project's whole-tile exclusion polygon
//! (`static_cover`).

use std::collections::{BTreeMap, HashSet};
use std::io::Cursor;
use std::sync::Arc;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::fastbin_lists::{TREE_LIST_EXTENSION, TreeListFile};
use wce_formats::old_lists::{OldList, OldListKind};
use wce_foundation::log;
use wce_foundation::math::{Float3, Float4x4, rotation_y, scaling, translation};
use wce_scene::render_scene::{EntityId, LayerId, MeshInstance, Payload, RenderScene};

use wce_foundation::math::Double3;
use wce_tile::ted_scene::TedScene;
use wce_tile::tile_project::TileProject;
use wce_tile::vegetation::{self, GeneratedTrees, GenerationParams, list_xz_to_metres};
use wce_tile::world_transform::world_transform;

use super::{TERRAIN, Tile, TileDocument};

/// The root attribute saying the packed lists (the carried ones of a decompiled project) are mirrored: the tile was flipped whole since
/// (`TileDocument::flip_tile`; "x", "z" or "xz"). Read by `convert_whole_tile_exclusion`.
pub const LIST_FLIP_ATTR: &str = "wce_list_flip";

/// The category generated for a climate the kit has none for: BOB's list for no particular climate.
pub const DEFAULT_TREE_LIST: &str = "default";

const SEED: u32 = 0x4971_0ae3;

/// The older tree lists' extension (Rome 2's tiles have no `.tree_list.bin`).
const OLD_TREE_LIST_EXTENSION: &str = ".tree_list";

/// The folder of a decompiled project its tile's vegetation files are carried in (`wce_tile_io::attila::stage_c::CARRIED_DIR`).
pub(crate) const CARRIED_DIR: &str = "decompiled_vegetation";

/// FUN_10429b80's yaw step (2 pi / 65536, as the game rounds it).
const YAW_STEP: f32 = f32::from_bits(0x38c9_10a4);

/// How close a list tree must be to a static instance (x and z, world units) to be that instance.
const SAME_TREE: f32 = 0.02;

/// One tree of a list, in the list's own frame.
#[derive(Clone, Debug)]
pub(crate) struct ListTree {
    pub model: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub scale: f32,
    pub freeform: bool,
    pub yaw: f32,
}

/// A generation running on a thread of its own: what it is for, and where its result lands (shared, so that the state stays `Clone`).
#[derive(Clone, Debug)]
pub(crate) struct Job<T> {
    pub name: String,
    pub done: Arc<std::sync::Mutex<Option<Result<T, String>>>>,
}

impl<T: Send + 'static> Job<T> {
    /// Runs `work` on a thread below normal priority (the editor's frames go first).
    pub(crate) fn start(name: String, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        let done = Arc::new(std::sync::Mutex::new(None));
        let slot = done.clone();
        let _ = std::thread::Builder::new().name("vegetation".to_owned()).spawn(move || {
            wce_foundation::jobs::lower_thread_priority();
            let result = work();
            *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(result);
        });
        Self { name, done }
    }

    /// Its result, once (None while it runs).
    pub(crate) fn take(&self) -> Option<Result<T, String>> {
        self.done.lock().unwrap_or_else(|p| p.into_inner()).take()
    }
}

/// A decoded list, kept while the display shows it, and the entities drawing it.
#[derive(Clone, Debug, Default)]
pub(crate) struct TreeList {
    pub name: String,
    pub trees: Arc<Vec<ListTree>>,

    /// The tile's packed lists, looked up once (`packed_tree_lists`).
    pub packed_names: std::cell::OnceCell<Vec<String>>,

    /// What the trees and the grass were made from (`follow_vegetation_inputs`'s `Made`).
    pub made_from: Option<Made>,

    /// The history, heights, painting and climate when they were last looked at; a change seen and since when (it is acted on once things
    /// have been still for a moment).
    pub gate: Option<u64>,
    pub pending: Option<(Made, std::time::Instant)>,

    /// What the entities show (the list's name, empty for none, and whether vegetation is hidden), and their ids.
    pub shown: Option<(String, bool)>,
    pub entities: std::ops::Range<EntityId>,

    /// The Assembly Kit's vegetation parameters, read once (None without a kit or when they don't read).
    pub params: std::cell::OnceCell<Option<Arc<GenerationParams>>>,

    /// The list being generated (`tree_list`), its trees drawn once it is done; the ones drawn before stay until then.
    pub job: Option<Job<(Vec<ListTree>, Arc<GeneratedTrees>)>>,

    /// Whether the trees placed by hand at these positions (x, z bits) are in or at an exclusion polygon, for the polygons of that hash
    /// (`follow_vegetation_inputs`).
    pub in_polygon: (u64, std::collections::HashMap<(u32, u32), bool>),

    /// The climate the static trees' entities have the models of.
    pub statics_climate: Option<String>,

    /// The generator's map the shown list was made from (its name's), kept while the generator's inputs stay the same: a change of the
    /// trees placed by hand makes the list again from it (`relist_trees`) instead of generating the trees again.
    pub generated: Option<(String, Arc<GeneratedTrees>)>,
}

/// What the vegetation was made from, as hashes (`follow_vegetation_inputs`): the tree generator's inputs (the heights, the painting, the
/// seeds, the exclusion polygons), the trees placed by hand in or at an exclusion polygon (those BOB adds to the list), all the trees placed
/// by hand, the grass's inputs, and the climate the grass was drawn in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Made {
    generator: u64,
    listed: u64,
    by_hand: u64,
    grass: u64,
    climate: String,
}

impl Tile {
    /// Whether the trees are being generated (on their thread), or are about to be after a change (the opening progress shows it).
    pub fn generating_trees(&self) -> bool {
        self.trees.job.is_some() || self.trees.pending.is_some()
    }

    /// Whether the grass is being generated (on its thread).
    pub fn generating_grass(&self) -> bool {
        self.grass.job.is_some()
    }

    /// The matrix an instance's model is drawn with: [`Tile::shown_matrix`], tilted to the terrain for a tree.
    pub fn drawn_matrix(&self, elem: usize) -> Float4x4 {
        let w = self.shown_matrix(elem);
        if self.tscene().type_of(elem) == "ProjectedDecalInstance" {
            return self.refit_decal(w);
        }

        if self.tscene().type_of(elem) != "VEGETATION_INSTANCE" {
            return w;
        }

        let p = Float3::new(w.m[0][3], w.m[1][3], w.m[2][3]);
        translation(p) * self.terrain_tilt(p.x, p.z) * translation(Float3::new(-p.x, -p.y, -p.z)) * w
    }

    /// A projected decal's box as the game draws it: refitted to the terrain under it when that is shorter (`wce_tile::decal_refit`; the game's
    /// `rescale_battle_prop_decals`, docs/re/renderer.md), so that it paints the ground and what stands within half a unit of it, not
    /// what stands higher. Read when the decal's entity is made or refreshed, as a landscape item's height is.
    pub(crate) fn refit_decal(&self, w: Float4x4) -> Float4x4 {
        if !self.project.has_height() {
            return w;
        }

        let u = self.unit();
        let rows: [[f64; 4]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| f64::from(w.m[r][c])));
        let ground = |x: f64, z: f64| self.project.height_at(x, z) / u + f64::from(self.context_lift(x as f32, z as f32));
        let step = self.project.mpp_x().min(self.project.mpp_z());
        let margins = [wce_tile::decal_refit::LOWER_MARGIN / u, wce_tile::decal_refit::UPPER_MARGIN / u];
        let Some(fit) = wce_tile::decal_refit::refit(rows, &ground, step, margins) else { return w };
        let mut out = w;
        for (r, row) in fit.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                out.m[r][c] = *v as f32;
            }
        }

        out
    }

    /// A placed tree's piece without the tilt, as its instance's POSITION5..7 ([`untilted_rows`]).
    pub(crate) fn untilted_piece_rows(&self, elem: usize, piece: usize) -> [[f32; 4]; 3] {
        let w = self.shown_matrix(elem);
        untilted_rows(&self.piece_props.get(&(elem, piece)).map_or(w, |p| w * super::view::piece_local(p)))
    }

    /// FUN_10429b80's tilt at a world point: the rotation that takes the up axis to the terrain normal, the normal from heights 0.5 m to each side.
    pub(crate) fn terrain_tilt(&self, x: f32, z: f32) -> Float4x4 {
        if !self.project.has_height() {
            return Float4x4::IDENTITY;
        }

        let h = |x: f32, z: f32| (self.project.height_at(f64::from(x), f64::from(z)) / self.unit()) as f32;
        tilt(h(x - 0.5, z) - h(x + 0.5, z), h(x, z - 0.5) - h(x, z + 0.5))
    }

    /// The packed tile's folder in the game files (`terrain/tiles/battle/<set>/.../<variation>/`), for a tile under a raw_data.
    pub(crate) fn packed_folder(&self) -> Option<String> {
        let dir = self.project.dir.to_string_lossy().replace('\\', "/").to_lowercase();
        let at = dir.find("/terrain/tiles/")?;
        Some(format!("{}/", dir[at + 1..].trim_end_matches('/')))
    }

    /// Whether the tile's packed lists (BOB's, made before) are mirrored along x and along z: the tile was flipped whole since (the root's
    /// `LIST_FLIP_ATTR`).
    pub(crate) fn list_flip(&self) -> (bool, bool) {
        let doc = self.tscene().doc();
        let v = doc.get(doc.roots()[0], LIST_FLIP_ATTR).unwrap_or_default();
        (v.contains('x'), v.contains('z'))
    }

    /// A file of `dir` by its name, whatever its case (the lists are named by lower case names, `ROME_Med.tree_list.bin` is `rome_med`'s).
    pub(crate) fn read_local(dir: &std::path::Path, file: &str) -> Option<Vec<u8>> {
        let file = file.to_lowercase();
        let path = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.is_file() && p.file_name().is_some_and(|f| f.to_string_lossy().to_lowercase() == file))?;
        std::fs::read(path).ok()
    }

    /// A file of the project by its name whatever its case ([`Self::read_local`]): the viewed variation's own when it has one, else the
    /// project folder's (as `TileProject::own_file`).
    pub(crate) fn read_own(&self, file: &str) -> Option<Vec<u8>> {
        Self::read_local(&self.project.own_dir(), file).or_else(|| Self::read_local(&self.project.dir, file))
    }

    /// The packed tree lists of the tile (their names: `default`, `rome_med`, ...): in its folder, the game files, or carried by a
    /// decompiled project. Drawn only when the trees can't be generated ([`Tile::trees_unavailable`]).
    fn packed_tree_lists(&self) -> &[String] {
        self.trees.packed_names.get_or_init(|| {
            let mut names = Vec::new();
            if let (Some(files), Some(folder)) = (self.files.as_deref(), self.packed_folder()) {
                for extension in [TREE_LIST_EXTENSION, OLD_TREE_LIST_EXTENSION] {
                    for path in files.list(&folder, extension) {
                        let file = &path[folder.len()..];
                        if !file.contains('/') {
                            names.push(file.trim_end_matches(extension).to_lowercase());
                        }
                    }
                }
            }

            let own = self.project.own_dir();
            for dir in [self.project.dir.clone(), own.clone(), own.join(CARRIED_DIR)].into_iter().filter_map(|d| std::fs::read_dir(d).ok())
            {
                for entry in dir.flatten() {
                    let file = entry.file_name().to_string_lossy().to_lowercase();
                    if let Some(name) = file.strip_suffix(TREE_LIST_EXTENSION).or_else(|| file.strip_suffix(OLD_TREE_LIST_EXTENSION)) {
                        names.push(name.to_owned());
                    }
                }
            }

            names.sort();
            names.dedup();
            names
        })
    }

    /// A packed list's file: the FASTBIN one, else the older one (whether it is); in the tile's folder, the game files, then the carried
    /// folder.
    fn read_tree_list(&self, name: &str) -> Option<(Vec<u8>, bool)> {
        [(TREE_LIST_EXTENSION, false), (OLD_TREE_LIST_EXTENSION, true)].into_iter().find_map(|(extension, old)| {
            let file = format!("{name}{extension}");
            let bytes = self
                .read_own(&file)
                .or_else(|| self.files.as_deref()?.read(&format!("{}{file}", self.packed_folder()?)).ok())
                .or_else(|| Self::read_local(&self.project.own_dir().join(CARRIED_DIR), &file))?;
            Some((bytes, old))
        })
    }

    /// A packed list's trees, mirrored as the tile was flipped since ([`Tile::list_flip`]); empty when it is missing or doesn't read.
    fn packed_tree_list(&self, name: &str) -> Vec<ListTree> {
        let Some((bytes, old)) = self.read_tree_list(name) else { return vec![] };
        let decoded = if old {
            OldList::parse(OldListKind::Tree, &bytes)
                .map(|list| old_list_trees(&list))
                .map_err(|error| format!("{name}{OLD_TREE_LIST_EXTENSION}: {error}"))
        } else {
            TreeListFile::decode(&mut Cursor::new(bytes), &None)
                .map(|file| list_trees(&file, self.unit(), self.project.extent_z()))
                .map_err(|error| format!("{name}{TREE_LIST_EXTENSION}: {error}"))
        };

        let mut trees = decoded.unwrap_or_else(|error| {
            log::warn(error);
            vec![]
        });
        let (fx, fz) = self.list_flip();
        let (ex, ez) = (self.project.extent_x() as f32, self.project.extent_z() as f32);
        for t in &mut trees {
            if fx {
                t.x = ex - t.x;
            }

            if fz {
                t.z = ez - t.z;
            }
        }

        trees
    }

    /// The list drawn: generated for [`Tile::tree_category`], or when the trees can't be generated, the packed list of the terrain look's
    /// climate as the game picks it (its own when the tile has one, else `default`). Empty for none.
    fn tree_list_wanted(&self) -> String {
        if self.trees_unavailable().is_none() {
            return self.tree_category().unwrap_or_default();
        }

        let packed = self.packed_tree_lists();
        let own = self.look.climate.to_lowercase();
        [own, DEFAULT_TREE_LIST.to_owned()].into_iter().find(|n| packed.contains(n)).unwrap_or_default()
    }

    /// The tree categories the kit's generator has (`default`, the climate keys), empty without its parameters.
    pub fn tree_categories(&self) -> Vec<String> {
        self.generation_params().map(|p| p.categories.iter().map(|c| c.to_lowercase()).collect()).unwrap_or_default()
    }

    /// The category the trees are generated for: the display's choice, else the terrain look's climate as the game picks it (its own list
    /// when the kit has one, else `default`). None without the kit's parameters.
    pub fn tree_category(&self) -> Option<String> {
        let params = self.generation_params()?;
        let want = if self.display.tree_category.is_empty() {
            self.look.climate.to_lowercase()
        } else {
            self.display.tree_category.to_lowercase()
        };
        Some(if params.category(&want).is_some() { want } else { DEFAULT_TREE_LIST.to_owned() })
    }

    /// Why the trees can't be generated; None when they can.
    pub fn trees_unavailable(&self) -> Option<&'static str> {
        if self.generation_params().is_none() {
            Some("no Assembly Kit vegetation parameters (Rome 2's and Three Kingdoms' kits have none)")
        } else if self.project.raw_root.is_none() {
            Some("the tile is not under an Assembly Kit's raw_data")
        } else if vegetation::seeds(self.tscene()).is_none() {
            Some("tile.ted has no <Vegetation> seeds")
        } else if self.project.blend.is_none()
            && crate::tk_ground::is_three_kingdoms(&self.project.dir)
            && !self.project.dir.join("blend_map.tif").is_file()
        {
            // Decompiled from its binary: its ground is Three Kingdoms' own blend maps, which the generator does not read.
            Some("the tile has no blend_map.tif")
        } else {
            None
        }
    }

    /// The climate whose conversions the static trees are drawn with: the trees' category (none for `default`), whether they are drawn or not.
    pub(crate) fn vegetation_climate(&self) -> String {
        self.tree_category().unwrap_or_default()
    }

    /// What the trees drawn are, for the ground chip: the reason they are not generated and the packed list drawn instead (if any).
    pub fn trees_note(&self) -> Option<String> {
        let why = self.trees_unavailable()?;
        Some(match self.display.tree_list.as_str() {
            "" => format!("not generated: {why}; the tile has no packed list either"),
            list => format!("not generated: {why}; the packed {list} list is drawn (BOB's, as shipped)"),
        })
    }

    /// A vegetation key as the shown list's climate converts it (BOB's static trees in that list), or the key itself.
    pub(crate) fn converted_vegetation_key(&self, key: &str) -> String {
        let climate = self.vegetation_climate();
        if climate.is_empty() {
            return key.to_owned();
        }

        self.generation_params()
            .and_then(|p| p.conversions.get(&climate).and_then(|t| t.get(&key.to_lowercase())).cloned())
            .unwrap_or_else(|| key.to_owned())
    }

    fn generation_params(&self) -> Option<Arc<GenerationParams>> {
        self.trees
            .params
            .get_or_init(|| {
                let dir = vegetation::params_dir(&self.project)?;
                match GenerationParams::load(&dir) {
                    Ok(p) => Some(Arc::new(p)),
                    Err(error) => {
                        log::warn(format!("vegetation parameters: {error}"));
                        None
                    }
                }
            })
            .clone()
    }

    /// Drops the decoded or generated list, so the next update reads or generates it again (after editing the seeds, the exclusions...).
    pub fn reload_tree_list(&mut self) {
        self.trees.generated = None;
        self.relist_trees();
    }

    /// Makes the list again from the generator's map it was made from, for the trees placed by hand as they are now (BOB adds those inside
    /// an exclusion polygon to the list after generating: they take a place in its order, and so turn the trees after them). The trees
    /// are generated again only when there is no such map (a packed list, nothing generated yet): the generator does not read them.
    pub(crate) fn relist_trees(&mut self) {
        // A list of the tile as it was is not wanted any more.
        self.trees.job = None;
        self.trees.name.clear();
        self.trees.shown = None;
    }

    /// BOB's trees for a list (a category) from the tile as it is now, on a thread of its own: what it reads of the tile is taken here
    /// (the heights, the painting, the seeds, the static trees), the generator runs there. With the generator's map of that list kept
    /// (`TreeList::generated`), only the static trees are added to it again.
    fn start_tree_job(&self, name: &str) -> Result<Job<(Vec<ListTree>, Arc<GeneratedTrees>)>, String> {
        let params = self.generation_params().ok_or("no Assembly Kit vegetation parameters")?;
        let category = params.category(name).ok_or_else(|| format!("no vegetation category {name}"))?;
        // A combined project's variation as its own scene (the others' polygons and trees are not its).
        let scene = self.project.variation_scene()?;
        let files = self.files.clone();
        let exists = move |p: &str| files.as_deref().is_none_or(|f| f.exists(&p.replace('\\', "/").to_lowercase()));
        let label = name.to_owned();
        let seeds = vegetation::seeds(&scene).ok_or("tile.ted has no <Vegetation> seeds")?;
        if let Some((_, generated)) = self.trees.generated.as_ref().filter(|(n, _)| n == name) {
            let generated = generated.clone();
            let statics = vegetation::static_trees_for(&scene, generated.exclusions());
            return Ok(Job::start(name.to_owned(), move || {
                let list = generated.tree_list(&params, &statics, &exists);
                Ok((list_of_generated(&list, seeds.stable), generated))
            }));
        }

        wce_foundation::wce_prof!("trees.start_job");
        // The tile's parts copied here; made into the generator's inputs on the job's thread.
        let source = vegetation::tile_input_source(&self.project)?;
        let statics = {
            wce_foundation::wce_prof!("trees.statics");
            vegetation::static_trees_for(&scene, source.exclusions())
        };
        Ok(Job::start(name.to_owned(), move || {
            let inputs = source.build()?;
            let start = std::time::Instant::now();
            let generated = Arc::new(GeneratedTrees::generate(inputs, &params, category, seeds));
            let list = generated.tree_list(&params, &statics, &exists);
            log::info(format!("{label}: {} trees generated in {:.2} s", list.len(), start.elapsed().as_secs_f32()));
            Ok((list_of_generated(&list, seeds.stable), generated))
        }))
    }

    /// A finished tree generation: its trees are the list's, drawn again at the next update. True when one finished.
    fn poll_tree_job(&mut self) -> bool {
        let Some(job) = &self.trees.job else { return false };
        let Some(result) = job.take() else { return false };
        let name = job.name.clone();
        self.trees.job = None;
        let trees = match result {
            Ok((trees, generated)) => {
                self.trees.generated = Some((name.clone(), generated));
                trees
            }

            Err(error) => {
                log::warn(format!("generating the {name} trees: {error}"));
                self.trees.generated = None;
                vec![]
            }
        };
        self.trees.name = name;
        self.trees.trees = Arc::new(trees);
        self.trees.shown = None;
        true
    }

    /// The trees of the display's list, once per list: generated for its category (on a thread: empty until it is done), or the packed
    /// list when the trees can't be generated; empty when it is off.
    pub(crate) fn tree_list(&mut self) -> Arc<Vec<ListTree>> {
        let name = self.display.tree_list.clone();
        if name.is_empty() {
            return Arc::default();
        }

        if self.trees.name == name {
            return self.trees.trees.clone();
        }

        // The packed list (it can't be generated): read now.
        if self.trees_unavailable().is_some() {
            self.trees.name.clone_from(&name);
            let trees = self.packed_tree_list(&name);
            self.trees.trees = Arc::new(trees);
            return self.trees.trees.clone();
        }

        // Generated on a thread: nothing new until it is done (`poll_tree_job`).
        if self.trees.job.as_ref().is_none_or(|j| j.name != name) {
            match self.start_tree_job(&name) {
                Ok(job) => self.trees.job = Some(job),
                Err(error) => {
                    log::warn(format!("generating the {name} trees: {error}"));
                    self.trees.name.clone_from(&name);
                    self.trees.trees = Arc::default();
                }
            }
        }

        Arc::default()
    }

    /// The trees and the grass made again when what they are made from changed: the heights, the painting, the seeds, the exclusion
    /// polygons and the static trees (the trees), the climate (the grass's models). Looked at when the history, the heights, the painting or
    /// the climate moved, and acted on once nothing has moved for `SETTLE` (a drag or a stroke makes them once, at its end).
    pub(crate) fn follow_vegetation_inputs(&mut self) {
        use std::hash::{Hash, Hasher};
        const SETTLE: std::time::Duration = std::time::Duration::from_millis(400);
        // Not during a stroke or a drag (the gizmo's, a building's): finding what changed hashes every exclusion (15 ms at each step of a
        // drag on western_city_a); the trees follow once it ends.
        if self.stroke_open || self.drag_open {
            return;
        }

        let heights = self.project.height.as_ref().map(|h| h.version());
        let blend = self.project.blend.as_ref().map(|b| b.changes());
        let climate = self.look.climate.to_lowercase();
        let mut g = std::hash::DefaultHasher::new();
        (self.history_version, heights, blend, &climate).hash(&mut g);
        let gate = g.finish();
        if self.trees.gate != Some(gate) {
            self.trees.gate = Some(gate);
            let (cached_for, mut cached) = std::mem::take(&mut self.trees.in_polygon);
            let sc = self.tscene();
            let mut grass = std::hash::DefaultHasher::new();
            (heights, blend, vegetation::grass_seed(sc), self.stable_vegetation()).hash(&mut grass);

            // The tree generator's inputs.
            let mut generator = std::hash::DefaultHasher::new();
            (heights, blend, vegetation::seeds(sc).map(|s| (s.trees, s.decals, s.vfx, s.stable))).hash(&mut generator);
            let exclusions = vegetation::exclusions(sc);
            let mut outlines = std::hash::DefaultHasher::new();
            for outline in &exclusions {
                outline.iter().for_each(|(x, z)| (x.to_bits(), z.to_bits()).hash(&mut outlines));
            }
            let outlines = outlines.finish();
            outlines.hash(&mut generator);

            // The trees placed by hand, all of them and those BOB adds to the list (in an exclusion polygon; within 1 cm of one too, as
            // their positions here are not BOB's to the last bit): from the index when it says how things are (their key, scale and
            // placement by number; reading three attribute texts of every tree after each edit was 2.5 ms on wildmen_city_a/medium).
            // Whether a tree is in a polygon is kept by its position while the polygons stay the same: testing all of them after each
            // edit took 22 ms on middle_men_port_a (4,410 trees in polygons of many points; a debug build).
            let (mut listed, mut trees) = (std::hash::DefaultHasher::new(), std::hash::DefaultHasher::new());
            if cached_for != outlines {
                cached.clear();
            }
            let mut seen = std::collections::HashMap::with_capacity(cached.len());
            let near = vegetation::ExclusionTest::new(exclusions, 0.01 * self.unit() as f32);
            let unit = self.unit() as f32;
            let mut in_list = |p: Float3| {
                let at = (p.x.to_bits(), p.z.to_bits());
                *seen.entry(at).or_insert_with(|| cached.get(&at).copied().unwrap_or_else(|| near.near(p.x * unit, p.z * unit)))
            };
            let doc = sc.doc();
            let ix = &self.idx;
            if ix.valid && ix.type_.len() == doc.elements().len() {
                if let Some(veg) = ix.type_names.iter().position(|t| t == "VEGETATION_INSTANCE").map(|t| t as u16) {
                    for &e in self.instances.iter().filter(|&&e| ix.type_[e] == veg) {
                        let p = self.world_position(e);
                        let key = ix.key[e].map(|k| ix.keys[k as usize].as_str());
                        let tree = (p.x.to_bits(), p.y.to_bits(), p.z.to_bits(), key, ix.scale[e].map(f32::to_bits), ix.mode[e]);
                        tree.hash(&mut trees);
                        if in_list(p) {
                            tree.hash(&mut listed);
                        }
                    }
                }
            } else {
                for &e in &self.instances {
                    if sc.type_of(e) == "VEGETATION_INSTANCE" {
                        let p = self.world_position(e);
                        let tree = (
                            p.x.to_bits(),
                            p.y.to_bits(),
                            p.z.to_bits(),
                            doc.get(e, "key"),
                            doc.get(e, "scale"),
                            doc.get(e, "surface_mode"),
                        );
                        tree.hash(&mut trees);
                        if in_list(p) {
                            tree.hash(&mut listed);
                        }
                    }
                }
            }
            self.trees.in_polygon = (outlines, seen);
            let now =
                Made { generator: generator.finish(), listed: listed.finish(), by_hand: trees.finish(), grass: grass.finish(), climate };
            match &self.trees.made_from {
                // The first look: what was made (or is about to be) is made from this.
                None => self.trees.made_from = Some(now),
                Some(made) if *made == now => self.trees.pending = None,
                Some(_) => self.trees.pending = Some((now, std::time::Instant::now())),
            }
        }

        let Some((now, since)) = self.trees.pending.clone() else { return };
        if since.elapsed() < SETTLE {
            return;
        }

        self.trees.pending = None;
        let Some(made) = self.trees.made_from.replace(now.clone()) else { return };
        if made.generator != now.generator {
            self.reload_tree_list();
        } else if made.listed != now.listed || (made.by_hand != now.by_hand && self.trees.generated.is_none()) {
            // The generated trees stay where they are; the list is made again for the trees placed by hand that BOB adds to it. They take
            // a place in it, and the list's sort (MSVC's, not stable) then orders the trees of every model differently, which turns
            // nearly all of them (their yaws follow the order): all are drawn again. A packed list (nothing generated) is read again for
            // any of them, as before. A tree placed by hand anywhere else is drawn by itself and changes nothing of the list.
            self.relist_trees();
        }

        if made.grass != now.grass {
            self.reload_grass();
        } else if made.climate != now.climate {
            // The same patches, the climate's models.
            self.grass.shown = None;
        }
    }

    /// The list trees generated (waiting for them, a minute at most) and put on the scene: a context's template, read on a worker, is
    /// taken at once, and the generation runs on a thread of its own.
    pub(crate) fn trees_now(&mut self, scene: &mut RenderScene, layer: LayerId) {
        let t0 = std::time::Instant::now();
        loop {
            self.update_list_trees(scene, layer, false);
            if self.trees.job.is_none() || t0.elapsed().as_secs() > 60 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.update_list_trees(scene, layer, false);
    }

    /// The entities of the list trees follow the display (after a publish, which dropped them, or a change of list or of the vegetation's
    /// visibility).
    pub(crate) fn update_list_trees(&mut self, scene: &mut RenderScene, layer: LayerId, published: bool) {
        // The trees of the terrain look's climate (or the one chosen), while they are on.
        let list = if self.display.show_trees { self.tree_list_wanted() } else { String::new() };
        if self.display.tree_list != list {
            self.display.tree_list = list;
        }

        self.poll_tree_job();
        let want = (self.display.tree_list.clone(), self.display.hidden_types.contains("VEGETATION_INSTANCE"));
        if !published && self.trees.shown.as_ref() == Some(&want) {
            return;
        }

        // A list being generated: the trees drawn stay until it is done (no gap while it works).
        if !published && !want.0.is_empty() && self.trees.name != want.0 && !want.1 {
            let _ = self.tree_list();
            if self.trees.job.as_ref().is_some_and(|j| j.name == want.0) {
                return;
            }
        }

        if !published {
            scene.remove_range(self.trees.entities.clone());
            // Their models go by the climate (publishing gives them the climate's of then).
            let climate = self.vegetation_climate();
            if self.trees.statics_climate.as_ref() != Some(&climate) {
                self.update_static_tree_models(scene);
                self.trees.statics_climate = Some(climate);
            }
        } else {
            self.trees.statics_climate = Some(self.vegetation_climate());
        }

        let first = scene.next_id();
        let added = if want.1 { 0 } else { self.add_list_trees(scene, layer) };
        self.trees.entities = first..first + added as EntityId;
        self.trees.shown = Some(want);
    }

    /// The static instances' model entities with the model of their key as the shown list's climate converts it.
    fn update_static_tree_models(&mut self, scene: &mut RenderScene) {
        wce_foundation::wce_prof!("trees.static_models");
        for &e in &self.instances.clone() {
            if self.first_entity.get(e).is_none_or(|&f| f == 0)
                || self.entity_count[e] != 1
                || self.tscene().type_of(e) != "VEGETATION_INSTANCE"
            {
                continue;
            }

            let Some(model) = self.vegetation_instance_model(e) else { continue };
            if let Some(Payload::MeshInstance(mi)) = scene.find(self.first_entity[e]).map(|en| en.payload.clone())
                && mi.model != model
            {
                scene.update_payload(self.first_entity[e], Payload::MeshInstance(MeshInstance { model, ..mi }));
            }
        }
    }

    /// Adds the list's trees that are not static instances (shown or hidden) to the layer; they can't be selected (they belong to the seeds,
    /// not to tile.ted).
    fn add_list_trees(&mut self, scene: &mut RenderScene, layer: LayerId) -> usize {
        wce_foundation::wce_prof!("trees.add_list");
        let trees = self.tree_list();
        if trees.is_empty() {
            return 0;
        }

        let cell = |x: f32, z: f32| ((x / SAME_TREE).round() as i32, (z / SAME_TREE).round() as i32);
        let mut statics = HashSet::new();
        for &e in &self.instances {
            // Hidden ones too: their list trees are the same trees, hidden with them.
            if self.tscene().type_of(e) == "VEGETATION_INSTANCE" {
                let p = self.world_position(e);
                statics.insert(cell(p.x, p.z));
            }
        }

        let is_static = |x: f32, z: f32| {
            let (cx, cz) = cell(x, z);
            (-1..=1).any(|dx| (-1..=1).any(|dz| statics.contains(&(cx + dx, cz + dz))))
        };

        // The lists' z runs the other way (z = extent - world z); their heights are in scene units.
        let unit = self.unit() as f32;
        let extent = self.project.extent_z() as f32;
        let mut added = 0;
        let water = {
            wce_foundation::wce_prof!("trees.water_mask");
            self.water_mask()
        };
        // Each tree's ground on the pool (kept or not, its height and the ground's tilt: a whole list's took 40 ms of a frame after a
        // stroke); its entity in order after.
        use rayon::prelude::*;
        let p = &self.project;
        let u = self.unit();
        let has_height = p.has_height();
        let ground = trees
            .par_iter()
            .map(|t| {
                let z = extent - t.z;
                // Not on a road: a tile's packed list was made before it, and the blend map alone need not rule its trees out (as grass).
                if is_static(t.x, z) || super::roads::road_at_in(p, f64::from(t.x), f64::from(z)) || water.under(t.x, z) {
                    return None;
                }

                let h = |x: f32, z: f32| (p.height_at(f64::from(x), f64::from(z)) / u) as f32;
                let y = if t.freeform || !has_height { t.y / unit } else { h(t.x, z) };
                let tilted = if has_height {
                    tilt(h(t.x - 0.5, z) - h(t.x + 0.5, z), h(t.x, z - 0.5) - h(t.x, z + 0.5))
                } else {
                    Float4x4::IDENTITY
                };
                Some((z, y, tilted))
            })
            .collect::<Vec<_>>();
        // Their matrices on the pool too; the entities in order.
        let lf = self.lifting_lf();
        let placed = trees
            .par_iter()
            .enumerate()
            .zip(ground)
            .filter_map(|((k, t), g)| {
                let (z, y, tilted) = g?;
                let at = translation(Float3::new(t.x, y + lf.map_or(0.0, |lf| lf.height_at(t.x, z)), z));
                let turn = rotation_y(-t.yaw) * scaling(t.scale / unit);
                let seed = ((k as u32).wrapping_mul(2_654_435_761) >> 8) as f32 / 16_777_216.0;
                Some((k, at * tilted * turn, seed, untilted_rows(&(at * turn))))
            })
            .collect::<Vec<_>>();
        let source = self.source(TERRAIN);
        for (k, w, seed, [p5, p6, p7]) in placed {
            let mi =
                MeshInstance { model: trees[k].model.clone(), lod: true, p4: [seed, 1.0, 0.0, 1000.0], p5, p6, p7, ..Default::default() };
            let e = scene.add(layer, w, Payload::MeshInstance(mi), source);
            if let Some(en) = scene.find_mut(e) {
                en.locked = true;
            }

            added += 1;
        }

        added
    }
}

/// A decompiled project's exclusion polygon over the whole tile (the decompiler's until 2026-11-12: BOB kept the static trees and generated
/// nothing) replaced by polygons around its static trees (`wce_tile::vegetation::static_cover`, without the squares where the carried lists
/// have generated trees), so that the trees are generated around them. Done on the project as it opens, before the document is made from
/// it (the document's tables and the drawing then start from the new scene; the document says it is modified,
/// `TileDocument::set_converted_on_open`). How many polygons it made; None when the tile is not a decompiled one or has no such polygon.
///
/// # Errors
///
/// The scene's edit failed or does not read again.
pub fn convert_whole_tile_exclusion(project: &mut TileProject) -> Result<Option<usize>, String> {
    let dir = project.own_dir().join(CARRIED_DIR);
    if !dir.is_dir() {
        return Ok(None);
    }

    let unit = project.unit_scale;
    let (ex, ez) = (project.extent_x(), project.extent_z());
    let scene = &project.scene;

    // The decompiler's rectangle (4 points), not an outline of the trees that happens to reach every edge.
    let whole = vegetation::exclusion_outlines(scene).into_iter().filter(|(_, pts)| pts.len() == 4).find(|(_, pts)| {
        let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        for &(x, z) in pts {
            let (x, z) = (f64::from(x) / unit, f64::from(z) / unit);
            lo = (lo.0.min(x), lo.1.min(z));
            hi = (hi.0.max(x), hi.1.max(z));
        }

        lo.0 <= 0.0 && lo.1 <= 0.0 && hi.0 >= ex && hi.1 >= ez
    });
    let Some((elem, _)) = whole else { return Ok(None) };
    let doc = scene.doc();
    let layer = std::iter::successors(Some(elem), |&e| doc.elements()[e].parent)
        .find(|&e| scene.is_layer(e))
        .or_else(|| scene.scene_graph())
        .ok_or("the tile's exclusion polygon is in no layer")?;

    // The static trees (metres), and the carried lists' trees that are none of them: their generated ones.
    let statics = (0..doc.elements().len())
        .filter(|&e| doc.elements()[e].name == "VEGETATION_INSTANCE" && scene.in_variation(e))
        .map(|e| {
            let p = world_transform(scene, e).position;
            (p.x / unit, p.z / unit)
        })
        .collect::<Vec<_>>();
    let key = |x: f64, z: f64| ((x * 20.0).round() as i64, (z * 20.0).round() as i64);
    let at = statics.iter().map(|&(x, z)| key(x, z)).collect::<HashSet<_>>();
    let is_static = |x: f64, z: f64| {
        let (kx, kz) = key(x, z);
        (-1..=1).any(|dx| (-1..=1).any(|dz| at.contains(&(kx + dx, kz + dz))))
    };

    let flip = doc.get(doc.roots()[0], LIST_FLIP_ATTR).unwrap_or_default();
    let (fx, fz) = (flip.contains('x'), flip.contains('z'));
    let mut generated = vec![];
    for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let Ok(bytes) = std::fs::read(entry.path()) else { continue };
        let trees = if name.ends_with(TREE_LIST_EXTENSION) {
            TreeListFile::decode(&mut Cursor::new(bytes), &None).map(|f| list_trees(&f, unit, ez)).ok()
        } else if name.ends_with(OLD_TREE_LIST_EXTENSION) {
            OldList::parse(OldListKind::Tree, &bytes).map(|l| old_list_trees(&l)).ok()
        } else {
            None
        };

        for tree in trees.unwrap_or_default() {
            // The list's z runs from the far edge; mirrored as the tile was since (`list_flip`).
            let x = if fx { ex - f64::from(tree.x) } else { f64::from(tree.x) };
            let z = if fz { f64::from(tree.z) } else { ez - f64::from(tree.z) };
            if !is_static(x, z) {
                generated.push((x, z));
            }
        }
    }

    let cover = vegetation::static_cover::static_cover(&statics, &generated, (ex, ez));
    let w = world_transform(scene, layer);
    let to_layer = |x: f64, z: f64| w.rotation.transpose() * (Double3::new(x * unit, 0.0, z * unit) - w.position);
    let local = cover.iter().map(|outline| outline.iter().map(|&(x, z)| to_layer(x, z)).collect::<Vec<_>>()).collect::<Vec<_>>();

    // On a copy (the project is left as it was when this fails). The polygon goes first (its layer, before it, keeps its index), then the
    // new ones at the layer's end; the scene read again, as the tile opens (`TileProject::make_references`).
    let mut edited = TedScene::parse(project.scene.save())?;
    edited.remove(elem)?;
    for pts in &local {
        edited.add_polygon(Some(layer), "VegetationExclusionPolygonInstance", "Static trees", pts, &BTreeMap::new())?;
    }

    let lens = project.scene.shown().map(<[String]>::to_vec);
    project.scene = TedScene::parse(edited.save())?;
    project.scene.set_shown(lens);
    Ok(Some(cover.len()))
}

impl TileDocument {
    /// The project was converted as it opened (`convert_whole_tile_exclusion`): the document says it is modified until it is saved.
    pub fn set_converted_on_open(&mut self) {
        self.tile_mut().converted_on_open = true;
    }
}

/// The generator's trees as the list draws them: grouped by path as the list stores them (paths differing only in case are separate lists),
/// in the list's order, with the game's yaws (they restart per path); `stable`: each by its place, as one tree more turns all after it.
fn list_of_generated(generated: &[vegetation::ListTree], stable: bool) -> Vec<ListTree> {
    let mut models: Vec<(&str, Vec<&vegetation::ListTree>)> = vec![];
    for t in generated {
        match models.iter_mut().find(|(p, _)| *p == t.path) {
            Some((_, v)) => v.push(t),
            None => models.push((&t.path, vec![t])),
        }
    }

    let mut trees = vec![];
    for (path, items) in models {
        let model = path.replace('\\', "/").to_lowercase();
        let mut rand = SEED;
        for t in items {
            rand = rand.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
            let scale = f32::from(t.scale_byte) / 127.0;
            trees.push(ListTree {
                model: model.clone(),
                x: t.x,
                y: t.y,
                z: t.z,
                scale,
                freeform: false,
                yaw: if stable { vegetation::generate::stable_yaw(t.x, t.z) } else { (rand >> 16) as f32 * YAW_STEP },
            });
        }
    }

    trees
}

/// A tree's untilted matrix as its instance's POSITION5..7 (the rows): the tree shaders blend it with the tilted world matrix per vertex
/// (the game's `P2 * yaw * scale` beside `P1 * tilt * yaw * scale`, FUN_10429b80), so the trunk stays upright on a slope and only the
/// roots follow it (docs/re/vegetation.md, "Placement").
pub(crate) fn untilted_rows(m: &Float4x4) -> [[f32; 4]; 3] {
    [m.m[0], m.m[1], m.m[2]]
}

/// The rotation taking the up axis to the normal of a terrain whose height drops by `dx` along +x and `dz` along +z over 1 m.
pub(crate) fn tilt(dx: f32, dz: f32) -> Float4x4 {
    let l = (dx * dx + 1.0 + dz * dz).sqrt();
    let (nx, ny, nz) = (dx / l, 1.0 / l, dz / l);
    let r = (nx * nx + ny * ny).sqrt();
    let (c, s) = (ny / r, -nx / r);

    // Columns: (c, s, 0), the normal, and their cross product.
    let mut t = Float4x4::IDENTITY;
    t.m[0] = [c, nx, s * nz, 0.0];
    t.m[1] = [s, ny, -c * nz, 0.0];
    t.m[2] = [0.0, nz, c * ny - s * nx, 0.0];
    t
}

/// The trees of a decoded list with the game's yaws, in metres (`unit` scene units each), z from the far edge of a tile `extent_z` metres
/// long as Attila's lists have it (Three Kingdoms' z is the scene's).
fn list_trees(file: &TreeListFile, unit: f64, extent_z: f64) -> Vec<ListTree> {
    let mut trees = Vec::new();
    let tk = *file.tree_list().three_kingdoms();
    let (to_m, extent) = (list_xz_to_metres(tk, unit) as f32, extent_z as f32);
    for vector in file.tree_list().tree_list() {
        let model = vector.key().replace('\\', "/").to_lowercase();
        let mut rand = SEED;
        for item in vector.value() {
            rand = rand.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
            trees.push(ListTree {
                model: model.clone(),
                x: *item.x() * to_m,
                y: *item.y(),
                z: if tk { extent - *item.z() * to_m } else { *item.z() * to_m },
                scale: *item.scale(),
                freeform: *item.flags() != 0,
                yaw: (rand >> 16) as f32 * YAW_STEP,
            });
        }
    }

    trees
}

/// The trees of an older list (Rome 2's), as [`list_trees`]: a yaw sequence per model, none freeform.
fn old_list_trees(list: &OldList) -> Vec<ListTree> {
    let mut trees = Vec::with_capacity(list.len());
    for (t, (name, first)) in list.types.iter().enumerate() {
        let model = String::from_utf8_lossy(name).replace('\\', "/").to_lowercase();
        let end = list.types.get(t + 1).map_or(list.len(), |(_, next)| *next as usize);
        let mut rand = SEED;
        for i in *first as usize..end.min(list.len()) {
            rand = rand.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
            let [x, y, z] = list.position(i);
            trees.push(ListTree {
                model: model.clone(),
                x,
                y,
                z,
                scale: list.scale(i).unwrap_or(1.0),
                freeform: false,
                yaw: (rand >> 16) as f32 * YAW_STEP,
            });
        }
    }

    trees
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilt_is_a_rotation_to_the_normal() {
        for (dx, dz) in [(0.0, 0.0), (0.7, 0.0), (0.0, -0.4), (0.5, 0.9), (-1.3, 0.2)] {
            let t = tilt(dx, dz);
            let col = |j: usize| Float3::new(t.m[0][j], t.m[1][j], t.m[2][j]);
            let l = (dx * dx + 1.0f32 + dz * dz).sqrt();
            let up = col(1);
            assert!((up.x - dx / l).abs() < 1e-6 && (up.y - 1.0 / l).abs() < 1e-6 && (up.z - dz / l).abs() < 1e-6);
            for i in 0..3 {
                for j in 0..3 {
                    let d = wce_foundation::math::dot(col(i), col(j));
                    assert!((d - if i == j { 1.0 } else { 0.0 }).abs() < 1e-5, "{dx} {dz}: {i}.{j} = {d}");
                }
            }

            // Right-handed: no mirroring of the model.
            let (a, b, c) = (col(0), col(1), col(2));
            let det = a.x * (b.y * c.z - b.z * c.y) - a.y * (b.x * c.z - b.z * c.x) + a.z * (b.x * c.y - b.y * c.x);
            assert!((det - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn yaws_follow_the_msvc_lcg() {
        let mut state = SEED;
        state = state.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
        assert_eq!(state, 0x4971_0ae3u32.wrapping_mul(214_013).wrapping_add(2_531_011));
        assert!(((state >> 16) as f32 * YAW_STEP) < std::f32::consts::TAU + 1e-3);
    }
}
