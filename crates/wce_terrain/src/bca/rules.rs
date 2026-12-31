//! The generator's rules as a file that is edited (`bca_generation_spec.xml`, [`RulesFile`]: only what an edit touches changes), and
//! rules of our own for when there is none ([`built_in`]), worked out from a tile database: what the areas of the game's and of a mod's
//! shipped battle maps stand on (docs/re/terry.md, "The BCA generator").

use std::collections::{BTreeSet, HashSet};

use wce_formats::xml_doc::XmlDoc;
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::{Tile, TileDatabase};

use super::one::known;
use super::{Placement, Spec, in_list};

/// The types of area the game knows, with how far past its 8 x 8 cells each one's region goes, and what it is.
pub const TYPES: [(&str, i32, &str); 18] = [
    ("coastal_battle", 1, "A landing on a beach"),
    ("land_ambush", 2, "An ambush: its tile must have ambush deployment zones"),
    ("fort_standard", 2, "An assault on a fort"),
    ("fort_sally", 2, "A sally from a fort"),
    ("fort_relief", 2, "A battle to relieve a fort"),
    ("land_normal", 4, "A battle in the open"),
    ("land_bridge", 1, "A river crossing: a bridge or a ford"),
    ("settlement_standard", 1, "A battle at a settlement"),
    ("settlement_sally", 2, "A sally from a settlement"),
    ("settlement_relief", 2, "A battle to relieve a settlement"),
    ("settlement_unfortified", 2, "A battle at a settlement without walls"),
    ("unfortified_port", 2, "An assault from the sea on a port without walls"),
    ("town_normal", 2, "A battle at a town"),
    ("naval_normal", 2, "A battle at sea"),
    ("naval_blockade", 2, "A blockade"),
    ("naval_breakout", 2, "A breakout from a blockade"),
    ("port_assault", 2, "An assault from the sea on a port"),
    ("battle_arena", 2, "An arena"),
];

/// A list of a type: the tiles it is made on, those that must not be about it, those nobody deploys on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum List {
    Infield,
    Restriction,
    Deployment,
}

impl List {
    pub const ALL: [Self; 3] = [Self::Infield, Self::Restriction, Self::Deployment];

    fn path(self) -> &'static [&'static str] {
        match self {
            Self::Infield => &["infield"],
            Self::Restriction => &["infield_restriction"],
            Self::Deployment => &["deployment", "restriction"],
        }
    }
}

/// An entry of a list, and the tile set it is of.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Word {
    set: String,
    text: String,
}

/// The sizes a settlement's tile comes in; the first has no walls. (Others, `custom`, are for one battle of their own.)
const SIZES: [&str; 3] = ["minor", "small", "medium"];
const RIVERS: [&str; 5] = ["river_ford", "river", "river_crossing", "river_mouth", "river_start"];
const COASTS: [&str; 2] = ["sea_coast_landing", "sea_coast"];

/// A tile's name in the lists: `<set>/<tile>`.
fn name_of(tile: &Tile) -> String {
    let l = tile.location.replace('\\', "/");
    l.trim_matches('/').trim_start_matches("terrain/tiles/battle/").to_owned()
}

/// The set of the invisible tiles Thrones of Britannia's villages stand under: they make the villages' areas, not the villages' own tiles.
const DUMMY: &str = "catchment_dummy";

/// Settlements' sets: `settlement_western_cities`, a mod's `tdd_settlement_elven_cities`, Thrones of Britannia's `viking_ringfort_ports`.
pub fn is_settlement(set: &str) -> bool {
    let set = set.to_ascii_lowercase();
    set.contains("settlement") || set.ends_with("_cities") || set.ends_with("_ports")
}

/// Whether a tile's location or folder (`terrain/tiles/battle/<set>/...`) is in a settlements' set.
pub fn in_settlement(location: &str) -> bool {
    location.split(['\\', '/']).filter(|p| !p.is_empty()).nth(3).is_some_and(is_settlement)
}

