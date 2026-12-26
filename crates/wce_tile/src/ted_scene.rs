//! The tile.ted scene graph on top of the lossless `XmlDoc`.
//!
//! The file is the source of truth of a TDD tile: layers (LayerInstance, UserInstanceGroup, INSTANCE_GROUP) holding instances
//! (BUILDING_INSTANCE, VEGETATION_INSTANCE, ProjectedDecalInstance, VFXInstance, POINT_LIGHT_INSTANCE, polygons, AI hints, siege AI,
//! deployment, capture locations, rivers ...). Every instance carries the base attributes flags, lf_offset, name, position, orientation,
//! surface_mode; the rest is type specific (docs/formats/tile_ted.md).
//!
//! Edits are attribute edits on the XmlDoc, so everything outside the edited values stays byte-identical, and an edit that does not change a
//! value (as float32) leaves the text alone. Numbers are written the way TEd writes them ([`format_ted_number`]): "%.6f" rounded half away from
//! zero, trailing zeros removed.
//!
//! Errors are messages, like the C++ code's exceptions.

use std::collections::BTreeMap;
use std::sync::Arc;

use wce_formats::c_num::{printf_f_msvc, printf_g, strtod_prefix, trim_fraction};
use wce_formats::xml_doc::{XmlDoc, XmlSplice, encode_entities};
use wce_foundation::math::Double3;

pub type Result<T> = std::result::Result<T, String>;

/// How TEd writes a number: float32, `%.6f` rounded half away from zero, trailing zeros removed (1.000000 -> "1", -0.000000 -> "-0",
/// 12.5 -> "12.5").
pub fn format_ted_number(v: f64) -> String {
    let d = f64::from(v as f32);

    // Not a number TEd writes; the C++ code read past the end of its text for these.
    if !d.is_finite() {
        return printf_g(d);
    }

    trim_fraction(&printf_f_msvc(d, 6)).to_owned()
}

/// A number at full precision, as tile.wce keeps it (the shortest text that reads back as the same f64); TEd's precision is applied when a
/// tile is converted for it (`project_files::to_ted`).
pub fn format_number(v: f64) -> String {
    if !v.is_finite() {
        return printf_g(v);
    }

    if v == 0.0 {
        return "0".to_owned();
    }

    format!("{v}")
}

/// `%g` (6 significant digits) of the value as float32, used for `<point position="x,y,z">`.
pub fn format_general(v: f64) -> String {
    printf_g(f64::from(v as f32))
}

/// "vector(1,2,3)" / "euler(..)", or "x,y,z" with an empty prefix.
pub fn parse_vec3(text: &str, prefix: &str) -> Option<Double3> {
    let mut t = text;
    if !prefix.is_empty() {
        if !t.starts_with(prefix) || t.len() < prefix.len() + 2 || t.as_bytes()[prefix.len()] != b'(' || !t.ends_with(')') {
            return None;
        }

        t = &t[prefix.len() + 1..t.len() - 1];
    }

    let mut v = [0.0; 3];
    for (i, value) in v.iter_mut().enumerate() {
        let (number, used) = strtod_prefix(t)?;
        *value = number;
        t = &t[used..];
        if i < 2 {
            t = t.strip_prefix(',')?;
        }
    }

    Some(v.into())
}

/// The first byte of the line that holds `pos` (start of its indentation).
pub(crate) fn line_start(t: &[u8], mut pos: usize) -> usize {
    while pos > 0 && t[pos - 1] != b'\n' {
        pos -= 1;
    }

    pos
}

/// Just after the newline that ends the line containing `pos`.
pub(crate) fn line_end(t: &[u8], pos: usize) -> usize {
    t[pos..].iter().position(|&c| c == b'\n').map_or(t.len(), |e| pos + e + 1)
}

pub(crate) fn indent_of(t: &[u8], pos: usize) -> Vec<u8> {
    let a = line_start(t, pos);
    let b = a + t[a..].iter().take_while(|&&c| c == b' ' || c == b'\t').count();
    t[a..b].to_vec()
}

/// The last occurrence of `pat` that starts at or before `pos`.
fn rfind_at(t: &[u8], pat: &[u8], pos: usize) -> Option<usize> {
    let last = pos.min(t.len().checked_sub(pat.len())?);
    (0..=last).rev().find(|&i| &t[i..i + pat.len()] == pat)
}

fn find(t: &[u8], pat: &[u8]) -> bool {
    t.windows(pat.len()).any(|w| w == pat)
}

/// Re-indents the lines of a cut piece from `old` to `new` indentation.
pub(crate) fn reindent(piece: &[u8], old: &[u8], new: &[u8], out: &mut Vec<u8>) {
    for line in piece.split_inclusive(|&c| c == b'\n') {
        if line.starts_with(old) {
            out.extend_from_slice(new);
            out.extend_from_slice(&line[old.len()..]);
        } else {
            out.extend_from_slice(line);
        }
    }
}

/// The text with `\r\n` line ends made `\n`.
fn lf(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for (i, &c) in text.iter().enumerate() {
        if c != b'\r' || text.get(i + 1) != Some(&b'\n') {
            out.push(c);
        }
    }

    out
}

/// `\n` line ends made `newline`.
fn with_newline(text: &[u8], newline: &[u8]) -> Vec<u8> {
    if newline == b"\n" {
        return text.to_vec();
    }

    let mut out = Vec::with_capacity(text.len() + text.len() / 40);
    for &c in text {
        if c == b'\n' {
            out.extend_from_slice(newline);
        } else {
            out.push(c);
        }
    }

    out
}

fn xml_error(error: wce_formats::xml_doc::XmlError) -> String {
    error.to_string()
}

/// A whole-document snapshot for undo of structural edits.
pub type Snapshot = Arc<XmlDoc>;

#[derive(Clone, Debug)]
pub struct TedScene {
    doc: XmlDoc,

    /// The variations shown of a combined scene (`crate::variations`; docs/plans/tile_variations.md, Revision 1), in the project's
    /// order: an element is there when it belongs to one of them, and reads as its display variation has it (the first of them it
    /// belongs to: its own values first, the transforms skip what it goes through); an edit of a value variations have of their own
    /// changes each.
    shown: Option<Vec<String>>,
}

impl TedScene {
    /// Keeps the bytes as the document's origin.
    ///
    /// # Errors
    ///
    /// Not XML, or not a tile.ted project.
    pub fn parse(bytes: Vec<u8>) -> Result<Self> {
        let doc = XmlDoc::parse(bytes).map_err(xml_error)?;
        if doc.roots().first().is_none_or(|&r| doc.elements()[r].name != "project") {
            return Err("not a tile.ted project".to_owned());
        }

        Ok(Self { doc, shown: None })
    }

    /// Another file of TEd's elements (a prefab's `INSTANCE_SELECTION`), read the same way.
    ///
    /// # Errors
    ///
    /// Not XML.
    pub fn parse_any(bytes: Vec<u8>) -> Result<Self> {
        Ok(Self { doc: XmlDoc::parse(bytes).map_err(xml_error)?, shown: None })
    }

    pub fn save(&self) -> Vec<u8> {
        self.doc.save()
    }

    pub fn doc(&self) -> &XmlDoc {
        &self.doc
    }

    /// Takes away an attribute an edit added to an element (`XmlDoc::remove_attr`): its text as before the edit, also when a structural
    /// edit since has made the addition part of the text. For an undo that knows the element had no such attribute. False when it has none.
    pub fn remove_added_attr(&mut self, elem: usize, name: &str) -> bool {
        self.doc.remove_attr(elem, name)
    }

    /// The document, for the edits of other modules of the crate (`crate::variations::edit`).
    pub(crate) fn doc_mut(&mut self) -> &mut XmlDoc {
        &mut self.doc
    }

    /// Shows variations of a combined scene (`None`: the scene as it is), in the project's order. See [`Self::get`].
    pub fn set_shown(&mut self, shown: Option<Vec<String>>) {
        self.shown = shown;
    }

    /// The variations shown, of a combined scene.
    pub fn shown(&self) -> Option<&[String]> {
        self.shown.as_deref()
    }

