//! Three Kingdoms' (and later games') text layouts, `*.twui.xml`: a `<layout version>` with a `<hierarchy>` (the tree of components,
//! each `<name this="GUID">`) and a flat `<components>` list (one `<name this="GUID" ...>` per hierarchy node, with its states, images
//! and callbacks). docs/formats/twui_xml.md.
//!
//! The layout is a [`XmlDoc`]: never printed again, every edit a span of its text, so an unedited file saves byte for byte and an edit
//! changes only its own lines. The tree edits (add, delete, duplicate, move, rename) touch both sections at once and return a new
//! document, for the undo history's snapshots. New elements are written as UIEd writes them (one attribute a line, tabs, the file's line
//! break).

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use wce_formats::xml_doc::XmlDoc;

pub type Result<T> = std::result::Result<T, String>;

/// True for the text of a `.twui.xml` layout: a `<layout>` root (after the declaration and comments).
pub fn looks_like_twui(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head);
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        if let Some(r) = rest.strip_prefix("<?") {
            rest = r.split_once("?>").map_or("", |(_, r)| r).trim_start();
        } else if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.split_once("-->").map_or("", |(_, r)| r).trim_start();
        } else {
            break;
        }
    }

    rest.strip_prefix("<layout").is_some_and(|r| r.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/'))
}

/// A new GUID in the layouts' form, upper case 8-4-4-16 (`5BA533E1-A6E4-4513-B5D9D5E2FE9AFF99`).
pub fn new_guid() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut words = [0u64; 2];
    for (i, w) in words.iter_mut().enumerate() {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        h.write_usize(i);
        *w = h.finish();
    }

    let hex = format!("{:016X}{:016X}", words[0], words[1]);
    format!("{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..32])
}

/// A node of the hierarchy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    /// The hierarchy element.
    pub elem: usize,
    pub guid: String,

    /// The element's name: the component's `id` as [`element_name`] writes it.
    pub name: String,
    pub depth: usize,
    pub children: Vec<TreeNode>,
}

/// The two sections of a layout, found in a document.
#[derive(Clone, Debug, Default)]
pub struct TwuiIndex {
    pub layout: Option<usize>,
    pub hierarchy: Option<usize>,
    pub components: Option<usize>,

    /// GUID -> hierarchy element.
    pub nodes: HashMap<String, usize>,

    /// GUID -> component element (a child of `<components>`), the first one of it.
    pub comps: HashMap<String, usize>,

    /// The GUIDs that more than one hierarchy node has (three of Three Kingdoms' layouts have some): such a GUID does not say which.
    pub shared: HashSet<String>,
}

/// An element and everything under it, in the file's order.
pub(crate) fn subtree(d: &XmlDoc, e: usize) -> Vec<usize> {
    let mut out = vec![];
    let mut stack = vec![e];
    while let Some(x) = stack.pop() {
        out.push(x);
        stack.extend(d.elements()[x].children.iter().rev().copied());
    }

    out
}

/// The GUID of an element: its `this`, else its `uniqueguid`.
pub fn guid_of(d: &XmlDoc, e: usize) -> Option<String> {
    d.get(e, "this").or_else(|| d.get(e, "uniqueguid"))
}

impl TwuiIndex {
    pub fn of(d: &XmlDoc) -> Self {
        let mut ix = Self::default();
        let els = d.elements();
        ix.layout = d.roots().iter().copied().find(|&r| els[r].name == "layout");
        let Some(layout) = ix.layout else { return ix };
        ix.hierarchy = els[layout].children.iter().copied().find(|&c| els[c].name == "hierarchy");
        ix.components = els[layout].children.iter().copied().find(|&c| els[c].name == "components");
        for e in ix.hierarchy.map(|h| subtree(d, h)).unwrap_or_default().into_iter().skip(1) {
            match d.get(e, "this").map(|g| ix.nodes.entry(g)) {
                Some(Entry::Vacant(at)) => {
                    at.insert(e);
                }

                Some(Entry::Occupied(at)) => {
                    ix.shared.insert(at.key().clone());
                }

                None => {}
            }
        }

        if let Some(c) = ix.components {
            for &e in &els[c].children {
                if let Some(g) = guid_of(d, e) {
                    ix.comps.entry(g).or_insert(e);
                }
            }
        }

        ix
    }

