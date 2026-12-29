//! The battle tile database as BOB's Terrain processor sees it (WARSCAPE::TILE_DATABASE, Warscape.AssemblyKit.dll): the tile sets and climates
//! of `_tile_database/_settings.xml` and the tiles of `_tile_database/TILES/*.xml`.
//!
//! Ids (`post_load_fixup`, 0x1029bc50): tile set `i` is `0x80000000 | (i + 1)`; the tiles are sorted (`sort`, the comparator fn 0x1038ed10:
//! larger width * height first, then more link targets, then the location ascending) and tile `i` is `i`. A variation is
//! `0x40000000 | index << 16 | tile id`. The comparator is a strict total order (locations are unique), so the sort algorithm doesn't matter.

use std::path::Path;

use crate::vegetation::ca_xml::{self, Element};

/// The tile id bit of a tile set.
pub const SET_BIT: u32 = 0x8000_0000;

/// The id bit of a tile's variation.
pub const VARIATION_BIT: u32 = 0x4000_0000;

/// `TILE_LINK_TEST`: TLT_EQUALS is 0, anything else 1 (`string_to_enum`, 0x100012f0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkTest {
    Equals,
    NotEquals,
}

pub(super) fn colour_eq(c: [f32; 3], p: [u8; 3]) -> bool {
    c[0] == f32::from(p[0]) && c[1] == f32::from(p[1]) && c[2] == f32::from(p[2])
}

#[derive(Clone, Debug, Default)]
pub struct TileSet {
    pub name: String,
    pub colour: [f32; 3],
    pub link_as_set: String,
    pub linking_tile: String,
    pub shared_geometry: String,
    pub also_place_tile_set: String,
    pub id: u32,
}

impl TileSet {
    /// The name links compare (fn 0x10299970): `link_as_set`, or the set's own name.
    pub fn link_name(&self) -> &str {
        if self.link_as_set.is_empty() { &self.name } else { &self.link_as_set }
    }
}

#[derive(Clone, Debug)]
pub struct Climate {
    pub name: String,
    pub colour: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Variation {
    pub location: String,
    pub colour: [f32; 3],
    pub barbarian: bool,
}

#[derive(Clone, Debug)]
pub struct Link {
    /// The set named by `link_set` (`None`: not a set of the database).
    pub set: Option<usize>,
    pub x: i32,
    pub y: i32,
    pub test: LinkTest,
    pub is_entry: bool,
}

#[derive(Clone, Debug)]
pub struct LinkTarget {
    pub set: Option<usize>,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Tile {
    /// `terrain\tiles\battle\<set>\<size>`, as the XML writes it.
    pub location: String,
    pub set: Option<usize>,
    pub width: i32,
    pub height: i32,
    pub colour: [f32; 3],

    /// One flag per cell (`string_to_mask`: '1' is part of the tile), row by row; empty: not masked.
    pub mask: Vec<bool>,
    pub random_rotatable: bool,

    /// `encampable` (an army can camp on it: `locations.blm`'s mask bit 1).
    pub encampable: bool,
    pub variations: Vec<Variation>,
    pub links: Vec<Link>,
    pub link_targets: Vec<LinkTarget>,
    pub id: u32,
}

impl Tile {
    pub fn masked(&self) -> bool {
        !self.mask.is_empty()
    }

    /// `subtile_masked_valid` (0x10299ff0): a cell inside the tile, and in the mask when there is one of the tile's size.
    pub fn subtile_masked_valid(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return false;
        }

        if self.mask.is_empty() {
            return true;
        }

        if self.mask.len() != (self.width * self.height) as usize {
            return false;
        }

        self.mask[(self.width * y + x) as usize]
    }

    pub fn variation_id(&self, index: usize) -> u32 {
        (index as u32) << 16 | VARIATION_BIT | (self.id & 0xffff)
    }
}

#[derive(Clone, Debug, Default)]
pub struct TileDatabase {
    pub sets: Vec<TileSet>,
    pub climates: Vec<Climate>,
    pub tiles: Vec<Tile>,
}

fn attr<'a>(e: &'a Element, name: &str) -> &'a str {
    e.attribute(name).unwrap_or_default()
}

fn num(e: &Element, name: &str) -> f32 {
    attr(e, name).trim().parse().unwrap_or(0.0)
}

fn colour(e: &Element) -> [f32; 3] {
    [num(e, "red"), num(e, "green"), num(e, "blue")]
}

