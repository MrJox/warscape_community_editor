//! The image a campaign map's trees are planted from (`trees.png`, with the colours' kinds in `tree_database.xml`), as BOB_Terrain's
//! *Trees* process reads it: a hex takes the colour of one of its cells, and a colour of the database gives it one tree of its folder's
//! models, up to [`JITTER`] from the hex's centre each way, in any of the six turns. So made, all 427,033 trees of `main_attila_map`,
//! `cha_attila_map` and `bel_attila_map` have their hex, and no hex is without its tree (`campaign_tree_image_check`).
//!
//! The image has a column of cells for each half hex across and a row for each half hex down, and one row more: the hexes' odd columns are
//! half a row up ([`hex_grid`](crate::hex_grid)), row 0 the south edge.

use std::collections::{HashMap, HashSet};

use wce_formats::xml_doc::XmlDoc;

use crate::cells::{CellLayer, Rgba};
use crate::forest::{EVERY_SEASON, Forest, Tree};

/// How far from its hex's centre a tree stands at most, east or north, in the campaign world's units.
pub const JITTER: f64 = 0.2;

/// What a colour of the image plants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeColour {
    pub colour: [u8; 3],

    /// The folders of its models (lower case, `/`) and the seasons their trees stand in: one for the year on Attila's maps.
    pub folders: Vec<(String, u8)>,

    /// The folder for snow, which the tree list has nothing of; empty: none said.
    pub snow: String,

    /// Farmland clears its trees.
    pub removable: bool,

    /// Which `TREE_TYPE` of the database it was read from; none: a new one.
    pub source: Option<usize>,
}

impl TreeColour {
    /// For the panels: its folder's name.
    pub fn name(&self) -> String {
        let folder = self.folders.first().map_or("", |f| f.0.as_str());
        let name = folder.rsplit('/').next().unwrap_or(folder).replace('_', " ");
        if self.removable { format!("{name} (farmland clears it)") } else { name }
    }
}

/// Where the game keeps its campaign trees' models, as its files write it.
const VEGETATION: &str = "RigidModels/campaign/vegetation/";

/// The kinds of Attila's own maps: the folder in [`VEGETATION`], the one for snow, the colour, whether farmland clears it.
const KINDS: [(&str, &str, [u8; 3], bool); 13] = [
    ("northern_grass", "northern_grass", [0, 0, 255], false),
    ("dense", "snow_tree_dense", [175, 127, 127], false),
    ("medium", "snow_tree_light", [175, 223, 127], false),
    ("mediterranean_dense", "snow_tree_dense", [255, 222, 0], false),
    ("mediterranean_medium", "snow_tree_light", [187, 171, 62], false),
    ("spruce_dense", "winter_spruce", [218, 52, 52], false),
    ("light_spruce_deciduous_mix", "winter_spruce_light", [255, 187, 42], false),
    ("light", "light", [100, 223, 127], true),
    ("light_spruce_deciduous_mix", "winter_spruce_light", [33, 62, 170], true),
    ("desert_acacia_dense", "desert_acacia_dense", [255, 26, 215], false),
    ("palm_light", "palm_light", [255, 168, 240], false),
    ("char_evgre", "char_evgre", [200, 65, 65], false),
    ("char_grass", "char_grass", [0, 0, 230], false),
];

/// The land without trees on the images of Attila's own maps.
pub const BARE: Rgba = [89, 105, 89, 255];

/// The kinds of Attila's own maps, for a map with no `tree_database.xml`.
pub fn known_kinds() -> Vec<TreeColour> {
    let kind = |(folder, snow, colour, removable): &(&str, &str, [u8; 3], bool)| {
        let snow = format!("{}{snow}", VEGETATION.to_lowercase());
        let folders = vec![(format!("{}{folder}", VEGETATION.to_lowercase()), EVERY_SEASON)];
        TreeColour { colour: *colour, folders, snow, removable: *removable, source: None }
    };
    KINDS.iter().map(kind).collect()
}

/// The path of a folder of models as the game's files write it.
fn written(folder: &str) -> String {
    let name = folder.strip_prefix(&VEGETATION.to_lowercase());
    name.map_or_else(|| folder.to_owned(), |n| format!("{VEGETATION}{n}"))
}

/// The folder a kind of this folder has for snow in Attila's own databases; its own when they don't have it.
pub fn usual_snow(folder: &str) -> String {
    let name = folder.strip_prefix(&VEGETATION.to_lowercase());
    KINDS.iter().find(|k| Some(k.0) == name).map_or_else(|| folder.to_owned(), |k| format!("{}{}", VEGETATION.to_lowercase(), k.1))
}