    /// The hierarchy's top node (`<root>`).
    pub fn root(&self, d: &XmlDoc) -> Option<usize> {
        self.hierarchy.and_then(|h| d.elements()[h].children.first().copied())
    }

    /// The layout's version (`<layout version>`).
    pub fn version(&self, d: &XmlDoc) -> Option<u32> {
        d.get(self.layout?, "version")?.trim().parse().ok()
    }

    /// The hierarchy as a tree, from `<root>`.
    pub fn tree(&self, d: &XmlDoc) -> Option<TreeNode> {
        fn node(d: &XmlDoc, e: usize, depth: usize) -> TreeNode {
            let el = &d.elements()[e];
            TreeNode {
                elem: e,
                guid: d.get(e, "this").unwrap_or_default(),
                name: el.name.clone(),
                depth,
                children: el.children.iter().map(|&c| node(d, c, depth + 1)).collect(),
            }
        }

        self.root(d).map(|r| node(d, r, 0))
    }
}

/// How deep components may be nested. The game's own layouts go to 23; the walks over a tree call themselves for each level, so a damaged file
/// nested thousands deep would close the editor.
pub const MAX_DEPTH: usize = 128;

/// # Errors
///
/// The layout's components are nested deeper than [`MAX_DEPTH`].
pub fn check_depth(d: &XmlDoc) -> Result<()> {
    let mut depth: Vec<usize> = vec![];
    for el in d.elements() {
        depth.push(el.parent.map_or(0, |p| depth[p] + 1));
    }

    // Every node counts, also one without a GUID or with another's. The hierarchy's root is two elements deep: `<layout><hierarchy><root>`.
    let nodes = TwuiIndex::of(d).hierarchy.map(|h| subtree(d, h)).unwrap_or_default();
    match nodes.into_iter().map(|e| depth[e].saturating_sub(2)).max() {
        Some(deepest) if deepest > MAX_DEPTH => {
            Err(format!("its components are nested {deepest} deep; the editor opens layouts of up to {MAX_DEPTH}"))
        }
        _ => Ok(()),
    }
}

/// [`TwuiIndex::version`] of a layout without its index.
pub fn version(d: &XmlDoc) -> Option<u32> {
    TwuiIndex::of(d).version(d)
}

/// [`TwuiIndex::tree`] of a layout without its index.
pub fn tree(d: &XmlDoc) -> Option<TreeNode> {
    TwuiIndex::of(d).tree(d)
}

/// What is wrong with a layout's structure: a component no hierarchy node names, a node without its component (or with two), a node whose
/// name is not its component's.
pub fn problems(d: &XmlDoc) -> Vec<String> {
    let ix = TwuiIndex::of(d);
    let mut out = vec![];
    if ix.layout.is_none() {
        return vec!["no <layout> root".to_owned()];
    }

    if ix.hierarchy.is_none() || ix.components.is_none() {
        out.push("no <hierarchy> or <components>".to_owned());
        return out;
    }

    let els = d.elements();
    let mut count: HashMap<String, usize> = HashMap::new();
    for &e in &els[ix.components.unwrap_or_default()].children {
        if let Some(g) = guid_of(d, e) {
            *count.entry(g).or_default() += 1;
        }
    }

    for &e in &els[ix.components.unwrap_or_default()].children {
        if let Some(g) = guid_of(d, e).filter(|g| !ix.nodes.contains_key(g)) {
            out.push(format!("component <{}> {g} has no hierarchy node", els[e].name));
        }
    }

    let mut nodes: Vec<_> = ix.nodes.iter().collect();
    nodes.sort_by_key(|(_, e)| **e);
    for (g, &e) in nodes {
        match count.get(g) {
            None => out.push(format!("hierarchy node <{}> {g} has no component", els[e].name)),
            Some(&n) if n > 1 => out.push(format!("{n} components for {g}")),
            _ => {
                let c = ix.comps[g];
                if els[c].name != els[e].name {
                    out.push(format!("hierarchy node <{}> {g} names component <{}>", els[e].name, els[c].name));
                }
            }
        }
    }

    out
}