fn flag(e: &Element, name: &str) -> bool {
    attr(e, name) == "true"
}

/// The root element of a document.
fn root(bytes: &[u8]) -> Element {
    ca_xml::parse(bytes).children.into_iter().next().unwrap_or_default()
}

impl TileDatabase {
    /// Reads `<folder>/_settings.xml` and `<folder>/TILES/*.xml` (`folder`: the kit's `terrain/tiles/battle/_tile_database`).
    ///
    /// # Errors
    ///
    /// Fails when `_settings.xml` can't be read.
    pub fn load(folder: &Path) -> Result<Self, String> {
        Self::load_layered(&[folder])
    }

    /// Reads the databases of `folders` as one, the first one's tiles over the later ones' (a projects' kit layout before the Assembly
    /// Kit: its few tiles and the kit's others). The settings are the first `_settings.xml` of the folders, and the tile sets only the later
    /// ones have (a mod's) are added to them; a tile is its first TILES file of a name, then its first of a location.
    ///
    /// # Errors
    ///
    /// Fails when no folder has a `_settings.xml` that reads.
    pub fn load_layered(folders: &[&Path]) -> Result<Self, String> {
        let folder = folders.iter().find(|f| f.join("_settings.xml").is_file()).or(folders.first()).ok_or("no tile database")?;
        let settings =
            std::fs::read(folder.join("_settings.xml")).map_err(|e| format!("{}: {e}", folder.join("_settings.xml").display()))?;
        let mut db = Self::default();
        let settings = root(&settings);
        for c in settings.child("CLIMATES").map(|c| c.children.as_slice()).unwrap_or_default().iter().filter(|c| c.name == "CLIMATE") {
            db.climates.push(Climate { name: attr(c, "name").to_owned(), colour: colour(c) });
        }

        for s in settings.child("TILE_SETS").map(|c| c.children.as_slice()).unwrap_or_default().iter().filter(|c| c.name == "TILE_SET") {
            db.sets.push(TileSet {
                name: attr(s, "name").to_owned(),
                colour: colour(s),
                link_as_set: attr(s, "link_as_set").to_owned(),
                linking_tile: attr(s, "linking_tile").to_owned(),
                shared_geometry: attr(s, "shared_geometry").to_owned(),
                also_place_tile_set: attr(s, "also_place_tile_set").to_owned(),
                id: 0,
            });
        }

        for later in folders.iter().filter(|f| **f != *folder) {
            let Ok(bytes) = std::fs::read(later.join("_settings.xml")) else { continue };
            let later = root(&bytes);
            for s in later.child("TILE_SETS").map(|c| c.children.as_slice()).unwrap_or_default().iter().filter(|c| c.name == "TILE_SET") {
                if !db.sets.iter().any(|known| known.name == attr(s, "name")) {
                    db.sets.push(TileSet {
                        name: attr(s, "name").to_owned(),
                        colour: colour(s),
                        link_as_set: attr(s, "link_as_set").to_owned(),
                        linking_tile: attr(s, "linking_tile").to_owned(),
                        shared_geometry: attr(s, "shared_geometry").to_owned(),
                        also_place_tile_set: attr(s, "also_place_tile_set").to_owned(),
                        id: 0,
                    });
                }
            }
        }

        // merge_all_from_folder (0x1029e3a0) adds these two sets when the database lacks them.
        for name in ["user", "assembly_kit"] {
            if !db.sets.iter().any(|s| s.name == name) {
                db.sets.push(TileSet {
                    name: name.to_owned(),
                    colour: [0.0; 3],
                    link_as_set: String::new(),
                    linking_tile: String::new(),
                    shared_geometry: String::new(),
                    also_place_tile_set: String::new(),
                    id: 0,
                });
            }
        }

        // In the folders' order: the first of a name or location is the one kept (`fix_up` sorts the tiles after).
        let mut names = std::collections::HashSet::new();
        let mut files = vec![];
        for (layer, f) in folders.iter().enumerate() {
            let mut own = std::fs::read_dir(f.join("TILES"))
                .map(|d| d.filter_map(Result::ok).map(|e| e.path()).collect::<Vec<_>>())
                .unwrap_or_default();
            own.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")));
            own.sort();
            files.extend(
                own.into_iter()
                    .filter(|p| names.insert(p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()))
                    .map(|p| (layer, p)),
            );
        }

        let mut tiles = vec![];
        for (layer, path) in files {
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let t = root(&bytes);
            if t.name != "TILE" {
                continue;
            }

            let set_of = |name: &str| db.sets.iter().position(|s| s.name == name);
            let list = |parent: &str, child: &str| {
                t.child(parent).map(|c| c.children.iter().filter(|e| e.name == child).cloned().collect::<Vec<_>>()).unwrap_or_default()
            };
            let tile = Tile {
                location: attr(&t, "location").to_owned(),
                set: set_of(attr(&t, "tile_set")),
                width: attr(&t, "width").trim().parse().unwrap_or(1),
                height: attr(&t, "height").trim().parse().unwrap_or(1),
                colour: colour(&t),
                mask: attr(&t, "mask").bytes().map(|c| c == b'1').collect(),
                random_rotatable: flag(&t, "random_rotatable"),
                encampable: flag(&t, "encampable"),
                variations: list("VARIATIONS", "VARIATION")
                    .iter()
                    .map(|v| Variation { location: attr(v, "location").to_owned(), colour: colour(v), barbarian: flag(v, "barbarian") })
                    .collect(),
                links: list("TILE_LINKS", "TILE_LINK")
                    .iter()
                    .map(|l| Link {
                        set: set_of(attr(l, "link_set")),
                        x: attr(l, "x").trim().parse().unwrap_or(0),
                        y: attr(l, "y").trim().parse().unwrap_or(0),
                        test: if attr(l, "test") == "TLT_EQUALS" { LinkTest::Equals } else { LinkTest::NotEquals },
                        is_entry: flag(l, "is_entry"),
                    })
                    .collect(),
                link_targets: list("TILE_LINK_TARGETS", "TILE_LINK_TARGET")
                    .iter()
                    .map(|l| LinkTarget {
                        set: set_of(attr(l, "tile_set")),
                        x: attr(l, "x").trim().parse().unwrap_or(0),
                        y: attr(l, "y").trim().parse().unwrap_or(0),
                    })
                    .collect(),
                id: 0,
            };

            tiles.push((layer, tile));
        }

        // Three Kingdoms gives each tile a folder of its own (`...\generic_sea\1x1\`): as a location and its variation, the tiles of a set
        // share the location. So a location that a folder of the database has more than once names its tiles with their first variation.
        // Any other names one tile, whatever its variations.
        let location = |t: &Tile| t.location.to_ascii_lowercase();
        let first = |t: &Tile| t.variations.first().map_or(String::new(), |v| v.location.to_ascii_lowercase());
        let mut firsts = std::collections::HashMap::<_, std::collections::HashSet<_>>::new();
        for (layer, t) in &tiles {
            firsts.entry((*layer, location(t))).or_default().insert(first(t));
        }

        let shared: std::collections::HashSet<String> = firsts.into_iter().filter(|(_, v)| v.len() > 1).map(|((_, l), _)| l).collect();
        let mut kept = std::collections::HashSet::new();
        for (_, tile) in tiles {
            let at = location(&tile);
            let variation = if shared.contains(&at) { first(&tile) } else { String::new() };
            if kept.insert((at, variation)) {
                db.tiles.push(tile);
            }
        }

        db.fix_up();
        Ok(db)
    }

