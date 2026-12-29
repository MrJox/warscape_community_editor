//! What a map's Scene panel lists: its `.terry` entities by what they are and their model's folder, a campaign's trees by their forest and
//! model, each group in the order of the files; and which of them are hidden or locked, which the view asks for (`shows`, `locks`).
//!
//! It follows the document by what its edits touched (`MapDocument::scene_since`, the forest's kinds): a tree planted is one group looked
//! at again. The rows are not kept: a group's are a run, found by where it begins, so a forest of 100,000 trees is a few runs.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use wce_editor::icons;
use wce_foundation::id_hash::IdMap;
use wce_scene::render_scene::DocumentId;
use wce_terrain::forest::{Forest, TreeId};
use wce_terrain::terry::{EntityKind, TerryEntity, TerryProject};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::{item_tree, model_name, tree_item};

/// The top 16 bits of a heading's key; under them its place in the list. (An entity's ids are far below, a tree's have its own.)
const HEADING: u64 = 0xf0e6;

/// A type of thing on a map.
pub struct Kind {
    pub icon: &'static str,

    /// Several of it, and one.
    pub name: &'static str,
    pub one: &'static str,
}

const fn kind(icon: &'static str, name: &'static str, one: &'static str) -> Kind {
    Kind { icon, name, one }
}

pub const KINDS: [Kind; 9] = [
    kind(icons::BOX, "Models", "Model"),
    kind(icons::SPARKLES, "Effects", "Effect"),
    kind(icons::SUN, "Lighting", "Lighting area"),
    kind(icons::TREE_PINE, "Vegetation", "Tree"),
    kind(icons::SWORDS, "Battle areas", "Battle catchment area"),
    kind(icons::SQUARE, "Catchment regions", "Catchment region"),
    kind(icons::FLAG, "Deployment zones", "Deployment zone"),
    kind(icons::FLAG, "Deployment regions", "Deployment zone region"),
    kind(icons::CIRCLE_DOT_DASHED, "Others", "Entity"),
];
pub const MODELS: usize = 0;
pub const EFFECTS: usize = 1;
pub const LIGHTING: usize = 2;
pub const TREES: usize = 3;
pub const BATTLE_AREAS: usize = 4;

/// What an entity is, and the model, effect or lighting it is of.
fn kind_of(p: &TerryProject, x: &TerryEntity) -> (usize, String) {
    match p.kind(x) {
        EntityKind::Prop(model) => (MODELS, model),
        EntityKind::Vfx(effect) => (EFFECTS, effect),
        EntityKind::EnvironmentVolume(lighting) => (LIGHTING, lighting),
        EntityKind::Bca(kind) => (BATTLE_AREAS, kind),
        EntityKind::CatchmentRegion => (5, String::new()),
        EntityKind::DeploymentZone => (6, String::new()),
        EntityKind::DeploymentRegion => (7, String::new()),
        EntityKind::Other => (8, String::new()),
    }
}

/// A campaign model's folder and its own name, without what all of them have.
pub fn folder_of(model: &str) -> (String, String) {
    let v = model.to_lowercase().replace('\\', "/");
    let v = v.find("campaign/").map_or(v.as_str(), |i| &v[i + "campaign/".len()..]).trim_end_matches(".rigid_model_v2");
    let (folder, name) = v.rsplit_once('/').unwrap_or(("", v));
    (folder.to_owned(), name.to_owned())
}

/// A heading: the map, a type, a folder, a tree's model.
struct Head {
    name: String,
    kind: Option<usize>,
    parent: Option<usize>,
    kids: Vec<usize>,

    /// What stands right under it, in order.
    items: Vec<u64>,

    /// All that stands under it, its kids' with it.
    total: usize,
}

/// A run of rows.
struct Run {
    /// The first one's place among all rows.
    start: usize,
    depth: usize,
    what: What,
}

enum What {
    Head(usize),

    /// Items of a heading, from its `from`th that is listed.
    Items(usize, usize),

    /// An item under another.
    Item(u64),
}

/// A row, found again each time it is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Head(usize),
    Item(u64),
}

/// Where an entity is listed: its heading, its type, and what it is of (none: it is of nothing to choose).
#[derive(Clone, Copy)]
struct Home {
    head: usize,
    kind: usize,
    value: Option<usize>,
}

/// A model, effect or lighting: how many are of it, and whether any was when the edits were last taken in.
struct Value {
    kind: usize,
    name: String,
    count: usize,
    there: bool,
}

