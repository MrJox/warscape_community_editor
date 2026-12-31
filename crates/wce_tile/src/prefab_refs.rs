//! Prefab references beyond filling them in (`project_files`): finding the groups that are exact copies of a prefab (so that they can be
//! made references), and a reference's **overrides**: the values its contents have that its prefab's do not.
//!
//! An override is an attribute of one of the contents' elements, found by its path (the element indices from the top of the contents, each
//! among its parent's elements) and checked by its element name. They are what the contents differ by from the prefab's, found when the
//! tile is saved (`overrides`), so any edit of a reference's contents is one; tile.wce keeps them in the reference, after its empty
//! `children`, and filling the reference in applies them (`apply`):
//!
//! ```text
//! <UserInstanceGroup wce_prefab="rocks" ...>
//!     <children/>
//!     <WceOverrides>
//!         <WceOverride path="1" element="BUILDING_INSTANCE" attr="scale" value="1.2"/>
//!     </WceOverrides>
//! </UserInstanceGroup>
//! ```
//!
//! Contents that differ by more than values (an element added, taken away or of another kind) are not a reference's: such a reference keeps
//! its own contents in the file. Matching a copy and the Inspector's marks leave out the height of what stands on the terrain (Landscape:
//! Above, and the points of such a polygon) and a drift of hundredths across: a copy on other ground is still the prefab's. What tile.wce
//! keeps ([`saved_overrides`]) is exact, those included: the game and TEd draw a landscape item at its file's height, not the terrain's, so
//! a reference filled in again has every byte its contents had (2026-11-15: a kit tile's fences and carts, saved as references, came back
//! at their prefab's heights, up to 4.8 m off the ground).

use std::collections::HashMap;

use wce_formats::xml_doc::{XmlDoc, decode_entities, encode_entities};

use crate::ted_scene::TedScene;

/// The element that holds a reference's overrides in tile.wce, and the one of each.
pub const OVERRIDES_ELEMENT: &str = "WceOverrides";
pub const OVERRIDE_ELEMENT: &str = "WceOverride";

/// One overridden value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Override {
    /// The element: its index among the contents' top elements, then among each parent's elements.
    pub path: Vec<usize>,
    pub element: String,
    pub attr: String,

    /// The value (decoded).
    pub value: String,
}

/// Whether each element stands on the terrain (Landscape: Above): its `surface_mode`, else its parent's (a polygon's point), not past a
/// group or a `children` element. Such an element's height is the terrain's under it, wherever the copy is: it is not compared
/// (`same_value`), and a prefab's is what a reference gets.
fn landscape_flags(doc: &XmlDoc) -> Vec<bool> {
    let els = doc.elements();
    let mut out = vec![false; els.len()];

    // Parents come before their children in the table.
    for (e, el) in els.iter().enumerate() {
        out[e] = match doc.get(e, "surface_mode") {
            Some(m) => m == "MSM_LANDSCAPE",
            None => el.parent.is_some_and(|p| out[p] && els[p].name != "children" && els[p].name != "UserInstanceGroup"),
        };
    }

    out
}

/// How far apart (in the file's units) two positions may be across (x and z) and be the same: TEd's copies of a prefab drift by
/// that much (up to about 7 hundredths for 90 % of the kit's drifted items).
pub const POSITION_TOLERANCE: f64 = 0.1;

/// A position's three numbers (`vector(x,y,z)` or `x,y,z`).
fn position_numbers(raw: &[u8]) -> Option<[f64; 3]> {
    let inner = raw.strip_prefix(b"vector(").and_then(|r| r.strip_suffix(b")")).unwrap_or(raw);
    let text = std::str::from_utf8(inner).ok()?;
    let mut it = text.split(',').map(|v| v.trim().parse::<f64>().ok());
    let v = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(v)
}

