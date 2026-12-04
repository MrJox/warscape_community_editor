//! What changed in a tile against another copy of it (the last save, docs/tools/tile/saving_and_launch.md, "Changes since saved"): the
//! scene's elements added, removed, moved to another layer or group, put in another order, or with other values, and the ground's maps'
//! regions that differ.
//!
//! Elements carry no identity of their own, so the two scenes are matched container by container (the scene graph's layers and groups):
//! first the children whose text is the same (whitespace aside: an element moved into a deeper group is indented again), then those of the
//! same type and name that are left (the nearest one, by position, of those), whose values are compared; what is left is added or removed.
//! An element is its block: the values per variation before it (`WceVariationValues`) go with it, compared and put back with it. Of the
//! matched ones, those out of their saved order (the fewest that explain it) are reordered. Removed and added elements whose text is the
//! same were moved to another container, into an added one (grouped) or out of a removed one (ungrouped) too. An element added or removed
//! with what it holds (a group, a layer) is one change. Outside the scene graph (`modules`, `camera`) the elements are matched by type, in order.

use std::collections::HashMap;

use rayon::prelude::*;
use wce_formats::xml_doc::XmlDoc;

use crate::ted_scene::{TedScene, parse_vec3};
use crate::variations::{VALUES, values_before};
use crate::world_transform::world_transform;
use wce_foundation::math::Double3;

/// What happened to an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Added,
    Removed,
    Changed,
    Moved,

    /// In its container still, but out of its saved order among the others.
    Reordered,
}

impl Kind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Changed => "changed",
            Self::Moved => "moved",
            Self::Reordered => "reordered",
        }
    }
}

/// A value of an element that differs: `None` where that side has no such attribute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttrChange {
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// A change of an element: `old` in the other copy, `new` in this one (`None` on the side it is not on).
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub kind: Kind,
    pub old: Option<usize>,
    pub new: Option<usize>,

    /// Of a removed, moved or reordered element: the container of this copy that stands for the one it was in (where reverting puts it
    /// back; none when that container is not here: moved out of a removed group).
    pub old_parent: Option<usize>,

    /// And the element of this copy it was in front of there (the next one after it as saved that kept its place); none: at the end.
    pub old_before: Option<usize>,

    /// Moved into an added container (grouped) or out of a removed one (ungrouped): that container's change (an index of the list).
    pub inside: Option<usize>,

    /// The values that differ (a changed element's; a layer's or group's own, its contents compared one by one).
    pub attrs: Vec<AttrChange>,

    /// What is inside it differs too (a polygon's points, a building's own elements): not values.
    pub contents: bool,

    /// Its values per variation (the `WceVariationValues` before it) differ.
    pub variations: bool,

    /// Outside the scene graph (`modules`, `camera`): only its values can be put back.
    pub settings: bool,

    /// A changed element whose positions (its own, its points', its elements') differ only in height: it followed the ground.
    pub heights_only: bool,
}

/// An element's text (whitespace left out) as a number: equal texts, equal numbers.
fn text_hash(t: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in t {
        if !b.is_ascii_whitespace() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    h
}

/// Each element's text's number (`text_hash`) and its contents' (inside its start tag), side by side.
fn hashes(doc: &XmlDoc) -> (Vec<u64>, Vec<u64>) {
    let t = doc.original_text();
    doc.elements()
        .par_iter()
        .map(|e| {
            let whole = text_hash(&t[e.start_off..e.end_off.max(e.start_off)]);
            let inner = if e.self_closing { 0 } else { text_hash(&t[e.start_end.min(e.end_off)..e.end_off]) };
            (whole, inner)
        })
        .unzip()
}

/// The values of two elements that differ, by name (their order aside).
fn attr_changes(a: &XmlDoc, ea: usize, b: &XmlDoc, eb: usize) -> Vec<AttrChange> {
    let values = |d: &XmlDoc, e: usize| d.elements()[e].attrs.iter().map(|at| (at.name.clone(), d.get(e, &at.name))).collect::<Vec<_>>();
    let (va, vb) = (values(a, ea), values(b, eb));
    let mut out = vec![];
    for (name, old) in &va {
        let new = vb.iter().find(|(n, _)| n == name).and_then(|(_, v)| v.clone());
        if old.as_ref() != new.as_ref() {
            out.push(AttrChange { name: name.clone(), old: old.clone(), new });
        }
    }

    for (name, new) in &vb {
        if !va.iter().any(|(n, _)| n == name) {
            out.push(AttrChange { name: name.clone(), old: None, new: new.clone() });
        }
    }

    out
}

struct Side<'a> {
    sc: &'a TedScene,
    whole: Vec<u64>,
    inner: Vec<u64>,
}

