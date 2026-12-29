//! A `.terry` project (docs/re/terry.md): `<project version><scene version>`, a flat list of `<entity id name>` with `<components>`
//! (one element per component: `ECTransform`, `ECRectangle`, `ECBattleCatchmentArea`, ...) and `<children>` (`<child id/>`). The text is
//! a lossless [`XmlDoc`]: an unedited project saves byte for byte and an edit rewrites only its attribute's value. This module indexes
//! the entities; their components are read from the document by name.
//!
//! Positions (`ECTransform position="x y z"`) are metres from the map's centre, x east, z north (256 a cell: docs/re/terry.md), relative
//! to the transform parent's: the entity whose `ECTransform` lists it in its own `<children>`. That is not the entity tree (`<entity>`'s
//! `<children>`): a BCA's entity children are its `Catchment Region` and its deployment zones, its transform's only the region, and the
//! zones' regions are placed on the map itself (`DZR 0` at -105150 under a BCA at -104192; BOB's deployment files agree). A polyline's point (x, y) is at (x, z) + its entity's position (checked against BOB's deployment files: the
//! points come out shifted by the tile's centre, y as z). No vanilla entity is turned or scaled (`rotation="0 0 0"`, `scale="1 1 1"`
//! on all of the campaign battle map's 52 016 transforms), so the shapes are read as translated only.
//!
//! Structural edits (an entity added or removed) are text splices of the document ([`XmlSplice`]): small, exact undo records.

use std::collections::{HashMap, HashSet};

use wce_formats::xml_doc::{XmlDoc, XmlError, XmlSplice};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerryEntity {
    /// Its `<entity>` element.
    pub elem: usize,

    /// The `id` attribute (hexadecimal in the file).
    pub id: u64,
    pub name: String,

    /// (component name, its element), in the file's order.
    pub components: Vec<(String, usize)>,

    /// The children's ids.
    pub children: Vec<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct TerryProject {
    pub doc: XmlDoc,
    pub entities: Vec<TerryEntity>,
    by_id: HashMap<u64, usize>,
    parents: HashMap<u64, u64>,
    transform_parents: HashMap<u64, u64>,
    transform_children: HashMap<u64, Vec<u64>>,

    /// [`Self::take_touched`].
    touched: Vec<u64>,
}

/// What an entity is, by its components (Terry's creation modes make these).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntityKind {
    /// A battle catchment area (`ECBattleCatchmentArea`) and its type.
    Bca(String),
    /// A BCA's `Catchment Region` (a rectangle child).
    CatchmentRegion,
    DeploymentZone,
    DeploymentRegion,

    /// A prop (`ECPropMesh` with its `ECMesh`): its model.
    Prop(String),

    /// A VFX (`ECVFX`): its effect.
    Vfx(String),

    /// An environment volume (`ECEnvironmentVolume`): its lighting file.
    EnvironmentVolume(String),
    Other,
}

impl EntityKind {
    pub fn name(&self) -> String {
        match self {
            Self::Bca(t) => format!("battle catchment area ({t})"),
            Self::CatchmentRegion => "catchment region".to_owned(),
            Self::DeploymentZone => "deployment zone".to_owned(),
            Self::DeploymentRegion => "deployment zone region".to_owned(),
            Self::Prop(_) => "prop".to_owned(),
            Self::Vfx(_) => "VFX".to_owned(),
            Self::EnvironmentVolume(_) => "environment volume".to_owned(),
            Self::Other => "entity".to_owned(),
        }
    }
}

/// Numbers of an attribute ("x y z").
fn numbers(v: &str) -> Vec<f64> {
    v.split_whitespace().filter_map(|t| t.parse().ok()).collect()
}

/// A number as Terry writes it (up to 9 significant digits, no trailing zeros).
pub fn number_text(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }

    let mut t = format!("{v:.9}");
    let digits = v.abs().log10().floor() as i32 + 1;
    if digits > 0 {
        t = format!("{v:.prec$}", prec = (9 - digits).max(0) as usize);
    }

    if t.contains('.') {
        t = t.trim_end_matches('0').trim_end_matches('.').to_owned();
    }

    t
}

impl TerryProject {
    /// # Errors
    ///
    /// The text is not XML.
    pub fn parse(bytes: Vec<u8>) -> Result<Self, XmlError> {
        let doc = XmlDoc::parse(bytes)?;
        let mut p = Self { doc, ..Default::default() };
        p.index();
        Ok(p)
    }

    fn index(&mut self) {
        self.entities = self.scene_elements().into_iter().map(|e| self.read_entity(e)).collect();
        self.number();
        (self.parents, self.transform_parents, self.transform_children) = Default::default();
        for i in 0..self.entities.len() {
            self.link(i);
        }
    }

