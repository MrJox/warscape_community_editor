//! What generating a project's BCAs again would do to it, before it is done (docs/plans/terrain_battle_finish.md, "Protected BCAs"):
//! the generator's BCAs ([`super::generate`]) held against those the project has. The protected ones (no active `ECProcedural`) stay as
//! they are, and none of their type is made on the tile one stands on; a generated one that comes out the same keeps its text and its
//! ids; the others are changed, gone or new. Terry removes and writes all of its own instead.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use wce_formats::xml_doc::{XmlError, XmlSplice};

use super::{Bca, Dz, Spec, is_generated, terry_xml};
use crate::cells::CellLayer;
use crate::nogo::{self, Allowed};
use crate::terry::{EntityKind, TerryEntity, TerryProject};

/// Metres in a cell.
const CELL: f64 = 256.0;

/// Points closer than this (metres) are the same: Terry writes a zone's with six digits.
const SAME: f64 = 0.06;

/// What happens to a BCA.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fate {
    New,
    Changed,
    Gone,

    /// Made with errors, and left out (`delete_invalid`).
    LeftOut,

    /// Not the generator's: left as it is.
    Protected,
    Same,
}

/// A BCA of the project, or one the generator makes, and what happens to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub fate: Fate,

    /// The project's (none: it isn't there yet).
    pub id: Option<u64>,

    /// The generator's (its index in what [`super::generate`] made).
    pub made: Option<usize>,
    pub name: String,
    pub kind: String,

    /// Its centre, in cells from the map's north-west corner.
    pub at: (f64, f64),

    /// Why.
    pub note: String,

    /// An ambush the game never uses for the no-go map (left out, unless it is protected): how many of its cells allow no land battles.
    pub blocked: usize,
}

impl Row {
    /// Whether some of its cells keep it from being used, and not all.
    pub fn partly(&self) -> bool {
        (1..nogo::CELLS).contains(&self.blocked)
    }
}

/// Which BCAs are generated again.
#[derive(Clone, Debug, PartialEq)]
pub enum Scope {
    All,

    /// Those centred in one of these rectangles of cells (x0, y0, x1, y1; the ends not in it).
    Cells(Vec<[f64; 4]>),

    /// These of the project.
    These(HashSet<u64>),
}

/// What the generator made of a map (on a worker).
#[derive(Clone, Debug, Default)]
pub struct Made {
    pub spec: Spec,
    pub w: u32,
    pub h: u32,
    pub bcas: Vec<Bca>,

    /// The cells' tile instances ([`super::cell_instances`]).
    pub cells: Vec<i32>,
}

impl Made {
    fn cell(&self, at: (f64, f64)) -> Option<i32> {
        // A centre on a corner of cells is the south-eastern one's, as the generator counts.
        let (x, y) = ((at.0 + 1e-4).floor() as i64, (at.1 + 1e-4).floor() as i64);
        let on = x >= 0 && y >= 0 && x < i64::from(self.w) && y < i64::from(self.h);
        on.then(|| self.cells.get((y * i64::from(self.w) + x) as usize).copied()).flatten().filter(|&i| i >= 0)
    }

