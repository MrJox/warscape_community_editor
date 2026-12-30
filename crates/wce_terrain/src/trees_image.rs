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
use crate::forest::{EVERY_SEASON, Forest};

/// How far from its hex's centre a tree stands at most, east or north, in the campaign world's units.
pub const JITTER: f64 = 0.2;

/// What a colour of the image plants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeColour {
    pub colour: [u8; 3],

    /// The folders of its models (lower case, `/`) and the seasons their trees stand in: one for the year on Attila's maps.
    pub folders: Vec<(String, u8)>,

    /// Farmland clears its trees.
    pub removable: bool,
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
    let kind = |(folder, _, colour, removable): &(&str, &str, [u8; 3], bool)| {
        let folders = vec![(format!("{}{folder}", VEGETATION.to_lowercase()), EVERY_SEASON)];
        TreeColour { colour: *colour, folders, removable: *removable }
    };
    KINDS.iter().map(kind).collect()
}

/// A `tree_database.xml` with the `kinds` that `was` (the file there is) has not: they are added at its end, the rest stays as it is.
pub fn database_with(was: Option<&[u8]>, kinds: &[TreeColour]) -> Vec<u8> {
    let has = was.and_then(|b| read_database(b).ok()).unwrap_or_default();
    let new: Vec<&TreeColour> = kinds.iter().filter(|k| !has.iter().any(|h| h.colour == k.colour)).collect();
    let was = was.unwrap_or(b"<TREE_DATABASE>\r\n</TREE_DATABASE>\r\n");
    if new.is_empty() {
        return was.to_vec();
    }
    let mut text = String::new();
    for k in new {
        let folder = k.folders.first().map_or("", |f| f.0.as_str());
        let name = folder.strip_prefix(&VEGETATION.to_lowercase());
        let written = name.map_or_else(|| folder.to_owned(), |n| format!("{VEGETATION}{n}"));
        let snow = KINDS.iter().find(|own| Some(own.0) == name).map_or_else(|| written.clone(), |own| format!("{VEGETATION}{}", own.1));
        text += "  <TREE_TYPE\r\n";
        for season in ["spring", "summer", "autumn", "winter"] {
            text += &format!("    {season}_folder='{written}'\r\n");
        }
        let [r, g, b] = k.colour;
        let removable = if k.removable { " can_be_removed='true'" } else { "" };
        text += &format!("    snow_folder='{snow}'\r\n    red='{r}' green='{g}' blue='{b}'{removable} />\r\n");
    }
    let end = was.windows(16).rposition(|w| w == b"</TREE_DATABASE>").unwrap_or(was.len());
    [&was[..end], text.as_bytes(), &was[end..]].concat()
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
                    let folders = vec![(folders[most.0].clone(), EVERY_SEASON)];
                    let kind = TreeColour { colour: new_colour(image, kinds), folders, removable: most.1 };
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
/// It doesn't read, or an entry has no colour or no folder.
pub fn read_database(bytes: &[u8]) -> Result<Vec<TreeColour>, String> {
    let doc = XmlDoc::parse(bytes.to_vec()).map_err(|e| e.to_string())?;
    let mut out: Vec<TreeColour> = vec![];
    for &e in doc.elements_named("TREE_TYPE") {
        let channel = |name: &str| -> Result<u8, String> {
            let v = doc.get(e, name).unwrap_or_default();
            v.trim().parse().map_err(|_| format!("a TREE_TYPE with {name}='{v}'"))
        };
        let mut folders: Vec<(String, u8)> = vec![];
        for (bit, season) in ["spring", "summer", "autumn", "winter"].iter().enumerate() {
            let Some(folder) = doc.get(e, &format!("{season}_folder")) else { continue };
            let folder = folder.trim().trim_end_matches(['/', '\\']).to_lowercase().replace('\\', "/");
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
        let colour = [channel("red")?, channel("green")?, channel("blue")?];
        // Of two entries of one colour the first counts.
        if !out.iter().any(|c| c.colour == colour) {
            out.push(TreeColour { colour, folders, removable });
        }
    }
    if out.is_empty() { Err("no TREE_TYPE in it".to_owned()) } else { Ok(out) }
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
            read_database(b"<TREE_DATABASE/>").is_err() && read_database(b"<TREE_DATABASE><TREE_TYPE red='1'/></TREE_DATABASE>").is_err()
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
        assert_eq!(read_database(&database_with(None, &kinds)).unwrap(), kinds);
        let own = database_with(None, &kinds[..3]);
        assert_eq!(database_with(Some(&own), &kinds[..3]), own);
        let more = database_with(Some(&own), &kinds);
        assert!(read_database(&more).unwrap() == kinds && more.starts_with(&own[..own.len() - 18]));
    }
}