/// Whether two raw values of an attribute are the same. Positions are the same across (x, z) within `POSITION_TOLERANCE`; the height of
/// what stands on the terrain (`landscape`, the prefab's element) is not compared, any other's must be equal. A polygon's `area` is not
/// compared: it is the flat area of its points (x, z), so it follows their drift (and a reference gets the prefab's points and area).
fn same_value(attr: &str, landscape: bool, a: &[u8], b: &[u8]) -> bool {
    if a == b || attr == "area" {
        return true;
    }

    if attr != "position" {
        return false;
    }

    let (Some(p), Some(q)) = (position_numbers(a), position_numbers(b)) else { return false };
    (p[0] - q[0]).abs() <= POSITION_TOLERANCE && (p[2] - q[2]).abs() <= POSITION_TOLERANCE && (landscape || p[1] == q[1])
}

/// Reads a contents text (elements at the top, at any column) as one document under a root element.
fn wrapped(children: &[u8]) -> Result<XmlDoc, String> {
    let mut text = b"<wce_contents>\n".to_vec();
    text.extend_from_slice(children);
    text.extend_from_slice(b"\n</wce_contents>\n");
    XmlDoc::parse(text).map_err(|e| e.to_string())
}

/// An element's path below the wrapping root.
fn path_of(doc: &XmlDoc, mut e: usize) -> Vec<usize> {
    let els = doc.elements();
    let mut path = vec![];
    while let Some(p) = els[e].parent {
        path.push(els[p].children.iter().position(|&c| c == e).unwrap_or(0));
        e = p;
    }

    path.reverse();
    path
}

/// The element at a path below the wrapping root.
fn at_path(doc: &XmlDoc, path: &[usize]) -> Option<usize> {
    let mut e = *doc.roots().first()?;
    for &i in path {
        e = *doc.elements()[e].children.get(i)?;
    }

    Some(e)
}

/// What a reference's contents (`current`) differ by from its prefab's (`base`): the attributes with other values or not in the prefab's,
/// in document order.
///
/// # Errors
///
/// A text does not read, or they differ by more than values (says where).
pub fn overrides(current: &[u8], base: &[u8]) -> Result<Vec<Override>, String> {
    overrides_with(current, base, false)
}

/// [`overrides`] as tile.wce keeps them: every value whose text differs from the prefab's (the landscape heights and the drift across too),
/// so that filling the reference in gives its contents back byte for byte.
///
/// # Errors
///
/// As [`overrides`].
pub fn saved_overrides(current: &[u8], base: &[u8]) -> Result<Vec<Override>, String> {
    overrides_with(current, base, true)
}

fn overrides_with(current: &[u8], base: &[u8], exact: bool) -> Result<Vec<Override>, String> {
    let (cur, base) = (wrapped(current)?, wrapped(base)?);
    let (ce, be) = (cur.elements(), base.elements());
    let on_terrain = landscape_flags(&base);
    let mut out = vec![];
    let mut stack = vec![(*cur.roots().first().ok_or("no contents")?, *base.roots().first().ok_or("no contents")?)];
    while let Some((c, b)) = stack.pop() {
        if ce[c].name != be[b].name || ce[c].children.len() != be[b].children.len() {
            let path = path_of(&cur, c).iter().map(usize::to_string).collect::<Vec<_>>().join(".");
            return Err(format!(
                "the contents differ at {} ({} instead of {})",
                if path.is_empty() { "the top".to_owned() } else { path },
                ce[c].name,
                be[b].name
            ));
        }

        for (i, a) in ce[c].attrs.iter().enumerate() {
            let raw = cur.attr_raw(c, i);
            let same =
                |j: usize| if exact { base.attr_raw(b, j) == raw } else { same_value(&a.name, on_terrain[b], base.attr_raw(b, j), raw) };
            if base.find_attr(b, &a.name).is_none_or(|j| !same(j)) {
                out.push(Override {
                    path: path_of(&cur, c),
                    element: ce[c].name.clone(),
                    attr: a.name.clone(),
                    value: String::from_utf8_lossy(&decode_entities(raw)).into_owned(),
                });
            }
        }

        // In document order: the last child first on the stack.
        stack.extend(ce[c].children.iter().copied().zip(be[b].children.iter().copied()).rev());
    }

    Ok(out)
}