/// A `tree_database.xml` that says `kinds`, made from the one there was: those read from it ([`TreeColour::source`]) are changed where they
/// stand, attribute by attribute, those no longer in `kinds` are taken out, the new ones are added at its end; the rest stays as it is.
///
/// # Errors
///
/// `was` doesn't read.
pub fn database_with(was: Option<&[u8]>, kinds: &[TreeColour]) -> Result<Vec<u8>, String> {
    let was = was.unwrap_or(b"<TREE_DATABASE>\r\n</TREE_DATABASE>\r\n");
    let had = read_database(was)?;
    let mut doc = XmlDoc::parse(was.to_vec()).map_err(|e| e.to_string())?;
    let elements = doc.elements_named("TREE_TYPE").to_vec();
    let mut gone = vec![];
    for (n, &e) in elements.iter().enumerate() {
        let Some(old) = had.iter().find(|h| h.source == Some(n)) else {
            // One whose colour an entry before it has counts for nothing: it must not when that one is gone, either.
            let colour = read_colour(&doc, e)?;
            if !kinds.iter().any(|k| k.colour == colour && k.source.is_some_and(|s| s < n)) {
                gone.push(e);
            }
            continue;
        };
        let Some(new) = kinds.iter().find(|k| k.source == Some(n)) else {
            gone.push(e);
            continue;
        };
        for (name, (a, b)) in ["red", "green", "blue"].iter().zip(old.colour.iter().zip(new.colour)) {
            if *a != b {
                doc.set(e, name, &b.to_string());
            }
        }
        if let ([(folder, _)], true) = (&new.folders[..], new.folders != old.folders) {
            for season in ["spring", "summer", "autumn", "winter"] {
                doc.set(e, &format!("{season}_folder"), &written(folder));
            }
        }
        if new.snow != old.snow {
            doc.set(e, "snow_folder", &written(&new.snow));
        }
        if new.removable != old.removable {
            doc.set(e, "can_be_removed", if new.removable { "true" } else { "false" });
        }
    }
    if !gone.is_empty() {
        doc.remove_elements_inplace(&gone).map_err(|e| e.to_string())?;
    }

    let was = if doc.modified() { doc.save() } else { was.to_vec() };
    let mut text = String::new();
    for k in kinds.iter().filter(|k| k.source.is_none()) {
        let folder = written(k.folders.first().map_or("", |f| f.0.as_str()));
        text += "  <TREE_TYPE\r\n";
        for season in ["spring", "summer", "autumn", "winter"] {
            text += &format!("    {season}_folder='{folder}'\r\n");
        }
        let [r, g, b] = k.colour;
        let removable = if k.removable { " can_be_removed='true'" } else { "" };
        text += &format!("    snow_folder='{}'\r\n    red='{r}' green='{g}' blue='{b}'{removable} />\r\n", written(&k.snow));
    }
    if text.is_empty() {
        return Ok(was);
    }
    let end = was.windows(16).rposition(|w| w == b"</TREE_DATABASE>").ok_or("no end of the TREE_DATABASE in it")?;
    Ok([&was[..end], text.as_bytes(), &was[end..]].concat())
}

/// What becomes of a kind.
pub enum KindEdit {
    /// It is another: its colour, its folder, whether farmland clears it.
    To(TreeColour),

    /// It goes, and its trees are of another kind (its place in the list) from now on.
    Into(usize),

    /// It goes, and its trees with it.
    Remove,
}

/// The kinds, the trees and the image's cells after an edit of a kind.
pub struct KindEdited {
    pub kinds: Vec<TreeColour>,
    pub forest: Forest,
    pub cells: Vec<CellChange>,

    /// How many trees it changed.
    pub trees: usize,
}

/// The kind at a hex, then the trees that are of kind `k`: on its hexes those of its folder, elsewhere those like it that are not of the
/// hex's own.
fn trees_of<'a>(
    image: &'a CellLayer,
    forest: &'a Forest,
    kinds: &'a [TreeColour],
    k: usize,
) -> impl Iterator<Item = crate::forest::TreeId> + 'a {
    let hexes = HexCells::new(image.width(), image.height());
    let places: HashMap<[u8; 3], usize> = kinds.iter().enumerate().map(|(i, k)| (k.colour, i)).collect();
    forest.kinds.iter().enumerate().flat_map(move |(m, trees)| {
        let model = trees.model();
        let folder = model.rsplit_once('/').map_or("", |m| m.0);
        let of: Vec<bool> = kinds.iter().map(|k| k.folders.iter().any(|f| f.0 == folder)).collect();
        let places = places.clone();
        let all = if of.get(k) == Some(&true) { trees.trees.as_slice() } else { &[] };
        all.iter().enumerate().filter(|(_, t)| !t.gone).filter_map(move |(i, t)| {
            let hex = hexes.and_then(|h| h.colour_at(image, forest.bounds, t));
            let own = match hex.and_then(|c| places.get(&c)) {
                Some(&at) if of[at] => at == k,
                _ => kinds.iter().enumerate().position(|(i, kind)| of[i] && kind.removable == (t.removable != 0)) == Some(k),
            };
            own.then_some(crate::forest::TreeId { kind: m as u32, tree: i as u32 })
        })
    })
}