impl Side<'_> {
    fn key(&self, e: usize) -> (&str, String) {
        (self.sc.type_of(e), self.sc.name(e))
    }

    fn at(&self, e: usize) -> Option<[f64; 3]> {
        self.sc.doc().get(e, "position").and_then(|p| parse_vec3(&p, "vector")).map(|p| [p.x, p.y, p.z])
    }

    /// A container's elements, without their values per variation (they are part of each element's block).
    fn items(&self, c: usize) -> Vec<usize> {
        let els = self.sc.doc().elements();
        self.sc.children(c).into_iter().filter(|&e| els[e].name != VALUES).collect()
    }

    /// The text's number of an element's values per variation (0: none).
    fn values(&self, e: usize) -> u64 {
        values_before(self.sc.doc(), e).into_iter().fold(0, |h, v| (h ^ self.whole[v]).wrapping_mul(0x0100_0000_01b3).rotate_left(7))
    }

    /// The text's number of an element apart from its position and orientation (what moving it to another container changes when that
    /// keeps its place in the world), and of what it holds.
    fn shape(&self, e: usize) -> u64 {
        let doc = self.sc.doc();
        let mut h = self.inner[e];
        for at in doc.elements()[e].attrs.iter().filter(|at| at.name != "position" && at.name != "orientation") {
            h = (h ^ text_hash(at.name.as_bytes()) ^ text_hash(doc.get(e, &at.name).unwrap_or_default().as_bytes()).rotate_left(17))
                .wrapping_mul(0x0100_0000_01b3);
        }

        (h ^ text_hash(doc.elements()[e].name.as_bytes())).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }

    /// Where an element is in the world (its containers' places and turns applied).
    fn world(&self, e: usize) -> Double3 {
        world_transform(self.sc, e).position
    }

    /// The text's number of an element's block: its values per variation and itself.
    fn block(&self, e: usize) -> u64 {
        (self.values(e) ^ self.whole[e]).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }

    /// The elements below an element, all the way down (its values per variation aside).
    fn descendants(&self, e: usize) -> Vec<usize> {
        let mut out = vec![];
        let mut stack = self.items(e);
        while let Some(d) = stack.pop() {
            out.push(d);
            stack.extend(self.items(d));
        }

        out
    }
}

/// Above this many pairs of unmatched elements of one type and name in a container, they are paired in order, not by the nearest position.
const PAIRS_MAX: usize = 1 << 20;

/// The changes of `new` against `old` (see the module's notes).
#[must_use]
pub fn diff(old: &TedScene, new: &TedScene) -> Vec<Change> {
    let ((wa, ia), (wb, ib)) = rayon::join(|| hashes(old.doc()), || hashes(new.doc()));
    let a = Side { sc: old, whole: wa, inner: ia };
    let b = Side { sc: new, whole: wb, inner: ib };
    let mut out = vec![];
    if let (Some(ga), Some(gb)) = (old.scene_graph(), new.scene_graph()) {
        container(&a, ga, &b, gb, &mut out);
    }

    moved(&a, &b, &mut out);
    regrouped(&a, &b, &mut out);

    // Outside the scene graph.
    let (ra, rb) = (old.doc().roots()[0], new.doc().roots()[0]);
    settings(&a, ra, &b, rb, &mut out);
    out
}

/// The indices of the longest run of increasing values of `seq` (one of them when there are several).
fn increasing(seq: &[usize]) -> Vec<usize> {
    // tails[l]: the index of the smallest end of a run of length l + 1; prev: each index's one before it in its run.
    let (mut tails, mut prev): (Vec<usize>, Vec<Option<usize>>) = (vec![], vec![None; seq.len()]);
    for (i, &v) in seq.iter().enumerate() {
        let l = tails.partition_point(|&t| seq[t] < v);
        prev[i] = l.checked_sub(1).map(|p| tails[p]);
        if l == tails.len() {
            tails.push(i);
        } else {
            tails[l] = i;
        }
    }

    let mut out = vec![];
    let mut at = tails.last().copied();
    while let Some(i) = at {
        out.push(i);
        at = prev[i];
    }

    out.reverse();
    out
}