    /// The scene's `<entity>` elements, in the file's order.
    fn scene_elements(&self) -> Vec<usize> {
        let elems = self.doc.elements();
        let scene = self.doc.roots().iter().flat_map(|&r| elems[r].children.iter().copied()).find(|&e| elems[e].name == "scene");
        scene.map_or_else(Vec::new, |s| elems[s].children.iter().copied().filter(|&e| elems[e].name == "entity").collect())
    }

    /// An element's `id`.
    fn id_of(&self, elem: usize) -> Option<u64> {
        let a = self.doc.find_attr(elem, "id")?;
        u64::from_str_radix(std::str::from_utf8(self.doc.attr_raw(elem, a)).ok()?, 16).ok()
    }

    fn read_entity(&self, elem: usize) -> TerryEntity {
        let elems = self.doc.elements();
        let name = self.doc.get(elem, "name").unwrap_or_default();
        let mut ent = TerryEntity { elem, id: self.id_of(elem).unwrap_or(0), name, ..Default::default() };
        for &c in &elems[elem].children {
            match elems[c].name.as_str() {
                "components" => ent.components = elems[c].children.iter().map(|&k| (elems[k].name.clone(), k)).collect(),
                "children" => ent.children = elems[c].children.iter().filter_map(|&k| self.id_of(k)).collect(),
                _ => {}
            }
        }
        ent
    }

    fn number(&mut self) {
        self.by_id = self.entities.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    }

    /// Notes whose parent an entity is.
    fn link(&mut self, i: usize) {
        let e = &self.entities[i];
        self.parents.extend(e.children.iter().map(|&c| (c, e.id)));
        let Some(t) = self.component(e, "ECTransform") else { return };
        let elems = self.doc.elements();
        let kids = elems[t].children.iter().filter(|&&c| elems[c].name == "children").flat_map(|&c| elems[c].children.iter());
        let kids: Vec<u64> = kids.filter_map(|&k| self.id_of(k)).collect();
        if !kids.is_empty() {
            self.transform_parents.extend(kids.iter().map(|&k| (k, e.id)));
            self.transform_children.insert(e.id, kids);
        }
    }

    /// Follows an edit of the document that added, took away or changed the entities `touched` and left every other as it was: those are
    /// read, the rest only follow their elements' new numbers. A scene of thousands is not read again for one entity.
    fn follow(&mut self, touched: &[u64]) {
        let set: HashSet<u64> = touched.iter().copied().collect();
        let mut old = std::mem::take(&mut self.entities).into_iter().filter(|e| !set.contains(&e.id));
        let mut new = Vec::with_capacity(old.size_hint().1.unwrap_or(0) + touched.len());
        for elem in self.scene_elements() {
            let id = self.id_of(elem).unwrap_or(0);
            if set.contains(&id) {
                new.push(self.read_entity(elem));
                continue;
            }

            let Some(mut e) = old.next().filter(|e| e.id == id) else { return self.index() };
            if e.elem != elem {
                for (_, c) in &mut e.components {
                    *c = *c + elem - e.elem;
                }
                e.elem = elem;
            }
            new.push(e);
        }
        if old.next().is_some() {
            return self.index();
        }

        self.entities = new;
        self.number();
        for map in [&mut self.parents, &mut self.transform_parents] {
            map.retain(|_, parent| !set.contains(parent));
        }
        for id in &set {
            self.transform_children.remove(id);
        }
        for id in &set {
            if let Some(&i) = self.by_id.get(id) {
                self.link(i);
            }
        }
    }

    /// Whether what is kept of the entities is what the document has (for tests).
    pub fn check(&self) -> bool {
        let mut fresh = self.clone();
        fresh.index();
        fresh.entities == self.entities
            && fresh.by_id == self.by_id
            && fresh.parents == self.parents
            && fresh.transform_parents == self.transform_parents
            && fresh.transform_children == self.transform_children
    }