// ---- writing new text

/// The indentation unit of the document: a tab unless it indents with spaces.
fn unit(d: &XmlDoc, near: usize) -> Vec<u8> {
    if d.indent_at(near).contains(&b' ') { b"    ".to_vec() } else { b"\t".to_vec() }
}

/// An element as UIEd writes it, at an indentation: one attribute on the tag's line, else the name alone and each attribute on a line of
/// its own one level deeper. `body` lines (already indented one level deeper) go inside; none: self-closing.
fn element_text(name: &str, attrs: &[(&str, String)], indent: &[u8], unit: &[u8], eol: &[u8], body: Option<&[u8]>) -> Vec<u8> {
    let mut t = indent.to_vec();
    t.push(b'<');
    t.extend_from_slice(name.as_bytes());
    if attrs.len() == 1 {
        t.extend_from_slice(format!(" {}=\"{}\"", attrs[0].0, encode_value(&attrs[0].1, b'"')).as_bytes());
    } else {
        for (k, v) in attrs {
            t.extend_from_slice(eol);
            t.extend_from_slice(indent);
            t.extend_from_slice(unit);
            t.extend_from_slice(format!("{k}=\"{}\"", encode_value(v, b'"')).as_bytes());
        }
    }

    match body {
        None => t.extend_from_slice(b"/>"),
        Some(body) => {
            t.push(b'>');
            t.extend_from_slice(eol);
            t.extend_from_slice(body);
            t.extend_from_slice(indent);
            t.extend_from_slice(format!("</{name}>").as_bytes());
        }
    }

    t.extend_from_slice(eol);
    t
}

/// The length of the numeric character reference (`&#10;`, `&#x1F;`) a text starts with.
fn char_ref(t: &str) -> Option<usize> {
    let body = &t.strip_prefix("&#")?[..t.find(';')? - 2];
    let digits = match body.strip_prefix('x') {
        Some(hex) => hex.bytes().all(|b| b.is_ascii_hexdigit()).then_some(hex),
        None => body.bytes().all(|b| b.is_ascii_digit()).then_some(body),
    }?;
    (!digits.is_empty()).then_some(body.len() + 3)
}

/// A value as UIEd writes it into an attribute quoted with `quote`: `&`, `<`, `>` and the quote as entities, control characters as numeric
/// references. A numeric reference stays one: `XmlDoc` reads it as it stands in the file (`&#10;`, the line breaks of the layouts' texts and
/// comments), so a value read, changed and written keeps it.
pub fn encode_value(value: &str, quote: u8) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(c) = rest.chars().next() {
        let mut len = c.len_utf8();
        match c {
            '&' => match char_ref(rest) {
                Some(n) => {
                    out.push_str(&rest[..n]);
                    len = n;
                }

                None => out.push_str("&amp;"),
            },
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if quote == b'"' => out.push_str("&quot;"),
            '\'' if quote == b'\'' => out.push_str("&apos;"),
            c if c < ' ' => out.push_str(&format!("&#{};", u32::from(c))),
            c => out.push(c),
        }

        rest = &rest[len..];
    }

    out
}

/// Lines re-indented from one indentation to another: each line's leading `from` becomes `to`.
fn reindent(text: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 64);
    for line in text.split_inclusive(|&b| b == b'\n') {
        match line.strip_prefix(from) {
            Some(rest) => {
                out.extend_from_slice(to);
                out.extend_from_slice(rest);
            }

            None => out.extend_from_slice(line),
        }
    }

    out
}

/// Where new last-child lines of `parent` go, and the spans that open a self-closing parent around them: the span to replace and the
/// text before and after the child's lines. The children's indentation comes back too.
struct ChildSlot {
    start: usize,
    end: usize,
    before: Vec<u8>,
    after: Vec<u8>,
    indent: Vec<u8>,
}

