//! The image a campaign map's trees are planted from (`trees.png`, `wce_terrain::trees_image`) in the map's document: a cell layer of the
//! model that every campaign map has. It is read from the projects or the kits, else made from the map's trees, and says at any time which
//! trees stand where: a stroke on it plants and takes away the trees of the hexes it paints, and any other edit of the trees changes its
//! cells. It is saved with the trees, in the projects' kit layout, its colours' kinds (`tree_database.xml`) beside it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use wce_editor_core::command::Command;
use wce_foundation::files::write_replacing;
use wce_terrain::cells::CellLayer;
use wce_terrain::forest::{Forest, TURNS, Tree, TreeId};
use wce_terrain::trees_image::{
    BARE, CellChange, Hex, HexCells, JITTER, KindEdit, TreeColour, database_with, edit_kind, follow_trees, hexes_changed, kind_use,
    known_kinds, new_kind, read_database,
};
use wce_terrain::{Item, LayerRole, MapModel};
use wce_tile_model::Blob;

use crate::MapDocument;
use crate::cells::{CellStrokeCommand, StepsCommand};
use crate::forest::read;

/// The folder a campaign map's BOB inputs are in, under a `raw_data`.
const DESIGN: &str = "EmpireDesignData/campaign_maps";
const IMAGE: &str = "trees.png";
const DATABASE: &str = "tree_database.xml";

/// A file of the projects as it was last read or saved; none: there was none.
struct OnDisk {
    file: PathBuf,
    was: Option<Vec<u8>>,
}

impl OnDisk {
    fn read(file: PathBuf) -> Result<Self, String> {
        Ok(Self { was: read(&file)?, file })
    }

    /// Why writing it would lose something.
    fn changed(&self) -> Result<Option<String>, String> {
        let same = read(&self.file)? == self.was;
        Ok((!same).then(|| format!("{} changed on disk. Overwrite it with this document's?", self.file.display())))
    }

    /// Whether it had to be written.
    fn write(&mut self, bytes: Vec<u8>) -> Result<bool, String> {
        let written = read(&self.file)?.as_ref() != Some(&bytes);
        if written {
            if let Some(dir) = self.file.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            write_replacing(&self.file, &bytes).map_err(|e| format!("{}: {e}", self.file.display()))?;
        }
        self.was = Some(bytes);
        Ok(written)
    }
}

/// The image's state beside its cells, which are the model's.
pub(crate) struct ImageState {
    image: OnDisk,
    database: OnDisk,

    /// The `tree_database.xml` read, the projects' or a kit's: the kinds (`MapModel::tree_kinds`) say where in it they are.
    known: Option<Vec<u8>>,
}

/// The image read or made, on a worker.
pub struct ImageRead {
    state: ImageState,
    layer: Item<CellLayer>,
    kinds: Vec<TreeColour>,

    /// Where it is from, for the log.
    pub said: String,
}