    /// Shows one variation of a combined scene alone (`None`: the scene as it is): it reads and places as its own file.
    pub fn set_variation(&mut self, variation: Option<String>) {
        self.shown = variation.map(|v| vec![v]);
    }

    /// The variation of the whole tile, of a combined scene: the first shown.
    pub fn variation(&self) -> Option<&str> {
        self.shown.as_ref().and_then(|s| s.first()).map(String::as_str)
    }

    /// The variation an element reads as: the first shown it belongs to (`crate::variations::display_variation`); none without a
    /// lens, or when it belongs to none shown.
    pub fn display_variation(&self, elem: usize) -> Option<&str> {
        crate::variations::display_variation(&self.doc, elem, self.shown.as_deref()?)
    }

    /// An attribute's value as the element's display variation has it: its own (`WceVariationStart`, `WceVariationValues`), else the
    /// element's.
    pub fn get(&self, elem: usize, name: &str) -> Option<String> {
        if let Some(v) = self.display_variation(elem)
            && let Some(own) = crate::variations::own_value(&self.doc, elem, v, name)
        {
            return Some(own);
        }

        self.doc.get(elem, name)
    }

    /// Whether `elem` is there (always, without a lens): it belongs to a shown variation, and it is not bookkeeping. Folders and groups
    /// gone through count as there; see [`Self::goes_through`].
    pub fn in_variation(&self, elem: usize) -> bool {
        if self.shown.is_none() {
            return true;
        }

        let name = self.type_of(elem);
        name != crate::variations::START && name != crate::variations::VALUES && self.display_variation(elem).is_some()
    }

    /// Whether `elem`'s display variation goes through it (`crate::variations::goes_through`): no transform of its own.
    pub fn goes_through(&self, elem: usize) -> bool {
        self.display_variation(elem).is_some_and(|v| crate::variations::goes_through(&self.doc, elem, v))
    }

    /// `<project version="17">`.
    pub fn project_version(&self) -> i32 {
        self.doc.get(self.doc.roots()[0], "version").and_then(|v| wce_formats::c_num::strtol(&v)).map_or(0, |v| v as i32)
    }

    /// The SCENE_GRAPH element, if the tile has one.
    pub fn scene_graph(&self) -> Option<usize> {
        let els = self.doc.elements();
        els[self.doc.roots()[0]]
            .children
            .iter()
            .filter(|&&c| els[c].name == "scene")
            .flat_map(|&c| els[c].children.iter().copied())
            .find(|&g| els[g].name == "SCENE_GRAPH")
    }

    /// Instances below `elem` without the `children` wrappers: direct instance children.
    pub fn children(&self, elem: usize) -> Vec<usize> {
        let els = self.doc.elements();
        els[elem].children.iter().filter(|&&c| els[c].name == "children").flat_map(|&c| els[c].children.iter().copied()).collect()
    }

    pub fn type_of(&self, elem: usize) -> &str {
        &self.doc.elements()[elem].name
    }

    /// LayerInstance, UserInstanceGroup, INSTANCE_GROUP, SCENE_GRAPH.
    pub fn is_layer(&self, elem: usize) -> bool {
        matches!(self.type_of(elem), "LayerInstance" | "UserInstanceGroup" | "INSTANCE_GROUP" | "SCENE_GRAPH")
    }

    pub fn name(&self, elem: usize) -> String {
        self.doc.get(elem, "name").unwrap_or_default()
    }

    pub fn position(&self, elem: usize) -> Option<Double3> {
        parse_vec3(&self.get(elem, "position")?, "vector")
    }

    /// orientation="euler(x,y,z)" (radians).
    pub fn euler(&self, elem: usize) -> Option<Double3> {
        parse_vec3(&self.get(elem, "orientation")?, "euler")
    }

    /// scale="vector(..)" or a plain number (uniform).
    pub fn scale(&self, elem: usize) -> Option<Double3> {
        let v = self.get(elem, "scale")?;
        parse_vec3(&v, "vector").or_else(|| strtod_prefix(&v).map(|(d, _)| Double3::new(d, d, d)))
    }

    fn flags(&self, elem: usize) -> String {
        self.get(elem, "flags").unwrap_or_default()
    }

    /// OIF_VISIBLE in flags.
    pub fn visible(&self, elem: usize) -> bool {
        self.flags(elem).contains("OIF_VISIBLE")
    }

    /// OIF_ACTIVE in flags.
    pub fn active(&self, elem: usize) -> bool {
        self.flags(elem).contains("OIF_ACTIVE")
    }

    /// A value equal (as float32) to the current one is a no-op.
    pub fn set_position(&mut self, elem: usize, v: Double3) {
        self.set_vector(elem, "position", "vector", v);
    }

    pub fn set_euler(&mut self, elem: usize, v: Double3) {
        self.set_vector(elem, "orientation", "euler", v);
    }

    /// # Errors
    ///
    /// The element has no position.
    pub fn translate(&mut self, elem: usize, delta: Double3) -> Result<()> {
        let p = self.position(elem).ok_or("element has no position")?;
        self.set_position(elem, p + delta);
        Ok(())
    }

    /// Sets an attribute. Where variations have values of their own for it (`crate::variations::overrides`), the edit is the viewed
    /// variation's (its own value, else the element's) and changes the others with it: a `position` moves by the same amount in each
    /// (each keeps its height on its own terrain; a component equal to the viewed one's takes the new one exactly), any other value
    /// changes where it was the viewed one's (a view state that differs stays). Setting the old value back undoes it.
    pub fn set_attr(&mut self, elem: usize, name: &str, value: &str) {
        let over = crate::variations::overrides(&self.doc, elem)
            .into_iter()
            .filter(|&o| self.doc.find_attr(o, name).is_some())
            .collect::<Vec<_>>();
        if over.is_empty() {
            self.doc.set(elem, name, value);
            return;
        }

        // The display variation's own value, or the element's.
        let viewed = self
            .display_variation(elem)
            .and_then(|v| {
                over.iter().copied().find(|&o| {
                    self.doc
                        .get(o, crate::variations::VARIATIONS_ATTR)
                        .is_some_and(|l| crate::variations::parse_list(&l).iter().any(|x| x == v))
                })
            })
            .unwrap_or(elem);
        let old = self.doc.get(viewed, name);
        let vector = |e: usize| self.doc.get(e, name).and_then(|t| parse_vec3(&t, "vector"));
        let moved = (name == "position").then(|| Some((vector(viewed)?, parse_vec3(value, "vector")?))).flatten();
        let values = std::iter::once(elem)
            .chain(over)
            .filter_map(|e| {
                if e == viewed {
                    return Some((e, value.to_owned()));
                }

                if let Some(((o, n), p)) = moved.zip(vector(e)) {
                    let q = Double3::new(
                        if p.x == o.x { n.x } else { p.x + (n.x - o.x) },
                        if p.y == o.y { n.y } else { p.y + (n.y - o.y) },
                        if p.z == o.z { n.z } else { p.z + (n.z - o.z) },
                    );
                    return Some((e, format!("vector({},{},{})", format_number(q.x), format_number(q.y), format_number(q.z))));
                }

                (self.doc.get(e, name) == old).then(|| (e, value.to_owned()))
            })
            .collect::<Vec<_>>();
        for (e, v) in values {
            self.doc.set(e, name, &v);
        }
    }

    pub fn modified(&self) -> bool {
        self.doc.modified()
    }

    /// The text as it was read (`XmlDoc::origin_shared`).
    pub fn origin_shared(&self) -> Arc<Vec<u8>> {
        self.doc.origin_shared()
    }

    pub fn revert_all(&mut self) {
        self.doc.revert_all();
    }

    fn set_vector(&mut self, elem: usize, attr: &str, prefix: &str, v: Double3) {
        if let Some(old) = self.get(elem, attr).and_then(|cur| parse_vec3(&cur, prefix))
            && (0..3).all(|i| old[i] == v[i])
        {
            return;
        }

        let text = format!("{prefix}({},{},{})", format_number(v.x), format_number(v.y), format_number(v.z));
        self.set_attr(elem, attr, &text);
    }