/// What the rules of our own list for a type. `ambush`: whether a tile's variation (`<set>/<tile>/<variation>`) has ambush zones.
fn listed(db: &TileDatabase, ambush: &dyn Fn(&str) -> bool, kind: &str, list: List) -> Vec<Word> {
    let sets = |of: &dyn Fn(&str) -> bool| -> Vec<Word> {
        let names = db.sets.iter().filter(|s| of(&s.name)).map(|s| s.name.clone());
        names.map(|n| Word { set: n.clone(), text: n }).collect()
    };
    let tiles = || db.tiles.iter().filter_map(|t| Some((t, &db.sets[t.set?])));
    let settlements = |ports: bool, sizes: &[&str]| -> Vec<Word> {
        let mut out = vec![];
        for (t, s) in tiles().filter(|(_, s)| is_settlement(&s.name)) {
            let port = s.name.contains("ports") || s.link_name().eq_ignore_ascii_case("sea_coast");
            for v in t.variations.iter().filter(|v| (port || !ports) && sizes.contains(&v.location.as_str())) {
                out.push(Word { set: s.name.clone(), text: format!("{}/{}", name_of(t), v.location) });
            }
        }
        out
    };
    // With dummies the walled towns' sets are whole ones, and the villages' are those named `settlement`: as that game's own rules are.
    let dummies = db.sets.iter().any(|s| s.name == DUMMY);
    let village = |n: &str| n.contains("settlement");
    let steep = |n: &str| n.starts_with("cliff") || n.ends_with("_mountains");
    let water = |n: &str| COASTS.contains(&n) || RIVERS.contains(&n);
    match (kind, list) {
        ("coastal_battle", List::Infield) => sets(&|n| n == COASTS[0]),
        ("coastal_battle", List::Restriction) => sets(&|n| is_settlement(n) || n == "river_mouth" || steep(n)),
        ("coastal_battle", List::Deployment) => sets(&|n| water(n) || n.starts_with("cliff")),
        ("land_bridge", List::Infield) => sets(&|n| matches!(n, "river_ford" | "river_crossing")),
        ("land_bridge", List::Restriction) => sets(&|n| is_settlement(n) || COASTS.contains(&n) || steep(n)),
        ("land_bridge", List::Deployment) => sets(&|n| RIVERS.contains(&n)),
        ("land_ambush", List::Restriction) => sets(&|n| is_settlement(n) || water(n) || steep(n)),
        ("land_ambush", List::Infield) => tiles()
            .filter(|(_, s)| !(is_settlement(&s.name) || water(&s.name) || steep(&s.name)))
            .filter(|(t, s)| t.width == t.height && matches!(t.width, 4 | 8) && !["swamp", "marsh"].iter().any(|w| s.name.contains(w)))
            .filter(|(t, _)| !t.variations.is_empty() && t.variations.iter().all(|v| ambush(&format!("{}/{}", name_of(t), v.location))))
            .map(|(t, s)| Word { set: s.name.clone(), text: name_of(t) })
            .collect(),
        ("settlement_standard", List::Infield) if dummies => sets(&|n| is_settlement(n) && !village(n)),
        ("settlement_unfortified", List::Infield) if dummies => sets(&|n| n == DUMMY),
        ("port_assault", List::Infield) if dummies => sets(&|n| n.ends_with("_ports") && !village(n)),
        ("unfortified_port", List::Infield) if dummies => sets(&|n| village(n) && n.contains("_ports")),
        ("settlement_standard", List::Infield) => settlements(false, &SIZES),
        ("settlement_unfortified", List::Infield) => settlements(false, &SIZES[..1]),
        ("port_assault", List::Infield) => settlements(true, &SIZES),
        ("unfortified_port", List::Infield) => settlements(true, &SIZES[..1]),
        _ => vec![],
    }
}