    /// Whether a BCA of the generator's is made of the tile under a place.
    fn stands_on(&self, b: &Bca, at: (f64, f64)) -> bool {
        exact(at) == Some(b.cell) || self.cell(at) == Some(b.instance as i32)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// By fate, then in the project's or the generator's order.
    pub rows: Vec<Row>,
}

/// The corner of cells a centre is on, as the generator puts them.
fn exact(at: (f64, f64)) -> Option<(i32, i32)> {
    let c = (at.0.round(), at.1.round());
    ((at.0 - c.0).abs() < 1e-3 && (at.1 - c.1).abs() < 1e-3).then_some((c.0 as i32, c.1 as i32))
}

/// A BCA's centre in cells from the map's north-west corner.
pub fn centre(p: &TerryProject, id: u64, w: u32, h: u32) -> (f64, f64) {
    let at = p.world_position(id);
    (f64::from(w / 2) + at[0] / CELL, f64::from(h / 2) - at[2] / CELL)
}

/// Whether a zone of a project is one the generator makes.
fn same_zone(p: &TerryProject, z: &TerryEntity, d: &Dz, (w, h): (u32, u32)) -> bool {
    let Some(c) = p.component(z, "ECDeploymentZone") else { return false };
    let is = |a: &str, v: &str| p.doc.get(c, a).as_deref() == Some(v);
    if !is("alliance_id", &d.alliance.to_string())
        || !is("configuration", &d.configuration.to_string())
        || !is("deployment_category", &format!("DZC_{}", d.category.to_uppercase()))
        || z.children.len() != d.regions.len()
    {
        return false;
    }

    let (cw, ch) = (f64::from(w / 2), f64::from(h / 2));
    z.children.iter().zip(&d.regions).all(|(&id, r)| {
        let Some(e) = p.entity(id) else { return false };
        let kind = p.component(e, "ECDeploymentZoneRegion").and_then(|c| p.doc.get(c, "region_type"));
        if kind.as_deref() != Some(if r.subtractive { "DZRT_SUBTRACTIVE" } else { "DZRT_ADDITIVE" }) {
            return false;
        }

        let Some((pts, true)) = p.polyline(e) else { return false };
        let at = p.world_position(id);
        pts.len() == r.points.len()
            && pts.iter().zip(&r.points).all(|(q, &(x, y))| {
                let to = ((f64::from(x) - cw) * CELL, (ch - f64::from(y)) * CELL);
                (at[0] + q[0] - to.0).abs() < SAME && (at[2] + q[1] - to.1).abs() < SAME
            })
    })
}

/// Whether zones of a project are those of `b`, in their order.
pub(super) fn same_zones(p: &TerryProject, zones: &[&TerryEntity], b: &Bca, size: (u32, u32)) -> bool {
    zones.len() == b.zones.len() && zones.iter().zip(&b.zones).all(|(z, d)| same_zone(p, z, d, size))
}

/// What of a BCA of the project (of the type and at the place of `b`) is not as the generator makes it: nothing, or in words. Its height
/// isn't looked at (it goes nowhere: BOB writes none).
fn difference(p: &TerryProject, e: &TerryEntity, b: &Bca, made: &Made) -> Option<&'static str> {
    let kids: Vec<&TerryEntity> = e.children.iter().filter_map(|&c| p.entity(c)).collect();
    let (zones, rest): (Vec<_>, Vec<_>) = kids.into_iter().partition(|k| matches!(p.kind(k), EntityKind::DeploymentZone));
    let side = f64::from(2048 + made.spec.types.get(b.type_index).map_or(0, |t| t.boundary) * 256);
    let square = |k: &TerryEntity, s: f64| p.rectangle(k).is_some_and(|r| (r[0] - s).abs() < SAME && (r[1] - s).abs() < SAME);
    let level = |k: &TerryEntity| p.local_position(k).is_none_or(|l| l[0].abs() < SAME && l[2].abs() < SAME);
    match &rest[..] {
        [region] if square(e, 2048.0) && square(region, side) && level(region) => {}
        _ => return Some("its size"),
    }

    let same = same_zones(p, &zones, b, (made.w, made.h));
    (!same).then_some("its deployment zones")
}

/// An entity's text and all that hangs from it, as a number: whether it is what it was.
pub fn text_hash(p: &TerryProject, id: u64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.entity_text(id).hash(&mut h);
    h.finish()
}

fn within(rects: &[[f64; 4]], c: (f64, f64)) -> bool {
    rects.iter().any(|r| c.0 >= r[0] && c.1 >= r[1] && c.0 < r[2] && c.1 < r[3])
}

impl Plan {
    pub fn new(p: &TerryProject, made: &Made, scope: &Scope) -> Self {
        Self::on(p, made, scope, None)
    }