    /// Sets or clears a flag. TEd writes the flags as " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE" (a leading space, always in that order; " " when
    /// none is set; checked by toggling the eye and the cursor of a layer in TEd and diffing the saved .ted, docs/formats/tile_ted.md), so a flag
    /// toggled here changes the same bytes TEd changes.
    pub fn set_flag(&mut self, elem: usize, flag: &str, on: bool) {
        let f = self.flags(elem);
        let mut tokens = f.split('|').map(|t| t.trim_matches(' ')).filter(|t| !t.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        let at = tokens.iter().position(|t| t == flag);
        if at.is_some() == on {
            return;
        }

        match at {
            Some(i) => {
                tokens.remove(i);
            }

            None => tokens.push(flag.to_owned()),
        }

        let rank = |x: &String| ["OIF_VISIBLE", "OIF_ACTIVE", "OIF_DRAGGABLE"].iter().position(|o| o == x).unwrap_or(3);
        tokens.sort_by_key(rank);
        self.set_attr(elem, "flags", &format!(" {}", tokens.join("|")));
    }

    /// Structural edits are done in place on the XmlDoc (no re-parse of the file) and recorded as text splices. A caller that wants an undo
    /// record brackets them:
    ///
    /// ```text
    /// let mark = scene.begin_edit();   // bakes pending attribute edits (they belong to earlier commands)
    /// ... structural edits and attribute edits ...
    /// let record = scene.end_edit(mark);   // bakes the attribute edits of this command too
    /// ```
    ///
    /// and undoes / redoes the record with `unapply` / `apply`. The text a record refers to is the text after the commands before it, which is
    /// what the undo stack guarantees (last in, first out).
    ///
    /// # Errors
    ///
    /// The pending edits can't be baked.
    pub fn begin_edit(&mut self) -> Result<usize> {
        self.doc.bake_pending().map_err(xml_error)?;
        Ok(self.doc.journal_mark())
    }

    /// # Errors
    ///
    /// The pending edits can't be baked.
    pub fn end_edit(&mut self, mark: usize) -> Result<Vec<XmlSplice>> {
        self.doc.bake_pending().map_err(xml_error)?;
        let record = self.doc.journal_since(mark);
        self.doc.journal_forget(mark);
        Ok(record)
    }

    /// # Errors
    ///
    /// The record does not fit the text.
    pub fn apply(&mut self, record: &[XmlSplice]) -> Result<()> {
        record.iter().try_for_each(|s| self.doc.apply_splice(s)).map_err(xml_error)
    }

    /// # Errors
    ///
    /// The record does not fit the text.
    pub fn unapply(&mut self, record: &[XmlSplice]) -> Result<()> {
        record.iter().rev().try_for_each(|s| self.doc.unapply_splice(s)).map_err(xml_error)
    }

    /// A copy placed right after `elem`; returns the copy's index. Element indices after the edit point shift: re-resolve any stored index.
    ///
    /// # Errors
    ///
    /// The element can't be copied.
    pub fn duplicate(&mut self, elem: usize) -> Result<usize> {
        self.doc.duplicate_element_inplace(elem).map_err(xml_error)
    }

    /// Removes the element with its values per variation (the `WceVariationValues` lines before it).
    ///
    /// # Errors
    ///
    /// The element can't be removed.
    pub fn remove(&mut self, elem: usize) -> Result<()> {
        let values = crate::variations::values_before(&self.doc, elem);
        self.doc.remove_element_inplace(elem).map_err(xml_error)?;
        // Nearest first: each is before the ones still to go, so their indices stay.
        for v in values {
            self.doc.remove_element_inplace(v).map_err(xml_error)?;
        }

        Ok(())
    }

    /// `remove` of many elements (none inside another) at once: one splice of the text, one patch of the element table.
    ///
    /// # Errors
    ///
    /// The elements can't be removed.
    pub fn remove_all(&mut self, elems: &[usize]) -> Result<()> {
        let mut all = elems.to_vec();
        for &e in elems {
            all.extend(crate::variations::values_before(&self.doc, e));
        }

        self.doc.remove_elements_inplace(&all).map_err(xml_error)
    }

    /// The first line of `elem`'s block: its first `WceVariationValues`, or itself. A move takes the block whole, and puts what it
    /// moves in front of it.
    pub fn lead(&self, elem: usize) -> usize {
        crate::variations::values_before(&self.doc, elem).last().copied().unwrap_or(elem)
    }

    pub fn snapshot(&self) -> Snapshot {
        Arc::new(self.doc.clone())
    }

    pub fn restore(&mut self, s: &Snapshot) {
        self.doc = (**s).clone();
    }

    pub fn is_descendant(&self, elem: usize, ancestor: usize) -> bool {
        let els = self.doc.elements();
        let mut p = els[elem].parent;
        while let Some(q) = p {
            if q == ancestor {
                return true;
            }

            p = els[q].parent;
        }

        false
    }

    /// A tile.ted without SCENE_GRAPH (e.g. custom_monte_rosa/aa) has no layer to work on; layer operations on it must fail cleanly.
    fn require_element(&self, elem: Option<usize>, what: &str) -> Result<usize> {
        elem.filter(|&e| e < self.doc.elements().len()).ok_or_else(|| format!("no such {what} (the tile has no SCENE_GRAPH?)"))
    }

    fn children_wrapper(&self, layer: usize) -> Option<usize> {
        let els = self.doc.elements();
        els[layer].children.iter().copied().rev().find(|&c| els[c].name == "children")
    }

    pub(crate) fn newline(&self) -> &'static [u8] {
        if find(self.doc.original_text(), b"\r\n") { b"\r\n" } else { b"\n" }
    }

    /// Where a new child of `layer` goes: the start of the line that holds its `</children>`, with the children's indentation. A container
    /// written empty (`<SCENE_GRAPH .../>`: an empty kit tile's root) is opened first, with an empty `<children>`. Pending edits baked.
    fn append_point(&mut self, layer: usize, missing: &str) -> Result<(usize, Vec<u8>)> {
        self.open_empty_container(layer)?;
        let wrapper = self.children_wrapper(layer).ok_or(missing)?;
        let t = self.doc.original_text();
        let close = rfind_at(t, b"</children>", self.doc.elements()[wrapper].end_off).ok_or(missing)?;
        let mut ind = indent_of(t, close);
        ind.extend_from_slice(b"    ");
        Ok((line_start(t, close), ind))
    }

    /// Opens a container written as an empty element (`<LayerInstance .../>`) into one with an empty `<children>`, on lines of their own.
    fn open_empty_container(&mut self, elem: usize) -> Result<()> {
        const CONTAINERS: [&str; 3] = ["SCENE_GRAPH", "LayerInstance", "UserInstanceGroup"];
        let e = &self.doc.elements()[elem];
        if self.children_wrapper(elem).is_some() || !CONTAINERS.contains(&e.name.as_str()) || !e.children.is_empty() {
            return Ok(());
        }

        let (name, end) = (e.name.clone(), e.end_off);
        let t = self.doc.original_text();
        if end < 2 || &t[end - 2..end] != b"/>" {
            return Ok(());
        }

        let ind = indent_of(t, e.start_off);
        let nl = self.newline();
        let mut body = b">".to_vec();
        for part in [&b"    <children>"[..], b"    </children>"] {
            body.extend_from_slice(nl);
            body.extend_from_slice(&ind);
            body.extend_from_slice(part);
        }

        body.extend_from_slice(nl);
        body.extend_from_slice(&ind);
        body.extend_from_slice(format!("</{name}>").as_bytes());
        self.doc.splice(end - 2, 2, &body).map_err(xml_error)?;
        Ok(())
    }

    fn last_child(&self, layer: usize) -> usize {
        let w = self.children_wrapper(layer).expect("the layer has its children element");
        *self.doc.elements()[w].children.last().expect("the inserted element")
    }