/// The rules of our own for a tile database, as a file.
pub fn built_in(db: &TileDatabase, ambush: &dyn Fn(&str) -> bool) -> RulesFile {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- Made by Warscape Community Editor from the tile database. A list has tile sets, tiles (set/tile) \
         or their variations (set/tile/variation). -->\n<root>\n  <global deployment_min_area=\"1\" deployment_split_width=\"1\" \
         deployment_coarseness=\"0.05\" map_border_for_outfield=\"32\" delete_invalid=\"true\" />\n",
    );
    let words = |tag: &str, words: Vec<Word>, pad: &str| {
        if words.is_empty() {
            return String::new();
        }
        let lines: String = words.iter().map(|w| format!("{pad}  {}\n", w.text)).collect();
        format!("{pad}<{tag}>\n{lines}{pad}</{tag}>\n")
    };
    for (kind, boundary, what) in TYPES {
        let of = |l| listed(db, ambush, kind, l);
        let deployment = match kind {
            "coastal_battle" => Some("category=\"Coast\" split=\"true\""),
            "land_bridge" => Some("category=\"River\" dual_config=\"false\""),
            _ => None,
        };
        let deployment = deployment.map_or_else(String::new, |d| {
            format!("    <deployment {d}>\n{}    </deployment>\n", words("restriction", of(List::Deployment), "      "))
        });
        out += &format!(
            "\n  <!-- {what} -->\n  <bca type=\"{kind}\" boundary=\"{boundary}\">\n{}{}{deployment}  </bca>\n",
            words("infield", of(List::Infield), "    "),
            words("infield_restriction", of(List::Restriction), "    "),
        );
    }
    out += "</root>\n";
    RulesFile { doc: XmlDoc::parse(out.into_bytes()).unwrap_or_default() }
}

/// The settlement sets of a map with a tile that `spec` makes no settlement area on (a mod's, with the game's rules). The villages
/// of rules with a [`DUMMY`] get theirs from it.
pub fn unnamed(spec: &Spec, db: &TileDatabase, placed: &PlacedMap) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = BTreeSet::new();
    let listed =
        |types: &[&str], k: &Placement| spec.types.iter().filter(|t| types.contains(&&*t.name)).any(|t| in_list(db, &t.infield, k));
    let dummies = spec.types.iter().any(|t| t.name == "settlement_unfortified" && t.infield.contains(DUMMY));
    for p in &placed.placements {
        if !seen.insert((p.location.as_ptr(), p.variation.as_ptr())) || !in_settlement(&p.location) {
            continue;
        }

        let Some(k) = known(db, p) else { continue };
        let sized = SIZES.contains(&db.tiles[k.tile].variations[k.variation].location.as_str());
        let made = listed(&["settlement_standard"], &k);
        let village = |s: &usize| dummies && db.sets[*s].name.contains("settlement");
        if let Some(s) = db.tiles[k.tile].set.filter(|s| sized && !made && !village(s)) {
            out.insert(db.sets[s].name.clone());
        }
    }

    out.into_iter().collect()
}

/// A rules file, edited in place: the text no edit touches keeps its bytes.
#[derive(Clone, Default)]
pub struct RulesFile {
    doc: XmlDoc,
}