    /// A tile as `load` reads it, from an entry (the open tile's, with its unsaved edits); its id is not one of the database's.
    pub fn tile_from_entry(&self, e: &wce_formats::tile_entry::TileEntry) -> Tile {
        let set_of = |name: &str| self.sets.iter().position(|s| s.name == name);
        Tile {
            location: e.location(),
            set: set_of(&e.tile_set()),
            width: e.width().max(1) as i32,
            height: e.height().max(1) as i32,
            colour: [e.red() as f32, e.green() as f32, e.blue() as f32],
            mask: e.mask().bytes().map(|c| c == b'1').collect(),
            random_rotatable: e.random_rotatable(),
            encampable: e.encampable(),
            variations: e
                .variations()
                .iter()
                .map(|v| Variation { location: v.location.clone(), colour: [0.0; 3], barbarian: false })
                .collect(),
            links: e
                .links()
                .iter()
                .map(|l| Link {
                    set: set_of(&l.link_set),
                    x: l.x,
                    y: l.y,
                    test: if l.test == "TLT_EQUALS" { LinkTest::Equals } else { LinkTest::NotEquals },
                    is_entry: l.is_entry,
                })
                .collect(),
            link_targets: e.link_targets().iter().map(|t| LinkTarget { set: set_of(&t.tile_set), x: t.x, y: t.y }).collect(),
            id: u32::MAX,
        }
    }