#[derive(Default)]
pub struct Outline {
    doc: Option<DocumentId>,
    revision: u64,
    forest_revision: u64,
    forest: Option<Arc<Forest>>,

    heads: Vec<Head>,
    named: HashMap<(usize, String), usize>,

    /// Where each entity is; with the entity it hangs from, for one that does.
    homes: IdMap<u64, Home>,
    parents: IdMap<u64, u64>,

    /// The heading of each of the forest's kinds.
    tree_heads: Vec<usize>,

    /// What the entities are of; another version when the map has the first or the last of one no more, a tree's model among them.
    values: Vec<Value>,
    value_at: HashMap<(usize, String), usize>,
    pub values_version: u64,

    /// Rows open, headings and entities (the map is open unless closed).
    open: HashSet<u64>,

    /// Rows closed by hand since the filter's words changed: the filter opens what holds a match, but for these.
    shut: HashSet<u64>,
    pub filter: String,
    filtered: String,

    /// With a filter: what each heading looked at lists.
    found: HashMap<usize, Vec<u64>>,
    runs: Vec<Run>,
    rows: usize,
    stale: bool,

    hidden: HashSet<u64>,
    locked: HashSet<u64>,
    types_off: [bool; KINDS.len()],

    /// Entities and trees whose eye or arrow, or that of what holds them, was switched since the view last looked.
    pub touched: Vec<u64>,
    pub touched_trees: Vec<u64>,
}

pub fn heading_key(head: usize) -> u64 {
    HEADING << 48 | head as u64
}

pub fn key_heading(key: u64) -> Option<usize> {
    (key >> 48 == HEADING).then_some((key & 0xffff_ffff) as usize)
}

impl Outline {
    /// Takes in what was done to the document.
    pub fn follow(&mut self, doc: DocumentId, d: &MapDocument) {
        if self.doc != Some(doc) {
            *self = Self { doc: Some(doc), ..Self::default() };
            let (_, name) = crate::tool::map_kind(&d.name);
            self.heads.push(Head { name: name.to_owned(), kind: None, parent: None, kids: vec![], items: vec![], total: 0 });
            self.open.insert(heading_key(0));
            self.revision = d.terry_revision.now();
            self.read(d);
            self.follow_values();
            self.forest_revision = u64::MAX;
        }
        let now = d.terry_revision.now();
        if self.revision != now {
            wce_foundation::wce_prof!("outline.follow");
            match (d.scene_since(self.revision), d.project()) {
                (Some(changes), Some(p)) => {
                    changes.changed.iter().for_each(|id| self.take(*id));
                    changes.changed.iter().filter_map(|id| p.entity(*id)).for_each(|x| self.put(p, x, false));
                    self.stale |= !changes.changed.is_empty();
                }
                _ => self.read(d),
            }
            self.revision = now;
            self.follow_values();
        }
        if self.forest_revision != d.forest_revision() {
            self.forest_revision = d.forest_revision();
            self.follow_forest(d.forest());
        }
    }

    fn follow_values(&mut self) {
        for v in &mut self.values {
            if v.there != (v.count > 0) {
                v.there = v.count > 0;
                self.values_version += 1;
            }
        }
    }

    /// The models, effects or lightings the map's entities are of.
    pub fn values(&self, kind: usize) -> impl Iterator<Item = &str> {
        self.values.iter().filter(move |v| v.kind == kind && v.count > 0).map(|v| v.name.as_str())
    }

    /// Every entity again.
    fn read(&mut self, d: &MapDocument) {
        wce_foundation::wce_prof!("outline.read");
        let ids: Vec<u64> = self.homes.keys().copied().collect();
        ids.into_iter().for_each(|id| self.take(id));
        if let Some(p) = d.project() {
            p.entities.iter().for_each(|x| self.put(p, x, true));
            self.heads.iter_mut().for_each(|h| h.items.sort_unstable());
        }
        self.stale = true;
    }

    fn count(&mut self, head: usize, by: isize) {
        let mut at = Some(head);
        while let Some(h) = at {
            self.heads[h].total = self.heads[h].total.saturating_add_signed(by);
            at = self.heads[h].parent;
        }
    }