/// The contents with the overrides applied. Returns them and the overrides that do not fit (no element at the path, or another kind):
/// those are left out.
///
/// # Errors
///
/// The contents do not read.
pub fn apply(children: &[u8], ovs: &[Override]) -> Result<(Vec<u8>, Vec<Override>), String> {
    if ovs.is_empty() {
        return Ok((children.to_vec(), vec![]));
    }

    let mut doc = wrapped(children)?;
    let mut lost = vec![];
    for o in ovs {
        match at_path(&doc, &o.path).filter(|&e| doc.elements()[e].name == o.element) {
            Some(e) if !o.path.is_empty() => doc.set(e, &o.attr, &o.value),
            _ => lost.push(o.clone()),
        }
    }

    // The root's lines off again.
    let text = doc.save();
    let start = b"<wce_contents>\n".len();
    let end = text.len() - b"\n</wce_contents>\n".len();
    Ok((text[start..end].to_vec(), lost))
}

/// The `WceOverrides` element of some overrides (at column 0, `\n` line ends, four spaces a level).
pub fn overrides_text(ovs: &[Override]) -> Vec<u8> {
    let mut out = format!("<{OVERRIDES_ELEMENT}>\n").into_bytes();
    for o in ovs {
        let path = o.path.iter().map(usize::to_string).collect::<Vec<_>>().join(".");
        let value = encode_entities(o.value.as_bytes(), b'"');
        out.extend_from_slice(
            format!("    <{OVERRIDE_ELEMENT} path=\"{path}\" element=\"{}\" attr=\"{}\" value=\"", o.element, o.attr).as_bytes(),
        );
        out.extend_from_slice(&value);
        out.extend_from_slice(b"\"/>\n");
    }

    out.extend_from_slice(format!("</{OVERRIDES_ELEMENT}>").as_bytes());
    out
}

/// The overrides an element holds (a reference's `WceOverrides`), those that read.
pub fn read_overrides(doc: &XmlDoc, reference: usize) -> Vec<Override> {
    let els = doc.elements();
    let Some(&holder) = els[reference].children.iter().find(|&&c| els[c].name == OVERRIDES_ELEMENT) else { return vec![] };
    els[holder]
        .children
        .iter()
        .filter(|&&c| els[c].name == OVERRIDE_ELEMENT)
        .filter_map(|&c| {
            let path = doc.get(c, "path")?;
            let path = if path.is_empty() { vec![] } else { path.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<usize>>>()? };
            Some(Override { path, element: doc.get(c, "element")?, attr: doc.get(c, "attr")?, value: doc.get(c, "value")? })
        })
        .collect()
}

/// The attributes an item of a reference overrides, each with the prefab's value (`None`: the prefab's item has no such attribute).
pub type Differences = Vec<(String, Option<String>)>;

/// A prefab's contents read once, to compare a reference's items with (the Inspector's override marks).
#[derive(Debug)]
pub struct BaseContents {
    doc: XmlDoc,
    on_terrain: Vec<bool>,
}

impl BaseContents {
    /// # Errors
    ///
    /// The contents do not read.
    pub fn parse(children: &[u8]) -> Result<Self, String> {
        let doc = wrapped(children)?;
        let on_terrain = landscape_flags(&doc);
        Ok(Self { doc, on_terrain })
    }

    /// The attributes of an element of a reference's contents (`current`'s `elem`, at `path` in them) that differ from the prefab's element
    /// at that path, each with the prefab's value (`None`: the prefab's has no such attribute). `None` when the prefab has no element of that
    /// kind there.
    pub fn differences(&self, current: &XmlDoc, elem: usize, path: &[usize]) -> Option<Differences> {
        let b = at_path(&self.doc, path).filter(|_| !path.is_empty())?;
        let c = &current.elements()[elem];
        if self.doc.elements()[b].name != c.name {
            return None;
        }

        Some(
            c.attrs
                .iter()
                .enumerate()
                .filter_map(|(i, a)| {
                    let base = self.doc.find_attr(b, &a.name);
                    if base.is_some_and(|j| same_value(&a.name, self.on_terrain[b], self.doc.attr_raw(b, j), current.attr_raw(elem, i))) {
                        return None;
                    }

                    Some((a.name.clone(), base.map(|j| String::from_utf8_lossy(&decode_entities(self.doc.attr_raw(b, j))).into_owned())))
                })
                .collect(),
        )
    }
}