    /// [`Self::new`] on a map with a no-go map: the ambushes the game would never use for it are left out, unless the spec keeps them.
    pub fn on(p: &TerryProject, made: &Made, scope: &Scope, nogo: Option<&CellLayer>) -> Self {
        let nogo = nogo.filter(|_| !made.spec.keep_unused);
        let blocked_at = |kind: &str, cell| nogo.filter(|_| kind == "land_ambush").map_or(0, |l| nogo::blocked(l, Allowed::Land, cell));
        let unused = |blocked: usize| match blocked {
            0 => String::new(),
            n => format!("the no-go map allows no land battles on {n} of its {} cells: the game never uses it", nogo::CELLS),
        };
        let mut at: HashMap<(i32, i32), Vec<(&TerryEntity, String)>> = HashMap::new();
        let (mut guards, mut rows, mut out) = (vec![], vec![], vec![]);
        for e in p.with_component("ECBattleCatchmentArea") {
            let EntityKind::Bca(kind) = p.kind(e) else { continue };
            let c = centre(p, e.id, made.w, made.h);
            let asked = match scope {
                Scope::All => true,
                Scope::Cells(r) => within(r, c),
                Scope::These(ids) => ids.contains(&e.id),
            };
            let row = |fate, note: &str| Row {
                fate,
                id: Some(e.id),
                made: None,
                name: e.name.clone(),
                kind: kind.clone(),
                at: c,
                note: note.to_owned(),
                blocked: 0,
            };
            if !is_generated(p, e) {
                if asked {
                    let blocked = exact(c).map_or(0, |c| blocked_at(&kind, c));
                    rows.push(Row { blocked, ..row(Fate::Protected, &unused(blocked)) });
                }
                guards.push((c, kind));
                continue;
            }

            if !asked {
                // Not looked at, and not made twice.
                out.push((c, kind));
                continue;
            }

            let (gone, twin) =
                (row(Fate::Gone, "no tile makes it"), exact(c).and_then(|c| at.get(&c)).is_some_and(|v| v.iter().any(|x| x.1 == kind)));
            match exact(c).filter(|_| !twin) {
                Some(c) => {
                    at.entry(c).or_default().push((e, kind));
                    rows.push(gone);
                }
                None if twin => rows.push(Row { note: "another of its type is at its place".to_owned(), ..gone }),
                None => rows.push(Row { note: "off the cells' corners".to_owned(), ..gone }),
            }
        }

        let place: HashMap<u64, usize> = rows.iter().enumerate().filter_map(|(i, r)| Some((r.id?, i))).collect();
        let mut by_kind: HashMap<&str, Vec<(f64, f64)>> = HashMap::new();
        for (c, kind) in &guards {
            by_kind.entry(kind).or_default().push(*c);
        }

        let taken: HashSet<((i32, i32), &str)> = out.iter().filter_map(|(c, k)| Some((exact(*c)?, k.as_str()))).collect();
        // The types and places asked for, by what stands there.
        let asked_tiles: Option<HashSet<(&str, i32)>> = matches!(scope, Scope::These(_)).then(|| {
            let of =
                |r: &Row| made.cell(r.at).map(|i| (made.spec.types.iter().find(|t| t.name == r.kind).map_or("", |t| t.name.as_str()), i));
            rows.iter().filter_map(of).collect()
        });
        for (i, b) in made.bcas.iter().enumerate() {
            let here = (f64::from(b.cell.0), f64::from(b.cell.1));
            let old = at.get(&b.cell).and_then(|v| v.iter().find(|x| x.1 == b.kind)).map(|x| x.0);
            let asked = match (scope, &asked_tiles) {
                (Scope::Cells(r), _) => within(r, here),
                (_, Some(tiles)) => old.is_some() || tiles.contains(&(b.kind.as_str(), b.instance as i32)),
                _ => true,
            };
            if !asked || taken.contains(&(b.cell, b.kind.as_str())) {
                continue;
            }

            let guarded = by_kind.get(b.kind.as_str()).is_some_and(|v| v.iter().any(|&c| made.stands_on(b, c)));
            let blocked = blocked_at(&b.kind, b.cell);
            let left_out = blocked > 0 || (made.spec.delete_invalid && !b.errors.is_empty());
            let why = || b.errors.iter().cloned().chain((blocked > 0).then(|| unused(blocked))).collect::<Vec<_>>().join("; ");
            let row = |fate, note: String| Row {
                fate,
                id: None,
                made: Some(i),
                name: b.name.clone(),
                kind: b.kind.clone(),
                at: here,
                note,
                blocked,
            };
            match old.map(|e| (e, place[&e.id])) {
                Some((_, k)) if guarded => "a protected one of its type is on its tile".clone_into(&mut rows[k].note),
                Some((_, k)) if left_out => (rows[k].note, rows[k].blocked) = (why(), blocked),
                Some((e, k)) => {
                    let what = difference(p, e, b, made);
                    let r = &mut rows[k];
                    r.fate = if what.is_some() { Fate::Changed } else { Fate::Same };
                    (r.made, r.note) = (Some(i), what.unwrap_or_default().to_owned());
                }
                None if guarded => {}
                None if left_out => rows.push(row(Fate::LeftOut, why())),
                None => rows.push(row(Fate::New, b.errors.join("; "))),
            }
        }

        // Those that a few painted cells would bring back first.
        rows.sort_by_key(|r| (r.fate, if r.partly() { r.blocked } else { nogo::CELLS }));
        Self { rows }
    }