    /// The heading of a name under another, made if there is none.
    fn head(&mut self, parent: usize, name: &str, kind: usize) -> usize {
        if let Some(&h) = self.named.get(&(parent, name.to_owned())) {
            return h;
        }
        let new = self.heads.len();
        self.heads.push(Head { name: name.to_owned(), kind: Some(kind), parent: Some(parent), kids: vec![], items: vec![], total: 0 });
        self.named.insert((parent, name.to_owned()), new);
        let order = |h: &Head| (h.kind.filter(|_| parent == 0), h.name.clone());
        let at = self.heads[parent].kids.partition_point(|&k| order(&self.heads[k]) < order(&self.heads[new]));
        self.heads[parent].kids.insert(at, new);
        new
    }

    /// The heading of a type's folder (`/` separated).
    fn folder(&mut self, kind: usize, folder: &str) -> usize {
        let top = self.head(0, KINDS[kind].name, kind);
        folder.split('/').filter(|f| !f.is_empty()).fold(top, |h, f| self.head(h, f, kind))
    }

    /// `last`: the headings' order is made after all of them.
    fn put(&mut self, p: &TerryProject, x: &TerryEntity, last: bool) {
        let (kind, of) = kind_of(p, x);
        let folder = match kind {
            MODELS => folder_of(&of).0,
            BATTLE_AREAS => of.clone(),
            _ => String::new(),
        };
        let value = (!of.is_empty() && kind != BATTLE_AREAS).then(|| {
            let new = self.values.len();
            let at = *self.value_at.entry((kind, of.clone())).or_insert(new);
            if at == new {
                self.values.push(Value { kind, name: of, count: 0, there: false });
            }
            self.values[at].count += 1;
            at
        });
        // Under the entity it hangs from, when it does; its type's heading is where its switches are.
        if let Some(parent) = p.parent_of(x.id) {
            self.parents.insert(x.id, parent);
            self.homes.insert(x.id, Home { head: 0, kind, value });
            return;
        }
        let head = self.folder(kind, &folder);
        self.homes.insert(x.id, Home { head, kind, value });
        let items = &mut self.heads[head].items;
        let at = if last { items.len() } else { items.partition_point(|i| *i < x.id) };
        items.insert(at, x.id);
        self.found.remove(&head);
        self.count(head, 1);
    }

    fn take(&mut self, id: u64) {
        let Some(Home { head, value, .. }) = self.homes.remove(&id) else { return };
        if let Some(v) = value {
            self.values[v].count -= 1;
        }
        if self.parents.remove(&id).is_some() {
            // Its name may be why what it hangs from was found.
            self.found.clear();
            return;
        }
        if let Ok(at) = self.heads[head].items.binary_search(&id) {
            self.heads[head].items.remove(at);
            self.count(head, -1);
        }
        self.found.remove(&head);
    }

    /// The models whose trees are others are read again.
    fn follow_forest(&mut self, forest: Option<&Arc<Forest>>) {
        wce_foundation::wce_prof!("outline.forest");
        let was = std::mem::replace(&mut self.forest, forest.cloned());
        let kinds = forest.map_or(&[][..], |f| &f.kinds);
        // The kinds an undo took away, and any after one that is of another model now.
        let same = |k: usize| was.as_ref().and_then(|w| w.kinds.get(k)).zip(kinds.get(k)).is_some_and(|(a, b)| a.model() == b.model());
        let stay = (0..self.tree_heads.len()).take_while(|&k| same(k)).count();
        for head in self.tree_heads.split_off(stay) {
            let items = std::mem::take(&mut self.heads[head].items);
            self.values_version += u64::from(!items.is_empty());
            self.found.remove(&head);
            self.count(head, -(items.len() as isize));
        }
        for (k, kind) in kinds.iter().enumerate() {
            if k < stay && was.as_ref().and_then(|w| w.kinds.get(k)).is_some_and(|w| Arc::ptr_eq(&w.trees, &kind.trees)) {
                continue;
            }
            if self.tree_heads.len() <= k {
                let name = model_name(&kind.model());
                let (folder, own) = name.split_once(" / ").unwrap_or(("", &name));
                let folder = self.folder(TREES, folder);
                let head = self.head(folder, own, TREES);
                self.tree_heads.push(head);
            }
            let head = self.tree_heads[k];
            let of = |tree: usize| tree_item(TreeId { kind: k as u32, tree: tree as u32 });
            let items: Vec<u64> = kind.trees.iter().enumerate().filter(|(_, t)| !t.gone).map(|(i, _)| of(i)).collect();
            let by = items.len() as isize - self.heads[head].items.len() as isize;
            self.values_version += u64::from(items.is_empty() != self.heads[head].items.is_empty());
            self.heads[head].items = items;
            self.found.remove(&head);
            self.count(head, by);
        }
        self.stale = true;
    }