fn last_child_slot(d: &XmlDoc, parent: usize) -> Result<ChildSlot> {
    let t = d.original_text();
    let p = &d.elements()[parent];
    let pin = d.indent_at(p.start_off);
    let u = unit(d, p.start_off);
    let eol = d.eol();
    let indent = [&pin[..], &u[..]].concat();
    if let Some(&last) = p.children.last() {
        let (_, le, aligned) = d.element_lines(last);
        if !aligned {
            return Err("the parent's last child does not end its line".to_owned());
        }

        return Ok(ChildSlot { start: le, end: le, before: vec![], after: vec![], indent: d.indent_at(d.elements()[last].start_off) });
    }

    if p.self_closing {
        // `<x a="b"/>` -> `<x a="b">` eol children pin `</x>`: the span from the attributes' end to the element's end.
        let close = t[p.attrs_end..p.end_off].iter().position(|&b| b == b'/').map_or(p.attrs_end, |i| p.attrs_end + i);
        let after = [&pin[..], b"</", p.name.as_bytes(), b">"].concat();
        return Ok(ChildSlot { start: close, end: p.end_off, before: [b">".as_slice(), eol].concat(), after, indent });
    }

    // `<x ...>` (whitespace) `</x>`: the children's lines go after the start tag's line; after comments, in front of the end tag's.
    let end_tag = t[p.start_end..p.end_off].windows(2).rposition(|w| w == b"</").map(|i| p.start_end + i).ok_or("no end tag")?;
    let content = &t[p.start_end..end_tag];
    if content.iter().all(u8::is_ascii_whitespace) {
        return Ok(ChildSlot { start: p.start_end, end: end_tag, before: eol.to_vec(), after: pin, indent });
    }

    if !only_comments(content) {
        return Err("the parent has text content".to_owned());
    }

    let line = end_tag - content.iter().rev().take_while(|b| matches!(b, b' ' | b'\t')).count();
    if t[line - 1] == b'\n' {
        return Ok(ChildSlot { start: line, end: line, before: vec![], after: vec![], indent });
    }

    Ok(ChildSlot { start: end_tag, end: end_tag, before: eol.to_vec(), after: pin, indent })
}

/// Whether a text is nothing but comments and whitespace.
fn only_comments(text: &[u8]) -> bool {
    let mut rest = text.trim_ascii_start();
    while let Some(r) = rest.strip_prefix(b"<!--") {
        let Some(end) = r.windows(3).position(|w| w == b"-->") else { return false };
        rest = r[end + 3..].trim_ascii_start();
    }

    rest.is_empty()
}

/// The spans that cut an element's lines out; when nothing else is in its parent, the parent closes itself instead (`<x .../>`, as UIEd
/// writes a leaf).
fn cut_spans(d: &XmlDoc, e: usize) -> Vec<(usize, usize, Vec<u8>)> {
    let els = d.elements();
    if let Some(p) = els[e].parent
        && els[p].children.len() == 1
        && !els[p].self_closing
    {
        // The rest of the parent: from its start tag to the child, and from there to its end tag (a comment written by hand stays).
        let t = d.original_text();
        let (from, to) = (els[p].start_end, els[p].end_off);
        let after = &t[els[e].end_off..to];
        let end_tag = after.windows(2).rposition(|w| w == b"</").unwrap_or(after.len());
        if [&t[from..els[e].start_off], &after[..end_tag]].iter().all(|x| x.iter().all(u8::is_ascii_whitespace)) {
            return vec![(from - 1, to, b"/>".to_vec())];
        }
    }

    let (s, e2, _) = d.element_lines(e);
    vec![(s, e2, vec![])]
}

