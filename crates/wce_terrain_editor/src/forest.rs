//! A campaign map's trees in its document: the forest (`MapModel::forest`), its own file in the projects (`working_data/campaign_maps/...`),
//! which the strokes on the trees' image edit (`trees_image`). A tree is no item of the scene: nothing picks one.
//!
//! A tree's height is the one it has on the land the forest was read with ([`Self::land`](ForestState::land)); how far that land has been
//! moved since is added where it is drawn and where it is written, so no edit of the heights touches the trees' history.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use wce_editor_core::command::Command;
use wce_foundation::files::write_replacing;
use wce_terrain::forest::{Forest, TreeId};
use wce_terrain::paged::PagedU16;
use wce_terrain::trees_image::{HexCells, usual_bounds};
use wce_terrain::{LfRole, MapModel};
use wce_terrain_io::attila::campaign_heights::{LandLevel, TreeLift, tree_list};

use crate::MapDocument;
use crate::cells::CellWatch;
use crate::trees_image::{ImageChange, ImageRead, ImageState};

/// The top 16 bits of a key that say it is a tree's (the view's drawn ones); under them its model's place in the list, then its own among the model's.
const TREE: u64 = 0xf0e5;

/// The trees' folder in an autosave copy.
const AUTOSAVE_TREES: &str = "trees";

pub fn tree_item(id: TreeId) -> u64 {
    TREE << 48 | u64::from(id.kind & 0xffff) << 32 | u64::from(id.tree)
}

pub fn item_tree(item: u64) -> Option<TreeId> {
    (item >> 48 == TREE).then_some(TreeId { kind: (item >> 32) as u32 & 0xffff, tree: item as u32 })
}

/// The forest's state beside its trees, which are the model's.
#[derive(Default)]
pub struct ForestState {
    /// The file's path in the game, and in the projects.
    path: String,
    file: Option<PathBuf>,

    /// That file as last read or saved; none: there was none.
    on_disk: Option<Vec<u8>>,

    /// The forest as it was read, and whether it is the project's already.
    read: Option<Arc<Forest>>,
    own: bool,

    /// The land it was read with.
    land: Option<Arc<LandLevel>>,

    /// Moves with every change of the trees, undo and redo included.
    revision: Arc<AtomicU64>,

    /// The image they are planted from (`trees_image`), when the map has one.
    pub(crate) image: Option<ImageState>,
}

/// A map's trees read, on a worker.
pub struct ForestRead {
    /// The image they are planted from, or why the one there is can't be used.
    pub image: Result<Option<ImageRead>, String>,

    forest: Arc<Forest>,
    path: String,
    file: PathBuf,
    on_disk: Option<Vec<u8>>,
    own: bool,
    land: Option<Arc<LandLevel>>,
}

impl ForestRead {
    /// The trees of the campaign map `map`: the restored copy's (`copy`), else the project's (`working`: its `working_data`), else the
    /// game's, else none yet, in the `world` of its `map_data.esf` (west, south, east, north). None: no map that has trees (Rome 2's
    /// without a list). Their image is looked for in the project's `raw_data` (`raw`), then in the kits' (`kits`).
    ///
    /// # Errors
    ///
    /// A list that doesn't read.
    pub fn new(
        map: &str,
        model: &MapModel,
        (working, raw, kits): (&Path, &Path, &[PathBuf]),
        copy: Option<&Path>,
        world: Option<[f64; 4]>,
        game: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Option<Self>, String> {
        let path = tree_list(map);
        let file = working.join(&path);
        let on_disk = read(&file)?;
        let restored = copy.map_or(Ok(None), |c| read(&c.join(AUTOSAVE_TREES).join(&path)))?;
        let own = restored.is_some() || on_disk.is_some();
        let forest = match restored.or_else(|| on_disk.clone()).or_else(|| game(&path)) {
            Some(bytes) => Forest::parse(&bytes).map(Arc::new).map_err(|e| format!("{path}: {e}"))?,
            None => {
                let tiles = model.layer(&wce_terrain::LayerRole::TileMap).map(|l| l.get());
                let Some(hexes) = tiles.and_then(|l| HexCells::new(l.width(), l.height())) else { return Ok(None) };
                let bounds = world.map_or_else(|| usual_bounds(&hexes), |w| w.map(|v| v as f32));
                Arc::new(Forest { bounds, kinds: vec![] })
            }
        };
        // The project's trees stand on the project's land, the game's on the game's.
        let land = if own {
            model.lf(LfRole::Land).map(|l| LandLevel::of(l.get(), model.built))
        } else {
            game(&format!("terrain/campaigns/{map}/lf_height_map.dds")).and_then(|b| LandLevel::shipped(&b))
        };
        let image = ImageRead::new(map, (model, &forest, own), raw, kits, copy.map(|c| c.join(AUTOSAVE_TREES)).as_deref());
        Ok(Some(Self { image, forest, path, file, on_disk, own, land: land.map(Arc::new) }))
    }
}

/// An edit of the trees: the forest before and after (the models it leaves alone are shared).
struct ForestCommand {
    name: String,
    before: Arc<Forest>,
    after: Arc<Forest>,
    key: u64,
    revision: Arc<AtomicU64>,

