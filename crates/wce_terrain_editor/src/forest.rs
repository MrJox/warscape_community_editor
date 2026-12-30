//! A campaign map's trees in its document: the forest (`MapModel::forest`), its own file in the projects (`working_data/campaign_maps/...`),
//! and what the view's gizmo and the Inspector do to the trees picked.
//!
//! A tree's height is the one it has on the land the forest was read with ([`Self::land`](ForestState::land)); how far that land has been
//! moved since is added where it is drawn and where it is written, so no edit of the heights touches the trees' history.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use wce_editor_core::command::Command;
use wce_editor_core::inspector::Inspector;
use wce_foundation::files::write_replacing;
use wce_foundation::math::Float4x4;
use wce_scene::render_scene::SourceRef;
use wce_terrain::forest::{Forest, TURNS, Tree, TreeId};
use wce_terrain::paged::PagedU16;
use wce_terrain::trees_image::{HexCells, usual_bounds};
use wce_terrain::{LfRole, MapModel};
use wce_terrain_io::attila::campaign_heights::{LandLevel, TreeLift, tree_list};

use crate::MapDocument;
use crate::cells::CellWatch;
use crate::trees_image::{ImageChange, ImageRead, ImageState};

/// The top 16 bits of a scene item's id that say it is a tree; under them its model's place in the list, then its own among the model's.
const TREE: u64 = 0xf0e5;

/// The trees' folder in an autosave copy.
const AUTOSAVE_TREES: &str = "trees";