    /// An empty LayerInstance appended to the parent's children; returns its index. Text splices on the document: element indices change.
    ///
    /// # Errors
    ///
    /// No such layer, or it has no children element.
    pub fn add_layer(&mut self, parent_layer: Option<usize>, name: &str) -> Result<usize> {
        let mut open = b"<LayerInstance flags=\" OIF_VISIBLE|OIF_ACTIVE\" export_type=\"LayerExportType_Normal\" lf_offset=\"0\" position=\"vector(0,0,0)\" name=\"".to_vec();
        open.extend(encode_entities(name.as_bytes(), b'"'));
        open.extend_from_slice(b"\" surface_mode=\"MSM_FREEFORM\" orientation=\"euler(0,0,0)\">");
        self.add_container(parent_layer, &open, b"</LayerInstance>")
    }

    /// An empty UserInstanceGroup (TEd's instance group) at a local position, appended to the layer's children; returns its index. Text
    /// splices on the document: element indices change.
    ///
    /// # Errors
    ///
    /// No such layer, or it has no children element.
    pub fn add_group(&mut self, parent_layer: Option<usize>, name: &str, position: Double3) -> Result<usize> {
        let mut open = b"<UserInstanceGroup flags=\" OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE\" lf_offset=\"0\" low_frequency_change_effect=\"GRM_AS_SINGLE\" position=\"".to_vec();
        open.extend_from_slice(
            format!("vector({},{},{})", format_number(position.x), format_number(position.y), format_number(position.z)).as_bytes(),
        );
        open.extend_from_slice(b"\" name=\"");
        open.extend(encode_entities(name.as_bytes(), b'"'));
        open.extend_from_slice(b"\" surface_mode=\"MSM_FREEFORM\" orientation=\"euler(0,0,0)\">");
        self.add_container(parent_layer, &open, b"</UserInstanceGroup>")
    }

    /// An element's lines with every pending edit, at column 0 and with `\n` line ends: the text a prefab file holds, or that
    /// [`Self::insert_element_text`] puts somewhere else.
    pub fn element_text(&self, elem: usize) -> Vec<u8> {
        let t = self.doc.original_text();
        let e = &self.doc.elements()[elem];
        let (a, b) = (line_start(t, e.start_off), line_end(t, e.end_off.saturating_sub(1)));
        let ind = indent_of(t, e.start_off);
        let mut out = vec![];
        reindent(&lf(&self.doc.text_of_range(a, b)), &ind, b"", &mut out);
        out
    }

    /// The lines of the elements inside a container's `<children>` (with every pending edit), at column 0 and with `\n` line ends; empty when
    /// it has none.
    pub fn children_text(&self, elem: usize) -> Vec<u8> {
        let Some(w) = self.children_wrapper(elem) else { return vec![] };
        let els = self.doc.elements();
        let (Some(&first), Some(&last)) = (els[w].children.first(), els[w].children.last()) else { return vec![] };
        let t = self.doc.original_text();
        let (a, b) = (line_start(t, els[first].start_off), line_end(t, els[last].end_off.saturating_sub(1)));
        let ind = indent_of(t, els[first].start_off);
        let mut out = vec![];
        reindent(&lf(&self.doc.text_of_range(a, b)), &ind, b"", &mut out);
        out
    }

    /// Replaces what is inside a container's `<children>` with `text` (lines at column 0, as [`Self::children_text`] gives them), indented
    /// under it and with the document's line ends. Text splices on the document: element indices change.
    ///
    /// # Errors
    ///
    /// No such element, or it has no `<children>` element.
    pub fn set_children_text(&mut self, elem: usize, text: &[u8]) -> Result<()> {
        let elem = self.require_element(Some(elem), "element")?;
        self.doc.bake_pending().map_err(xml_error)?;
        let w = self.children_wrapper(elem).ok_or("the element has no children element")?;
        let t = self.doc.original_text();
        let open_end = line_end(t, self.doc.elements()[w].start_off);
        let close = rfind_at(t, b"</children>", self.doc.elements()[w].end_off).ok_or("the element has no children element")?;
        let close_start = line_start(t, close);
        if close_start < open_end {
            return Err("the children element is on one line".to_owned());
        }

        let mut ind = indent_of(t, close);
        ind.extend_from_slice(b"    ");
        let mut body = vec![];
        reindent(text, b"", &ind, &mut body);
        let body = with_newline(&body, self.newline());
        self.doc.splice(open_end, close_start - open_end, &body).map_err(xml_error)?;
        Ok(())
    }

    /// Appends an element given as text (lines at column 0, as [`Self::element_text`] gives them) to a layer's children; returns its index.
    /// Text splices on the document: element indices change.
    ///
    /// # Errors
    ///
    /// No such layer, it has no children element, or the text is not one element.
    pub fn insert_element_text(&mut self, layer: usize, text: &[u8]) -> Result<usize> {
        let layer = self.require_element(Some(layer), "layer")?;
        self.doc.bake_pending().map_err(xml_error)?;
        let (at, ind) = self.append_point(layer, "layer has no children element")?;
        let before = self.doc.elements()[self.children_wrapper(layer).ok_or("layer has no children element")?].children.len();
        let mut body = vec![];
        reindent(text, b"", &ind, &mut body);
        if !body.ends_with(b"\n") {
            body.push(b'\n');
        }

        let body = with_newline(&body, self.newline());
        self.doc.splice(at, 0, &body).map_err(xml_error)?;
        let w = self.children_wrapper(layer).ok_or("layer has no children element")?;
        if self.doc.elements()[w].children.len() != before + 1 {
            return Err("the text is not one element".to_owned());
        }

        Ok(self.last_child(layer))
    }

    /// An element's block (its values per variation, the `WceVariationValues` lines before it, and itself) as [`Self::element_text`]
    /// gives an element: what [`Self::splice_elements`] puts back whole.
    pub fn block_text(&self, elem: usize) -> Vec<u8> {
        let t = self.doc.original_text();
        let els = self.doc.elements();
        let lead = self.lead(elem);
        let (a, b) = (line_start(t, els[lead].start_off), line_end(t, els[elem].end_off.saturating_sub(1)));
        let ind = indent_of(t, els[lead].start_off);
        let mut out = vec![];
        reindent(&lf(&self.doc.text_of_range(a, b)), &ind, b"", &mut out);
        out
    }

    /// Elements taken away (each with its values per variation, none inside another) and texts put in (whole elements, lines at column
    /// 0 as [`Self::block_text`] gives them) at once: each text into a layer's children in front of an element's block (`Some`) or at their
    /// end; texts for the same place go in in the order given. The elements and places are of the document as it is now: the edits are
    /// made from the end of the text back, so none moves what another one names. Element indices change.
    ///
    /// # Errors
    ///
    /// No such element, a place that is not in its layer or is taken away, or the text did not read.
    pub fn splice_elements(&mut self, remove: &[usize], insert: &[(usize, Option<usize>, Vec<u8>)]) -> Result<()> {
        enum Op {
            Remove(usize),
            Insert(usize, Option<usize>, Vec<u8>),
        }

        self.doc.bake_pending().map_err(xml_error)?;
        let n = self.doc.elements().len();
        let named = remove.iter().chain(insert.iter().flat_map(|(l, b, _)| std::iter::once(l).chain(b)));
        if named.into_iter().any(|&e| e >= n) {
            return Err("no such element".to_owned());
        }

        let gone = |e: usize| remove.iter().any(|&r| r == e || self.is_descendant(e, r));
        let remove: Vec<usize> = remove.iter().copied().filter(|&e| !remove.iter().any(|&r| r != e && self.is_descendant(e, r))).collect();

        // Each edit's place in the text: an element's block's first line, or the line of a layer's `</children>` (its end when written
        // empty). Texts for the same place are joined, in order.
        let mut places: Vec<(usize, Option<usize>, Vec<u8>)> = vec![];
        for (layer, before, text) in insert {
            if gone(*layer) || before.is_some_and(gone) {
                return Err("a place to put back is taken away".to_owned());
            }

            if let Some(b) = before
                && self.doc.elements()[*b].parent.and_then(|w| self.doc.elements()[w].parent) != Some(*layer)
            {
                return Err("the element to put it in front of is not in that layer".to_owned());
            }

            let mut text = lf(text);
            if !text.ends_with(b"\n") {
                text.push(b'\n');
            }

            match places.iter_mut().find(|p| p.0 == *layer && p.1 == *before) {
                Some(p) => p.2.extend_from_slice(&text),
                None => places.push((*layer, *before, text)),
            }
        }

        let t = self.doc.original_text();
        let els = self.doc.elements();
        let block_start = |e: usize| line_start(t, els[self.lead(e)].start_off);
        let mut ops: Vec<(usize, Op)> = remove.iter().map(|&e| (block_start(e), Op::Remove(e))).collect();
        for (layer, before, text) in places {
            let at = match (before, self.children_wrapper(layer)) {
                (Some(b), _) => block_start(b),
                (None, Some(w)) => line_start(t, rfind_at(t, b"</children>", els[w].end_off).ok_or("the layer has no children element")?),
                (None, None) => els[layer].end_off,
            };
            ops.push((at, Op::Insert(layer, before, text)));
        }

        ops.sort_by_key(|op| std::cmp::Reverse(op.0));
        for (_, op) in ops {
            match op {
                Op::Remove(e) => self.remove(e)?,
                Op::Insert(layer, before, text) => self.insert_text_at(layer, before, &text)?,
            }
        }

        Ok(())
    }