    /// `post_load_fixup`: the sort and the ids.
    fn fix_up(&mut self) {
        self.tiles.sort_by(|a, b| {
            let (aa, ba) = (a.width * a.height, b.width * b.height);
            ba.cmp(&aa).then(b.link_targets.len().cmp(&a.link_targets.len())).then_with(|| a.location.as_bytes().cmp(b.location.as_bytes()))
        });

        for (i, t) in self.tiles.iter_mut().enumerate() {
            t.id = i as u32;
        }

        for (i, s) in self.sets.iter_mut().enumerate() {
            s.id = SET_BIT | (i as u32 + 1);
        }
    }

    /// The tile map's colours that name plain ground: the sets with tiles of one cell and none that link to others, but the sea.
    pub fn plain_ground(&self) -> std::collections::HashSet<[u8; 3]> {
        let of = |s: usize| self.tiles.iter().filter(move |t| t.set == Some(s));
        let plain = |s: &usize| {
            self.sets[*s].name != "sea"
                && of(*s).any(|t| (t.width, t.height) == (1, 1))
                && of(*s).all(|t| t.links.is_empty() && t.link_targets.is_empty())
        };
        (0..self.sets.len()).filter(plain).map(|s| self.sets[s].colour.map(|v| v as u8)).collect()
    }

    /// `tile_from_id` (0x1029d150): any id without the set bit is `tiles[id & 0xffff]` (0 is the first tile).
    pub fn tile_from_id(&self, id: u32) -> Option<usize> {
        if id & SET_BIT != 0 {
            return None;
        }

        let i = (id & 0xffff) as usize;
        (i < self.tiles.len()).then_some(i)
    }

    /// `tile_set_from_id` (0x1029d230).
    /// What a tile map's colour names (`get_tile_id`, 0x10281b40): a tile set's id, else a tile's, else a variation's; black, and a colour
    /// of none, is 0.
    pub fn id_of_colour(&self, p: [u8; 3]) -> u32 {
        if p == [0; 3] {
            return 0;
        }

        if let Some(s) = self.sets.iter().find(|s| colour_eq(s.colour, p)) {
            return s.id;
        }

        for t in &self.tiles {
            if colour_eq(t.colour, p) {
                return t.id;
            }

            if let Some(v) = t.variations.iter().position(|v| colour_eq(v.colour, p)) {
                return t.variation_id(v);
            }
        }

        0
    }

    pub fn set_from_id(&self, id: u32) -> Option<usize> {
        self.sets.iter().position(|s| s.id == id)
    }

    pub fn set_from_name(&self, name: &str) -> Option<usize> {
        self.sets.iter().position(|s| s.name == name)
    }