/// Two containers matched: their children compared (see the module's notes).
fn container(a: &Side, ca: usize, b: &Side, cb: usize, out: &mut Vec<Change>) {
    let (xa, xb) = (a.items(ca), b.items(cb));

    // Each saved element's match here (an index of `xb`). The same text first: unchanged.
    let mut matched: Vec<Option<usize>> = vec![None; xa.len()];
    let mut by_hash: HashMap<u64, Vec<usize>> = HashMap::new();
    for (k, &e) in xb.iter().enumerate().rev() {
        by_hash.entry(b.block(e)).or_default().push(k);
    }

    let mut used_b = vec![false; xb.len()];
    for (i, &e) in xa.iter().enumerate() {
        if let Some(k) = by_hash.get_mut(&a.block(e)).and_then(Vec::pop) {
            used_b[k] = true;
            matched[i] = Some(k);
        }
    }

    // The same type and name: the nearest pairs first (in order when there are too many to weigh).
    let mut groups: HashMap<(&str, String), (Vec<usize>, Vec<usize>)> = HashMap::new();
    for (i, &e) in xa.iter().enumerate().filter(|(i, _)| matched[*i].is_none()) {
        groups.entry(a.key(e)).or_default().0.push(i);
    }

    for (k, &e) in xb.iter().enumerate().filter(|(k, _)| !used_b[*k]) {
        groups.entry(b.key(e)).or_default().1.push(k);
    }

    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by_key(|(ga, gb)| (ga.first().copied().unwrap_or(usize::MAX), gb.first().copied().unwrap_or(usize::MAX)));
    let mut added = vec![];
    for (ga, gb) in groups {
        let mut pairs = vec![];
        if ga.len() * gb.len() <= PAIRS_MAX {
            // Each one's position read once, not once a pair.
            let qs: Vec<Option<[f64; 3]>> = gb.iter().map(|&kb| b.at(xb[kb])).collect();
            let mut all = vec![];
            for (i, &ia) in ga.iter().enumerate() {
                let p = a.at(xa[ia]);
                for (j, q) in qs.iter().enumerate() {
                    let d = match (p, *q) {
                        (Some(p), Some(q)) => (0..3).map(|k| (q[k] - p[k]).powi(2)).sum::<f64>(),
                        _ => f64::MAX,
                    };
                    all.push((d, i, j));
                }
            }

            all.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));
            let (mut ua, mut ub) = (vec![false; ga.len()], vec![false; gb.len()]);
            for (_, i, j) in all {
                if !ua[i] && !ub[j] {
                    ua[i] = true;
                    ub[j] = true;
                    pairs.push((i, j));
                }
            }

            pairs.sort_unstable();
        } else {
            pairs = (0..ga.len().min(gb.len())).map(|k| (k, k)).collect();
        }

        let mut ub = vec![false; gb.len()];
        for (i, j) in pairs {
            ub[j] = true;
            matched[ga[i]] = Some(gb[j]);
            let (ea, eb) = (xa[ga[i]], xb[gb[j]]);
            let attrs = attr_changes(a.sc.doc(), ea, b.sc.doc(), eb);
            if a.sc.is_layer(ea) && b.sc.is_layer(eb) {
                if !attrs.is_empty() {
                    out.push(Change { kind: Kind::Changed, old: Some(ea), new: Some(eb), attrs, ..blank() });
                }

                container(a, ea, b, eb, out);
            } else {
                let contents = a.inner[ea] != b.inner[eb];
                let variations = a.values(ea) != b.values(eb);
                if !attrs.is_empty() || contents || variations {
                    let heights_only = !variations && only_heights(a.sc.doc(), ea, b.sc.doc(), eb);
                    out.push(Change {
                        kind: Kind::Changed,
                        old: Some(ea),
                        new: Some(eb),
                        attrs,
                        contents,
                        variations,
                        heights_only,
                        ..blank()
                    });
                }
            }
        }

        added.extend(gb.iter().enumerate().filter(|(j, _)| !ub[*j]).map(|(_, &k)| xb[k]));
    }

    // Those out of their saved order: the matched ones off the longest run that kept it.
    let order: Vec<usize> = (0..xa.len()).filter(|&i| matched[i].is_some()).collect();
    let kept_run = increasing(&order.iter().map(|&i| matched[i].unwrap_or(0)).collect::<Vec<_>>());
    let mut kept = vec![false; xa.len()];
    for r in kept_run {
        kept[order[r]] = true;
    }

    // Where a saved element goes back: in front of the next one after it that kept its place.
    let before = |i: usize| (i + 1..xa.len()).find(|&j| kept[j]).and_then(|j| matched[j]).map(|k| xb[k]);
    for (i, &ea) in xa.iter().enumerate() {
        let back = Change { old_parent: Some(cb), old_before: before(i), ..blank() };
        match matched[i] {
            Some(k) if !kept[i] => out.push(Change { kind: Kind::Reordered, old: Some(ea), new: Some(xb[k]), ..back }),
            Some(_) => {}
            None => out.push(Change { kind: Kind::Removed, old: Some(ea), ..back }),
        }
    }

    for eb in added {
        out.push(Change { kind: Kind::Added, new: Some(eb), ..blank() });
    }
}