    /// The heading right over an item, or over the entity it hangs from.
    fn home(&self, item: u64) -> Option<usize> {
        if let Some(id) = item_tree(item) {
            return self.tree_heads.get(id.kind as usize).copied();
        }
        let mut id = item;
        while let Some(&up) = self.parents.get(&id) {
            id = up;
        }
        self.homes.get(&id).map(|h| h.head)
    }

    fn kind(&self, item: u64) -> Option<usize> {
        if item_tree(item).is_some() { Some(TREES) } else { self.homes.get(&item).map(|h| h.kind) }
    }

    /// What is over a row: the entity it hangs from, the headings.
    fn above(&self, key: u64) -> Option<u64> {
        if let Some(h) = key_heading(key) {
            return self.heads.get(h)?.parent.map(heading_key);
        }
        self.parents.get(&key).copied().or_else(|| self.home(key).map(heading_key))
    }

    fn any_above(&self, key: u64, of: &HashSet<u64>) -> bool {
        !of.is_empty() && std::iter::successors(Some(key), |k| self.above(*k)).any(|k| of.contains(&k))
    }

    /// Whether an item is seen: its type is shown, and its eye and those over it are open.
    pub fn shows(&self, item: u64) -> bool {
        !(self.types_off.contains(&true) && self.kind(item).is_some_and(|k| self.types_off[k])) && !self.any_above(item, &self.hidden)
    }

    /// Whether a click passes it by.
    pub fn locks(&self, item: u64) -> bool {
        self.any_above(item, &self.locked)
    }

    /// A row's own switches: visible, selectable.
    pub fn own(&self, key: u64) -> (bool, bool) {
        (!self.hidden.contains(&key), !self.locked.contains(&key))
    }

    pub fn show(&mut self, d: &MapDocument, keys: &[u64], on: bool) {
        for k in keys {
            if on {
                self.hidden.remove(k)
            } else {
                self.hidden.insert(*k)
            };
            self.touch(d, *k);
        }
    }

    pub fn unlock(&mut self, d: &MapDocument, keys: &[u64], on: bool) {
        for k in keys {
            if on {
                self.locked.remove(k)
            } else {
                self.locked.insert(*k)
            };
            self.touch(d, *k);
        }
    }

    fn touch(&mut self, d: &MapDocument, key: u64) {
        for item in self.under(d, key) {
            if item_tree(item).is_some() { self.touched_trees.push(item) } else { self.touched.push(item) }
        }
    }

    /// All the entities and trees at and under a row.
    pub fn under(&self, d: &MapDocument, key: u64) -> Vec<u64> {
        let (mut out, mut heads) = (vec![], vec![]);
        match key_heading(key) {
            Some(h) => heads.push(h),
            None => out.push(key),
        }
        while let Some(h) = heads.pop().and_then(|h| self.heads.get(h)) {
            out.extend(&h.items);
            heads.extend(&h.kids);
        }
        if let Some(p) = d.project() {
            let mut at = 0;
            while let Some(&id) = out.get(at) {
                out.extend(p.entity(id).iter().flat_map(|x| &x.children));
                at += 1;
            }
        }
        out
    }

    /// The types on the map: each with how many, and whether it is shown.
    pub fn types(&self) -> Vec<(usize, usize, bool)> {
        let mut n = [0; KINDS.len()];
        self.homes.values().for_each(|h| n[h.kind] += 1);
        n[TREES] = self.forest.as_ref().map_or(0, |f| f.standing());
        (0..KINDS.len()).filter(|&k| n[k] > 0).map(|k| (k, n[k], !self.types_off[k])).collect()
    }

    pub fn types_hidden(&self) -> usize {
        self.types_off.iter().filter(|t| **t).count()
    }

    pub fn show_type(&mut self, kind: usize, on: bool) {
        if self.types_off[kind] != on {
            return;
        }
        self.types_off[kind] = !on;
        if kind == TREES {
            let heads = self.tree_heads.iter().flat_map(|&h| &self.heads[h].items);
            self.touched_trees.extend(heads);
        } else {
            self.touched.extend(self.homes.iter().filter(|(_, h)| h.kind == kind).map(|(id, _)| *id));
        }
        self.stale = true;
    }

    pub fn open(&mut self, key: u64, on: bool) {
        let (open, shut) =
            if on { (self.open.insert(key), self.shut.remove(&key)) } else { (self.open.remove(&key), self.shut.insert(key)) };
        self.stale |= open || shut;
    }