/// Every GUID a component and its hierarchy subtree define (`this` and `uniqueguid` values), for a copy to replace.
fn defined_guids(d: &XmlDoc, ix: &TwuiIndex, node: usize, out: &mut Vec<String>) {
    let els = d.elements();
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if let Some(g) = d.get(n, "this") {
            if let Some(&c) = ix.comps.get(&g) {
                let mut cs = vec![c];
                while let Some(x) = cs.pop() {
                    for a in ["this", "uniqueguid"] {
                        if let Some(v) = d.get(x, a)
                            && !v.is_empty()
                            && !out.contains(&v)
                        {
                            out.push(v);
                        }
                    }

                    cs.extend(els[x].children.iter().copied());
                }
            }

            if !out.contains(&g) {
                out.push(g);
            }
        }

        stack.extend(els[n].children.iter().copied());
    }
}

/// A text with every quoted attribute value equal to a mapped GUID replaced (any attribute whose whole value is the GUID, so
/// `currentstate`, `componentimage`, `transition_m_target_state` follow).
fn remap_text(text: &[u8], map: &HashMap<String, String>) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let b = text[i];
        if (b == b'"' || b == b'\'')
            && let Some(len) = text[i + 1..].iter().position(|&c| c == b)
            && let Ok(v) = std::str::from_utf8(&text[i + 1..i + 1 + len])
            && let Some(new) = map.get(v)
        {
            out.push(b);
            out.extend_from_slice(new.as_bytes());
            out.push(b);
            i += len + 2;
            continue;
        }

        out.push(b);
        i += 1;
    }

    out
}

fn ensure_layout(d: &XmlDoc) -> Result<(XmlDoc, TwuiIndex)> {
    let d = d.baked_copy().map_err(|e| e.to_string())?;
    let ix = TwuiIndex::of(&d);
    if ix.hierarchy.is_none() || ix.components.is_none() {
        return Err("not a layout: no <hierarchy> or <components>".to_owned());
    }

    Ok((d, ix))
}

/// The hierarchy node of a GUID. One that several nodes share is refused: which of them is meant is not known.
fn node_of(ix: &TwuiIndex, guid: &str) -> Result<usize> {
    if ix.shared.contains(guid) {
        return Err(format!("several components share the GUID {guid}: give each its own in a text editor first"));
    }

    ix.nodes.get(guid).copied().ok_or_else(|| format!("no component {guid} in the hierarchy"))
}

/// The component element of a GUID, if it is the only one it can be: what an attribute edit changes.
///
/// # Errors
///
/// `<components>` has none, or several components share the GUID.
pub fn component_of(ix: &TwuiIndex, guid: &str) -> Result<usize> {
    node_of(ix, guid)?;
    ix.comps.get(guid).copied().ok_or_else(|| format!("the hierarchy names {guid}, <components> has no such component"))
}

fn replaced(d: &XmlDoc, spans: Vec<(usize, usize, Vec<u8>)>) -> Result<XmlDoc> {
    d.with_spans_replaced(spans).map_err(|e| e.to_string())
}

/// The element name UIEd gives a component's id: lower case, `_` for anything but a letter, a digit or `_`, and a `_` before a digit
/// at the start (`3K_HUD_paragraph-TEST2`: `_3k_hud_paragraph_test2`).
pub fn element_name(id: &str) -> String {
    let mut s: String = id.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
        s.insert(0, '_');
    }

    s
}

// ---- the tree edits

/// The layout with a new component as the last child of `parent`: a hierarchy leaf and a component with one state.
/// Returns it with the new GUID.
pub fn add_child(d: &XmlDoc, parent: &str, id: &str) -> Result<(XmlDoc, String)> {
    let (d, ix) = ensure_layout(d)?;
    let p = node_of(&ix, parent)?;
    let name = element_name(id);
    let (g, state) = (new_guid(), new_guid());
    let eol = d.eol();
    let u = unit(&d, d.elements()[p].start_off);

    let slot = last_child_slot(&d, p)?;
    let leaf = element_text(&name, &[("this", g.clone())], &slot.indent, &u, eol, None);
    let mut spans = vec![(slot.start, slot.end, [slot.before, leaf, slot.after].concat())];

    let cslot = last_child_slot(&d, ix.components.unwrap_or_default())?;
    let ci = &cslot.indent;
    let state_text = element_text(
        "newstate",
        &[
            ("this", state.clone()),
            ("name", "NewState".into()),
            ("width", "100".into()),
            ("height", "40".into()),
            ("interactive", "true".into()),
            ("uniqueguid", state.clone()),
        ],
        &[&ci[..], &u, &u].concat(),
        &u,
        eol,
        None,
    );
    let states = element_text("states", &[], &[&ci[..], &u].concat(), &u, eol, Some(&state_text));
    let comp = element_text(
        &name,
        &[
            ("this", g.clone()),
            ("id", id.to_owned()),
            ("offset", "0.00,0.00".into()),
            ("priority", "100".into()),
            ("uniqueguid", g.clone()),
            ("currentstate", state.clone()),
            ("defaultstate", state),
        ],
        ci,
        &u,
        eol,
        Some(&states),
    );
    spans.push((cslot.start, cslot.end, [cslot.before, comp, cslot.after].concat()));
    Ok((replaced(&d, spans)?, g))
}