fn blank() -> Change {
    Change {
        kind: Kind::Changed,
        old: None,
        new: None,
        old_parent: None,
        old_before: None,
        inside: None,
        attrs: vec![],
        contents: false,
        variations: false,
        settings: false,
        heights_only: false,
    }
}

/// A position's numbers: `vector(x,y,z)` or `x,y,z`.
fn position_of(v: &str) -> Option<[f64; 3]> {
    let inner = v.strip_prefix("vector(").and_then(|r| r.strip_suffix(')')).unwrap_or(v);
    let mut it = inner.split(',').map(|n| n.trim().parse::<f64>());
    let p = [it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?];
    it.next().is_none().then_some(p)
}

/// Whether two elements (and all they hold, element for element) differ only in the heights of their positions.
fn only_heights(a: &XmlDoc, ea: usize, b: &XmlDoc, eb: usize) -> bool {
    let (xa, xb) = (&a.elements()[ea], &b.elements()[eb]);
    if xa.name != xb.name || xa.attrs.len() != xb.attrs.len() || xa.children.len() != xb.children.len() {
        return false;
    }

    for at in &xa.attrs {
        let (va, vb) = (a.get(ea, &at.name), b.get(eb, &at.name));
        if va == vb {
            continue;
        }

        // Only positions follow the ground (a scale or a target stretched in y is an edit).
        if at.name != "position" && !at.name.ends_with("_position") {
            return false;
        }

        let (Some(pa), Some(pb)) = (va.as_deref().and_then(position_of), vb.as_deref().and_then(position_of)) else { return false };
        let near = |u: f64, v: f64| (u - v).abs() <= 1e-4 * u.abs().max(v.abs()).max(1.0);
        if !near(pa[0], pb[0]) || !near(pa[2], pb[2]) {
            return false;
        }
    }

    xa.children.iter().zip(&xb.children).all(|(&ca, &cb)| only_heights(a, ca, b, cb))
}

/// Pairs elements of one side (`queries`: (a number of the caller's, element)) with elements of the other (`cands`: (element, a number
/// of the caller's)), each used once: the same text first, then (what moving between containers changes: its position and orientation
/// in its new container's terms) the same text apart from those, at the same place in the world, the nearest. (query number, candidate
/// element, candidate number) of each pair.
fn pair_moves(q_side: &Side, queries: &[(usize, usize)], c_side: &Side, cands: &[(usize, usize)]) -> Vec<(usize, usize, usize)> {
    let mut out = vec![];
    let mut used = vec![false; cands.len()];
    let mut exact: HashMap<u64, Vec<usize>> = HashMap::new();
    for (j, &(e, _)) in cands.iter().enumerate().rev() {
        exact.entry(c_side.block(e)).or_default().push(j);
    }

    let mut left = vec![];
    for &(q, e) in queries {
        match exact.get_mut(&q_side.block(e)).and_then(Vec::pop) {
            Some(j) => {
                used[j] = true;
                out.push((q, cands[j].0, cands[j].1));
            }

            None => left.push((q, e)),
        }
    }

    if left.is_empty() {
        return out;
    }

    let mut shaped: HashMap<u64, Vec<usize>> = HashMap::new();
    for (j, &(e, _)) in cands.iter().enumerate().filter(|(j, _)| !used[*j]) {
        shaped.entry(c_side.shape(e)).or_default().push(j);
    }

    for (q, e) in left {
        let Some(js) = shaped.get(&q_side.shape(e)) else { continue };
        let p = q_side.world(e);
        let reach = SAME_PLACE * (1.0 + p.to_array().iter().fold(0.0f64, |m, v| m.max(v.abs())));
        let near = js
            .iter()
            .filter(|&&j| !used[j])
            .map(|&j| (j, c_side.world(cands[j].0).max_abs_diff(p)))
            .filter(|&(_, d)| d <= reach)
            .min_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((j, _)) = near {
            used[j] = true;
            out.push((q, cands[j].0, cands[j].1));
        }
    }

    out
}