impl ImageRead {
    /// The image of the campaign map `map`: the restored copy's (`copy`), else the project's (`raw`: its `raw_data`), else the first of the
    /// kits' (`kits`: their `raw_data`), else one made from the `forest`. The project's own trees (`own`) correct a kit's image. None: the
    /// map has no tile map, whose size it is (Rome 2's).
    ///
    /// # Errors
    ///
    /// The file there is doesn't read or is not of the map's size: it is not replaced.
    pub(crate) fn new(
        map: &str,
        (model, forest, own): (&MapModel, &Forest, bool),
        raw: &Path,
        kits: &[PathBuf],
        copy: Option<&Path>,
    ) -> Result<Option<Self>, String> {
        let Some(tiles) = model.layer(&LayerRole::TileMap).map(|l| l.get()) else { return Ok(None) };
        let (w, h) = (tiles.width(), tiles.height());
        if HexCells::new(w, h).is_none() {
            return Ok(None);
        }
        let place = |root: &Path, file: &str| root.join(DESIGN).join(map).join(file);
        let first = |file: &str, on_disk: &OnDisk| -> Result<Option<Vec<u8>>, String> {
            if let Some(b) = copy.map_or(Ok(None), |c| read(&c.join(file)))? {
                return Ok(Some(b));
            }
            if on_disk.was.is_some() {
                return Ok(on_disk.was.clone());
            }
            for root in kits {
                if let Some(b) = read(&place(root, file))? {
                    return Ok(Some(b));
                }
            }
            Ok(None)
        };
        let (image, database) = (OnDisk::read(place(raw, IMAGE))?, OnDisk::read(place(raw, DATABASE))?);
        let (bytes, known) = (first(IMAGE, &image)?, first(DATABASE, &database)?);
        let mut colours = match &known {
            Some(b) => read_database(b).map_err(|e| format!("{DATABASE}: {e}"))?,
            None => known_kinds(),
        };

        let (mut layer, mut said) = match &bytes {
            Some(b) => {
                let layer = wce_terrain_io::attila::read_layer(b).map_err(|e| format!("{IMAGE}: {e}"))?;
                if (layer.width(), layer.height()) != (w, h) {
                    return Err(format!("{IMAGE} is {} x {}, the map's tile map {w} x {h}", layer.width(), layer.height()));
                }
                (Item::new(IMAGE, layer, Blob::Bytes(Arc::from(&b[..]))), format!("{IMAGE} read"))
            }
            None => {
                let item = Item::new(IMAGE, CellLayer::filled(w, h, true, BARE), Blob::Bytes(Arc::from(&[][..])));
                (item, format!("{IMAGE} made from the map's trees"))
            }
        };
        let kits_own = bytes.is_some() && image.was.is_none() && copy.is_none() && own;
        if bytes.is_none() || kits_own {
            let cells = follow_trees(layer.get(), forest, &mut colours, None);
            if bytes.is_none() || !cells.is_empty() {
                let l = layer.edit();
                for ((x, y), _, to) in &cells {
                    l.paint(*x, *y, *to);
                }
                said += &format!(", {} cells", cells.len());
            }
        }
        let state = ImageState { image, database, known };
        Ok(Some(Self { state, layer, kinds: colours, said }))
    }

    /// The image into the map's layers.
    pub(crate) fn give(self, model: &mut MapModel) -> ImageState {
        model.layers.retain(|(r, _)| *r != LayerRole::Trees);
        model.layers.push((LayerRole::Trees, self.layer));
        model.tree_kinds = Arc::new(self.kinds);
        self.state
    }
}

/// What an edit changes in the image: cells of its layer, in order, and the kinds (before, after) when they are others.
pub(crate) struct ImageChange {
    pub(crate) layer: usize,
    pub(crate) cells: Vec<CellChange>,
    pub(crate) kinds: Option<(Arc<Vec<TreeColour>>, Arc<Vec<TreeColour>>)>,
}

/// What a stroke on the image did to the trees.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Planted {
    pub planted: usize,
    pub removed: usize,

    /// Of the planted, those whose ground is not all read yet: they have the land's height without its tiles'.
    pub guessed: Vec<TreeId>,

    /// Hexes of a colour whose folder has no models.
    pub without_models: usize,
}

/// What the trees of a stroke are made with.
pub struct Planting<'a> {
    /// The ground's height at a point of the view, and whether it is all read.
    pub ground: &'a dyn Fn(f64, f64) -> (f32, bool),

    /// The models of a folder (lower case, `/`), as a tree list writes them.
    pub models: &'a dyn Fn(&str) -> Vec<String>,

    /// 0 .. 1, without 1.
    pub chance: &'a mut dyn FnMut() -> f64,
}

impl MapDocument {
    /// What the image's colours plant; none: the map has no image.
    pub fn tree_colours(&self) -> Option<&Arc<Vec<TreeColour>>> {
        self.forest.image.as_ref()?;
        self.model().map(|m| &m.tree_kinds)
    }

    /// A finished stroke on the image (it is in the layer already) onto the history, with the trees it plants and takes away: each hex
    /// whose colour it changed loses the trees that stand on it and gets its new colour's.
    ///
    /// # Errors
    ///
    /// The map has no trees to edit, or a model no tree can have. The stroke is on the history without them.
    pub fn plant_cells(&mut self, stroke: CellStrokeCommand, by: &mut Planting) -> Result<Planted, String> {
        let made = self.planted(&stroke, by);
        let name = stroke.name.clone();
        let mut steps: Vec<Box<dyn Command<Option<MapModel>>>> = vec![Box::new(stroke)];
        let out = made.map(|(after, planted)| {
            steps.extend(self.forest_step(&name, after));
            planted
        });
        self.push_steps(StepsCommand { name, steps });
        out
    }