    /// Opens what is over an item.
    pub fn reveal(&mut self, item: u64) {
        let mut at = self.above(item);
        while let Some(k) = at {
            self.open(k, true);
            at = self.above(k);
        }
    }

    /// The name of an entity or a tree, as its row has it.
    pub fn label<'a>(&self, d: &'a MapDocument, item: u64) -> Cow<'a, str> {
        if let Some(id) = item_tree(item) {
            let head = self.tree_heads.get(id.kind as usize).map_or("", |&h| self.heads[h].name.as_str());
            return Cow::Owned(format!("{head} {}", id.tree + 1));
        }
        d.project().and_then(|p| p.entity(item)).map_or(Cow::Borrowed(""), |x| Cow::Borrowed(x.name.as_str()))
    }

    /// Whether an entity, or one that hangs from it, has the filter's words in its name or its type's.
    fn matches(&self, p: &TerryProject, id: u64) -> bool {
        self.named(p, id) || p.entity(id).is_some_and(|x| x.children.iter().any(|&c| self.matches(p, c)))
    }

    /// Whether an entity has the filter's words itself: what hangs from it is then all listed.
    fn named(&self, p: &TerryProject, id: u64) -> bool {
        let Some(x) = p.entity(id) else { return false };
        let kind = self.kind(id).map_or("", |k| KINDS[k].one);
        // "protected" finds the battle catchment areas that are.
        let area = self.kind(id) == Some(BATTLE_AREAS);
        x.name.to_lowercase().contains(&self.filtered)
            || (area && self.filtered == "protected" && !wce_terrain::bca::is_generated(p, x))
            || kind.to_lowercase().contains(&self.filtered)
    }

    /// Makes the runs again when what they are of changed.
    pub fn arrange(&mut self, d: &MapDocument) {
        let filter = self.filter.trim().to_lowercase();
        if filter != self.filtered {
            self.filtered = filter;
            self.found.clear();
            self.shut.clear();
            self.stale = true;
        }
        if !std::mem::take(&mut self.stale) || self.heads.is_empty() {
            return;
        }
        wce_foundation::wce_prof!("outline.arrange");
        (self.runs, self.rows) = (vec![], 0);
        self.lay_head(d, 0, 0, self.filtered.is_empty());
    }

    fn run(&mut self, depth: usize, what: What, rows: usize) {
        self.runs.push(Run { start: self.rows, depth, what });
        self.rows += rows;
    }

    /// `whole`: no filter, or a heading over it has the filter's words: all of it is listed. Whether anything was.
    fn lay_head(&mut self, d: &MapDocument, head: usize, depth: usize, whole: bool) -> bool {
        let h = &self.heads[head];
        if head != 0 && (h.total == 0 || h.kind.is_some_and(|k| self.types_off[k])) {
            return false;
        }
        let whole = whole || head != 0 && h.name.to_lowercase().contains(&self.filtered);
        let (runs, rows) = (self.runs.len(), self.rows);
        self.run(depth, What::Head(head), 1);
        // A filter opens what holds a match; what is listed whole is as it was left.
        if whole && !self.open.contains(&heading_key(head)) {
            return true;
        }
        let mut any = whole;
        for k in self.heads[head].kids.clone() {
            any |= self.lay_head(d, k, depth + 1, whole);
        }
        if whole {
            self.found.remove(&head);
        } else if !self.found.contains_key(&head) {
            let items = self.heads[head].items.iter();
            let found = d.project().map(|p| items.copied().filter(|&i| self.matches(p, i)).collect()).unwrap_or_default();
            self.found.insert(head, found);
        }

        // One run, cut where an open entity shows what hangs from it.
        let listed = self.listed(head);
        let n = listed.len();
        any |= n > 0;
        let p = d.project().filter(|p| !p.entities.is_empty());
        let opened: Vec<(usize, u64)> = match p {
            Some(p) if !self.tree_heads.contains(&head) => {
                let opens = |id: u64| p.entity(id).is_some_and(|x| !x.children.is_empty()) && self.opens(p, id, whole);
                listed.iter().copied().enumerate().filter(|&(_, id)| opens(id)).collect()
            }
            _ => vec![],
        };
        let mut from = 0;
        for (i, id) in opened {
            self.run(depth + 1, What::Items(head, from), i + 1 - from);
            if let Some(p) = p {
                self.lay_children(p, id, depth + 2, whole || self.named(p, id));
            }
            from = i + 1;
        }
        if from < n {
            self.run(depth + 1, What::Items(head, from), n - from);
        }
        if !any && head != 0 {
            self.runs.truncate(runs);
            self.rows = rows;
        } else if !whole && self.shut.contains(&heading_key(head)) {
            // Its own row stays.
            self.runs.truncate(runs + 1);
            self.rows = rows + 1;
        }
        any
    }

    /// What hangs from an entity, the types not shown too (greyed): its row says how many it holds.
    fn lay_children(&mut self, p: &TerryProject, id: u64, depth: usize, whole: bool) {
        for &c in p.entity(id).iter().flat_map(|x| &x.children) {
            if self.kind(c).is_none() || !(whole || self.matches(p, c)) {
                continue;
            }
            self.run(depth, What::Item(c), 1);
            if self.opens(p, c, whole) {
                self.lay_children(p, c, depth + 1, whole || self.named(p, c));
            }
        }
    }

    /// Whether an entity's row shows what hangs from it: opened by hand, or by the filter for a match under it when it isn't one itself.
    fn opens(&self, p: &TerryProject, id: u64, whole: bool) -> bool {
        if whole || self.named(p, id) { self.open.contains(&id) } else { !self.shut.contains(&id) }
    }

    fn listed(&self, head: usize) -> &[u64] {
        self.found.get(&head).unwrap_or(&self.heads[head].items)
    }

    pub fn len(&self) -> usize {
        self.rows
    }

    /// The row at a place, and its depth.
    pub fn at(&self, row: usize) -> Option<(At, usize)> {
        let run = &self.runs[self.runs.partition_point(|r| r.start <= row).checked_sub(1)?];
        let at = match run.what {
            What::Head(h) => At::Head(h),
            What::Items(h, from) => At::Item(*self.listed(h).get(from + row - run.start)?),
            What::Item(id) => At::Item(id),
        };
        Some((at, run.depth))
    }

    /// Where the row of a key is now.
    pub fn find(&self, key: u64) -> Option<usize> {
        if let Some(head) = key_heading(key) {
            return self.runs.iter().find(|r| matches!(r.what, What::Head(h) if h == head)).map(|r| r.start);
        }
        if self.parents.contains_key(&key) {
            return self.runs.iter().find(|r| matches!(r.what, What::Item(id) if id == key)).map(|r| r.start);
        }
        let head = self.home(key)?;
        let i = self.listed(head).binary_search(&key).ok()?;
        let of = |r: &&Run| matches!(r.what, What::Items(h, from) if h == head && from <= i);
        self.runs.iter().rev().find(of).map(|r| r.start + i - if let What::Items(_, from) = r.what { from } else { 0 })
    }

    pub fn is_open(&self, d: &MapDocument, row: usize) -> bool {
        match self.at(row) {
            // A heading is open when what follows is under it.
            Some((at, depth)) => {
                let next = self.at(row + 1).is_some_and(|n| n.1 > depth);
                next && self.holds(d, at) > 0
            }
            None => false,
        }
    }

    /// Whether a row has anything to open to: the map has not, with nothing found or no type of it shown.
    pub fn can_open(&self, d: &MapDocument, at: At) -> bool {
        let shut = if self.filtered.is_empty() { !self.open.contains(&heading_key(0)) } else { self.shut.contains(&heading_key(0)) };
        let listed = |h: &usize| self.heads[*h].total > 0 && !self.heads[*h].kind.is_some_and(|k| self.types_off[k]);
        match at {
            At::Head(0) => self.rows > 1 || shut && self.heads[0].kids.iter().any(listed),
            _ => self.holds(d, at) > 0,
        }
    }

    /// How many a row holds.
    pub fn holds(&self, d: &MapDocument, at: At) -> usize {
        match at {
            At::Head(h) => self.heads[h].total,
            At::Item(id) if item_tree(id).is_some() => 0,
            At::Item(id) => d.project().and_then(|p| p.entity(id)).map_or(0, |x| x.children.len()),
        }
    }

    pub fn head_name(&self, head: usize) -> &str {
        &self.heads[head].name
    }

    pub fn head_kind(&self, head: usize) -> Option<usize> {
        self.heads[head].kind
    }

    pub fn item_kind(&self, item: u64) -> usize {
        self.kind(item).unwrap_or(KINDS.len() - 1)
    }
}

#[cfg(test)]
#[path = "outline_test.rs"]
mod tests;