    /// `tiles_match` (0x1029d550).
    pub fn tiles_match(&self, a: u32, b: u32) -> bool {
        match (self.tile_from_id(a), self.tile_from_id(b)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    /// `tile_sets_match` (0x1029d300) without transition sets (no tile of the XML database has one).
    pub fn tile_sets_match(&self, a: u32, b: u32) -> bool {
        if a == 0 || b == 0 {
            return false;
        }

        let set_of = |id: u32| if id & SET_BIT != 0 { self.set_from_id(id) } else { self.tile_from_id(id).and_then(|t| self.tiles[t].set) };
        let (sa, sb) = (set_of(a), set_of(b));
        sa.is_some() && sa == sb
    }

    /// This database with a colour of its own for every tile set and climate that black or another one's colour stands for (a mod's, whose
    /// packs keep none), so a tile map made from a list names each (`placed_cells`). The colours the others have stay.
    #[must_use]
    pub fn with_own_colours(&self) -> Self {
        let mut db = self.clone();
        let key = |c: [f32; 3]| c.map(|v| v as u8);
        let mut taken: std::collections::HashSet<[u8; 3]> =
            db.tiles.iter().flat_map(|t| std::iter::once(key(t.colour)).chain(t.variations.iter().map(|v| key(v.colour)))).collect();
        taken.insert([0; 3]);
        for colours in [
            db.sets.iter_mut().map(|s| &mut s.colour).collect::<Vec<_>>(),
            db.climates.iter_mut().map(|c| &mut c.colour).collect::<Vec<_>>(),
        ] {
            // The first of a colour keeps it (the one a tile map's colour names).
            let mut own = std::collections::HashSet::new();
            let free: Vec<bool> = colours.iter().map(|c| **c != [0.0; 3] && own.insert(key(**c))).collect();
            let mut next = 0u32;
            for (c, _) in colours.into_iter().zip(free).filter(|(_, has)| !has) {
                // Well apart from each other: steps of the golden ratio through each channel.
                *c = loop {
                    next += 1;
                    let v = next.wrapping_mul(0x9E37_79B9).to_le_bytes();
                    let made = [v[3] / 2 + 64, v[2] / 2 + 64, v[1] / 2 + 64];
                    if !taken.contains(&made) && own.insert(made) {
                        break made.map(f32::from);
                    }
                };
            }
        }

        db
    }

    /// A database of these tiles alone, with this one's tile sets and climates, the tiles sorted and numbered as `load` does
    /// (`post_load_fixup`): what a fill of chosen tiles reads.
    #[must_use]
    pub fn with_tiles(&self, tiles: Vec<Tile>) -> Self {
        let mut db = Self { sets: self.sets.clone(), climates: self.climates.clone(), tiles };
        db.fix_up();
        db
    }

    pub fn tile_location_of(&self, tile: usize, variation: usize) -> String {
        format!("{}\\{}", self.tiles[tile].location, self.tiles[tile].variations[variation].location)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_layer_adds_its_tile_sets_and_keeps_the_first_tile() {
        let dir = std::env::temp_dir().join(format!("wce_tile_db_{}", std::process::id()));
        let write = |folder: &str, set: &str, tile: &str, tile_set: &str| {
            let at = dir.join(folder);
            std::fs::create_dir_all(at.join("TILES")).unwrap();
            std::fs::write(at.join("_settings.xml"), format!("<SETTINGS><TILE_SETS><TILE_SET name='{set}'/></TILE_SETS></SETTINGS>"))
                .unwrap();
            let xml = format!("<TILE location='terrain\\tiles\\battle\\{tile}' tile_set='{tile_set}' width='1' height='1'/>");
            std::fs::write(at.join("TILES").join(format!("{tile}.xml")), xml).unwrap();
        };

        write("first", "kit_set", "shared", "kit_set");
        write("second", "mod_set", "shared", "mod_set");
        write("third", "mod_set", "only_mod", "mod_set");
        let (a, b, c) = (dir.join("first"), dir.join("second"), dir.join("third"));
        let db = TileDatabase::load_layered(&[a.as_path(), b.as_path(), c.as_path()]).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        let set_of =
            |name: &str| db.tiles.iter().find(|t| t.location.ends_with(name)).and_then(|t| t.set).map(|s| db.sets[s].name.as_str());
        assert_eq!(set_of("only_mod"), Some("mod_set"), "a mod's set is known, so its tiles match");
        assert_eq!(set_of("shared"), Some("kit_set"), "the first layer's tile wins");
    }

    #[test]
    fn tiles_that_share_a_location_are_told_by_their_first_variation() {
        let dir = std::env::temp_dir().join(format!("wce_tile_db_shared_{}", std::process::id()));
        let write = |folder: &str, name: &str, location: &str, variation: &str, width: u32| {
            std::fs::create_dir_all(dir.join(folder).join("TILES")).unwrap();
            std::fs::write(dir.join(folder).join("_settings.xml"), "<SETTINGS/>").unwrap();
            let variations = format!("<VARIATIONS><VARIATION location='{variation}'/></VARIATIONS>");
            let xml = format!("<TILE location='{location}' tile_set='' width='{width}' height='1'>{variations}</TILE>");
            std::fs::write(dir.join(folder).join("TILES").join(format!("{name}.xml")), xml).unwrap();
        };

        // Three Kingdoms: a set's tiles share its folder, one of them a project's.
        write("kit", "sea_1", "sea", "1x1", 1);
        write("kit", "sea_8", "sea", "8x8", 8);
        write("project", "my_sea", "sea", "8x8", 7);
        // A location of one tile: the project's over the kit's, whatever its file and its first variation are called.
        write("kit", "farm", "farm", "old", 2);
        write("project", "my_farm", "farm", "new", 3);
        let (project, kit) = (dir.join("project"), dir.join("kit"));
        let db = TileDatabase::load_layered(&[project.as_path(), kit.as_path()]).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        let widths = |location: &str| db.tiles.iter().filter(|t| t.location == location).map(|t| t.width).collect::<Vec<_>>();
        assert_eq!(widths("sea"), [7, 1]);
        assert_eq!(widths("farm"), [3]);
    }
}