    /// The entities the edits since the last call added, took away or changed (`insert_entities`, `remove_entities`, ...): what a
    /// [`Self::redo`] or [`Self::undo`] of their splices needs to know.
    pub fn take_touched(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.touched)
    }

    /// Entities with all that hangs from them, as their children or as what their `ECTransform` moves.
    pub fn with_descendants(&self, ids: impl IntoIterator<Item = u64>) -> HashSet<u64> {
        let mut out = HashSet::new();
        let mut todo: Vec<u64> = ids.into_iter().collect();
        while let Some(id) = todo.pop() {
            if out.insert(id) {
                todo.extend(self.entity(id).into_iter().flat_map(|e| e.children.iter()));
                todo.extend(self.transform_children.get(&id).into_iter().flatten());
            }
        }
        out
    }

    /// The entity an entity's position is relative to (its parent's `ECTransform` lists it).
    pub fn transform_parent_of(&self, id: u64) -> Option<u64> {
        self.transform_parents.get(&id).copied()
    }

    /// Sets an attribute of the `<entity>` element itself (its name).
    pub fn set_entity_attr(&mut self, id: u64, attr: &str, value: &str) {
        let Some(&i) = self.by_id.get(&id) else { return };
        self.doc.set(self.entities[i].elem, attr, value);
        match attr {
            "name" => value.clone_into(&mut self.entities[i].name),
            _ => self.index(),
        }
    }

    /// Where an entity is among the scene's.
    pub fn place_of(&self, id: u64) -> Option<usize> {
        self.by_id.get(&id).copied()
    }

    pub fn save(&self) -> Vec<u8> {
        self.doc.save()
    }

    pub fn entity(&self, id: u64) -> Option<&TerryEntity> {
        self.by_id.get(&id).map(|&i| &self.entities[i])
    }

    pub fn parent_of(&self, id: u64) -> Option<u64> {
        self.parents.get(&id).copied()
    }

    /// What an entity is.
    pub fn kind(&self, e: &TerryEntity) -> EntityKind {
        let has = |n: &str| e.components.iter().any(|(c, _)| c == n);
        if let Some(c) = self.component(e, "ECBattleCatchmentArea") {
            return EntityKind::Bca(self.doc.get(c, "catchment_type").unwrap_or_default());
        }

        let attr = |c: &str, a: &str| self.component(e, c).and_then(|k| self.doc.get(k, a)).unwrap_or_default();
        if has("ECPropMesh") {
            return EntityKind::Prop(attr("ECMesh", "model_path"));
        }

        if has("ECVFX") {
            return EntityKind::Vfx(attr("ECVFX", "vfx"));
        }

        if has("ECEnvironmentVolume") {
            return EntityKind::EnvironmentVolume(attr("ECEnvironmentVolume", "lighting_file"));
        }

        if has("ECDeploymentZone") {
            EntityKind::DeploymentZone
        } else if has("ECDeploymentZoneRegion") {
            EntityKind::DeploymentRegion
        } else if has("ECRectangle")
            && self.parent_of(e.id).and_then(|p| self.entity(p)).is_some_and(|p| self.component(p, "ECBattleCatchmentArea").is_some())
        {
            EntityKind::CatchmentRegion
        } else {
            EntityKind::Other
        }
    }

    /// An entity's position relative to its parent (metres), none without a transform.
    pub fn local_position(&self, e: &TerryEntity) -> Option<[f64; 3]> {
        let t = self.component(e, "ECTransform")?;
        let v = numbers(&self.doc.get(t, "position")?);
        (v.len() == 3).then(|| [v[0], v[1], v[2]])
    }

    /// An entity's position on the map: its own added to its transform ancestors' (an entity without a transform: its transform parent's).
    pub fn world_position(&self, id: u64) -> [f64; 3] {
        let mut p = [0.0; 3];
        let mut at = Some(id);
        let mut guard = 0;
        while let Some(i) = at.filter(|_| guard < 64) {
            if let Some(l) = self.entity(i).and_then(|e| self.local_position(e)) {
                p = [p[0] + l[0], p[1] + l[1], p[2] + l[2]];
            }

            at = self.transform_parent_of(i);
            guard += 1;
        }

        p
    }

    /// An `ECRectangle`'s width and height (metres, centred on the entity).
    pub fn rectangle(&self, e: &TerryEntity) -> Option<[f64; 2]> {
        let c = self.component(e, "ECRectangle")?;
        Some([self.doc.get(c, "width")?.parse().ok()?, self.doc.get(c, "height")?.parse().ok()?])
    }

    /// An `ECPolyline`'s points (x, z offsets from the entity, metres) and whether it is closed.
    pub fn polyline(&self, e: &TerryEntity) -> Option<(Vec<[f64; 2]>, bool)> {
        let c = self.component(e, "ECPolyline")?;
        let elems = self.doc.elements();
        let line = elems[c].children.iter().copied().find(|&k| elems[k].name == "polyline")?;
        let closed = self.doc.get(line, "closed").is_some_and(|v| v == "true");
        let pts = elems[line]
            .children
            .iter()
            .filter(|&&k| elems[k].name == "point")
            .filter_map(|&k| Some([self.doc.get(k, "x")?.parse().ok()?, self.doc.get(k, "y")?.parse().ok()?]))
            .collect();
        Some((pts, closed))
    }

    /// Sets an attribute of an entity's component; its value before (none: no such entity, component or attribute).
    pub fn set_attr(&mut self, id: u64, component: &str, attr: &str, value: &str) -> Option<String> {
        let e = self.entity(id)?;
        let c = self.component(e, component)?;
        let before = self.doc.get(c, attr)?;
        self.doc.set(c, attr, value);
        Some(before)
    }

    /// Lists `child` in `parent`'s entity `<children>` (opening a `<children/>`). The splices that did it.
    pub fn add_child(&mut self, parent: u64, child: u64) -> Result<Vec<XmlSplice>, XmlError> {
        self.doc.bake_pending()?;
        let mark = self.doc.journal_mark();
        let (eol, indent) = self.style();
        let step = if indent.len() >= 8 { indent[..indent.len() / 2].to_owned() } else { "    ".to_owned() };
        let e = self.entity(parent).ok_or_else(|| XmlError::Edit("no such entity".to_owned()))?;
        let elems = self.doc.elements();
        let c = elems[e.elem]
            .children
            .iter()
            .copied()
            .find(|&k| elems[k].name == "children")
            .ok_or_else(|| XmlError::Edit("no <children>".to_owned()))?;
        let el = &elems[c];
        let line = format!("{indent}{step}{step}<child id=\"{child:x}\"/>{eol}");
        if el.self_closing {
            let text = format!(">{eol}{line}{indent}{step}</children>");
            self.doc.splice(el.attrs_end, el.start_end - el.attrs_end, text.as_bytes())?;
        } else {
            let t = self.doc.original_text();
            let close = el.end_off - "</children>".len();
            let ls = t[..close].iter().rposition(|&b| b == b'\n').map_or(close, |p| p + 1);
            self.doc.splice(ls, 0, line.as_bytes())?;
        }

        let out = self.doc.journal_since(mark);
        self.follow(&[parent, child]);
        self.touched.extend([parent, child]);
        Ok(out)
    }

    /// An unused entity id (one past the largest).
    pub fn next_id(&self) -> u64 {
        self.entities.iter().map(|e| e.id).max().map_or(0x1_0000_0000_0000, |m| m + 1)
    }

    /// The text's line ending and the scene's entity indent (as the kit writes: CRLF or LF, eight spaces).
    fn style(&self) -> (&'static str, String) {
        let t = self.doc.original_text();
        let eol = if t.windows(2).any(|w| w == b"\r\n") { "\r\n" } else { "\n" };
        let indent = self.entities.first().map_or_else(
            || "        ".to_owned(),
            |e| {
                let off = self.doc.elements()[e.elem].start_off;
                let ls = t[..off].iter().rposition(|&c| c == b'\n').map_or(0, |p| p + 1);
                // What is before it on its line may be other elements.
                let blank = t[ls..off].iter().take_while(|c| c.is_ascii_whitespace()).count();
                String::from_utf8_lossy(&t[ls..ls + blank]).into_owned()
            },
        );

        (eol, indent)
    }

    /// Adds entities (their XML, `{eol}` for the line ending, `{i}` for one indent step: the text indented as a scene's entities are) at
    /// the scene's end. The splices that did it (empty on failure).
    pub fn insert_entities(&mut self, xml: &str) -> Result<Vec<XmlSplice>, XmlError> {
        self.doc.bake_pending()?;
        let mark = self.doc.journal_mark();

        // An old project (`<project version="2"><scene version="3">`, the kit's empty ones) is written as Terry writes one with entities,
        // version 3 and 10: BOB's `Terry file` fails on entities under the old header (exit 1, no message).
        let elems = self.doc.elements();
        let root = self.doc.roots().iter().copied().find(|&r| elems[r].name == "project");
        let scene_el = root.and_then(|r| elems[r].children.iter().copied().find(|&e| elems[e].name == "scene"));
        let old = |e: usize, min: u32| self.doc.get(e, "version").and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v < min);
        let (old_project, old_scene) = (root.is_some_and(|r| old(r, 3)), scene_el.is_some_and(|s| old(s, 10)));
        if let (true, Some(r)) = (old_project, root) {
            self.doc.set(r, "version", "3");
        }

        if let (true, Some(s)) = (old_scene, scene_el) {
            self.doc.set(s, "version", "10");
        }

        self.doc.bake_pending()?;
        let (eol, indent) = self.style();
        let step = if indent.len() >= 8 { &indent[..indent.len() / 2] } else { "    " };
        let body: String = xml.lines().map(|l| format!("{indent}{}{eol}", l.replace("{i}", step))).collect();
        let elems = self.doc.elements();
        let scene = self
            .doc
            .roots()
            .iter()
            .flat_map(|&r| elems[r].children.iter().copied())
            .find(|&e| elems[e].name == "scene")
            .ok_or_else(|| XmlError::Edit("no scene".to_owned()))?;
        let el = &elems[scene];
        if el.self_closing {
            // `<scene version="10"/>` (an empty project) opened: the tag's `/>` becomes `>`, the entities, then `</scene>` at the scene's indent.
            let t = self.doc.original_text();
            let ls = t[..el.start_off].iter().rposition(|&c| c == b'\n').map_or(0, |p| p + 1);
            let scene_indent = String::from_utf8_lossy(&t[ls..el.start_off]).into_owned();
            let text = format!(">{eol}{body}{scene_indent}</scene>");
            let (pos, len) = (el.attrs_end, el.start_end - el.attrs_end);
            self.doc.splice(pos, len, text.as_bytes())?;
        } else {
            let t = self.doc.original_text();
            let close = el.end_off - "</scene>".len();
            // Before the end tag's line; before the tag itself where that line has more on it.
            let ls = t[..close].iter().rposition(|&c| c == b'\n').map_or(close, |p| p + 1);
            let own_line = t[ls..close].iter().all(u8::is_ascii_whitespace);
            self.doc.splice(if own_line { ls } else { close }, 0, body.as_bytes())?;
        }

        let out = self.doc.journal_since(mark);
        // The new ones are the last: those past the ones there were.
        let new: Vec<u64> = self.scene_elements().iter().skip(self.entities.len()).filter_map(|&e| self.id_of(e)).collect();
        self.follow(&new);
        self.touched.extend(new);
        Ok(out)
    }

    /// Replaces an `ECPolyline`'s points (x, z offsets from the entity, metres): the `<point>` lines between `<polyline>` and its end tag
    /// written again in the first point's indent (the file's line ending), the rest of the file as it was. The splices that did it.
    pub fn set_polyline(&mut self, id: u64, pts: &[[f64; 2]]) -> Result<Vec<XmlSplice>, XmlError> {
        self.doc.bake_pending()?;
        let missing = || XmlError::Edit("no polyline".to_owned());
        let e = self.entity(id).ok_or_else(missing)?;
        let c = self.component(e, "ECPolyline").ok_or_else(missing)?;
        let elems = self.doc.elements();
        let line = elems[c].children.iter().copied().find(|&k| elems[k].name == "polyline").ok_or_else(missing)?;
        let el = &elems[line];
        if el.self_closing {
            return Err(XmlError::Edit("a polyline without points".to_owned()));
        }

        let t = self.doc.original_text();
        let indent_of = |off: usize| {
            let ls = t[..off].iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
            String::from_utf8_lossy(&t[ls..off]).into_owned()
        };

        let (eol, _) = self.style();
        let own = indent_of(el.start_off);
        let first = el.children.iter().copied().find(|&k| elems[k].name == "point");
        let step = if own.contains('\t') { "\t".to_owned() } else { "    ".to_owned() };
        let point_indent = first.map_or_else(|| format!("{own}{step}"), |k| indent_of(elems[k].start_off));
        let mut text = String::from(eol);
        for q in pts {
            text += &format!("{point_indent}<point x=\"{}\" y=\"{}\"/>{eol}", number_text(q[0]), number_text(q[1]));
        }

        text += &own;
        let close = el.end_off - "</polyline>".len();
        let (pos, len) = (el.start_end, close - el.start_end);
        let mark = self.doc.journal_mark();
        self.doc.splice(pos, len, text.as_bytes())?;
        let out = self.doc.journal_since(mark);
        self.follow(&[id]);
        self.touched.push(id);
        Ok(out)
    }

    /// Removes entities, their descendants and every `<child id>` naming them. The splices that did it.
    pub fn remove_entities(&mut self, ids: &[u64]) -> Result<Vec<XmlSplice>, XmlError> {
        self.doc.bake_pending()?;
        let mark = self.doc.journal_mark();
        let mut gone: HashSet<u64> = HashSet::new();
        let mut todo: Vec<u64> = ids.to_vec();
        while let Some(id) = todo.pop() {
            if gone.insert(id)
                && let Some(e) = self.entity(id)
            {
                todo.extend(e.children.iter().copied());
            }
        }

        // The entities' elements and the references to them.
        let elems = self.doc.elements();
        let mut doomed: Vec<usize> = gone.iter().filter_map(|&id| self.entity(id).map(|e| e.elem)).collect();
        let is_ref = |k: usize| elems[k].name == "child" && self.id_of(k).is_some_and(|i| gone.contains(&i));
        doomed.extend((0..elems.len()).filter(|&k| is_ref(k)));
        doomed.sort_unstable();
        doomed.dedup();

        // An element inside another doomed one goes with it.
        let inside = |k: usize| {
            let mut p = elems[k].parent;
            while let Some(q) = p {
                if doomed.binary_search(&q).is_ok() {
                    return true;
                }

                p = elems[q].parent;
            }

            false
        };

        // The entities that list one of them change too.
        let parents: Vec<u64> = gone
            .iter()
            .flat_map(|id| [self.parents.get(id), self.transform_parents.get(id)])
            .flatten()
            .copied()
            .filter(|p| !gone.contains(p))
            .collect();
        let top: Vec<usize> = doomed.iter().copied().filter(|&k| !inside(k)).collect();
        self.doc.remove_elements_inplace(&top)?;
        gone.extend(parents);
        let gone: Vec<u64> = gone.into_iter().collect();
        let out = self.doc.journal_since(mark);
        self.follow(&gone);
        self.touched.extend(gone);
        Ok(out)
    }

    /// Marks entities as the generator's own or not (`ECProcedural`, whose `active` Terry goes by): the component switched on or off, or
    /// added where there is none to switch on. The splices that did it.
    pub fn set_generated(&mut self, ids: &[u64], on: bool) -> Result<Vec<XmlSplice>, XmlError> {
        self.doc.bake_pending()?;
        let mark = self.doc.journal_mark();
        let (mut bare, mut touched) = (vec![], vec![]);
        for &id in ids {
            let Some(e) = self.entity(id) else { continue };
            match self.component(e, "ECProcedural") {
                Some(c) if (self.doc.get(c, "active").as_deref() != Some("false")) != on => {
                    self.doc.set(c, "active", if on { "true" } else { "false" });
                    touched.push(id);
                }
                None if on => bare.extend(e.components.last().map(|&(_, c)| (c, id))),
                _ => {}
            }
        }

        self.doc.bake_pending()?;
        // After their last component, the last entity first: the elements before keep their numbers.
        bare.sort_unstable();
        let (eol, _) = self.style();
        for &(c, id) in bare.iter().rev() {
            let t = self.doc.original_text();
            let el = &self.doc.elements()[c];
            let ls = t[..el.start_off].iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
            let before = &t[ls..el.start_off];
            let own_line = before.iter().all(u8::is_ascii_whitespace);
            let lead = if own_line { format!("{eol}{}", String::from_utf8_lossy(before)) } else { String::new() };
            let at = el.end_off;
            self.doc.splice(at, 0, format!("{lead}<ECProcedural active=\"true\"/>").as_bytes())?;
            touched.push(id);
        }

        let out = self.doc.journal_since(mark);
        self.follow(&touched);
        self.touched.extend(touched);
        Ok(out)
    }

    /// An entity's XML and its descendants' (each `<entity>` element's text as the file has it, without the indent of its first line).
    pub fn entity_text(&self, id: u64) -> Vec<(u64, String)> {
        let mut out = vec![];
        let mut todo = vec![id];
        while let Some(i) = todo.pop() {
            let Some(e) = self.entity(i) else { continue };
            let el = &self.doc.elements()[e.elem];
            out.push((i, String::from_utf8_lossy(&self.doc.text_of_range(el.start_off, el.end_off)).into_owned()));
            todo.extend(e.children.iter().rev().copied());
        }

        out
    }

    /// Applies recorded splices again (redo); `touched`: the entities they touch ([`Self::take_touched`]).
    pub fn redo(&mut self, splices: &[XmlSplice], touched: &[u64]) {
        for s in splices {
            let _ = self.doc.apply_splice(s);
        }

        self.follow(touched);
    }

    /// Takes recorded splices back (undo), as [`Self::redo`].
    pub fn undo(&mut self, splices: &[XmlSplice], touched: &[u64]) {
        for s in splices.iter().rev() {
            let _ = self.doc.unapply_splice(s);
        }

        self.follow(touched);
    }

    /// The element of an entity's component.
    pub fn component(&self, ent: &TerryEntity, name: &str) -> Option<usize> {
        ent.components.iter().find(|(n, _)| n == name).map(|&(_, e)| e)
    }

    /// The entities with a component.
    pub fn with_component<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a TerryEntity> + 'a {
        self.entities.iter().filter(move |e| e.components.iter().any(|(n, _)| n == name))
    }
}