    pub fn count(&self, fate: Fate) -> usize {
        self.of(fate).len()
    }

    /// The rows of a fate.
    pub fn of(&self, fate: Fate) -> &[Row] {
        let from = self.rows.partition_point(|r| r.fate < fate);
        &self.rows[from..self.rows.partition_point(|r| r.fate <= fate)]
    }

    /// Whether doing it would do something.
    pub fn changes(&self) -> bool {
        [Fate::New, Fate::Changed, Fate::Gone].iter().any(|&f| self.count(f) > 0)
    }

    /// Does it to the project it was made of: the splices that did it (`height`: metres at a point, metres from the map's centre). A
    /// changed one keeps its name; a new one's is the generator's, or the next free number where that is taken.
    ///
    /// # Errors
    ///
    /// The text can't be edited.
    pub fn apply(&self, p: &mut TerryProject, made: &Made, height: &dyn Fn(f64, f64) -> f64) -> Result<Vec<XmlSplice>, XmlError> {
        let old: Vec<u64> = [Fate::Changed, Fate::Gone].iter().flat_map(|&f| self.of(f)).filter_map(|r| r.id).collect();
        let gone: HashSet<u64> = self.of(Fate::Gone).iter().filter_map(|r| r.id).collect();
        let mut names: HashSet<&str> =
            p.with_component("ECBattleCatchmentArea").filter(|e| !gone.contains(&e.id)).map(|e| e.name.as_str()).collect();
        let number = |n: &str| n.strip_prefix("BCA ").and_then(|v| v.parse::<usize>().ok());
        let mut next = names.iter().copied().chain(made.bcas.iter().map(|b| b.name.as_str())).filter_map(number).max().map_or(0, |n| n + 1);
        let mut bcas = vec![];
        for r in self.of(Fate::Changed).iter().chain(self.of(Fate::New)) {
            let Some(b) = r.made.and_then(|i| made.bcas.get(i)) else { continue };
            let mut b = b.clone();
            if r.id.is_some() {
                b.name.clone_from(&r.name);
            } else if !names.insert(&r.name) {
                b.name = format!("BCA {next:05}");
                next += 1;
            }
            bcas.push(b);
        }

        // In the generator's order, as Terry writes them.
        bcas.sort_by_key(|b| (b.instance, b.type_index));
        let first = p.next_id();
        let mut out = if old.is_empty() { vec![] } else { p.remove_entities(&old)? };
        if !bcas.is_empty() {
            let (xml, _) = terry_xml(&made.spec, &bcas.iter().collect::<Vec<_>>(), made.w, made.h, first, height);
            out.extend(p.insert_entities(&xml)?);
        }

        Ok(out)
    }
}