/// An element's path in a reference's contents: the element indices from the reference's `children` element down to it. `None` when it
/// is not below it.
pub fn path_in(doc: &XmlDoc, reference: usize, elem: usize) -> Option<Vec<usize>> {
    let els = doc.elements();
    let ch = *els[reference].children.iter().find(|&&c| els[c].name == "children")?;
    let mut path = vec![];
    let mut e = elem;
    while e != ch {
        let p = els[e].parent?;
        path.push(els[p].children.iter().position(|&c| c == e)?);
        e = p;
    }

    path.reverse();
    Some(path)
}

/// The element at a path in a reference's contents (`path_in` the other way).
pub fn element_at(doc: &XmlDoc, reference: usize, path: &[usize]) -> Option<usize> {
    let els = doc.elements();
    let mut e = *els[reference].children.iter().find(|&&c| els[c].name == "children")?;
    for &i in path {
        e = *els[e].children.get(i)?;
    }

    Some(e)
}

// ---- copies

/// The prefabs' contents by key (case aside), to compare the groups named after one with.
#[derive(Debug, Default)]
pub struct ContentIndex {
    by_key: HashMap<String, (String, BaseContents)>,
}

impl ContentIndex {
    /// From each prefab's key and contents (as a copy holds them: the references in them filled in). Empty contents are left out.
    pub fn new<'a>(prefabs: impl IntoIterator<Item = (&'a str, Vec<u8>)>) -> Self {
        let mut by_key = HashMap::new();
        for (key, contents) in prefabs {
            let Ok(base) = BaseContents::parse(&contents) else { continue };
            if base.doc.roots().first().is_none_or(|&r| base.doc.elements()[r].children.is_empty()) {
                continue;
            }

            by_key.entry(key.to_lowercase()).or_insert((key.to_owned(), base));
        }

        Self { by_key }
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }
}

impl BaseContents {
    /// Whether a group's contents (`current`'s `children` element) are the prefab's: the same elements, attributes and values, as
    /// `same_value` compares them.
    fn same_as(&self, current: &XmlDoc, children: usize) -> bool {
        let (ce, be) = (current.elements(), self.doc.elements());
        let Some(&root) = self.doc.roots().first() else { return false };
        let mut stack = vec![(children, root)];
        while let Some((c, b)) = stack.pop() {
            if ce[c].children.len() != be[b].children.len() {
                return false;
            }

            // The contents' tops (`children` and the root) have no attributes to compare.
            if c != children {
                if ce[c].name != be[b].name || ce[c].attrs.len() != be[b].attrs.len() {
                    return false;
                }

                let same = ce[c].attrs.iter().enumerate().all(|(i, a)| {
                    self.doc
                        .find_attr(b, &a.name)
                        .is_some_and(|j| same_value(&a.name, self.on_terrain[b], self.doc.attr_raw(b, j), current.attr_raw(c, i)))
                });
                if !same {
                    return false;
                }
            }

            stack.extend(ce[c].children.iter().copied().zip(be[b].children.iter().copied()));
        }

        true
    }
}

/// What turning a tile's groups into references found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recognised {
    /// The instance groups that are copies of a prefab, and its key (outermost ones only; not the references there are already).
    pub copies: Vec<(usize, String)>,

    /// Groups named after a prefab whose contents differ from it (left as they are).
    pub named_but_different: usize,
}

/// Whether an element is an instance group of a Three Kingdoms tile's object files, a prefab instance or what stands on a building slot:
/// the export writes such a one whole, into the file it is from.
pub fn of_tile_files(doc: &XmlDoc, e: usize) -> bool {
    use crate::project_files::{BMD_REF_ATTR, DISTRICT_REF_ATTR};
    doc.elements()[e].name == "UserInstanceGroup" && [BMD_REF_ATTR, DISTRICT_REF_ATTR].iter().any(|a| doc.find_attr(e, a).is_some())
}