    fn planted(&self, stroke: &CellStrokeCommand, by: &mut Planting) -> Result<(Forest, Planted), String> {
        let before = self.forest().ok_or("this map has no trees that can be edited")?;
        let layer = self.cell_layer(stroke.layer).ok_or("no such layer")?;
        let (hexes, colours) =
            HexCells::new(layer.width(), layer.height()).zip(self.tree_colours()).ok_or("this map has no image of its trees")?;
        let mut changed: Vec<Hex> = stroke
            .record
            .changed(layer)
            .filter_map(|c| hexes.hex_of(i64::from(c.0), i64::from(c.1)).filter(|&h| hexes.decides(h) == c))
            .collect();
        changed.sort_unstable();

        let mut out = Planted::default();
        let mut forest = (**before).clone();
        let on: HashSet<Hex> = changed.iter().copied().collect();
        for kind in forest.kinds.iter_mut().filter(|_| !on.is_empty()) {
            let there = |t: &Tree| !t.gone && hexes.hex_at(before.bounds, t.at[0], t.at[2]).is_some_and(|h| on.contains(&h));
            if kind.trees.iter().any(there) {
                for t in Arc::make_mut(&mut kind.trees).iter_mut().filter(|t| there(t)) {
                    t.gone = true;
                    out.removed += 1;
                }
            }
        }

        let mut models: HashMap<&str, Vec<String>> = HashMap::new();
        for hex in changed {
            let colour = hexes.colour(layer, hex);
            let Some(kind) = colours.iter().find(|c| c.colour == colour) else { continue };
            for (folder, seasons) in &kind.folders {
                let of = models.entry(folder).or_insert_with(|| (by.models)(folder));
                if of.is_empty() {
                    out.without_models += 1;
                    continue;
                }
                let model = &of[((by.chance)() * of.len() as f64) as usize];
                let (x, z) = hexes.centre(before.bounds, hex);
                let mut off = || ((by.chance)() * 2.0 - 1.0) * JITTER;
                let [x0, z0, x1, z1] = before.bounds;
                let at = [((x + off()) as f32).clamp(x0, x1), 0.0, ((z + off()) as f32).clamp(z0, z1)];
                let turn = ((by.chance)() * f64::from(TURNS)) as u8;
                let mut tree = Tree { at, removable: u8::from(kind.removable), turn, seasons: *seasons, gone: false };
                let (vx, vz) = self.tree_in_view(before, at);
                let (y, known) = (by.ground)(vx, vz);
                tree.at[1] = (f64::from(y) * self.terry_frame.unit - self.lift_at(before, at)) as f32;
                let new = forest.add(model, tree)?;
                out.planted += 1;
                out.guessed.extend((!known).then_some(new));
            }
        }
        Ok((forest, out))
    }