    /// Text (whole elements, lines at column 0) into a layer's children, in front of an element's block or at their end.
    fn insert_text_at(&mut self, layer: usize, before: Option<usize>, text: &[u8]) -> Result<()> {
        self.doc.bake_pending().map_err(xml_error)?;
        let (at, ind) = match before {
            Some(b) => {
                let (t, off) = (self.doc.original_text(), self.doc.elements()[self.lead(b)].start_off);
                (line_start(t, off), indent_of(t, off))
            }

            None => self.append_point(layer, "layer has no children element")?,
        };
        let mut body = vec![];
        reindent(text, b"", &ind, &mut body);
        let body = with_newline(&body, self.newline());
        self.doc.splice(at, 0, &body).map_err(xml_error)?;
        Ok(())
    }

    /// Elements' texts appended to a layer's children in one splice (an export's generated items: one splice each was a reparse each,
    /// 80 s for a river's few thousand reeds).
    ///
    /// # Errors
    ///
    /// No such layer, it has no children element, or a text is not one element.
    pub fn insert_elements_text(&mut self, layer: usize, texts: &[Vec<u8>]) -> Result<()> {
        if texts.is_empty() {
            return Ok(());
        }

        let layer = self.require_element(Some(layer), "layer")?;
        self.doc.bake_pending().map_err(xml_error)?;
        let (at, ind) = self.append_point(layer, "layer has no children element")?;
        let before = self.doc.elements()[self.children_wrapper(layer).ok_or("layer has no children element")?].children.len();
        let mut body = vec![];
        for text in texts {
            reindent(text, b"", &ind, &mut body);
            if !body.ends_with(b"\n") {
                body.push(b'\n');
            }
        }

        let body = with_newline(&body, self.newline());
        self.doc.splice(at, 0, &body).map_err(xml_error)?;
        let w = self.children_wrapper(layer).ok_or("layer has no children element")?;
        if self.doc.elements()[w].children.len() != before + texts.len() {
            return Err("a text is not one element".to_owned());
        }

        Ok(())
    }

    /// An element with an empty `<children>` appended to the layer's children: `open` is its start tag, `close` its end tag.
    fn add_container(&mut self, parent_layer: Option<usize>, open: &[u8], close: &[u8]) -> Result<usize> {
        let parent = self.require_element(parent_layer, "layer")?;
        self.doc.bake_pending().map_err(xml_error)?;
        let (at, ind) = self.append_point(parent, "layer has no children element")?;
        let nl = self.newline();
        let mut snippet = ind.clone();
        snippet.extend_from_slice(open);
        for part in [b"    <children>".as_slice(), b"    </children>", close] {
            snippet.extend_from_slice(nl);
            snippet.extend_from_slice(&ind);
            snippet.extend_from_slice(part);
        }

        snippet.extend_from_slice(nl);
        self.doc.splice(at, 0, &snippet).map_err(xml_error)?;
        Ok(self.last_child(parent))
    }

    /// An instance without children (`<tag attr="value" .../>`, the attributes in the order given, then `position` and `orientation` at
    /// zero when not given) appended to the layer's children; returns its index. Text splices on the document: element indices after it
    /// change.
    ///
    /// # Errors
    ///
    /// No such layer, or it has no children element.
    pub fn add_instance(&mut self, layer: Option<usize>, tag: &str, attrs: &[(String, String)]) -> Result<usize> {
        let layer = self.require_element(layer, "layer")?;
        self.doc.bake_pending().map_err(xml_error)?;
        let (at, ind) = self.append_point(layer, "layer has no children element")?;
        let mut snippet = ind.clone();
        snippet.push(b'<');
        snippet.extend_from_slice(tag.as_bytes());
        let mut all = attrs.to_vec();
        for (k, v) in [("position", "vector(0,0,0)"), ("orientation", "euler(0,0,0)")] {
            if !all.iter().any(|(n, _)| n == k) {
                all.push((k.to_owned(), v.to_owned()));
            }
        }

        for (k, v) in &all {
            snippet.push(b' ');
            snippet.extend_from_slice(k.as_bytes());
            snippet.extend_from_slice(b"=\"");
            snippet.extend(encode_entities(v.as_bytes(), b'"'));
            snippet.push(b'"');
        }

        snippet.extend_from_slice(b"/>");
        snippet.extend_from_slice(self.newline());
        self.doc.splice(at, 0, &snippet).map_err(xml_error)?;
        Ok(self.last_child(layer))
    }

    /// An instance with an empty `<children>` (a siege AI node or edge, a deployment zone group), its attributes as
    /// [`Self::add_instance`]'s, appended to the layer's children; returns its index. Text splices on the document.
    ///
    /// # Errors
    ///
    /// No such layer, or it has no children element.
    pub fn add_container_instance(&mut self, layer: Option<usize>, tag: &str, attrs: &[(String, String)]) -> Result<usize> {
        let layer = self.require_element(layer, "layer")?;
        self.doc.bake_pending().map_err(xml_error)?;
        let (at, ind) = self.append_point(layer, "layer has no children element")?;
        let nl = self.newline().to_vec();
        let mut snippet = ind.clone();
        snippet.push(b'<');
        snippet.extend_from_slice(tag.as_bytes());
        let mut all = attrs.to_vec();
        for (k, v) in [("position", "vector(0,0,0)"), ("orientation", "euler(0,0,0)")] {
            if !all.iter().any(|(n, _)| n == k) {
                all.push((k.to_owned(), v.to_owned()));
            }
        }

        for (k, v) in &all {
            snippet.push(b' ');
            snippet.extend_from_slice(k.as_bytes());
            snippet.extend_from_slice(b"=\"");
            snippet.extend(encode_entities(v.as_bytes(), b'"'));
            snippet.push(b'"');
        }

        snippet.push(b'>');
        let close = format!("</{tag}>");
        for part in [b"    <children>".as_slice(), b"    </children>", close.as_bytes()] {
            snippet.extend_from_slice(&nl);
            snippet.extend_from_slice(&ind);
            snippet.extend_from_slice(part);
        }

        snippet.extend_from_slice(&nl);
        self.doc.splice(at, 0, &snippet).map_err(xml_error)?;
        Ok(self.last_child(layer))
    }

    /// Moves the element (with its subtree) to the end of the layer's children; returns the new index.
    ///
    /// # Errors
    ///
    /// As [`Self::move_element`].
    pub fn move_to_layer(&mut self, elem: usize, layer: usize) -> Result<usize> {
        self.move_element(elem, layer, None)
    }