#[cfg(test)]
fn tests_text() -> &'static str {
    tests::TEXT
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const TEXT: &str = r#"<project version="3">
    <scene version="10">
        <entity id="140532c302f8fd6" name="Thermopylae">
            <components>
                <ECRectangle width="2048" height="2048" active="true"/>
                <ECTransform rotation="0 0 0" scale="1 1 1" active="true" position="-31744 26.9883385 -13568">
                    <children>
                        <child id="140532c302f8fd7"/>
                    </children>
                </ECTransform>
                <ECBattleCatchmentArea catchment_type="land_normal" active="true"/>
            </components>
            <children>
                <child id="140532c302f8fd7"/>
            </children>
        </entity>
        <entity id="140532c302f8fd7" name="Catchment Region">
            <components>
                <ECRectangle width="3434.16406" height="3352.6875" active="true"/>
            </components>
            <children/>
        </entity>
    </scene>
</project>
"#;

    #[test]
    fn index_and_edit() {
        let mut p = TerryProject::parse(TEXT.as_bytes().to_vec()).expect("xml");
        assert_eq!(p.save(), TEXT.as_bytes());
        assert_eq!(p.entities.len(), 2);
        let bca = p.with_component("ECBattleCatchmentArea").next().expect("a BCA").clone();
        assert_eq!(bca.name, "Thermopylae");
        assert_eq!(bca.children, vec![0x1_4053_2c30_2f8f_d7]);
        assert_eq!(p.entity(bca.children[0]).map(|e| e.name.as_str()), Some("Catchment Region"));
        let t = p.component(&bca, "ECBattleCatchmentArea").expect("component");
        p.doc.set(t, "catchment_type", "land_ambush");
        assert_eq!(p.save(), TEXT.replace("catchment_type=\"land_normal\"", "catchment_type=\"land_ambush\"").as_bytes());
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;

    const EMPTY: &str = "<project version=\"3\">\r\n    <scene version=\"10\"/>\r\n</project>\r\n";

    fn bca(id: u64) -> String {
        format!(
            "<entity id=\"{id:x}\" name=\"new\">\n{{i}}<components>\n{{i}}{{i}}<ECRectangle width=\"2048\" height=\"2048\" active=\"true\"/>\n{{i}}{{i}}<ECTransform rotation=\"0 0 0\" scale=\"1 1 1\" active=\"true\" position=\"256 0 -512\"/>\n{{i}}{{i}}<ECBattleCatchmentArea catchment_type=\"land_normal\" active=\"true\"/>\n{{i}}</components>\n{{i}}<children/>\n</entity>"
        )
    }

    #[test]
    fn insert_into_an_empty_scene_and_back() {
        let mut p = TerryProject::parse(EMPTY.as_bytes().to_vec()).expect("xml");
        let s = p.insert_entities(&bca(0x10)).expect("inserted");
        let text = String::from_utf8(p.save()).expect("utf8");
        assert!(text.starts_with("<project version=\"3\">\r\n    <scene version=\"10\">\r\n        <entity id=\"10\" name=\"new\">\r\n            <components>\r\n"), "{text}");
        assert!(text.ends_with("        </entity>\r\n    </scene>\r\n</project>\r\n"), "{text}");
        assert_eq!(p.entities.len(), 1);
        assert_eq!(p.world_position(0x10), [256.0, 0.0, -512.0]);
        assert_eq!(p.kind(&p.entities[0]), EntityKind::Bca("land_normal".to_owned()));
        assert!(p.check());
        let touched = p.take_touched();
        p.undo(&s, &touched);
        assert!(p.check());
        assert_eq!(p.save(), EMPTY.as_bytes());
        assert!(p.entities.is_empty());
        p.redo(&s, &touched);
        assert!(p.check());
        assert_eq!(String::from_utf8(p.save()).expect("utf8"), text);
    }

    /// A file without a line for each element: the new entity goes in the scene, before its end tag.
    #[test]
    fn insert_into_a_scene_on_one_line() {
        let mut p = TerryProject::parse(EMPTY.as_bytes().to_vec()).expect("xml");
        p.insert_entities(&bca(0x10)).expect("inserted");
        let text: String = String::from_utf8(p.save()).expect("utf8").lines().map(str::trim).collect();
        let mut p = TerryProject::parse(text.clone().into_bytes()).expect("xml");
        let s = p.insert_entities(&bca(0x11)).expect("inserted");
        assert_eq!(p.entities.iter().map(|e| e.id).collect::<Vec<_>>(), [0x10, 0x11]);
        assert!(p.check());
        let touched = p.take_touched();
        p.undo(&s, &touched);
        assert_eq!(String::from_utf8(p.save()).expect("utf8"), text);
    }

    #[test]
    fn an_old_project_gets_terrys_versions() {
        let old = "<project version=\"2\">
    <scene version=\"3\"/>
</project>
";
        let mut p = TerryProject::parse(old.as_bytes().to_vec()).expect("xml");
        let s = p.insert_entities(&bca(0x10)).expect("inserted");
        let text = String::from_utf8(p.save()).expect("utf8");
        assert!(
            text.starts_with(
                "<project version=\"3\">
    <scene version=\"10\">
        <entity id=\"10\""
            ),
            "{text}"
        );
        assert!(p.check());
        let touched = p.take_touched();
        p.undo(&s, &touched);
        assert!(p.check());
        assert_eq!(p.save(), old.as_bytes());
    }

    #[test]
    fn remove_takes_children_and_references() {
        let mut p = TerryProject::parse(super::tests_text().as_bytes().to_vec()).expect("xml");
        let before = p.save();
        assert_eq!(p.world_position(0x1_4053_2c30_2f8f_d7), [-31744.0, 26.9883385, -13568.0]);
        let s = p.insert_entities(&bca(0x99)).expect("inserted");
        let s2 = p.remove_entities(&[0x1_4053_2c30_2f8f_d6]).expect("removed");
        assert_eq!(p.entities.len(), 1);
        assert!(!String::from_utf8_lossy(&p.save()).contains("140532c302f8fd7"), "the child and every reference go");
        assert!(p.check());
        let touched = p.take_touched();
        p.undo(&s2, &touched);
        assert!(p.check());
        p.undo(&s, &touched);
        assert!(p.check());
        assert_eq!(p.save(), before);
        assert_eq!(p.entities.len(), 2);
    }

    #[test]
    fn a_zone_under_a_bca() {
        let mut p = TerryProject::parse(super::tests_text().as_bytes().to_vec()).expect("xml");
        let before = p.save();
        let zone = "<entity id=\"77\" name=\"DZ 0/0\">\n{i}<components>\n{i}{i}<ECDeploymentZone alliance_id=\"0\" active=\"true\"/>\n{i}</components>\n{i}<children/>\n</entity>";
        let mut s = p.insert_entities(zone).expect("inserted");
        s.extend(p.add_child(0x1_4053_2c30_2f8f_d6, 0x77).expect("child"));
        assert_eq!(p.parent_of(0x77), Some(0x1_4053_2c30_2f8f_d6));
        assert_eq!(p.transform_parent_of(0x77), None, "a zone is no transform child");
        assert_eq!(p.transform_parent_of(0x1_4053_2c30_2f8f_d7), Some(0x1_4053_2c30_2f8f_d6));
        assert_eq!(p.world_position(0x77), [0.0; 3]);
        assert!(p.check());
        let touched = p.take_touched();
        p.undo(&s, &touched);
        assert!(p.check());
        assert_eq!(p.save(), before);
    }

    #[test]
    fn numbers_as_terry_writes_them() {
        assert_eq!(number_text(-31744.0), "-31744");
        assert_eq!(number_text(26.988338470458984), "26.9883385");
        assert_eq!(number_text(3434.164_06), "3434.16406");
        assert_eq!(number_text(0.5), "0.5");
    }

    #[test]
    fn a_polylines_points_rewritten_and_back() {
        let mut p = TerryProject::parse(super::tests_text().as_bytes().to_vec()).expect("xml");
        let region = "<entity id=\"20\" name=\"DZR 0\">\n{i}<components>\n{i}{i}<ECDeploymentZoneRegion active=\"true\" region_type=\"DZRT_ADDITIVE\"/>\n\
{i}{i}<ECPolyline active=\"true\">\n{i}{i}{i}<polyline closed=\"true\">\n{i}{i}{i}{i}<point x=\"0\" y=\"0\"/>\n{i}{i}{i}{i}<point x=\"100\" y=\"0\"/>\n\
{i}{i}{i}{i}<point x=\"100\" y=\"-50\"/>\n{i}{i}{i}</polyline>\n{i}{i}</ECPolyline>\n{i}{i}<ECTransform rotation=\"0 0 0\" scale=\"1 1 1\" active=\"true\" position=\"10 0 20\"/>\n\
{i}</components>\n{i}<children/>\n</entity>";
        p.insert_entities(region).expect("inserted");
        let before = p.save();
        let s = p.set_polyline(0x20, &[[0.0, 0.0], [120.5, 0.0], [120.5, -60.0], [0.0, -60.0]]).expect("set");
        let e = p.entity(0x20).expect("the region").clone();
        assert_eq!(p.polyline(&e), Some((vec![[0.0, 0.0], [120.5, 0.0], [120.5, -60.0], [0.0, -60.0]], true)));
        let text = String::from_utf8(p.save()).expect("utf-8");
        assert!(text.contains("                        <point x=\"120.5\" y=\"-60\"/>\n                        <point x=\"0\" y=\"-60\"/>\n                    </polyline>"));
        assert!(p.check());
        let touched = p.take_touched();
        p.undo(&s, &touched);
        assert!(p.check());
        assert_eq!(p.save(), before);
    }

    /// Every edit, its undo and its redo leaves what a fresh read of the file gives, wherever in the scene it is.
    #[test]
    fn what_is_kept_follows_every_edit() {
        let mut p = TerryProject::parse(super::tests_text().as_bytes().to_vec()).expect("xml");
        for id in [0x30, 0x31, 0x32] {
            p.insert_entities(&bca(id)).expect("inserted");
        }
        p.take_touched();
        let start = p.save();
        type Edit = fn(&mut TerryProject) -> Vec<XmlSplice>;
        let edits: [Edit; 4] = [
            |p| p.remove_entities(&[0x31]).expect("the middle one"),
            |p| p.remove_entities(&[0x1_4053_2c30_2f8f_d7]).expect("a child, whose parent stays"),
            |p| p.add_child(0x30, 0x32).expect("a child"),
            |p| p.insert_entities(&bca(0x40)).expect("one more"),
        ];
        let mut done = vec![];
        for edit in edits {
            let splices = edit(&mut p);
            assert!(p.check());
            done.push((splices, p.take_touched()));
        }
        let end = p.save();
        assert!(p.with_descendants([0x30]).contains(&0x32));
        for (splices, touched) in done.iter().rev() {
            p.undo(splices, touched);
            assert!(p.check());
        }
        assert_eq!(p.save(), start);
        for (splices, touched) in &done {
            p.redo(splices, touched);
            assert!(p.check());
        }
        assert_eq!(p.save(), end);
    }
}