/// The layout without a component and everything under it (both sections). The root can't go. The components of a GUID that a node
/// elsewhere has too stay.
pub fn delete(d: &XmlDoc, guid: &str) -> Result<XmlDoc> {
    let (d, ix) = ensure_layout(d)?;
    let n = node_of(&ix, guid)?;
    if Some(n) == ix.root(&d) {
        return Err("the root can't be deleted".to_owned());
    }

    let mut spans = cut_spans(&d, n);
    let (hierarchy, components) = (ix.hierarchy.unwrap_or_default(), ix.components.unwrap_or_default());
    let inside: HashSet<usize> = subtree(&d, n).into_iter().collect();
    let (mut gone, mut stay) = (HashSet::new(), HashSet::new());
    for x in subtree(&d, hierarchy) {
        if let Some(g) = d.get(x, "this") {
            if inside.contains(&x) { &mut gone } else { &mut stay }.insert(g);
        }
    }

    for &c in &d.elements()[components].children {
        if guid_of(&d, c).is_some_and(|g| gone.contains(&g) && !stay.contains(&g)) {
            let (s, e, _) = d.element_lines(c);
            spans.push((s, e, vec![]));
        }
    }

    replaced(&d, spans)
}

/// The layout with a copy of a component and its subtree right after it, every GUID they define replaced (and every attribute naming one
/// of them). Returns it with the copy's GUID.
pub fn duplicate(d: &XmlDoc, guid: &str) -> Result<(XmlDoc, String)> {
    let (d, ix) = ensure_layout(d)?;
    let n = node_of(&ix, guid)?;
    if Some(n) == ix.root(&d) {
        return Err("the root can't be duplicated".to_owned());
    }

    for g in subtree_guids(&d, guid) {
        node_of(&ix, &g)?;
    }

    let mut defined = vec![];
    defined_guids(&d, &ix, n, &mut defined);
    let map: HashMap<String, String> = defined.iter().map(|g| (g.clone(), new_guid())).collect();
    let t = d.original_text();
    let (s, e, aligned) = d.element_lines(n);
    if !aligned {
        return Err("the component does not have its lines to itself".to_owned());
    }

    let mut spans = vec![(e, e, remap_text(&t[s..e], &map))];
    let cslot = last_child_slot(&d, ix.components.unwrap_or_default())?;
    let mut comps = cslot.before.clone();
    for x in subtree(&d, n) {
        if let Some(g) = d.get(x, "this")
            && let Some(&c) = ix.comps.get(&g)
        {
            let (cs, ce, _) = d.element_lines(c);
            comps.extend_from_slice(&remap_text(&t[cs..ce], &map));
        }
    }

    comps.extend_from_slice(&cslot.after);
    spans.push((cslot.start, cslot.end, comps));
    Ok((replaced(&d, spans)?, map[guid].clone()))
}