    /// What it changes in the trees' image.
    image: Option<ImageChange>,
    watch: Arc<CellWatch>,
}

impl ForestCommand {
    fn put(&self, model: &mut Option<MapModel>, forest: &Arc<Forest>, undo: bool) {
        let Some(m) = model.as_mut() else { return };
        m.forest = Some(forest.clone());
        self.revision.fetch_add(1, Ordering::Relaxed);
        let Some(change) = &self.image else { return };
        if let Some((before, after)) = &change.kinds {
            m.tree_kinds = if undo { before.clone() } else { after.clone() };
        }
        let Some((_, item)) = m.layers.get_mut(change.layer).filter(|_| !change.cells.is_empty()) else { return };
        let (layer, cells) = (item.edit(), &change.cells);
        if undo {
            cells.iter().rev().for_each(|((x, y), was, _)| _ = layer.paint(*x, *y, *was));
        } else {
            cells.iter().for_each(|((x, y), _, to)| _ = layer.paint(*x, *y, *to));
        }
        let rect =
            cells.iter().fold([u32::MAX, u32::MAX, 0, 0], |r, ((x, y), ..)| [r[0].min(*x), r[1].min(*y), r[2].max(x + 1), r[3].max(y + 1)]);
        self.watch.note(change.layer, rect);
    }
}

impl Command<Option<MapModel>> for ForestCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, model: &mut Option<MapModel>) {
        self.put(model, &self.after, false);
    }

    fn revert(&mut self, model: &mut Option<MapModel>) {
        self.put(model, &self.before, true);
    }

    fn merge_key(&self) -> u64 {
        self.key
    }

    fn merge_from(&mut self, next: &dyn Command<Option<MapModel>>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>() else { return false };
        self.after = n.after.clone();
        if let Some(more) = &n.image {
            let own = self.image.get_or_insert_with(|| ImageChange { layer: more.layer, cells: vec![], kinds: None });
            own.cells.extend_from_slice(&more.cells);
            if let Some((before, after)) = &more.kinds {
                own.kinds.get_or_insert_with(|| (before.clone(), after.clone())).1 = after.clone();
            }
        }
        true
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// What a forest's file is made of, away from the document (an export's worker).
pub struct ForestFile {
    forest: Arc<Forest>,
    land: Option<Arc<LandLevel>>,
    metres: f64,
    cell: f64,
}

impl ForestFile {
    /// How far the trees rise on `land`, a kit map's or one's in its built form.
    pub fn lift(&self, land: &PagedU16, built: bool) -> Option<TreeLift> {
        TreeLift::new(self.land.clone()?, LandLevel::of(land, built), self.metres, self.cell)
    }

    /// The tree list for the land `model` has now.
    pub fn bytes(&self, model: &MapModel) -> Vec<u8> {
        let lift = model.lf(LfRole::Land).and_then(|l| self.lift(l.get(), model.built));
        self.forest.write(|u, v| lift.as_ref().map_or(0.0, |l| l.at(u, v)))
    }
}

/// The trees.
impl MapDocument {
    pub fn forest(&self) -> Option<&Arc<Forest>> {
        self.model()?.forest.as_ref()
    }

    pub fn take_forest(&mut self, read: ForestRead) {
        let ForestRead { image, forest, path, file, on_disk, own, land } = read;
        let image = self.model_mut().and_then(|m| {
            m.forest = Some(forest.clone());
            image.ok().flatten().map(|i| i.give(m))
        });
        let revision = self.forest.revision.clone();
        revision.fetch_add(1, Ordering::Relaxed);
        self.forest = ForestState { path, file: Some(file), on_disk, read: Some(forest), own, land, revision, image };
    }

    /// Which state of the trees the document holds: another number after any change of them.
    pub fn forest_revision(&self) -> u64 {
        self.forest.revision.load(Ordering::Relaxed)
    }

    /// The forest when it is the project's: edited, or saved in it before.
    pub fn own_forest(&self) -> Option<ForestFile> {
        let edited = self.forest()? != self.forest.read.as_ref()?;
        (self.forest.own || edited).then(|| self.forest_file()).flatten()
    }

    pub fn forest_file(&self) -> Option<ForestFile> {
        let (forest, land) = (self.forest()?.clone(), self.forest.land.clone());
        Some(ForestFile { forest, land, metres: self.placed.lf_height, cell: self.terry_frame.cell })
    }

    /// Edits the trees, as one step of the history named `name`; the steps of one gesture (`key` not 0) are one. An error, or an edit
    /// that changes nothing, leaves no step.
    ///
    /// # Errors
    ///
    /// The map has no trees to edit, or what `edit` says.
    pub fn edit_forest<R>(&mut self, name: &str, key: u64, edit: impl FnOnce(&mut Forest) -> Result<R, String>) -> Result<R, String> {
        let before = self.forest().ok_or("this map has no trees that can be edited")?.clone();
        let mut after = (*before).clone();
        let out = edit(&mut after)?;
        let same = after.kinds.len() == before.kinds.len()
            && after.kinds.iter().zip(&before.kinds).all(|(a, b)| Arc::ptr_eq(&a.trees, &b.trees) || a.trees == b.trees);
        if !same {
            let revision = self.forest.revision.clone();
            let image = self.image_follows(&before, &after);
            let (after, watch) = (Arc::new(after), self.cells.clone());
            self.push_forest(Box::new(ForestCommand { name: name.to_owned(), before, after, key, revision, image, watch }));
        }
        Ok(out)
    }

    /// The step from the trees as they are to `after`, to go on the history with others; none when they are the same.
    pub(crate) fn forest_step(&self, name: &str, after: Forest) -> Option<Box<dyn Command<Option<MapModel>>>> {
        let before = self.forest()?.clone();
        let revision = self.forest.revision.clone();
        // (The stroke that comes with it is on the image already.)
        let (image, watch) = (None, self.cells.clone());
        (*before != after)
            .then(|| Box::new(ForestCommand { name: name.to_owned(), before, after: Arc::new(after), key: 0, revision, image, watch }) as _)
    }

    /// An edit of the trees' image and kinds onto the history, with the trees after it.
    pub(crate) fn push_image(&mut self, name: &str, after: Arc<Forest>, change: ImageChange) {
        let Some(before) = self.forest().cloned() else { return };
        let (revision, watch) = (self.forest.revision.clone(), self.cells.clone());
        self.push_forest(Box::new(ForestCommand { name: name.to_owned(), before, after, key: 0, revision, image: Some(change), watch }));
    }

    /// The steps of the gesture before are one step of the history from now on.
    pub fn end_forest_stroke(&mut self) {
        wce_editor_core::document::Document::history_mut(self).break_merge();
    }

    /// Where a tree is in the view.
    pub fn tree_in_view(&self, forest: &Forest, at: [f32; 3]) -> (f64, f64) {
        let (u, v) = forest.across_down(at);
        let (w, h, t) = (self.placed.width, self.placed.height, self.terry_frame);
        let (x, z) = t.of_cell(u * f64::from(w), v * f64::from(h), w, h);
        t.to_frame(x, z)
    }

    /// The trees' coordinates of a point of the view.
    pub fn view_to_trees(&self, forest: &Forest, x: f64, z: f64) -> (f32, f32) {
        let (w, h, t) = (self.placed.width, self.placed.height, self.terry_frame);
        let (x, z) = t.from_frame(x, z);
        let (cx, cy) = t.cell_of(x, z, w, h);
        let [x0, z0, x1, z1] = forest.bounds.map(f64::from);
        ((x0 + cx / f64::from(w.max(1)) * (x1 - x0)) as f32, (z0 + (1.0 - cy / f64::from(h.max(1))) * (z1 - z0)) as f32)
    }

    /// How far the land under a tree is from where it was when the forest was read.
    pub fn lift_at(&self, forest: &Forest, at: [f32; 3]) -> f64 {
        let (u, v) = forest.across_down(at);
        self.forest_lift.as_ref().map_or(0.0, |l| f64::from(l.at(u, v)))
    }

    /// Puts trees on the ground of the view (`ground`: its height at a point; none: not known). Those that were.
    ///
    /// # Errors
    ///
    /// The map has no trees to edit.
    pub fn trees_to_ground(&mut self, ids: &[TreeId], ground: &dyn Fn(f64, f64) -> Option<f32>) -> Result<Vec<TreeId>, String> {
        let forest = self.forest().ok_or("this map has no trees that can be edited")?.clone();
        let unit = self.terry_frame.unit;
        let heights = ids.iter().filter_map(|&id| {
            let at = forest.tree(id)?.at;
            let (x, z) = self.tree_in_view(&forest, at);
            Some((id, (f64::from(ground(x, z)?) * unit - self.lift_at(&forest, at)) as f32))
        });
        let heights: Vec<(TreeId, f32)> = heights.collect();
        self.edit_forest("trees to the ground", 0, |f| {
            Ok(heights.iter().filter(|(id, y)| f.edit(*id, |t| t.at[1] = *y)).map(|h| h.0).collect())
        })
    }

    /// Why saving the trees would lose something: their file is not as it was last read or saved.
    pub(crate) fn forest_changed(&self) -> Result<Option<String>, String> {
        let Some(file) = self.forest.file.as_ref().filter(|_| self.own_forest().is_some()) else { return Ok(None) };
        let same = read(file)? == self.forest.on_disk;
        Ok((!same).then(|| format!("{} changed on disk. Overwrite it with this document's?", file.display())))
    }

    /// Writes the trees' file when they are the project's and it is not as they are. Whether it was written.
    pub(crate) fn save_forest(&mut self, overwrite: bool) -> Result<bool, String> {
        let Some((made, model)) = self.own_forest().zip(self.model()) else { return Ok(false) };
        if !overwrite && let Some(why) = self.forest_changed()? {
            return Err(why);
        }
        let Some(file) = self.forest.file.clone() else { return Ok(false) };
        let bytes = made.bytes(model);
        let written = read(&file)?.as_ref() != Some(&bytes);
        if written {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            write_replacing(&file, &bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        (self.forest.on_disk, self.forest.own) = (Some(bytes), true);
        Ok(written)
    }

    /// The trees into an autosave copy's folder.
    pub(crate) fn autosave_forest(&self, dir: &Path) -> Result<(), String> {
        self.autosave_image(&dir.join(AUTOSAVE_TREES))?;
        let Some((made, model)) = self.own_forest().zip(self.model()) else { return Ok(()) };
        let file = dir.join(AUTOSAVE_TREES).join(&self.forest.path);
        let folder = file.parent().unwrap_or(dir);
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        std::fs::write(&file, made.bytes(model)).map_err(|e| format!("{}: {e}", file.display()))
    }
}

/// A model's name for the panels: its forest and its own (`spruce dense / tree clump spruce 2`).
pub fn model_name(model: &str) -> String {
    let mut parts = model.trim_end_matches(".rigid_model_v2").rsplit(['/', '\\']);
    let (name, folder) = (parts.next().unwrap_or(model), parts.next());
    match folder {
        Some(f) => format!("{} / {}", f, name).replace('_', " "),
        None => name.replace('_', " "),
    }
}

pub(crate) fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
#[path = "forest_test.rs"]
mod tests;