/// How many hexes have a kind's colour, and how many trees are of it.
pub fn kind_use(image: &CellLayer, forest: &Forest, kinds: &[TreeColour], k: usize) -> (usize, usize) {
    let Some((kind, hexes)) = kinds.get(k).zip(HexCells::new(image.width(), image.height())) else { return (0, 0) };
    let painted = (0..hexes.columns).flat_map(|c| (0..hexes.rows).map(move |r| (c, r))).filter(|&h| hexes.colour(image, h) == kind.colour);
    (painted.count(), trees_of(image, forest, kinds, k).count())
}

/// Why a colour can't be given to a kind (`k`: which; none: a new one): another has it, or cells of the image that plant nothing do.
///
/// # Errors
///
/// That.
pub fn colour_free(image: &CellLayer, kinds: &[TreeColour], k: Option<usize>, colour: [u8; 3]) -> Result<(), String> {
    if let Some((_, other)) = kinds.iter().enumerate().find(|(i, o)| Some(*i) != k && o.colour == colour) {
        return Err(format!("{} has that colour already", other.name()));
    }
    let own = k.is_some_and(|k| kinds[k].colour == colour);
    let used = !own && image.histogram().iter().any(|(i, n)| *n > 0 && image.palette()[usize::from(*i)][..3] == colour);
    if used { Err("places without trees have that colour in trees.png: choose another".to_owned()) } else { Ok(()) }
}

/// A new kind of tree, of a folder: its colour is free.
pub fn new_kind(image: &CellLayer, kinds: &[TreeColour], folder: &str, removable: bool) -> TreeColour {
    let folders = vec![(folder.to_owned(), EVERY_SEASON)];
    TreeColour { colour: new_colour(image, kinds), folders, snow: usual_snow(folder), removable, source: None }
}