    /// Moves `elem` (with its subtree) into the children of `layer`, in front of the child `before` (`None`: at the end); also reorders
    /// inside one layer. Returns the moved element's new index.
    ///
    /// # Errors
    ///
    /// No such element or layer, a layer moved into itself, or `before` is not a child of the layer.
    pub fn move_element(&mut self, elem: usize, layer: usize, before: Option<usize>) -> Result<usize> {
        let elem = self.require_element(Some(elem), "element")?;
        let layer = self.require_element(Some(layer), "layer")?;
        if elem == layer || self.is_descendant(layer, elem) {
            return Err("cannot move a layer into itself".to_owned());
        }

        if before.is_some_and(|b| b == elem || self.is_descendant(b, elem)) {
            return Err("cannot move an element in front of itself".to_owned());
        }

        self.doc.bake_pending().map_err(xml_error)?;
        // The element's block: its values per variation go with it (m lines before it).
        let lead = self.lead(elem);
        let m = elem - lead;
        let t = self.doc.original_text();
        let e = &self.doc.elements()[elem];
        let sub = self.doc.subtree_size(elem) + m;
        let (cut_a, cut_b) = (line_start(t, self.doc.elements()[lead].start_off), line_end(t, e.end_off - 1));
        let piece = t[cut_a..cut_b].to_vec();
        let wrapper = self.children_wrapper(layer).ok_or("target layer has no children element")?;
        let w = &self.doc.elements()[wrapper];

        // Where it goes: in front of `before`'s block (the start of its line), or in front of </children>; k = its position among the
        // target's children afterwards.
        let kids = &w.children;
        let pos_lead = kids.iter().position(|&c| c == lead).unwrap_or(kids.len());
        let gone = |pos: usize| if pos_lead < pos { m + 1 } else { 0 };
        let (at, ref_off, k) = match before {
            Some(b) => {
                let b = self.lead(b);
                let pos_before = kids.iter().position(|&c| c == b).ok_or("the element to put it in front of is not in that layer")?;
                let off = self.doc.elements()[b].start_off;
                (line_start(t, off), off, pos_before - gone(pos_before) + m)
            }

            None => {
                let close = rfind_at(t, b"</children>", w.end_off).ok_or("target layer has no children element")?;
                (line_start(t, close), close, kids.len() - gone(kids.len()) + m)
            }
        };

        // Already there.
        if at == cut_a || at == cut_b {
            return Ok(elem);
        }

        let old_ind = indent_of(t, e.start_off);
        let mut new_ind = indent_of(t, ref_off);
        if before.is_none() {
            new_ind.extend_from_slice(b"    ");
        }

        let mut moved = vec![];
        reindent(&piece, &old_ind, &new_ind, &mut moved);

        // The later edit first, so the earlier offsets stay valid.
        if cut_a < at {
            self.doc.splice(at, 0, &moved).map_err(xml_error)?;
            self.doc.splice(cut_a, cut_b - cut_a, b"").map_err(xml_error)?;
        } else {
            self.doc.splice(cut_a, cut_b - cut_a, b"").map_err(xml_error)?;
            self.doc.splice(at, 0, &moved).map_err(xml_error)?;
        }

        // The layer's own index shifts down when the cut was before it.
        let new_layer = layer - if lead < layer { sub } else { 0 };
        let w2 = self.children_wrapper(new_layer).ok_or("target layer has no children element")?;
        Ok(self.doc.elements()[w2].children[k])
    }

    /// Moves several elements (with their subtrees) into `layer`, in front of the child `before` (`None`: at the end), keeping their document
    /// order. All the cuts and the one insertion are computed against the same text and applied from the highest offset down, so none of them
    /// disturbs the offsets of the others. Returns the new indices of the moved elements in that order (elements below one that is also moved
    /// go with it and are not listed).
    ///
    /// # Errors
    ///
    /// As [`Self::move_element`], or the target is inside a moved element.
    pub fn move_elements(&mut self, mut elems: Vec<usize>, layer: usize, before: Option<usize>) -> Result<Vec<usize>> {
        let layer = self.require_element(Some(layer), "layer")?;
        elems.sort_unstable();
        elems.dedup();
        for &e in &elems {
            self.require_element(Some(e), "element")?;
            if e == layer || self.is_descendant(layer, e) {
                return Err("cannot move a layer into itself".to_owned());
            }
        }

        // An element whose ancestor is moved too goes with it.
        let els = self.doc.elements();
        let top = elems
            .iter()
            .copied()
            .filter(|&e| {
                let mut p = els[e].parent;
                while let Some(q) = p {
                    if elems.binary_search(&q).is_ok() {
                        return false;
                    }

                    p = els[q].parent;
                }

                true
            })
            .collect::<Vec<_>>();

        let elems = top;
        if elems.is_empty() {
            return Ok(vec![]);
        }

        if let Some(b) = before
            && elems.iter().any(|&e| b == e || self.is_descendant(b, e))
        {
            return Err("cannot move an element in front of itself".to_owned());
        }

        self.doc.bake_pending().map_err(xml_error)?;
        let t = self.doc.original_text();
        let wrapper = self.children_wrapper(layer).ok_or("target layer has no children element")?;
        let w = &self.doc.elements()[wrapper];
        // Each element's block: its values per variation go with it, and what goes in front of `before` goes in front of its block.
        let leads = elems.iter().map(|&e| self.lead(e)).collect::<Vec<_>>();
        let before = before.map(|b| self.lead(b));
        let (at, ref_off) = match before {
            Some(b) => {
                if !w.children.contains(&b) {
                    return Err("the element to put it in front of is not in that layer".to_owned());
                }

                let off = self.doc.elements()[b].start_off;
                (line_start(t, off), off)
            }

            None => {
                let close = rfind_at(t, b"</children>", w.end_off).ok_or("target layer has no children element")?;
                (line_start(t, close), close)
            }
        };

        let mut new_ind = indent_of(t, ref_off);
        if before.is_none() {
            new_ind.extend_from_slice(b"    ");
        }

        let mut edits = vec![];
        let mut inserted = vec![];
        let mut cut_before_target = 0;
        let mut moved = vec![];
        let mut offsets = vec![];
        for (&e, &lead) in elems.iter().zip(&leads) {
            let el = &self.doc.elements()[e];
            let (a, b) = (line_start(t, self.doc.elements()[lead].start_off), line_end(t, el.end_off - 1));
            reindent(&t[a..b], &indent_of(t, el.start_off), &new_ind, &mut inserted);
            if at > a && at < b {
                return Err("the target position is inside a moved element".to_owned());
            }

            edits.push((a, b - a, vec![]));
            if lead < layer {
                cut_before_target += self.doc.subtree_size(e) + (e - lead);
            }

            offsets.push(moved.len() + (e - lead));
            moved.extend(lead..=e);
        }

        moved.sort_unstable();

        // Position of the moved blocks among the target's children afterwards.
        let k = w.children.iter().take_while(|&&c| Some(c) != before).filter(|c| moved.binary_search(c).is_err()).count();
        edits.push((at, 0, inserted));

        // Highest offset first; a stable sort keeps the insertion after a cut that starts at the same offset.
        edits.sort_by_key(|e| std::cmp::Reverse(e.0));
        for (pos, len, text) in edits {
            self.doc.splice(pos, len, &text).map_err(xml_error)?;
        }

        let w2 = self.children_wrapper(layer - cut_before_target).ok_or("target layer has no children element")?;
        let kids = &self.doc.elements()[w2].children;
        Ok(offsets.iter().map(|&i| kids[k + i]).collect())
    }

    /// The `<point>` children of a polygon (instances with a `<points>` child: AI hints, no-go / go zones, vegetation exclusion, siege AI,
    /// deployment ...).
    pub fn polygon_points(&self, elem: usize) -> Vec<usize> {
        let els = self.doc.elements();
        els[elem]
            .children
            .iter()
            .filter(|&&c| els[c].name == "points")
            .flat_map(|&c| els[c].children.iter().copied())
            .filter(|&p| els[p].name == "point")
            .collect()
    }

    /// Local offset from the instance position (scene units).
    pub fn point_position(&self, point_elem: usize) -> Option<Double3> {
        parse_vec3(&self.doc.get(point_elem, "position")?, "")
    }