/// How near (a share of the distance from the origin, at least one unit's) an element's world place must be to count as the same place.
const SAME_PLACE: f64 = 1e-4;

/// Removed and added elements alike: moved (to another container; in the same one they would have matched).
fn moved(a: &Side, b: &Side, out: &mut Vec<Change>) {
    let queries: Vec<(usize, usize)> =
        out.iter().enumerate().filter_map(|(k, c)| (c.kind == Kind::Removed).then_some(k).zip(c.old)).collect();
    let cands: Vec<(usize, usize)> =
        out.iter().enumerate().filter_map(|(k, c)| (c.kind == Kind::Added).then_some(k).zip(c.new)).map(|(k, e)| (e, k)).collect();
    let mut gone = vec![false; out.len()];
    for (k, e, j) in pair_moves(a, &queries, b, &cands) {
        out[k].kind = Kind::Moved;
        out[k].new = Some(e);
        gone[j] = true;
    }

    let mut k = 0;
    out.retain(|_| {
        k += 1;
        !gone[k - 1]
    });
}

/// Elements moved into an added container (grouped: removed here, inside it there) or out of a removed one (ungrouped: inside it then,
/// added here): moved, the container's change noted (`Change::inside`). The list keeps its length.
fn regrouped(a: &Side, b: &Side, out: &mut [Change]) {
    // Into an added container: what it holds.
    let held: Vec<(usize, usize)> = out
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == Kind::Added && c.new.is_some_and(|g| b.sc.is_layer(g)))
        .flat_map(|(k, c)| b.descendants(c.new.unwrap_or_default()).into_iter().map(move |d| (d, k)))
        .collect();
    let queries: Vec<(usize, usize)> =
        out.iter().enumerate().filter_map(|(k, c)| (c.kind == Kind::Removed).then_some(k).zip(c.old)).collect();
    for (k, d, g) in pair_moves(a, &queries, b, &held) {
        out[k].kind = Kind::Moved;
        out[k].new = Some(d);
        out[k].inside = Some(g);
    }

    // Out of a removed container: what it held.
    let held: Vec<(usize, usize)> = out
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == Kind::Removed && c.old.is_some_and(|g| a.sc.is_layer(g)))
        .flat_map(|(k, c)| a.descendants(c.old.unwrap_or_default()).into_iter().map(move |d| (d, k)))
        .collect();
    let queries: Vec<(usize, usize)> =
        out.iter().enumerate().filter_map(|(k, c)| (c.kind == Kind::Added).then_some(k).zip(c.new)).collect();
    for (k, d, g) in pair_moves(b, &queries, a, &held) {
        out[k].kind = Kind::Moved;
        out[k].old = Some(d);
        out[k].inside = Some(g);
    }
}

/// The elements outside the scene graph, matched by type in order (the `scene` itself skipped): their values.
fn settings(a: &Side, ea: usize, b: &Side, eb: usize, out: &mut Vec<Change>) {
    let (da, db) = (a.sc.doc(), b.sc.doc());
    if a.whole[ea] == b.whole[eb] {
        return;
    }

    // Its values (the root's version marks aside), then its elements'.
    let attrs: Vec<AttrChange> =
        attr_changes(da, ea, db, eb).into_iter().filter(|c| da.elements()[ea].parent.is_some() || !c.name.contains("version")).collect();
    if !attrs.is_empty() {
        out.push(Change { kind: Kind::Changed, old: Some(ea), new: Some(eb), attrs, settings: true, ..blank() });
    }

    let (ka, kb) = (&da.elements()[ea].children, &db.elements()[eb].children);

    let mut taken = vec![false; kb.len()];
    for &ca in ka {
        let name = &da.elements()[ca].name;
        if name == "scene" {
            continue;
        }

        if let Some(k) = (0..kb.len()).find(|&k| !taken[k] && &db.elements()[kb[k]].name == name) {
            taken[k] = true;
            settings(a, ca, b, kb[k], out);
        }
    }
}

/// A map's side in pixels of the blocks [`map_diff`] looks at.
pub const BLOCK: u32 = 8;

/// A region of a map that differs: its blocks (by * `bw` + bx), the rectangle they cover (pixels, end exclusive) and how many pixels
/// differ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapRegion {
    pub blocks: Vec<u32>,
    pub rect: (u32, u32, u32, u32),
    pub pixels: usize,
}