/// The instance groups of a scene named after a prefab (its key, case aside) whose contents are that prefab's (`BaseContents::same_as`),
/// outermost first: a group inside one found, inside a reference or inside one of the tile's own files ([`of_tile_files`]) is part of it.
pub fn recognise(scene: &TedScene, index: &ContentIndex, named: &dyn Fn(&str) -> bool) -> Recognised {
    let mut out = Recognised::default();
    if index.is_empty() {
        return out;
    }

    let doc = scene.doc();
    let els = doc.elements();
    let is_ref = |e: usize| doc.get(e, crate::project_files::PREFAB_ATTR).is_some_and(|k| !k.is_empty());
    let mut taken: Vec<bool> = vec![false; els.len()];
    for (g, el) in els.iter().enumerate() {
        // Inside a reference or a copy found: part of it (the parent comes first in the table, so it is marked already).
        if el.parent.is_some_and(|p| taken[p]) || is_ref(g) || of_tile_files(doc, g) {
            taken[g] = true;
            continue;
        }

        if el.name != "UserInstanceGroup" {
            continue;
        }

        let Some(&ch) = el.children.iter().find(|&&c| els[c].name == "children") else { continue };
        if els[ch].children.is_empty() {
            continue;
        }

        let name = doc.get(g, "name").unwrap_or_default();
        match index.by_key.get(&name.to_lowercase()) {
            Some((key, base)) if base.same_as(doc, ch) => {
                out.copies.push((g, key.clone()));
                taken[g] = true;
            }

            _ if named(&name) => out.named_but_different += 1,
            _ => {}
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "<BUILDING_INSTANCE position=\"vector(1,0,0)\" key=\"rock\" scale=\"1\"/>\n<UserInstanceGroup name=\"in\">\n    <children>\n        <BUILDING_INSTANCE position=\"vector(2,0,0)\" key=\"rock\"/>\n    </children>\n</UserInstanceGroup>\n";

    #[test]
    fn overrides_are_the_values_that_differ_and_apply_back() {
        let current = BASE.replace("scale=\"1\"", "scale=\"1.5\"").replace("vector(2,0,0)", "vector(2,0,3)");
        let ovs = overrides(current.as_bytes(), BASE.as_bytes()).unwrap();
        assert_eq!(
            ovs,
            vec![
                Override { path: vec![0], element: "BUILDING_INSTANCE".into(), attr: "scale".into(), value: "1.5".into() },
                Override {
                    path: vec![1, 0, 0],
                    element: "BUILDING_INSTANCE".into(),
                    attr: "position".into(),
                    value: "vector(2,0,3)".into()
                },
            ]
        );

        let (back, lost) = apply(BASE.as_bytes(), &ovs).unwrap();
        assert!(lost.is_empty());
        assert_eq!(String::from_utf8(back).unwrap(), current);

        // Through the file's text.
        let text = overrides_text(&ovs);
        let doc = XmlDoc::parse([b"<g>".as_slice(), &text, b"</g>"].concat()).unwrap();
        assert_eq!(read_overrides(&doc, 0), ovs);

        // An element added is not an override; one that no longer fits is left out.
        assert!(overrides(format!("{BASE}<VFXInstance/>\n").as_bytes(), BASE.as_bytes()).is_err());
        let stale = Override { path: vec![1], element: "BUILDING_INSTANCE".into(), attr: "scale".into(), value: "2".into() };
        let (same, lost) = apply(BASE.as_bytes(), std::slice::from_ref(&stale)).unwrap();
        assert_eq!((same, lost), (BASE.as_bytes().to_vec(), vec![stale]));
    }

    #[test]
    fn the_height_of_what_stands_on_the_terrain_is_not_compared() {
        let base = "<BUILDING_INSTANCE position=\"vector(1,0.5,2)\" surface_mode=\"MSM_LANDSCAPE\"/>\n<BUILDING_INSTANCE position=\"vector(3,0.5,4)\" surface_mode=\"MSM_FREEFORM\"/>\n<VegetationExclusionPolygonInstance surface_mode=\"MSM_LANDSCAPE\" area=\"12\">\n    <point position=\"5,1,6\"/>\n</VegetationExclusionPolygonInstance>\n";
        let copy = base.replace("vector(1,0.5,2)", "vector(1,7,2)").replace("5,1,6", "5,-3,6");
        assert_eq!(overrides(copy.as_bytes(), base.as_bytes()).unwrap(), vec![], "landscape heights are the terrain's");

        let moved = copy.replace("vector(1,7,2)", "vector(1.5,7,2)").replace("vector(3,0.5,4)", "vector(3,0.6,4)");
        assert_eq!(
            overrides(moved.as_bytes(), base.as_bytes()).unwrap().iter().map(|o| o.path.clone()).collect::<Vec<_>>(),
            vec![vec![0], vec![1]],
            "x/z, and a freeform height, count"
        );

        let drift = copy.replace("vector(3,0.5,4)", "vector(3.02,0.5,3.97)").replace("area=\"12\"", "area=\"12.0001\"");
        assert!(drift.contains("12.0001"));
        assert_eq!(
            overrides(drift.as_bytes(), base.as_bytes()).unwrap(),
            vec![],
            "a drift of hundredths across (and the area it changes) is no override"
        );

        // What tile.wce keeps is exact: the copy comes back byte for byte, its landscape heights and drift included.
        for text in [&copy, &moved, &drift] {
            let saved = saved_overrides(text.as_bytes(), base.as_bytes()).unwrap();
            let (back, lost) = apply(base.as_bytes(), &saved).unwrap();
            assert_eq!((String::from_utf8(back).unwrap(), lost), (text.clone(), vec![]), "saved overrides give the copy back");
        }

        assert_eq!(
            saved_overrides(copy.as_bytes(), base.as_bytes())
                .unwrap()
                .iter()
                .map(|o| (o.path.clone(), o.value.clone()))
                .collect::<Vec<_>>(),
            vec![(vec![0], "vector(1,7,2)".to_owned()), (vec![2, 0], "5,-3,6".to_owned())],
            "the landscape heights are kept"
        );

        let index = ContentIndex::new([("p", base.as_bytes().to_vec())]);
        let tile = format!(
            "<project><SCENE_GRAPH><children>\n<UserInstanceGroup name=\"p\">\n<children>\n{copy}</children>\n</UserInstanceGroup>\n</children></SCENE_GRAPH></project>\n"
        );
        let scene = TedScene::parse_any(tile.into_bytes()).unwrap();
        assert_eq!(recognise(&scene, &index, &|_| true).copies.len(), 1);
    }

    #[test]
    fn exact_copies_are_found_outermost_first() {
        let index = ContentIndex::new([
            ("rocks", BASE.as_bytes().to_vec()),
            ("inner", b"<BUILDING_INSTANCE position=\"vector(2,0,0)\" key=\"rock\"/>\n".to_vec()),
        ]);
        let indented = BASE.lines().map(|l| format!("                {l}\n")).collect::<String>();
        let text = |mark: &str| {
            format!(
                "<project><SCENE_GRAPH><children>\n<UserInstanceGroup name=\"ROCKS\"{mark} position=\"vector(9,9,9)\">\n<children>\n{indented}</children>\n</UserInstanceGroup>\n<UserInstanceGroup name=\"other\" position=\"vector(9,9,9)\">\n<children>\n{indented}</children>\n</UserInstanceGroup>\n<UserInstanceGroup name=\"rocks\">\n<children>\n<BUILDING_INSTANCE position=\"vector(5,0,0)\" key=\"rock\"/>\n</children>\n</UserInstanceGroup>\n</children></SCENE_GRAPH></project>\n"
            )
        };
        let scene = TedScene::parse_any(text("").into_bytes()).unwrap();
        let found = recognise(&scene, &index, &|n| n == "rocks");
        assert_eq!(
            found.copies.len(),
            1,
            "the inner group is part of the copy, and the same contents under another name are not one: {found:?}"
        );
        assert_eq!(found.copies[0].1, "rocks");
        assert_eq!(scene.name(found.copies[0].0), "ROCKS");
        assert_eq!(found.named_but_different, 1);

        let theirs = text(" wce_bmd_ref=\"I4\"");
        let found = recognise(&TedScene::parse_any(theirs.into_bytes()).unwrap(), &index, &|n| n == "rocks");
        assert_eq!((found.copies.len(), found.named_but_different), (0, 1), "a prefab instance of the tile's own files stays one");
    }
}