    /// Shoelace on x, z of the local points (what TEd stores in `area`).
    pub fn polygon_area(&self, elem: usize) -> f64 {
        let pts = self.polygon_points(elem);
        let mut a = 0.0;
        for i in 0..pts.len() {
            let (Some(p), Some(q)) = (self.point_position(pts[i]), self.point_position(pts[(i + 1) % pts.len()])) else { return 0.0 };
            a += p.x * q.z - q.x * p.z;
        }

        a.abs() / 2.0
    }

    fn refresh_area(&mut self, elem: usize) {
        if self.doc.get(elem, "area").is_some() {
            let area = format_number(self.polygon_area(elem));
            self.set_attr(elem, "area", &area);
        }
    }

    pub fn point_text(local: Double3) -> String {
        format!("{},{},{}", format_number(local.x), format_number(local.y), format_number(local.z))
    }

    /// Also refreshes `area`.
    ///
    /// # Errors
    ///
    /// No such point.
    pub fn set_polygon_point(&mut self, elem: usize, index: usize, local: Double3) -> Result<()> {
        let pts = self.polygon_points(elem);
        let p = *pts.get(index).ok_or("point index out of range")?;
        self.doc.set(p, "position", &Self::point_text(local));
        self.refresh_area(elem);
        Ok(())
    }

    /// # Errors
    ///
    /// No such point.
    pub fn insert_polygon_point(&mut self, elem: usize, after_index: usize, local: Double3) -> Result<()> {
        let pts = self.polygon_points(elem);
        let p = *pts.get(after_index).ok_or("point index out of range")?;
        let copy = self.doc.duplicate_element_inplace(p).map_err(xml_error)?;
        self.doc.set(copy, "position", &Self::point_text(local));
        self.refresh_area(elem);
        Ok(())
    }

    /// Refuses below 2 points.
    ///
    /// # Errors
    ///
    /// The point can't be removed from the text.
    pub fn remove_polygon_point(&mut self, elem: usize, index: usize) -> Result<bool> {
        let pts = self.polygon_points(elem);
        if pts.len() <= 2 || index >= pts.len() {
            return Ok(false);
        }

        self.doc.remove_element_inplace(pts[index]).map_err(xml_error)?;
        self.refresh_area(elem);
        Ok(true)
    }