/// The layout with a component moved under `parent`, before its child `before` (none: last); as it is when the component stands there
/// already. Moving into its own subtree, or the root, is refused. The `<components>` order stays.
pub fn move_node(layout: &XmlDoc, guid: &str, parent: &str, before: Option<&str>) -> Result<XmlDoc> {
    let (d, ix) = ensure_layout(layout)?;
    let n = node_of(&ix, guid)?;
    let p = node_of(&ix, parent)?;
    if Some(n) == ix.root(&d) {
        return Err("the root can't move".to_owned());
    }

    let mut x = Some(p);
    while let Some(y) = x {
        if y == n {
            return Err("a component can't move into itself".to_owned());
        }

        x = d.elements()[y].parent;
    }

    // The sibling to stand before.
    let siblings = &d.elements()[p].children;
    let before = match before {
        None => None,
        Some(b) => {
            let mut hits = siblings.iter().copied().filter(|&c| d.get(c, "this").as_deref() == Some(b));
            let hit = hits.next().ok_or_else(|| format!("{b} is not a child of {parent}"))?;
            if hits.next().is_some() {
                node_of(&ix, b)?;
            }

            Some(hit)
        }
    };
    if let Some(at) = siblings.iter().position(|&c| c == n)
        && (before == Some(n) || before == siblings.get(at + 1).copied())
    {
        return Ok(layout.clone());
    }

    let t = d.original_text();
    let (s, e, aligned) = d.element_lines(n);
    if !aligned {
        return Err("the component does not have its lines to itself".to_owned());
    }

    let old_indent = d.indent_at(d.elements()[n].start_off);
    let mut spans = cut_spans(&d, n);
    let block = |to: &[u8]| reindent(&t[s..e], &old_indent, to);
    match before {
        Some(bn) => {
            let (bs, _, baligned) = d.element_lines(bn);
            if !baligned {
                return Err("the target does not have its lines to itself".to_owned());
            }

            spans.push((bs, bs, block(&d.indent_at(d.elements()[bn].start_off))));
        }

        None => {
            let mut slot = last_child_slot(&d, p)?;
            let lines = block(&slot.indent);
            slot.before.extend_from_slice(&lines);
            slot.before.extend_from_slice(&slot.after);
            spans.push((slot.start, slot.end, slot.before));
        }
    }

    replaced(&d, spans)
}

/// The layout with a component's `id` set (without the spaces around it) and its element renamed in both sections ([`element_name`]);
/// as it is when the component has that id. An empty id is refused.
pub fn rename(layout: &XmlDoc, guid: &str, id: &str) -> Result<XmlDoc> {
    let id = id.trim();
    if id.is_empty() {
        return Err("a component needs a name".to_owned());
    }

    let (d, ix) = ensure_layout(layout)?;
    let n = node_of(&ix, guid)?;
    let c = component_of(&ix, guid)?;
    if d.get(c, "id").as_deref() == Some(id) {
        return Ok(layout.clone());
    }

    let name = element_name(id);
    let t = d.original_text();
    let mut spans = vec![];
    for e in [n, c] {
        let el = &d.elements()[e];
        let start = el.start_off + 1;
        spans.push((start, start + el.name.len(), name.as_bytes().to_vec()));
        if !el.self_closing {
            let end_tag = format!("</{}", el.name);
            let at = t[..el.end_off].windows(end_tag.len()).rposition(|w| w == end_tag.as_bytes()).ok_or("no end tag")?;
            spans.push((at + 2, at + 2 + el.name.len(), name.as_bytes().to_vec()));
        }
    }

    let el = &d.elements()[c];
    spans.push(match el.attrs.iter().find(|a| a.name == "id") {
        Some(a) => (a.value_off, a.value_off + a.value_len, encode_value(id, a.quote).into_bytes()),
        None => (el.attrs_end, el.attrs_end, format!(" id=\"{}\"", encode_value(id, b'"')).into_bytes()),
    });
    replaced(&d, spans)
}

/// The GUIDs of a subtree, the node's first.
pub fn subtree_guids(d: &XmlDoc, guid: &str) -> Vec<String> {
    let ix = TwuiIndex::of(d);
    let Some(&n) = ix.nodes.get(guid) else { return vec![] };
    let mut seen = HashSet::new();
    subtree(d, n).into_iter().filter_map(|x| d.get(x, "this")).filter(|g| seen.insert(g.clone())).collect()
}