impl RulesFile {
    /// # Errors
    ///
    /// The text is no XML, or has no `<root>`.
    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        let doc = XmlDoc::parse(bytes).map_err(|e| e.to_string())?;
        let out = Self { doc };
        out.root().map(|_| out.clone()).ok_or_else(|| "it has no <root>: no battle catchment area rules".to_owned())
    }

    pub fn save(&self) -> Vec<u8> {
        self.doc.save()
    }

    pub fn spec(&self) -> Spec {
        Spec::parse(&self.save())
    }

    fn root(&self) -> Option<usize> {
        self.doc.roots().iter().copied().find(|&r| self.doc.elements()[r].name == "root")
    }

    fn child(&self, of: usize, name: &str) -> Option<usize> {
        self.doc.elements()[of].children.iter().copied().find(|&c| self.doc.elements()[c].name == name)
    }

    fn kind(&self, kind: &str) -> Option<usize> {
        let root = self.root()?;
        let bca = |&c: &usize| self.doc.elements()[c].name == "bca" && self.doc.get(c, "type").as_deref() == Some(kind);
        self.doc.elements()[root].children.iter().copied().find(bca)
    }

    fn list(&self, kind: &str, list: List) -> Option<usize> {
        list.path().iter().try_fold(self.kind(kind)?, |e, name| self.child(e, name))
    }

    /// The span of an element's text in the document's.
    fn inside(&self, e: usize) -> Option<(usize, usize)> {
        let (el, text) = (&self.doc.elements()[e], self.doc.original_text());
        let end = text[..el.end_off].windows(2).rposition(|w| w == b"</").filter(|_| !el.self_closing)?;
        Some((el.start_end, end.max(el.start_end)))
    }

    /// The words of a list, with where they are.
    fn spans(&self, e: usize) -> Vec<(usize, usize)> {
        let Some((mut i, end)) = self.inside(e) else { return vec![] };
        let text = self.doc.original_text();
        let mut out = vec![];
        while i < end {
            if text[i..end].starts_with(b"<!--") {
                i = text[i..end].windows(3).position(|w| w == b"-->").map_or(end, |p| i + p + 3);
            } else if text[i].is_ascii_whitespace() {
                i += 1;
            } else {
                let from = i;
                while i < end && !text[i].is_ascii_whitespace() && text[i] != b'<' {
                    i += 1;
                }
                out.push((from, i.max(from + 1)));
                i = i.max(from + 1);
            }
        }

        out
    }

    fn word(&self, (from, to): (usize, usize)) -> String {
        String::from_utf8_lossy(&self.doc.original_text()[from..to]).into_owned()
    }

    /// A list's entries, in the file's order.
    pub fn words(&self, kind: &str, list: List) -> Vec<String> {
        self.list(kind, list).map(|e| self.spans(e).into_iter().map(|s| self.word(s)).collect()).unwrap_or_default()
    }

    fn take(&mut self, doc: Result<XmlDoc, wce_formats::xml_doc::XmlError>) -> Result<(), String> {
        self.doc = doc.map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Sets an attribute of the globals.
    ///
    /// # Errors
    ///
    /// The file has no `<global>`, or can't be edited.
    pub fn set_global(&mut self, name: &str, value: &str) -> Result<(), String> {
        let e = self.root().and_then(|r| self.child(r, "global")).ok_or("the rules have no <global>")?;
        self.take(self.doc.with_attr_added(e, name, value))
    }

    /// Sets an attribute of a type; of its deployment when `deployment`.
    ///
    /// # Errors
    ///
    /// The file has no such type or deployment, or can't be edited.
    pub fn set(&mut self, kind: &str, deployment: bool, name: &str, value: &str) -> Result<(), String> {
        let e = self.kind(kind).ok_or_else(|| format!("the rules have no {kind}"))?;
        let e = if deployment { self.child(e, "deployment").ok_or("the type has no deployment zones")? } else { e };
        self.take(self.doc.with_attr_added(e, name, value))
    }

    /// Gives a type deployment zones of a category, or takes them away (with their list).
    ///
    /// # Errors
    ///
    /// The file has no such type, or can't be edited.
    pub fn set_zones(&mut self, kind: &str, category: Option<&str>) -> Result<(), String> {
        let e = self.kind(kind).ok_or_else(|| format!("the rules have no {kind}"))?;
        match (self.child(e, "deployment"), category) {
            (Some(_), Some(c)) => self.set(kind, true, "category", c),
            (Some(d), None) => self.take(self.doc.removed_element(d)),
            (None, Some(c)) => self.take(self.doc.with_child_text(e, format!("<deployment category=\"{c}\"/>").as_bytes()).map(|d| d.0)),
            (None, None) => Ok(()),
        }
    }

    /// Adds a type the file doesn't have, with nothing in its lists.
    ///
    /// # Errors
    ///
    /// The file has it, or can't be edited.
    pub fn add_type(&mut self, kind: &str, boundary: i32) -> Result<(), String> {
        if self.kind(kind).is_some() {
            return Err(format!("the rules have {kind} already"));
        }
        let root = self.root().ok_or("the rules have no <root>")?;
        self.take(self.doc.with_child_text(root, format!("<bca type=\"{kind}\" boundary=\"{boundary}\"/>").as_bytes()).map(|d| d.0))
    }

    /// Adds entries at the end of a list, those it doesn't have. How many.
    ///
    /// # Errors
    ///
    /// The type isn't there, an entry is no name, or the file can't be edited.
    pub fn add(&mut self, kind: &str, list: List, words: &[String]) -> Result<usize, String> {
        if let Some(bad) = words.iter().find(|w| w.is_empty() || w.contains(|c: char| c.is_whitespace() || "<>&\"'".contains(c))) {
            return Err(format!("\"{bad}\" is no name of a tile set or a tile"));
        }

        let there: HashSet<String> = self.words(kind, list).into_iter().collect();
        let mut new: Vec<&String> = vec![];
        for w in words.iter().filter(|w| !there.contains(*w)) {
            if !new.contains(&w) {
                new.push(w);
            }
        }
        if new.is_empty() {
            return Ok(0);
        }

        // The elements on the way to the list are made when they aren't there.
        let mut out = self.clone();
        let mut e = out.kind(kind).ok_or_else(|| format!("the rules have no {kind}"))?;
        for name in list.path() {
            e = match out.child(e, name) {
                Some(c) => c,
                None if *name == "deployment" => return Err("the type has no deployment zones".to_owned()),
                None => {
                    let (doc, c) = out.doc.with_child_text(e, format!("<{name}/>").as_bytes()).map_err(|e| e.to_string())?;
                    out.doc = doc;
                    c
                }
            };
        }

        let eol = String::from_utf8_lossy(out.doc.eol()).into_owned();
        let indent = |at: usize| String::from_utf8_lossy(&out.doc.indent_at(at)).into_owned();
        let doc = if let Some(&last) = out.spans(e).last() {
            let pad = indent(last.0);
            let text: String = new.iter().map(|w| format!("{eol}{pad}{w}")).collect();
            out.doc.with_spans_replaced(vec![(last.1, last.1, text.into_bytes())])
        } else {
            let pad = indent(out.doc.elements()[e].start_off);
            let unit = if pad.contains('\t') { "\t" } else { "  " };
            let lines: String = new.iter().map(|w| format!("{eol}{pad}{unit}{w}")).collect();
            match out.inside(e) {
                // Before the line of the end tag, after what comments there are.
                Some((from, to)) => {
                    let text = &out.doc.original_text()[from..to];
                    let at = from + text.iter().rposition(|b| !b.is_ascii_whitespace()).map_or(0, |p| p + 1);
                    out.doc.with_spans_replaced(vec![(at, to, format!("{lines}{eol}{pad}").into_bytes())])
                }
                None => out.doc.with_inner_text(e, format!("{lines}{eol}{pad}").as_bytes()),
            }
        };
        out.take(doc)?;
        *self = out;
        Ok(new.len())
    }

    /// Takes entries out of a list, with their lines when they have them to themselves. How many.
    ///
    /// # Errors
    ///
    /// The file can't be edited.
    pub fn remove(&mut self, kind: &str, list: List, words: &[String]) -> Result<usize, String> {
        let Some(e) = self.list(kind, list) else { return Ok(0) };
        let text = self.doc.original_text();
        let mut spans = vec![];
        for (from, to) in self.spans(e).into_iter().filter(|&s| words.contains(&self.word(s))) {
            let blank = |b: &u8| matches!(b, b' ' | b'\t');
            let start = text[..from].iter().rposition(|b| !blank(b)).map_or(0, |p| p + 1);
            let end = to + text[to..].iter().take_while(|b| blank(b) || **b == b'\r').count();
            let alone = text[..start].last() == Some(&b'\n') && text.get(end) == Some(&b'\n');
            spans.push(if alone { (start, end + 1, vec![]) } else { (from, to, vec![]) });
        }

        let n = spans.len();
        if n > 0 {
            self.take(self.doc.with_spans_replaced(spans))?;
        }
        Ok(n)
    }

    /// Adds what the rules of our own list for some tile sets, where the file has the type and doesn't name them. How many entries.
    ///
    /// # Errors
    ///
    /// The file can't be edited.
    pub fn complete(&mut self, db: &TileDatabase, ambush: &dyn Fn(&str) -> bool, sets: &[String]) -> Result<usize, String> {
        let mut out = self.clone();
        let mut n = 0;
        for (kind, _, _) in TYPES {
            if out.kind(kind).is_none() {
                continue;
            }
            for list in List::ALL {
                // (Its restrictions only where it is made on something.)
                if list != List::Infield && out.words(kind, List::Infield).is_empty()
                    || list == List::Deployment && out.list(kind, list).is_none()
                {
                    continue;
                }
                let there: HashSet<String> = out.words(kind, list).into_iter().collect();
                let named = |w: &Word| there.contains(&w.set) || w.text.rsplit_once('/').is_some_and(|t| there.contains(t.0));
                let ours = listed(db, ambush, kind, list).into_iter().filter(|w| sets.contains(&w.set) && !named(w));
                n += out.add(kind, list, &ours.map(|w| w.text).collect::<Vec<_>>())?;
            }
        }

        *self = out;
        Ok(n)
    }
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