    /// A new polygon in `layer`, points in scene space (world). type: AI_HINT_POLYGON_INSTANCE, NOGO_REGION_POLYGON_INSTANCE,
    /// GO_REGION_POLYGON_INSTANCE, VegetationExclusionPolygonInstance, SIEGE_AI_POLYGON_INSTANCE. `extra` overrides attributes (hint_type,
    /// polygon_closed ...).
    ///
    /// # Errors
    ///
    /// No such layer, or fewer than 2 points.
    pub fn add_polygon(
        &mut self,
        layer: Option<usize>,
        kind: &str,
        name: &str,
        world_points: &[Double3],
        extra: &BTreeMap<String, String>,
    ) -> Result<usize> {
        let layer = self.require_element(layer, "layer")?;
        if world_points.len() < 2 {
            return Err("a polygon needs at least 2 points".to_owned());
        }

        // Attribute defaults per type (most common values in the shipped tiles).
        let mut a = [
            ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
            ("lf_offset", "0"),
            ("line_colour", "argb(1.0,1.0,1.0,1.0)"),
            ("polygon_closed", "1"),
            ("recenter_polygon", "0"),
            ("polygon_shape", "PS_POLYGON"),
            ("selected_line_colour", "argb(1.0,0.0,0.0,1.0)"),
            ("surface_mode", "MSM_LANDSCAPE"),
            ("orientation", "euler(0,0,0)"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect::<BTreeMap<_, _>>();
        let mut set = |k: &str, v: &str| {
            a.insert(k.to_owned(), v.to_owned());
        };

        match kind {
            "AI_HINT_POLYGON_INSTANCE" => {
                for (k, v) in [
                    ("hint_type", "AIH_COVER_LINE"),
                    ("generated", "false"),
                    ("is_generated", "false"),
                    ("max_subdivisions", "100"),
                    ("subdivision_length", "5"),
                    ("polygon_closed", "0"),
                ] {
                    set(k, v);
                }
            }

            "NOGO_REGION_POLYGON_INSTANCE" => set("line_colour", "argb(0.65,0.0,0.0,1.0)"),
            "SIEGE_AI_POLYGON_INSTANCE" => set("polygon_closed", "0"),
            // Not TEd's: a procedural wall (docs/plans/procedural_walls.md), with its template's values.
            crate::new_instances::WALL_SPLINE
            | crate::new_instances::ROAD_SPLINE
            | crate::new_instances::HEIGHT_PATCH
            | crate::new_instances::ROAD_GUIDE
            | crate::building_spline::BUILDING_SPLINE
            | crate::new_instances::MEASURE_LINE
            | crate::new_instances::ANGLE_FINDER => {
                for (k, v) in crate::new_instances::template(kind).map_or(&[][..], |t| t.attrs) {
                    if !matches!(*k, "position" | "name" | "area") {
                        set(k, v);
                    }
                }
            }
            _ => {}
        }

        for (k, v) in extra {
            a.insert(k.clone(), v.clone());
        }

        // Centroid position, local points.
        let n = world_points.len() as f64;
        let mut c = Double3::ZERO;
        for &p in world_points {
            c += p / n;
        }

        a.insert("position".to_owned(), format!("vector({},{},{})", format_number(c.x), format_number(c.y), format_number(c.z)));
        a.insert("name".to_owned(), name.to_owned());
        let local = world_points.iter().map(|&p| p - c).collect::<Vec<_>>();
        let mut area = 0.0;
        for i in 0..local.len() {
            let (p, q) = (local[i], local[(i + 1) % local.len()]);
            area += p.x * q.z - q.x * p.z;
        }

        // A tape measure is a line with only its template's attributes: no area, none of the polygons' look.
        if crate::new_instances::MEASURE_KINDS.contains(&kind) {
            let keep = crate::new_instances::template(kind).map_or(&[][..], |t| t.attrs);
            a.retain(|k, _| keep.iter().any(|(t, _)| t == k) || extra.contains_key(k));
        } else {
            a.insert("area".to_owned(), format_number(area.abs() / 2.0));
        }

        self.doc.bake_pending().map_err(xml_error)?;
        let (at, ind) = self.append_point(layer, "layer has no children element")?;
        let nl = self.newline();
        let mut snippet = ind.clone();
        snippet.push(b'<');
        snippet.extend_from_slice(kind.as_bytes());

        // TEd's attribute order (as in shipped tiles), then anything else.
        let emit = |snippet: &mut Vec<u8>, k: &str, v: &str| {
            snippet.push(b' ');
            snippet.extend_from_slice(k.as_bytes());
            snippet.extend_from_slice(b"=\"");
            snippet.extend(encode_entities(v.as_bytes(), b'"'));
            snippet.push(b'"');
        };

        let order = [
            "flags",
            "recenter_polygon",
            "lf_offset",
            "line_colour",
            "subdivision_length",
            "max_subdivisions",
            "hint_type",
            "is_generated",
            "polygon_closed",
            "position",
            "selected_line_colour",
            "name",
            "polygon_shape",
            "area",
            "generated",
            "surface_mode",
            "orientation",
        ];

        for k in order {
            if let Some(v) = a.remove(k) {
                emit(&mut snippet, k, &v);
            }
        }

        for (k, v) in &a {
            emit(&mut snippet, k, v);
        }

        let line = |snippet: &mut Vec<u8>, extra_indent: &str, text: &[u8]| {
            snippet.extend_from_slice(nl);
            snippet.extend_from_slice(&ind);
            snippet.extend_from_slice(extra_indent.as_bytes());
            snippet.extend_from_slice(text);
        };

        snippet.push(b'>');
        line(&mut snippet, "    ", b"<points>");
        for p in &local {
            line(&mut snippet, "        ", format!("<point position=\"{}\"/>", Self::point_text(*p)).as_bytes());
        }

        line(&mut snippet, "    ", b"</points>");
        line(&mut snippet, "", format!("</{kind}>").as_bytes());
        snippet.extend_from_slice(nl);
        self.doc.splice(at, 0, &snippet).map_err(xml_error)?;
        Ok(self.last_child(layer))
    }

    /// All instances (depth first) of a given element name, e.g. "BUILDING_INSTANCE"; of a combined scene, the viewed variation's
    /// ([`Self::in_variation`]).
    pub fn find_all(&self, kind: &str) -> Vec<usize> {
        self.doc.elements_named(kind).iter().copied().filter(|&i| self.in_variation(i)).collect()
    }

    /// Layer path "Logic/Go Zones" of an element.
    pub fn layer_path(&self, elem: usize) -> String {
        let els = self.doc.elements();
        let mut names = vec![];
        let mut p = els[elem].parent;
        while let Some(q) = p {
            if self.is_layer(q) && els[q].name != "SCENE_GRAPH" {
                names.push(self.name(q));
            }

            p = els[q].parent;
        }

        names.reverse();
        names.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_root_written_closed_takes_children() {
        // An empty kit tile's (terrain_plains/1x1/ab).
        let text = b"<project version=\"16\">\n    <modules>\n        <Vegetation generation_seed=\"1\"/>\n    </modules>\n    <scene>\n        <SCENE_GRAPH flags=\" OIF_VISIBLE|OIF_ACTIVE\" export_type=\"LayerExportType_Normal\" lf_offset=\"0\" position=\"vector(0,0,0)\" name=\"root\" surface_mode=\"MSM_FREEFORM\" orientation=\"euler(0,0,0)\"/>\n    </scene>\n</project>\n".to_vec();
        let mut sc = TedScene::parse_any(text).unwrap();
        let root = sc.scene_graph();
        let layer = sc.add_layer(root, "WCE things").unwrap();
        assert_eq!(sc.name(layer), "WCE things");
        let back = TedScene::parse_any(sc.save()).unwrap();
        let root = back.scene_graph().unwrap();
        assert_eq!(back.find_all("LayerInstance").len(), 1);
        assert!(back.is_descendant(back.find_all("LayerInstance")[0], root));
    }
    use crate::world_transform::world_transform;

    const COMBINED: &str = "<project version=\"17\" wce_variations=\"a,b\">
    <scene>
        <SCENE_GRAPH>
            <children>
                <LayerInstance name=\"one\">
                    <children>
                        <UserInstanceGroup name=\"g\" position=\"vector(10,0,0)\" wce_group_variations=\"a\">
                            <children>
                                <WceVariationValues wce_variations=\"b\" position=\"vector(1,5,1)\"/>
                                <BUILDING_INSTANCE name=\"x\" position=\"vector(1,2,1)\"/>
                            </children>
                        </UserInstanceGroup>
                    </children>
                </LayerInstance>
                <LayerInstance name=\"two\" wce_variations=\"a\">
                    <children>
                        <BUILDING_INSTANCE name=\"y\" position=\"vector(0,0,0)\"/>
                    </children>
                </LayerInstance>
            </children>
        </SCENE_GRAPH>
    </scene>
</project>
";

    fn viewing(v: &str) -> TedScene {
        let mut sc = TedScene::parse(COMBINED.as_bytes().to_vec()).unwrap();
        sc.set_variation(Some(v.to_owned()));
        sc
    }

    fn named(sc: &TedScene, name: &str) -> usize {
        (0..sc.doc().elements().len()).find(|&e| sc.doc().get(e, "name").as_deref() == Some(name)).unwrap()
    }

    #[test]
    fn a_viewed_variation_reads_and_places_as_its_own_file() {
        let (a, b) = (viewing("a"), viewing("b"));
        assert_eq!(world_transform(&a, named(&a, "x")).position, Double3::new(11.0, 2.0, 1.0));
        assert_eq!(b.position(named(&b, "x")), Some(Double3::new(1.0, 5.0, 1.0)), "its own height");
        assert_eq!(world_transform(&b, named(&b, "x")).position, Double3::new(1.0, 5.0, 1.0), "not in the group in b");
        assert_eq!(a.find_all("BUILDING_INSTANCE").len(), 2);
        assert_eq!(b.find_all("BUILDING_INSTANCE"), vec![named(&b, "x")]);
    }

    #[test]
    fn an_edit_moves_every_variation_by_the_same_amount() {
        let mut b = viewing("b");
        let x = named(&b, "x");
        b.set_position(x, Double3::new(2.0, 5.0, 1.0));
        assert_eq!(b.doc().get(x, "position").as_deref(), Some("vector(2,2,1)"), "the others keep their height");
        assert_eq!(b.position(x), Some(Double3::new(2.0, 5.0, 1.0)));
        assert_eq!(b.doc().get(x - 1, "position").as_deref(), Some("vector(2,5,1)"));
        b.set_attr(x, "position", "vector(1,5,1)");
        assert_eq!(b.save(), COMBINED.as_bytes(), "the old value back undoes it");
    }

    #[test]
    fn the_values_of_a_variation_go_with_their_element() {
        let mut b = viewing("b");
        let x = b.move_element(named(&b, "x"), named(&b, "one"), None).unwrap();
        assert_eq!(b.doc().get(x, "name").as_deref(), Some("x"));
        assert_eq!(b.position(x), Some(Double3::new(1.0, 5.0, 1.0)));
        let text = String::from_utf8(b.save()).unwrap();
        assert!(text.contains(
            "<WceVariationValues wce_variations=\"b\" position=\"vector(1,5,1)\"/>\n                        <BUILDING_INSTANCE name=\"x\""
        ));

        let x = b.move_elements(vec![x], named(&b, "g"), None).unwrap()[0];
        assert_eq!(b.position(x), Some(Double3::new(1.0, 5.0, 1.0)));
        assert_eq!(b.save(), COMBINED.as_bytes(), "back where it was");

        b.remove(x).unwrap();
        assert!(!String::from_utf8(b.save()).unwrap().contains(crate::variations::VALUES));
    }

    #[test]
    fn spliced_blocks_go_back_whole_and_in_their_places() {
        // An element taken away with its values and put back from its block's text.
        let mut sc = viewing("b");
        let saved = sc.block_text(named(&sc, "x"));
        assert!(String::from_utf8_lossy(&saved).starts_with("<WceVariationValues"), "the values line first");
        sc.splice_elements(&[named(&sc, "x")], &[]).unwrap();
        assert!(!String::from_utf8(sc.save()).unwrap().contains(crate::variations::VALUES));
        sc.splice_elements(&[], &[(named(&sc, "g"), None, saved.clone())]).unwrap();
        assert_eq!(sc.save(), COMBINED.as_bytes());

        // Replaced in its place in one go: the old one away, the saved one in front of the one after it.
        let mut sc = viewing("a");
        let one = named(&sc, "one");
        sc.insert_element_text(one, b"<BUILDING_INSTANCE name=\"w\"/>").unwrap();
        let before = sc.save();
        let (g, w) = (named(&sc, "g"), named(&sc, "w"));
        let saved = sc.block_text(g);
        sc.set_attr(g, "name", "h");
        sc.splice_elements(&[named(&sc, "h")], &[(one, Some(w), saved)]).unwrap();
        assert_eq!(sc.save(), before);

        // Two texts for one place keep their order; one in front of an element taken away is refused.
        let (one, w) = (named(&sc, "one"), named(&sc, "w"));
        let texts = [&b"<BUILDING_INSTANCE name=\"p\"/>"[..], b"<BUILDING_INSTANCE name=\"q\"/>"].map(|t| (one, Some(w), t.to_vec()));
        sc.splice_elements(&[], &texts).unwrap();
        let text = String::from_utf8(sc.save()).unwrap();
        assert!(text.find("\"p\"") < text.find("\"q\"") && text.find("\"q\"") < text.find("\"w\""), "{text}");
        assert!(sc.splice_elements(&[w], &[(one, Some(w), b"<BUILDING_INSTANCE/>".to_vec())]).is_err());
    }
}