/// The seasons' names in the Inspector, by their bits.
const SEASONS: [&str; 4] = ["spring", "summer", "autumn", "winter"];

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

    /// The height of the land under a tree now, as the trees have theirs.
    fn tree_ground(&self, forest: &Forest, at: [f32; 3]) -> f64 {
        let (u, v) = forest.across_down(at);
        self.placed.lf_metres(u * f64::from(self.placed.width), v * f64::from(self.placed.height)) / 0.2 * self.terry_frame.unit
    }

    /// How far the land under a tree is from where it was when the forest was read.
    pub fn lift_at(&self, forest: &Forest, at: [f32; 3]) -> f64 {
        let (u, v) = forest.across_down(at);
        self.forest_lift.as_ref().map_or(0.0, |l| f64::from(l.at(u, v)))
    }

    pub(crate) fn tree_transform(&self, id: TreeId) -> Option<Float4x4> {
        let forest = self.forest()?;
        let t = forest.tree(id)?;
        let (x, z) = self.tree_in_view(forest, t.at);
        let mut m = Float4x4::IDENTITY;
        let (s, c) = (f32::from(t.turn) * std::f32::consts::TAU / f32::from(TURNS)).sin_cos();
        (m.m[0][0], m.m[0][2], m.m[2][0], m.m[2][2]) = (c, s, -s, c);
        let y = f64::from(t.at[1]) + self.lift_at(forest, t.at);
        (m.m[0][3], m.m[1][3], m.m[2][3]) = (x as f32, (y / self.terry_frame.unit) as f32, z as f32);
        Some(m)
    }

    /// Moves and turns trees by the gizmo's `delta` since the drag began: over the ground, which they follow; their turn is by sixths.
    pub(crate) fn transform_trees(&mut self, starts: &[(TreeId, Tree)], delta: &Float4x4, gesture: u64) {
        let Some(forest) = self.forest().cloned() else { return };
        let d = &delta.m;
        let turned = d[0][2].atan2(d[0][0]) / std::f32::consts::TAU * f32::from(TURNS);
        let turned = turned.round() as i32;
        let unit = self.terry_frame.unit;
        let mut to = vec![];
        for &(id, t) in starts {
            let from = self.tree_in_view(&forest, t.at);
            let (x, y, z) = (from.0 as f32, (f64::from(t.at[1]) / unit) as f32, from.1 as f32);
            let at: [f32; 3] = std::array::from_fn(|r| d[r][0] * x + d[r][1] * y + d[r][2] * z + d[r][3]);
            let mut n = t;
            n.turn = (i32::from(t.turn) + turned).rem_euclid(i32::from(TURNS)) as u8;
            let moved = (at[0] - x).abs() > 0.01 || (at[2] - z).abs() > 0.01;
            if moved {
                let (e, s) = self.view_to_trees(&forest, f64::from(at[0]), f64::from(at[2]));
                if !forest.inside(e, s) {
                    continue;
                }
                (n.at[0], n.at[2]) = (e, s);
            }
            let ground = |at| self.tree_ground(&forest, at) - self.lift_at(&forest, at);
            let up = f64::from(at[1] - y) * unit + if moved { ground(n.at) - ground(t.at) } else { 0.0 };
            n.at[1] = if up.abs() < 1e-6 { t.at[1] } else { (f64::from(t.at[1]) + up) as f32 };
            to.push((id, n));
        }
        let name = if to.len() == 1 { "move a tree".to_owned() } else { format!("move {} trees", to.len()) };
        let _ = self.edit_forest(&name, gesture | 1 << 63, |f| {
            for (id, n) in to {
                f.edit(id, |t| *t = n);
            }
            Ok(())
        });
    }

    /// Copies of trees, `east` further east.
    ///
    /// # Errors
    ///
    /// The map has no trees to edit.
    pub fn copy_trees(&mut self, ids: &[TreeId], east: f32) -> Result<Vec<TreeId>, String> {
        let forest = self.forest().ok_or("this map has no trees that can be edited")?;
        let trees: Vec<(String, Tree)> =
            ids.iter().filter_map(|&id| Some((forest.kinds.get(id.kind as usize)?.model(), *forest.tree(id)?))).collect();
        self.edit_forest("duplicate trees", 0, |f| {
            trees
                .iter()
                .map(|(m, t)| {
                    let at = [t.at[0] + east, t.at[1], t.at[2]];
                    f.add(m, Tree { at, ..*t })
                })
                .collect()
        })
    }

    /// Puts items on the ground of the view (`ground`: its height at a point): trees and the scene's entities. How many.
    ///
    /// # Errors
    ///
    /// Trees, on a map with none to edit.
    pub fn put_down(&mut self, items: &[u64], ground: &dyn Fn(f64, f64) -> f32) -> Result<usize, String> {
        let unit = self.terry_frame.unit;
        let trees: Vec<TreeId> = items.iter().filter_map(|&i| item_tree(i)).collect();
        if !trees.is_empty() {
            let forest = self.forest().ok_or("this map has no trees that can be edited")?.clone();
            let heights: Vec<(TreeId, f32)> = trees
                .iter()
                .filter_map(|&id| {
                    let at = forest.tree(id)?.at;
                    let (x, z) = self.tree_in_view(&forest, at);
                    Some((id, (f64::from(ground(x, z)) * unit - self.lift_at(&forest, at)) as f32))
                })
                .collect();
            return self
                .edit_forest("trees to the ground", 0, |f| Ok(heights.iter().filter(|(id, y)| f.edit(*id, |t| t.at[1] = *y)).count()));
        }
        Ok(self.stand_entities(items, ground))
    }

    /// Deletes trees. How many there were.
    ///
    /// # Errors
    ///
    /// The map has no trees to edit.
    pub fn delete_trees(&mut self, ids: &[TreeId]) -> Result<usize, String> {
        let name = if ids.len() == 1 { "delete a tree".to_owned() } else { format!("delete {} trees", ids.len()) };
        self.edit_forest(&name, 0, |f| Ok(ids.iter().filter(|&&id| f.delete(id)).count()))
    }

    pub(crate) fn describe_tree(&self, id: TreeId) -> String {
        let model = self.forest().filter(|f| f.tree(id).is_some()).map(|f| f.kinds[id.kind as usize].model());
        model.map_or_else(String::new, |m| format!("{} (tree)", model_name(&m)))
    }

    /// The Inspector of the trees picked: what they are, for all of them at once.
    pub(crate) fn inspect_trees(&mut self, ids: &[TreeId], ins: &mut dyn Inspector) {
        let Some(forest) = self.forest().cloned() else { return };
        let trees: Vec<(TreeId, Tree)> = ids.iter().filter_map(|&id| Some((id, *forest.tree(id)?))).collect();
        let Some(&(first, t)) = trees.first() else { return };
        let label = |name: &str, differ: usize| if differ == 0 { name.to_owned() } else { format!("{name} ({differ} differ)") };
        let differ = |f: &dyn Fn(&(TreeId, Tree)) -> u32| trees.iter().filter(|x| f(x) != f(&trees[0])).count();
        ins.section(&if trees.len() == 1 { "Tree".to_owned() } else { format!("{} trees", trees.len()) });

        let mut edit: Option<Box<dyn Fn(&mut Tree)>> = None;
        let mut models: Vec<String> = forest.kinds.iter().map(|k| k.model()).collect();
        let own = models[first.kind as usize].clone();
        models.sort_unstable();
        let names: Vec<String> = models.iter().map(|m| model_name(m)).collect();
        let mut k = models.iter().position(|m| *m == own).unwrap_or(0) as i32;
        let model = ins
            .edit_choice("tree.model", &label("model", differ(&|x| x.0.kind)), &mut k, &names)
            .then(|| models[k.max(0) as usize].clone());

        let turns: Vec<String> = (0..TURNS).map(|n| format!("{}°", u32::from(n) * 360 / u32::from(TURNS))).collect();
        let mut turn = i32::from(t.turn.min(TURNS - 1));
        if ins.edit_choice("tree.turn", &label("turn", differ(&|x| u32::from(x.1.turn))), &mut turn, &turns) {
            edit = Some(Box::new(move |t| t.turn = turn as u8));
        }
        let mut removable = t.removable != 0;
        if ins.edit_bool("tree.removable", &label("farmland clears it", differ(&|x| u32::from(x.1.removable != 0))), &mut removable) {
            edit = Some(Box::new(move |t| t.removable = u8::from(removable)));
        }
        for (bit, name) in SEASONS.iter().enumerate() {
            let bit = 1u8 << bit;
            let mut on = t.seasons & bit != 0;
            if ins.edit_bool(&format!("tree.{name}"), &label(name, differ(&|x| u32::from(x.1.seasons & bit))), &mut on) {
                edit = Some(Box::new(move |t| t.seasons = if on { t.seasons | bit } else { t.seasons & !bit }));
            }
        }
        if trees.len() == 1 {
            ins.text("tree.at", "on the map", &format!("{:.2}, {:.2}, {:.2}", t.at[0], t.at[1], t.at[2]));
        }

        if let Some(edit) = edit {
            let _ = self.edit_forest("change trees", 0, |f| {
                for (id, _) in &trees {
                    f.edit(*id, &edit);
                }
                Ok(())
            });
        }
        if let Some(model) = model {
            let _ = self.set_tree_models(&trees.iter().map(|t| t.0).collect::<Vec<_>>(), &model);
        }
    }

    /// Gives trees another model: the trees they now are, for the selection (`moved_trees`).
    ///
    /// # Errors
    ///
    /// The map has no trees to edit, or a model no tree can have.
    pub fn set_tree_models(&mut self, ids: &[TreeId], model: &str) -> Result<Vec<TreeId>, String> {
        let new: Vec<TreeId> =
            self.edit_forest("another model for trees", 0, |f| ids.iter().map(|&id| f.set_model(id, model)).collect())?;
        self.moved_trees = new.iter().map(|&id| tree_item(id)).collect();
        Ok(new)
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

/// The trees among scene items, when they are all trees.
pub(crate) fn trees_of(items: &[SourceRef]) -> Option<Vec<TreeId>> {
    let ids: Vec<TreeId> = items.iter().filter_map(|i| item_tree(i.item)).collect();
    (!ids.is_empty() && ids.len() == items.len()).then_some(ids)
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