/// Edits a kind, with the cells and the trees that are of it: they stay where they are, and get models of the new folder (`pick`: one by
/// chance).
///
/// # Errors
///
/// A colour that is not free, a folder without models, or no such kind.
pub fn edit_kind(
    image: &CellLayer,
    forest: &Forest,
    kinds: &[TreeColour],
    k: usize,
    edit: KindEdit,
    pick: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<KindEdited, String> {
    let old = kinds.get(k).ok_or("no such kind")?;
    let mut out = KindEdited { kinds: kinds.to_vec(), forest: forest.clone(), cells: vec![], trees: 0 };
    let to = match &edit {
        KindEdit::To(new) => {
            if new.colour != old.colour {
                colour_free(image, kinds, Some(k), new.colour)?;
            }
            out.kinds[k] = new.clone();
            Some(new)
        }
        KindEdit::Into(other) => Some(kinds.get(*other).filter(|_| *other != k).ok_or("no such kind to turn them into")?),
        KindEdit::Remove => None,
    };
    if !matches!(edit, KindEdit::To(_)) {
        out.kinds.remove(k);
    }

    for id in trees_of(image, forest, kinds, k) {
        let Some(new) = to else {
            out.forest.delete(id);
            out.trees += 1;
            continue;
        };
        // One that differs from its kind (farmland clears it or not) does so still, unless that is what is edited.
        let removable = new.removable != old.removable || matches!(edit, KindEdit::Into(_));
        if new.folders == old.folders && !removable {
            break;
        }
        let mut id = id;
        if new.folders != old.folders {
            let folder = new.folders.first().map_or("", |f| f.0.as_str());
            let model = pick(folder).ok_or_else(|| format!("the game has no models in {folder}"))?;
            id = out.forest.set_model(id, &model)?;
        }
        if removable {
            out.forest.edit(id, |t| t.removable = u8::from(new.removable));
        }
        out.trees += 1;
    }

    let colour = to.map_or_else(|| bare_colour(image, kinds), |t| [t.colour[0], t.colour[1], t.colour[2], 255]);
    if colour[..3] != old.colour {
        let of: Vec<bool> = image.palette().iter().map(|c| c[..3] == old.colour).collect();
        let w = image.width();
        let cells = image.cells().iter().enumerate().filter(|(_, c)| of[usize::from(**c)]);
        out.cells = cells.map(|(i, c)| ((i as u32 % w, i as u32 / w), image.palette()[usize::from(*c)], colour)).collect();
    }
    if to.is_none() && !out.cells.is_empty() {
        // Trees of other kinds that stood on its hexes show again.
        let mut bare = image.clone();
        out.cells.iter().for_each(|((x, y), _, to)| _ = bare.paint(*x, *y, *to));
        let hexes = HexCells::new(image.width(), image.height()).ok_or("no image of hexes")?;
        let on = out.cells.iter().filter_map(|((x, y), ..)| hexes.hex_of(i64::from(*x), i64::from(*y))).collect();
        let shown = follow_trees(&bare, &out.forest, &mut out.kinds, Some(&on));
        out.cells.extend(shown);
    }
    Ok(out)
}

/// A colour that no kind and no cell of the image has, far from the kinds'.
fn new_colour(image: &CellLayer, kinds: &[TreeColour]) -> [u8; 3] {
    let away = |c: [u8; 3], o: &[u8]| c.iter().zip(o).map(|(a, b)| u32::from(a.abs_diff(*b))).sum::<u32>();
    let used = |c: [u8; 3]| image.palette().iter().any(|p| p[..3] == c);
    // Hues a golden section apart; the ones nearest to a colour in use are passed over.
    let hue = |n: u32| -> [u8; 3] {
        let h = f64::from(n) * 0.618_034 % 1.0 * 6.0;
        let strength = [235.0, 165.0][n as usize / 16 % 2];
        [0.0, 4.0, 2.0].map(|o| (strength * (((h + o) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0)) as u8)
    };
    let least = |c: [u8; 3]| kinds.iter().map(|k| away(c, &k.colour)).chain([away(c, &BARE)]).min().unwrap_or(0);
    let best = (0..64).map(hue).filter(|c| !used(*c) && least(*c) > 0).max_by_key(|c| least(*c));
    // (An image with every one of those: the first colour that is free.)
    let free = || (1..1u32 << 24).map(|v| [(v >> 16) as u8, (v >> 8) as u8, v as u8]).find(|c| !used(*c) && least(*c) > 0);
    best.or_else(free).unwrap_or_default()
}

/// A cell of the image that changes: from its colour to another.
pub type CellChange = ((u32, u32), Rgba, Rgba);

/// What makes an image say which trees stand on the hexes `on` (none: on all of them). A hex whose colour is a kind of a tree there keeps
/// it; else it gets the colour of most of them, a new one in `kinds` for a kind that has none; one without trees is bare.
pub fn follow_trees(image: &CellLayer, forest: &Forest, kinds: &mut Vec<TreeColour>, on: Option<&HashSet<Hex>>) -> Vec<CellChange> {
    let Some(hexes) = HexCells::new(image.width(), image.height()) else { return vec![] };
    let folders: Vec<String> = forest.kinds.iter().map(|k| k.model().rsplit_once('/').map_or(String::new(), |m| m.0.to_owned())).collect();
    let mut there: HashMap<Hex, Vec<(usize, bool)>> = HashMap::new();
    for (k, kind) in forest.kinds.iter().enumerate() {
        for t in kind.trees.iter().filter(|t| !t.gone) {
            let hex = hexes.hex_at(forest.bounds, t.at[0], t.at[2]).filter(|h| on.is_none_or(|on| on.contains(h)));
            if let Some(hex) = hex {
                there.entry(hex).or_default().push((k, t.removable != 0));
            }
        }
    }

    let mut out = vec![];
    let mut bare = None;
    let mut look = |hex: Hex| {
        let colour = hexes.colour(image, hex);
        let now = kinds.iter().find(|k| k.colour == colour);
        let is = |kind: &TreeColour, &(k, removable): &(usize, bool)| {
            kind.removable == removable && kind.folders.iter().any(|f| f.0 == folders[k])
        };
        let to: Rgba = match there.get(&hex) {
            None if now.is_none() => return,
            None => *bare.get_or_insert_with(|| bare_colour(image, kinds)),
            Some(trees) if now.is_some_and(|n| trees.iter().any(|t| is(n, t))) => return,
            Some(trees) => {
                let most = trees.iter().max_by_key(|t| trees.iter().filter(|o| o == t).count()).expect("a hex with trees");
                let kind = kinds.iter().find(|k| is(k, most)).cloned().unwrap_or_else(|| {
                    let kind = new_kind(image, kinds, &folders[most.0], most.1);
                    kinds.push(kind.clone());
                    kind
                });
                let [r, g, b] = kind.colour;
                [r, g, b, 255]
            }
        };
        out.extend(hexes.cells(hex).into_iter().map(|(x, y)| ((x, y), image.colour(x, y), to)).filter(|c| c.1 != c.2));
    };
    match on {
        Some(on) => {
            let mut on: Vec<Hex> = on.iter().copied().collect();
            on.sort_unstable();
            on.into_iter().for_each(&mut look);
        }
        None => (0..hexes.columns).flat_map(|c| (0..hexes.rows).map(move |r| (c, r))).for_each(&mut look),
    }
    out
}

/// The hexes where trees came, went or became another kind between two states of a forest.
pub fn hexes_changed(hexes: &HexCells, before: &Forest, after: &Forest) -> HashSet<Hex> {
    let mut out = HashSet::new();
    for (k, new) in after.kinds.iter().enumerate() {
        let old = before.kinds.get(k).map(|k| &k.trees);
        if old.is_some_and(|o| std::sync::Arc::ptr_eq(o, &new.trees)) {
            continue;
        }
        let old = old.map_or(&[][..], |o| o.as_slice());
        for i in 0..old.len().max(new.trees.len()) {
            // Where it stands and as what; its height and its turn are not in the image.
            let of = |t: Option<&crate::forest::Tree>| t.filter(|t| !t.gone).map(|t| (t.at[0], t.at[2], t.removable != 0));
            let (a, b) = (of(old.get(i)), of(new.trees.get(i)));
            if a != b {
                out.extend([a, b].into_iter().flatten().filter_map(|t| hexes.hex_at(after.bounds, t.0, t.1)));
            }
        }
    }
    out
}

/// The world of a map of these cells whose `map_data.esf` is not known: its hexes as large as Attila's.
pub fn usual_bounds(hexes: &HexCells) -> [f32; 4] {
    [0.0, 0.0, (f64::from(hexes.columns - 1) * 0.668_473) as f32, ((f64::from(hexes.rows) + 0.5) * 0.771_886) as f32]
}

/// The colours of a `tree_database.xml`.
///
/// # Errors
///
/// It is no `TREE_DATABASE`, or an entry has no colour or no folder.
pub fn read_database(bytes: &[u8]) -> Result<Vec<TreeColour>, String> {
    let doc = XmlDoc::parse(bytes.to_vec()).map_err(|e| e.to_string())?;
    if doc.elements_named("TREE_DATABASE").is_empty() {
        return Err("no TREE_DATABASE in it".to_owned());
    }
    let path = |folder: &str| folder.trim().trim_end_matches(['/', '\\']).to_lowercase().replace('\\', "/");
    let mut out: Vec<TreeColour> = vec![];
    for (n, &e) in doc.elements_named("TREE_TYPE").iter().enumerate() {
        let mut folders: Vec<(String, u8)> = vec![];
        for (bit, season) in ["spring", "summer", "autumn", "winter"].iter().enumerate() {
            let Some(folder) = doc.get(e, &format!("{season}_folder")) else { continue };
            let folder = path(&folder);
            match folders.iter_mut().find(|f| f.0 == folder) {
                _ if folder.is_empty() => {}
                Some(f) => f.1 |= 1 << bit,
                None => folders.push((folder, 1 << bit)),
            }
        }
        if folders.is_empty() {
            return Err("a TREE_TYPE with no folder of models".to_owned());
        }
        let removable = doc.get(e, "can_be_removed").is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
        let snow = doc.get(e, "snow_folder").map(|f| path(&f)).unwrap_or_default();
        let colour = read_colour(&doc, e)?;
        // Of two entries of one colour the first counts.
        if !out.iter().any(|c| c.colour == colour) {
            out.push(TreeColour { colour, folders, snow, removable, source: Some(n) });
        }
    }
    Ok(out)
}

fn read_colour(doc: &XmlDoc, e: usize) -> Result<[u8; 3], String> {
    let channel = |name: &str| -> Result<u8, String> {
        let v = doc.get(e, name).unwrap_or_default();
        v.trim().parse().map_err(|_| format!("a TREE_TYPE with {name}='{v}'"))
    };
    Ok([channel("red")?, channel("green")?, channel("blue")?])
}

/// The hexes of an image: column from the west, row from the south.
pub type Hex = (u32, u32);

/// How the cells of an image are shared out between the hexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HexCells {
    pub columns: u32,
    pub rows: u32,
}

impl HexCells {
    /// None: an image of no hex grid's size.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        (width >= 4 && width.is_multiple_of(2) && height >= 3 && !height.is_multiple_of(2))
            .then_some(Self { columns: width / 2, rows: (height - 1) / 2 })
    }

    /// The hex a cell of the image is on; none past the staggered ends of the columns.
    pub fn hex_of(&self, x: i64, y: i64) -> Option<Hex> {
        let (c, last) = (x.div_euclid(2), i64::from(self.rows) * 2);
        let r = (last - c.rem_euclid(2) - y).div_euclid(2);
        (c >= 0 && c < i64::from(self.columns) && y >= 0 && r >= 0 && r < i64::from(self.rows)).then_some((c as u32, r as u32))
    }

    /// The cell whose colour the hex takes.
    pub fn decides(&self, (c, r): Hex) -> (u32, u32) {
        (2 * c, 2 * self.rows - c % 2 - 2 * r)
    }

    /// A hex's four cells.
    pub fn cells(&self, hex: Hex) -> [(u32, u32); 4] {
        let (x, y) = self.decides(hex);
        [(x, y), (x + 1, y), (x, y - 1), (x + 1, y - 1)]
    }

    /// The distance between two columns' centres and between two rows', in the units of `bounds` (west, south, east, north). The world ends
    /// at the last column's centre, and half a row past the last row's.
    fn steps(&self, bounds: [f32; 4]) -> (f64, f64) {
        let [x0, z0, x1, z1] = bounds.map(f64::from);
        ((x1 - x0) / f64::from(self.columns - 1), (z1 - z0) / (f64::from(self.rows) + 0.5))
    }

    /// A hex's centre in the world (east, north).
    pub fn centre(&self, bounds: [f32; 4], (c, r): Hex) -> (f64, f64) {
        let (w, h) = self.steps(bounds);
        (f64::from(bounds[0]) + f64::from(c) * w, f64::from(bounds[1]) + (f64::from(r) + f64::from(c % 2) * 0.5) * h)
    }

    /// The hex a place of the world is on (its centre is the nearest).
    pub fn hex_at(&self, bounds: [f32; 4], x: f32, z: f32) -> Option<Hex> {
        let (w, h) = self.steps(bounds);
        let (x, z) = (f64::from(x), f64::from(z));
        let c = ((x - f64::from(bounds[0])) / w).round() as i64;
        (c - 1..=c + 1)
            .filter(|c| (0..i64::from(self.columns)).contains(c))
            .filter_map(|c| {
                let r = ((z - f64::from(bounds[1])) / h - (c % 2) as f64 * 0.5).round() as i64;
                let hex = (c as u32, u32::try_from(r).ok().filter(|r| *r < self.rows)?);
                let at = self.centre(bounds, hex);
                Some(((at.0 - x).hypot(at.1 - z), hex))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, hex)| hex)
    }

    /// The colour of the hex a tree stands on.
    fn colour_at(&self, image: &CellLayer, bounds: [f32; 4], t: &Tree) -> Option<[u8; 3]> {
        self.hex_at(bounds, t.at[0], t.at[2]).map(|h| self.colour(image, h))
    }

    /// The colour a hex has in the image.
    pub fn colour(&self, image: &CellLayer, hex: Hex) -> [u8; 3] {
        let (x, y) = self.decides(hex);
        let c = image.colour(x, y);
        [c[0], c[1], c[2]]
    }
}