    /// The image's files: its cells, and what its colours are.
    fn image_files(&self) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
        let Some((i, item)) = self.forest.image.as_ref().zip(self.model().and_then(|m| m.layer(&LayerRole::Trees))) else {
            return Ok(None);
        };
        let cells = wce_terrain_io::attila::layer_bytes(item).map_err(|e| e.to_string())?;
        let kinds = self.model().map_or(&[][..], |m| m.tree_kinds.as_slice());
        let database = database_with(i.known.as_deref(), kinds).map_err(|e| format!("{DATABASE}: {e}"))?;
        Ok(Some((cells, database)))
    }

    /// Why saving the image would lose something: a file of it is not as it was last read or saved.
    pub(crate) fn image_changed(&self) -> Result<Option<String>, String> {
        let Some(i) = &self.forest.image else { return Ok(None) };
        Ok(i.image.changed()?.or(i.database.changed()?))
    }

    /// Writes the image and its database into the projects, whatever was edited: a project has them. Whether one was written.
    pub(crate) fn save_image(&mut self, overwrite: bool) -> Result<bool, String> {
        if !overwrite && let Some(why) = self.image_changed()? {
            return Err(why);
        }
        let files = self.image_files()?;
        let Some((i, (image, database))) = self.forest.image.as_mut().zip(files) else { return Ok(false) };
        let database = i.database.write(database)?;
        Ok(i.image.write(image)? || database)
    }

    /// The image's place in the model's layers.
    fn image_layer(&self) -> Option<usize> {
        self.model()?.layers.iter().position(|(r, _)| *r == LayerRole::Trees)
    }

    /// What an edit of the trees changes in the image. A kind without a colour gets one.
    pub(crate) fn image_follows(&self, before: &Forest, after: &Forest) -> Option<ImageChange> {
        let layer = self.image_layer()?;
        let image = self.cell_layer(layer)?;
        let on = hexes_changed(&HexCells::new(image.width(), image.height())?, before, after);
        if on.is_empty() {
            return None;
        }
        let was = self.tree_colours()?;
        let mut colours = (**was).clone();
        let cells = follow_trees(image, after, &mut colours, Some(&on));
        let kinds = (colours.len() > was.len()).then(|| (was.clone(), Arc::new(colours)));
        (!cells.is_empty()).then_some(ImageChange { layer, cells, kinds })
    }

    /// Edits a kind of tree (its place in [`Self::tree_colours`]), with its cells in the image and its trees, as one step of the history.
    /// `pick`: a model of a folder by chance, as a tree list writes it. How many trees changed.
    ///
    /// # Errors
    ///
    /// The map has no image of its trees, or what [`edit_kind`] says.
    pub fn edit_tree_kind(&mut self, k: usize, edit: KindEdit, pick: &mut dyn FnMut(&str) -> Option<String>) -> Result<usize, String> {
        let layer = self.image_layer().ok_or("this map has no image of its trees")?;
        let (image, forest) = self.cell_layer(layer).zip(self.forest()).ok_or("this map has no trees that can be edited")?;
        let kinds = self.tree_colours().ok_or("this map has no image of its trees")?.clone();
        let name = match (&edit, kinds.get(k).map(TreeColour::name).unwrap_or_default()) {
            (KindEdit::To(_), kind) => format!("edit the tree kind {kind}"),
            (_, kind) => format!("delete the tree kind {kind}"),
        };
        let done = edit_kind(image, forest, &kinds, k, edit, pick)?;
        let forest = if done.trees > 0 { Arc::new(done.forest) } else { forest.clone() };
        if done.kinds != *kinds {
            let change = ImageChange { layer, cells: done.cells, kinds: Some((kinds, Arc::new(done.kinds))) };
            self.push_image(&name, forest, change);
        }
        Ok(done.trees)
    }

    /// A new kind of tree of a folder of models, with a colour of its own: its place in the list.
    ///
    /// # Errors
    ///
    /// The map has no image of its trees.
    pub fn add_tree_kind(&mut self, folder: &str, removable: bool) -> Result<usize, String> {
        let layer = self.image_layer().ok_or("this map has no image of its trees")?;
        let (image, forest) = self.cell_layer(layer).zip(self.forest()).ok_or("this map has no trees that can be edited")?;
        let kinds = self.tree_colours().ok_or("this map has no image of its trees")?.clone();
        let mut more = (*kinds).clone();
        more.push(new_kind(image, &kinds, folder, removable));
        let forest = forest.clone();
        self.push_image("add a tree kind", forest, ImageChange { layer, cells: vec![], kinds: Some((kinds.clone(), Arc::new(more))) });
        Ok(kinds.len())
    }

    /// How many hexes of the image are of a kind, and how many trees.
    pub fn tree_kind_use(&self, k: usize) -> (usize, usize) {
        let image = self.image_layer().and_then(|l| self.cell_layer(l));
        let found = image.zip(self.forest()).zip(self.tree_colours());
        found.map_or((0, 0), |((image, forest), kinds)| kind_use(image, forest, kinds, k))
    }

    /// The image into an autosave copy's folder of trees.
    pub(crate) fn autosave_image(&self, dir: &Path) -> Result<(), String> {
        let Some((image, database)) = self.image_files()? else { return Ok(()) };
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for (name, bytes) in [(IMAGE, image), (DATABASE, database)] {
            let file = dir.join(name);
            std::fs::write(&file, bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        Ok(())
    }
}