/// The regions of a map `w` x `h` whose pixels differ (`differs(i)`, i = y * w + x): the blocks with one at least, joined where they
/// touch (corners too), the biggest first.
#[must_use]
pub fn map_diff(w: u32, h: u32, differs: &(dyn Fn(usize) -> bool + Sync)) -> Vec<MapRegion> {
    let (bw, bh) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
    let counts: Vec<usize> = (0..bw * bh)
        .into_par_iter()
        .map(|b| {
            let (bx, by) = (b % bw, b / bw);
            let mut n = 0;
            for y in by * BLOCK..((by + 1) * BLOCK).min(h) {
                for x in bx * BLOCK..((bx + 1) * BLOCK).min(w) {
                    n += usize::from(differs((y * w + x) as usize));
                }
            }

            n
        })
        .collect();

    let mut seen = vec![false; counts.len()];
    let mut out = vec![];
    for start in 0..counts.len() {
        if seen[start] || counts[start] == 0 {
            continue;
        }

        seen[start] = true;
        let mut stack = vec![start];
        let mut r = MapRegion { blocks: vec![], rect: (u32::MAX, u32::MAX, 0, 0), pixels: 0 };
        while let Some(b) = stack.pop() {
            let (bx, by) = (b as u32 % bw, b as u32 / bw);
            r.blocks.push(b as u32);
            r.pixels += counts[b];
            r.rect = (
                r.rect.0.min(bx * BLOCK),
                r.rect.1.min(by * BLOCK),
                r.rect.2.max(((bx + 1) * BLOCK).min(w)),
                r.rect.3.max(((by + 1) * BLOCK).min(h)),
            );
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (x, y) = (i64::from(bx) + dx, i64::from(by) + dy);
                    if x < 0 || y < 0 || x >= i64::from(bw) || y >= i64::from(bh) {
                        continue;
                    }

                    let n = (y as u32 * bw + x as u32) as usize;
                    if !seen[n] && counts[n] != 0 {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }

        r.blocks.sort_unstable();
        out.push(r);
    }

    out.sort_by_key(|r| std::cmp::Reverse(r.pixels));
    out
}

/// The pixels of a region's blocks, row by row (x, y).
pub fn region_pixels(r: &MapRegion, w: u32, h: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
    let bw = w.div_ceil(BLOCK);
    r.blocks.iter().flat_map(move |&b| {
        let (bx, by) = (b % bw, b / bw);
        (by * BLOCK..((by + 1) * BLOCK).min(h)).flat_map(move |y| (bx * BLOCK..((bx + 1) * BLOCK).min(w)).map(move |x| (x, y)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "<project version=\"16\">\n    <modules>\n        <Vegetation generation_seed=\"1\"/>\n    </modules>\n    <scene>\n        <SCENE_GRAPH name=\"root\" position=\"vector(0,0,0)\">\n            <children>\n";
    const TAIL: &str = "            </children>\n        </SCENE_GRAPH>\n    </scene>\n</project>\n";

    fn scene(body: &str, seed: u32) -> TedScene {
        TedScene::parse(format!("{}{body}{TAIL}", HEAD.replace("seed=\"1\"", &format!("seed=\"{seed}\""))).into_bytes()).unwrap()
    }

    fn layer(name: &str, inner: &str) -> String {
        format!(
            "<LayerInstance name=\"{name}\" flags=\" OIF_VISIBLE\" position=\"vector(0,0,0)\">\n<children>\n{inner}</children>\n</LayerInstance>\n"
        )
    }

    fn building(key: &str, x: f64) -> String {
        format!("<BUILDING_INSTANCE key=\"{key}\" name=\"{key}\" position=\"vector({x},0,0)\" orientation=\"euler(0,0,0)\"/>\n")
    }

    #[test]
    fn an_unchanged_scene_has_no_changes_and_each_kind_is_found() {
        let old_body = layer("A", &(building("hut", 0.0) + &building("hut", 10.0) + &building("barn", 20.0))) + &layer("B", "");
        let old = scene(&old_body, 1);
        assert!(diff(&old, &scene(&old_body, 1)).is_empty());

        // Indented again (as when moved into a deeper group): still the same.
        let reindented = old_body.replace("<BUILDING", "        <BUILDING");
        assert!(diff(&old, &scene(&reindented, 1)).is_empty());

        // The hut at 10 moved a little, the barn into B, a tower added, the seed changed.
        let new_body =
            layer("A", &(building("hut", 0.0) + &building("hut", 11.0) + &building("tower", 30.0))) + &layer("B", &building("barn", 20.0));
        let new = scene(&new_body, 2);
        let c = diff(&old, &new);
        let kinds = |k: Kind| c.iter().filter(|c| c.kind == k).count();
        assert_eq!((kinds(Kind::Changed), kinds(Kind::Added), kinds(Kind::Removed), kinds(Kind::Moved)), (2, 1, 0, 1), "{c:#?}");
        let hut = c.iter().find(|c| c.kind == Kind::Changed && !c.settings).unwrap();
        assert_eq!(
            hut.attrs,
            vec![AttrChange { name: "position".into(), old: Some("vector(10,0,0)".into()), new: Some("vector(11,0,0)".into()) }]
        );
        let seed = c.iter().find(|c| c.settings).unwrap();
        assert_eq!(seed.attrs[0].name, "generation_seed");
        let barn = c.iter().find(|c| c.kind == Kind::Moved).unwrap();
        assert_eq!(new.name(barn.new.unwrap()), "barn");
        assert_eq!(new.name(barn.old_parent.unwrap()), "A", "put back where it was");

        // A layer taken away with what it holds: one change.
        let c = diff(&old, &scene(&layer("B", ""), 1));
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].kind, old.name(c[0].old.unwrap())), (Kind::Removed, "A".to_owned()));
    }

    #[test]
    fn a_change_of_heights_alone_is_told_from_a_move() {
        let poly = |y: f64, px: f64| {
            format!(
                "<NOGO_REGION_POLYGON_INSTANCE name=\"n\" position=\"vector(5,{y},5)\">
<points>
<point position=\"{px},{y},0\"/>
</points>
</NOGO_REGION_POLYGON_INSTANCE>
"
            )
        };
        let old = scene(&layer("A", &(building("hut", 0.0) + &poly(0.0, 1.0))), 1);
        let raised = scene(&layer("A", &(building("hut", 0.0).replace("vector(0,0,0)", "vector(0,2.5,0)") + &poly(3.0, 1.0))), 1);
        let c = diff(&old, &raised);
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|c| c.heights_only), "{c:#?}");
        let moved = scene(&layer("A", &(building("hut", 0.0) + &poly(3.0, 2.0))), 1);
        let c = diff(&old, &moved);
        assert_eq!((c.len(), c[0].heights_only), (1, false), "a point moved sideways");
        let scaled = |y: f64| building("hut", 0.0).replace("/>", &format!(" scale=\"vector(1,{y},1)\"/>"));
        let c = diff(&scene(&layer("A", &scaled(1.0)), 1), &scene(&layer("A", &scaled(2.0)), 1));
        assert_eq!((c.len(), c[0].heights_only), (1, false), "a scale stretched in y");
    }

    #[test]
    fn of_two_alike_the_nearest_one_is_the_changed_one() {
        let old = scene(&layer("A", &(building("hut", 0.0) + &building("hut", 100.0))), 1);
        // The far one moved a little, the near one removed.
        let new = scene(&layer("A", &building("hut", 101.0)), 1);
        let c = diff(&old, &new);
        assert_eq!(c.len(), 2, "{c:#?}");
        let removed = c.iter().find(|c| c.kind == Kind::Removed).unwrap();
        assert_eq!(old.doc().get(removed.old.unwrap(), "position").as_deref(), Some("vector(0,0,0)"));
    }

    fn group(name: &str, inner: &str) -> String {
        format!("<UserInstanceGroup name=\"{name}\" position=\"vector(0,0,0)\">\n<children>\n{inner}</children>\n</UserInstanceGroup>\n")
    }

    #[test]
    fn a_removed_one_goes_back_in_front_of_the_next_that_kept_its_place_and_an_order_change_is_found() {
        let (h, t, w, b) = (building("hut", 0.0), building("tower", 10.0), building("well", 20.0), building("barn", 30.0));
        let old = scene(&layer("A", &format!("{h}{t}{w}{b}")), 1);

        // The tower taken away: back in front of the well.
        let new = scene(&layer("A", &format!("{h}{w}{b}")), 1);
        let c = diff(&old, &new);
        assert_eq!(c.len(), 1, "{c:#?}");
        assert_eq!((c[0].kind, new.name(c[0].old_before.unwrap())), (Kind::Removed, "well".to_owned()));

        // The barn put first: the one out of order, back in front of nothing (the end).
        let new = scene(&layer("A", &format!("{b}{h}{t}{w}")), 1);
        let c = diff(&old, &new);
        assert_eq!(c.len(), 1, "{c:#?}");
        assert_eq!((c[0].kind, new.name(c[0].new.unwrap()), c[0].old_before), (Kind::Reordered, "barn".to_owned(), None));
    }

    #[test]
    fn grouped_and_ungrouped_elements_are_moved_with_their_group_noted() {
        let (h, t, w) = (building("hut", 0.0), building("tower", 10.0), building("well", 20.0));
        let old = scene(&layer("A", &format!("{h}{t}{w}")), 1);
        let grouped = scene(&layer("A", &format!("{}{w}", group("g", &format!("{h}{t}")))), 1);
        let c = diff(&old, &grouped);
        let g = c.iter().position(|c| c.kind == Kind::Added).expect("the group added");
        let moved: Vec<_> = c.iter().filter(|c| c.kind == Kind::Moved).collect();
        assert_eq!(moved.len(), 2, "{c:#?}");
        assert!(moved.iter().all(|m| m.inside == Some(g) && m.old_parent.is_some()), "{c:#?}");
        assert!(!c.iter().any(|c| c.kind == Kind::Removed));

        // Back again: out of the removed group, nowhere to go back to but with it.
        let c = diff(&grouped, &old);
        let g = c.iter().position(|c| c.kind == Kind::Removed).expect("the group removed");
        let moved: Vec<_> = c.iter().filter(|c| c.kind == Kind::Moved).collect();
        assert_eq!(moved.len(), 2, "{c:#?}");
        assert!(moved.iter().all(|m| m.inside == Some(g) && m.old_parent.is_none()), "{c:#?}");
    }

    #[test]
    fn an_element_grouped_where_it_stood_is_moved_though_its_own_position_changed() {
        let (h, t) = (building("hut", 0.0), building("tower", 10.0));
        let old = scene(&layer("A", &format!("{h}{t}")), 1);

        // A group at x 5 holding the hut at -5: the hut's text differs, its place in the world does not.
        let g =
            group("g", &building("hut", -5.0)).replace("name=\"g\" position=\"vector(0,0,0)\"", "name=\"g\" position=\"vector(5,0,0)\"");
        let new = scene(&layer("A", &format!("{g}{t}")), 1);
        let c = diff(&old, &new);
        let moved: Vec<_> = c.iter().filter(|c| c.kind == Kind::Moved).collect();
        assert_eq!(moved.len(), 1, "{c:#?}");
        assert!(moved[0].inside.is_some() && !c.iter().any(|c| c.kind == Kind::Removed), "{c:#?}");

        // Somewhere else in the world: removed, not moved.
        let g = g.replace("vector(-5,0,0)", "vector(-4,0,0)");
        let c = diff(&old, &scene(&layer("A", &format!("{g}{t}")), 1));
        assert!(c.iter().any(|c| c.kind == Kind::Removed) && !c.iter().any(|c| c.kind == Kind::Moved), "{c:#?}");
    }

    #[test]
    fn values_per_variation_are_part_of_their_element() {
        let values = |y: f64| format!("<WceVariationValues wce_variations=\"b\" position=\"vector(0,{y},0)\"/>\n");
        let (h, t) = (building("hut", 0.0), building("tower", 10.0));
        let old = scene(&layer("A", &format!("{}{h}{t}", values(1.0))), 1);
        let c = diff(&old, &scene(&layer("A", &format!("{}{h}{t}", values(2.0))), 1));
        assert_eq!(c.len(), 1, "{c:#?}");
        assert!(c[0].variations && c[0].attrs.is_empty() && old.name(c[0].old.unwrap()) == "hut", "{c:#?}");

        // The hut moved behind the tower with its values: reordered, nothing else.
        let c = diff(&old, &scene(&layer("A", &format!("{t}{}{h}", values(1.0))), 1));
        assert_eq!(c.len(), 1, "{c:#?}");
        assert_eq!(c[0].kind, Kind::Reordered);
    }

    #[test]
    fn a_map_s_regions_are_its_touching_blocks() {
        let (w, h) = (64u32, 40u32);
        let mut d = vec![false; (w * h) as usize];
        // Two spots: one 2 blocks wide, one a pixel.
        for y in 3..6 {
            for x in 5..20 {
                d[(y * w + x) as usize] = true;
            }
        }

        d[(35 * w + 60) as usize] = true;
        let r = map_diff(w, h, &|i| d[i]);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].pixels, r[0].rect), (45, (0, 0, 24, 8)));
        assert_eq!((r[1].pixels, r[1].rect), (1, (56, 32, 64, 40)));
        assert_eq!(region_pixels(&r[1], w, h).count(), 64);
    }
}