/// The colour that takes trees away: the one of most cells among those that plant nothing (else [`BARE`]).
pub fn bare_colour(image: &CellLayer, database: &[TreeColour]) -> [u8; 4] {
    let colours = image.histogram().into_iter().map(|(i, n)| (n, image.palette()[usize::from(i)]));
    let bare = colours.filter(|(_, c)| !database.iter().any(|d| d.colour[..] == c[..3]));
    bare.max_by_key(|b| b.0).map_or(BARE, |b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forest::Tree;

    #[test]
    fn each_cell_is_of_the_hex_that_has_it() {
        let h = HexCells::new(8, 11).unwrap();
        assert_eq!((h.columns, h.rows), (4, 5));
        assert!(HexCells::new(8, 10).is_none() && HexCells::new(7, 11).is_none());
        let mut seen = std::collections::HashSet::new();
        for c in 0..4 {
            for r in 0..5 {
                for (x, y) in h.cells((c, r)) {
                    assert!(x < 8 && y < 11 && seen.insert((x, y)));
                    assert_eq!(h.hex_of(i64::from(x), i64::from(y)), Some((c, r)));
                }
            }
        }
        // What is left over: the top of the even columns and the bottom of the odd ones.
        for (x, y) in [(0, 0), (5, 0), (2, 10), (-1, 3), (8, 3), (0, -1), (0, 11)] {
            let inside = (0..8).contains(&x) && (0..11).contains(&y) && seen.contains(&(x as u32, y as u32));
            assert_eq!(h.hex_of(x, y).is_some(), inside, "{x}, {y}");
        }
    }

    #[test]
    fn a_tree_is_on_the_hex_it_was_planted_on() {
        let (h, b) = (HexCells::new(2032, 1441).unwrap(), [0.0, 0.0, 678.5, 556.143_9]);
        for hex in [(0, 0), (1, 0), (27, 567), (1007, 719), (500, 300), (501, 300)] {
            let (x, z) = h.centre(b, hex);
            for (dx, dz) in [(0.0, 0.0), (JITTER, JITTER), (-JITTER, JITTER), (JITTER, -JITTER), (-JITTER, -JITTER)] {
                assert_eq!(h.hex_at(b, (x + dx) as f32, (z + dz) as f32), Some(hex));
            }
        }
    }

    #[test]
    fn the_database_names_the_colours() {
        let text = br"<TREE_DATABASE>
<!--a kind-->
  <TREE_TYPE
    spring_folder='RigidModels/campaign/vegetation/light'
    summer_folder='RigidModels/campaign/vegetation/light'
    autumn_folder='RigidModels\campaign\vegetation\light'
    winter_folder='RigidModels/campaign/vegetation/snowy'
    snow_folder='RigidModels/campaign/vegetation/deep'
    red='100' green='223' blue='127' can_be_removed = 'true'/>
  <TREE_TYPE spring_folder='a/pine_wood' summer_folder='a/pine_wood' autumn_folder='a/pine_wood' winter_folder='a/pine_wood'
    red='1' green='2' blue='3' />
</TREE_DATABASE>";
        let db = read_database(text).unwrap();
        assert_eq!(
            db[0].folders,
            [("rigidmodels/campaign/vegetation/light".to_owned(), 7), ("rigidmodels/campaign/vegetation/snowy".to_owned(), 8)]
        );
        assert!(db[0].removable && !db[1].removable && db[0].colour == [100, 223, 127]);
        assert_eq!((db[1].name(), db[1].folders[0].1), ("pine wood".to_owned(), EVERY_SEASON));
        assert!(
            read_database(b"<TREE_DATABASE/>").unwrap().is_empty()
                && read_database(b"<A/>").is_err()
                && read_database(b"<TREE_DATABASE><TREE_TYPE red='1'/></TREE_DATABASE>").is_err()
        );
    }

    #[test]
    fn an_image_made_from_trees_follows_them() {
        let mut f = Forest { bounds: [0.0, 0.0, 6.0, 5.5], kinds: vec![] };
        let h = HexCells::new(14, 11).unwrap();
        let tree = |hex: Hex, removable: u8| {
            let (x, z) = h.centre([0.0, 0.0, 6.0, 5.5], hex);
            Tree { at: [x as f32, 0.0, z as f32], removable, turn: 0, seasons: 15, gone: false }
        };
        f.add("RigidModels/campaign/vegetation/light\\a.m", tree((1, 1), 1)).unwrap();
        f.add("RigidModels/campaign/vegetation/mallorn\\b.m", tree((2, 3), 0)).unwrap();
        let mut image = CellLayer::filled(14, 11, true, BARE);
        let mut kinds = known_kinds();
        let paint = |image: &mut CellLayer, c: Vec<CellChange>| c.iter().for_each(|((x, y), _, to)| assert!(image.paint(*x, *y, *to)));
        let made = follow_trees(&image, &f, &mut kinds, None);
        assert_eq!((made.len(), kinds.len()), (8, KINDS.len() + 1));
        paint(&mut image, made);
        assert_eq!((h.colour(&image, (1, 1)), kinds[KINDS.len()].name()), ([100, 223, 127], "mallorn".to_owned()));
        assert!(follow_trees(&image, &f, &mut kinds, None).is_empty(), "it says so already");

        // One goes, another moves.
        let was = f.clone();
        let mallorn = crate::forest::TreeId { kind: 1, tree: 0 };
        f.edit(mallorn, |t| t.at = tree((4, 0), 0).at);
        f.delete(crate::forest::TreeId { kind: 0, tree: 0 });
        let on = hexes_changed(&h, &was, &f);
        assert_eq!(on, HashSet::from([(1, 1), (2, 3), (4, 0)]));
        let moved = follow_trees(&image, &f, &mut kinds, Some(&on));
        paint(&mut image, moved);
        let bare = [BARE[0], BARE[1], BARE[2]];
        assert_eq!([(1, 1), (2, 3), (4, 0)].map(|x| h.colour(&image, x)), [bare, bare, kinds[KINDS.len()].colour]);

        // Its database, new and added to.
        let bare = |k: &[TreeColour]| k.iter().map(|k| TreeColour { source: None, ..k.clone() }).collect::<Vec<_>>();
        let whole = database_with(None, &kinds).unwrap();
        assert_eq!(bare(&read_database(&whole).unwrap()), kinds);
        let own = database_with(None, &kinds[..3]).unwrap();
        let mut had = read_database(&own).unwrap();
        assert_eq!(database_with(Some(&own), &had).unwrap(), own);
        had.extend_from_slice(&kinds[3..]);
        assert_eq!(database_with(Some(&own), &had).unwrap(), whole);
    }

    #[test]
    fn an_edited_database_keeps_the_rest() {
        let entry = |f: &str, c: &str| {
            format!(
                "<!-- {f} -->\n  <TREE_TYPE spring_folder='a/{f}' summer_folder='a/{f}'\n    autumn_folder='a/{f}' winter_folder='a/{f}' snow_folder='a/snow'  {c} />\n"
            )
        };
        let file = |e: &[String]| format!("<TREE_DATABASE>\n{}</TREE_DATABASE>", e.concat()).into_bytes();
        let (one, two, three) = (
            entry("one", "red='1' green='0' blue='0'"),
            entry("two", "red='2' green='0' blue='0' can_be_removed = 'true' other='x'"),
            entry("three", "red='3' green='0' blue='0'"),
        );
        let was = file(&[one.clone(), two.clone(), three.clone()]);
        let mut kinds = read_database(&was).unwrap();
        assert_eq!(database_with(Some(&was), &kinds).unwrap(), was);
        kinds[1].colour = [9, 0, 7];
        kinds[1].removable = false;
        kinds[2].folders[0].0 = "a/four".to_owned();
        let edited = [
            one.clone(),
            two.replace("'2'", "'9'").replace("blue='0'", "blue='7'").replace("'true'", "'false'"),
            three.replace("a/three", "a/four"),
        ];
        assert_eq!(String::from_utf8(database_with(Some(&was), &kinds).unwrap()), String::from_utf8(file(&edited)));
        kinds.remove(1);
        let left = read_database(&database_with(Some(&was), &kinds).unwrap()).unwrap();
        assert_eq!(left.iter().map(|k| k.colour[0]).collect::<Vec<_>>(), [1, 3]);
        kinds.clear();
        assert!(read_database(&database_with(Some(&was), &kinds).unwrap()).unwrap().is_empty());
        // An entry shadowed by one of its colour doesn't come to count.
        let twice = file(&[one.clone(), one.replace("a/one", "a/uno")]);
        assert_eq!(database_with(Some(&twice), &read_database(&twice).unwrap()).unwrap(), twice);
        assert!(read_database(&database_with(Some(&twice), &[]).unwrap()).unwrap().is_empty());
    }

    #[test]
    fn an_edited_kind_takes_its_trees_along() {
        let bounds = [0.0, 0.0, 6.0, 5.5];
        let h = HexCells::new(14, 11).unwrap();
        let mut f = Forest { bounds, kinds: vec![] };
        let mut plant = |hex: Hex, folder: &str| {
            let (x, z) = h.centre(bounds, hex);
            let t = Tree { at: [x as f32, 1.0, z as f32], removable: 0, turn: 2, seasons: 15, gone: false };
            f.add(&format!("{folder}/1.m"), t).unwrap();
        };
        [((1, 1), "a/x"), ((2, 3), "a/x"), ((2, 3), "a/x"), ((2, 3), "a/y"), ((4, 0), "a/y")]
            .into_iter()
            .for_each(|(hex, m)| plant(hex, m));
        let mut image = CellLayer::filled(14, 11, true, BARE);
        let mut kinds = vec![];
        follow_trees(&image, &f, &mut kinds, None).iter().for_each(|((x, y), _, to)| _ = image.paint(*x, *y, *to));
        assert_eq!((kinds.len(), kind_use(&image, &f, &kinds, 0), kind_use(&image, &f, &kinds, 1)), (2, (2, 3), (1, 2)));

        let mut pick = |folder: &str| (folder != "a/none").then(|| format!("{folder}/7.m"));
        let mut edit = |e: KindEdit| {
            edit_kind(&image, &f, &kinds, 0, e, &mut pick).map(|out| {
                let mut i = image.clone();
                out.cells.iter().for_each(|((x, y), was, to)| assert!(i.colour(*x, *y) == *was && i.paint(*x, *y, *to)));
                assert!(follow_trees(&i, &out.forest, &mut out.kinds.clone(), None).is_empty(), "the image says what the trees are");
                (out, i)
            })
        };
        let of = |f: &Forest, folder: &str| f.kinds.iter().filter(|k| k.model().starts_with(folder)).map(|k| k.standing()).sum::<usize>();

        let new = TreeColour { colour: [5, 6, 7], folders: vec![("a/z".to_owned(), 15)], removable: true, ..kinds[0].clone() };
        let (out, i) = edit(KindEdit::To(new.clone())).unwrap();
        assert_eq!((out.trees, h.colour(&i, (1, 1)), of(&out.forest, "a/z"), of(&out.forest, "a/y")), (3, [5, 6, 7], 3, 2));
        let z = out.forest.kinds.iter().find(|k| k.model() == "a/z/7.m").unwrap();
        assert!(z.trees.iter().all(|t| t.removable == 1 && t.turn == 2 && t.at[1] == 1.0));
        assert!(edit(KindEdit::To(TreeColour { colour: kinds[1].colour, ..new.clone() })).is_err(), "another kind's colour");
        assert!(edit(KindEdit::To(TreeColour { colour: [BARE[0], BARE[1], BARE[2]], ..new.clone() })).is_err(), "the bare land's");
        assert!(edit(KindEdit::To(TreeColour { folders: vec![("a/none".to_owned(), 15)], ..new })).is_err(), "no models");

        let (out, i) = edit(KindEdit::Into(1)).unwrap();
        assert_eq!((out.kinds.len(), of(&out.forest, "a/y"), h.colour(&i, (1, 1))), (1, 5, kinds[1].colour));
        let (out, i) = edit(KindEdit::Remove).unwrap();
        assert_eq!((out.trees, of(&out.forest, "a/x"), of(&out.forest, "a/y")), (3, 0, 2));
        assert_eq!(([h.colour(&i, (1, 1)), h.colour(&i, (2, 3))]), [[BARE[0], BARE[1], BARE[2]], kinds[1].colour]);
    }
}
