//! A battle map's battle catchment areas (BCAs): the generated ones and the protected (docs/plans/terrain_battle_finish.md, "Protected
//! BCAs: the design"), and the generator's work done to them as one step of the history.

use std::collections::{HashMap, HashSet};

use wce_editor_core::inspector::Inspector;
use wce_foundation::log;
use wce_terrain::MapModel;
use wce_terrain::bca::one::{self, Rules};
use wce_terrain::bca::plan::{Fate, Made, Plan, centre, text_hash};
use wce_terrain::bca::{BcaType, Spec, is_generated, procedural, terry_xml};
use wce_terrain::terry::{EntityKind, TerryEntity};

use crate::MapDocument;
use crate::document::TERRY_CELL;
use crate::terry::{TerryAttrCommand, TerryAttrsCommand, TerryRevision};

/// The generated BCAs' ids and texts as the file or the generator had them: one that is in neither was edited by hand.
#[derive(Default)]
pub struct Seen(HashSet<(u64, u64)>);

impl Seen {
    pub(crate) fn of(model: Option<&MapModel>) -> Self {
        let p = model.and_then(|m| m.project.as_ref()).map(|p| p.get());
        Self(p.map(|p| procedural(p).into_iter().map(|id| (id, text_hash(p, id))).collect()).unwrap_or_default())
    }
}

impl MapDocument {
    /// Whether an entity is a battle map's BCA.
    pub fn is_battle_area(&self, id: u64) -> bool {
        !self.terry_frame.y_from_lf && self.project().is_some_and(|p| p.entity(id).is_some_and(|e| matches!(p.kind(e), EntityKind::Bca(_))))
    }

    /// Whether an entity is a BCA the generator leaves as it is.
    pub fn is_protected_area(&self, id: u64) -> bool {
        self.is_battle_area(id) && self.project().is_some_and(|p| p.entity(id).is_some_and(|e| !is_generated(p, e)))
    }

    /// Protects BCAs from the generator, or gives them to it: one step on the history. How many it changed.
    ///
    /// # Errors
    ///
    /// None of them is a BCA, or the scene can't be edited.
    pub fn protect_areas(&mut self, ids: &[u64], on: bool) -> Result<usize, String> {
        let ids: Vec<u64> = ids.iter().copied().filter(|&id| self.is_battle_area(id)).collect();
        if ids.is_empty() {
            return Err("no battle catchment area is selected".to_owned());
        }

        let ids: Vec<u64> = ids.into_iter().filter(|&id| self.is_protected_area(id) != on).collect();
        if !ids.is_empty() {
            let name = if on { "protect battle catchment areas" } else { "unprotect battle catchment areas" };
            self.edit_scene(name, |p| p.set_generated(&ids, !on).map_err(|e| e.to_string()))?;
        }

        Ok(ids.len())
    }

    /// The generated BCAs a plan would change or take away that were edited by hand since the map was opened.
    pub fn areas_by_hand(&self, plan: &Plan) -> Vec<u64> {
        let Some(p) = self.project() else { return vec![] };
        let rows = [Fate::Changed, Fate::Gone].into_iter().flat_map(|f| plan.of(f));
        rows.filter_map(|r| r.id).filter(|&id| !self.areas.0.contains(&(id, text_hash(p, id)))).collect()
    }

    /// Does what a plan of this scene says: one step on the history, or none when it changes nothing.
    ///
    /// # Errors
    ///
    /// The map has no scene, or its text can't be edited.
    pub fn generate_areas(&mut self, plan: &Plan, made: &Made) -> Result<(), String> {
        if !plan.changes() {
            return Ok(());
        }

        let height = self.ground();
        let before = self.project().map_or(0, wce_terrain::terry::TerryProject::next_id);
        self.edit_scene("generate battle catchment areas", |p| plan.apply(p, made, &height).map_err(|e| e.to_string()))?;
        if let Some(p) = self.project() {
            let new: Vec<(u64, u64)> = procedural(p).into_iter().filter(|&id| id >= before).map(|id| (id, text_hash(p, id))).collect();
            self.areas.0.extend(new);
        }

        Ok(())
    }

    /// The Inspector's *protected* switch of some BCAs: what it was set to.
    pub(crate) fn inspect_protected(&self, ids: &[u64], ins: &mut dyn Inspector) -> Option<bool> {
        let n = ids.iter().filter(|&&id| self.is_protected_area(id)).count();
        let mut on = n == ids.len();
        let label = if n == 0 || on { "protected".to_owned() } else { format!("protected ({n} of {})", ids.len()) };
        let set = ins.edit_bool("protected", &label, &mut on);
        ins.tooltip("Generate leaves a protected battle catchment area as it is, and makes no other of its type on its tile. One that isn't is the generator's: the next Generate may change it or take it away.");
        set.then_some(on)
    }

    /// The types a battle area can have: the kit's.
    pub fn area_types(&self) -> Vec<String> {
        self.area_rules.as_ref().map(|r| r.spec.types.iter().map(|t| t.name.clone()).collect()).unwrap_or_default()
    }

    fn cell_at(&self, at: [f64; 2]) -> (f64, f64) {
        self.terry_frame.cell_of(at[0], at[1], self.placed.width, self.placed.height)
    }

    /// Where a battle area of a type made at a point goes (metres): the centre of the tile there that makes the type, with its name;
    /// else the nearest corner of cells.
    pub fn area_place(&self, kind: &str, at: [f64; 2]) -> ([f64; 2], Option<String>) {
        let c = self.cell_at(at);
        let cell = (c.0.floor() as i32, c.1.floor() as i32);
        let tile = self.area_rules.as_ref().and_then(|r| one::on_tile(r, &self.db, &self.placed, kind, cell));
        let (corner, name) = tile.map_or(((c.0.round() as i32, c.1.round() as i32), None), |(c, n)| (c, Some(n)));
        let (x, z) = self.terry_frame.of_cell(f64::from(corner.0), f64::from(corner.1), self.placed.width, self.placed.height);
        ([x, z], name)
    }

    /// A battle area made by hand at [`Self::area_place`], with the deployment zones the generator gives its type there: one step on the
    /// history. Its id, and what to say.
    ///
    /// # Errors
    ///
    /// The map takes none, or one of the type is there already.
    pub fn new_area(&mut self, kind: &str, at: [f64; 2]) -> Result<(u64, String), String> {
        if self.terry_frame.y_from_lf {
            return Err(
                "battle catchment areas are a battle map's (a campaign map's .terry has props, VFX and environment volumes)".to_owned()
            );
        }

        let (place, tile) = self.area_place(kind, at);
        let c = self.cell_at(place);
        let cell = (c.0.round() as i32, c.1.round() as i32);
        let (w, h) = (self.placed.width, self.placed.height);
        if cell.0 < 0 || cell.1 < 0 || cell.0 > w as i32 || cell.1 > h as i32 {
            return Err("that is off the map".to_owned());
        }

        let p = self.project().ok_or("this map has no .terry project")?;
        let twin = p.with_component("ECBattleCatchmentArea").find(|e| {
            let c = centre(p, e.id, w, h);
            (c.0 - f64::from(cell.0)).hypot(c.1 - f64::from(cell.1)) < 0.5 && matches!(p.kind(e), EntityKind::Bca(k) if k == kind)
        });
        if let Some(e) = twin {
            return Err(format!("{} ({kind}) is there already: protect that one to keep it from Generate", e.name));
        }

        // A type the kit's spec doesn't have, or no spec: a plain one, a cell larger around, as most are.
        let known = self.area_rules.clone().filter(|r| r.spec.types.iter().any(|t| t.name == kind));
        let rules = known.unwrap_or_else(|| {
            let t = BcaType { name: kind.to_owned(), boundary: 1, ..BcaType::default() };
            std::sync::Arc::new(Rules { spec: Spec { types: vec![t], ..Spec::default() }, roots: vec![] })
        });
        let mut b = one::make(&rules, &self.db, &self.placed, kind, cell)?;
        b.name = one::free_name(p);
        // Zones with an error are not ones to play with.
        let wrong = b.errors.join("; ");
        if !b.errors.is_empty() {
            b.zones.clear();
        }

        let id = p.next_id();
        let (xml, _) = terry_xml(&rules.spec, &[&b], w, h, id, &self.ground());
        let xml = xml.replace("{i}{i}<ECProcedural active=\"true\"/>\n", "");
        self.edit_scene("new battle catchment area", |p| p.insert_entities(&xml).map_err(|e| e.to_string()))?;
        let on = tile.map_or_else(|| format!("at cell {}, {}", cell.0, cell.1), |t| format!("on {t}"));
        let zones = match (b.zones.len(), wrong.is_empty()) {
            (_, false) => format!("; no deployment zones: {wrong}"),
            (0, _) => String::new(),
            (n, _) => format!("; {n} deployment zones"),
        };
        Ok((id, format!("{} ({kind}) {on}{zones}", b.name)))
    }

    /// The LF's metres at a point.
    fn ground(&self) -> impl Fn(f64, f64) -> f64 + use<> {
        let (placed, frame) = (self.placed.clone(), self.terry_frame);
        move |x, z| {
            let (cx, cy) = frame.cell_of(x, z, placed.width, placed.height);
            placed.lf_metres(cx, cy)
        }
    }

    /// Makes the deployment zones of battle areas again, as the generator would where they are: one step on the history, or none when
    /// they are those already. What was done.
    ///
    /// # Errors
    ///
    /// None of them can have zones, or the ground there gives none: they keep what they have.
    pub fn remake_zones(&mut self, ids: &[u64]) -> Result<String, String> {
        let rules = self.area_rules.clone().ok_or("no Assembly Kit has the generator's rules (bca_generation_spec.xml)")?;
        let p = self.project().ok_or("this map has no .terry project")?;
        let (size, mut made, mut wrong) = ((self.placed.width, self.placed.height), vec![], vec![]);
        for e in ids.iter().filter(|&&id| self.is_battle_area(id)).filter_map(|&id| p.entity(id)) {
            let EntityKind::Bca(kind) = p.kind(e) else { continue };
            if !has_zones(&rules.spec, &kind) {
                wrong.push(format!("{}: {kind} has no deployment zones of its own", e.name));
                continue;
            }

            let c = centre(p, e.id, size.0, size.1);
            let b = one::make(&rules, &self.db, &self.placed, &kind, (c.0.round() as i32, c.1.round() as i32))?;
            if b.errors.is_empty() { made.push((e.id, b)) } else { wrong.push(format!("{}: {}", e.name, b.errors.join("; "))) }
        }

        if made.is_empty() {
            return Err(if wrong.is_empty() { "no battle catchment area is selected".to_owned() } else { wrong.join("; ") });
        }

        let ground = self.ground();
        let mut changed = 0;
        // An edit that changes nothing is not put on the history.
        let same = made.iter().all(|(id, b)| one::same(p, *id, b, size));
        if !same {
            self.edit_scene("make deployment zones", |p| {
                let mut out = vec![];
                for (id, b) in &made {
                    let s = one::set_zones(p, *id, b, size, &ground).map_err(|e| e.to_string())?;
                    changed += usize::from(!s.is_empty());
                    out.extend(s);
                }
                Ok(out)
            })?;
        }

        let kept = made.len() - changed;
        let mut said = format!("deployment zones made again: {changed}; as they were: {kept}");
        if !wrong.is_empty() {
            said += &format!("; left alone: {}", wrong.join("; "));
        }
        Ok(said)
    }

    pub(crate) fn remake_zones_said(&mut self, ids: &[u64]) {
        match self.remake_zones(ids) {
            Ok(m) => log::info(m),
            Err(e) => log::warn(format!("deployment zones: {e}")),
        }
    }

    /// What moves when items do: a deployment zone is its regions; the regions of a battle area's zones follow it.
    pub(crate) fn moved_with(&self, items: impl Iterator<Item = u64>) -> (Vec<u64>, HashMap<u64, u64>) {
        let (mut ids, mut followers) = (vec![], HashMap::new());
        let p = self.project().filter(|_| !self.terry_frame.y_from_lf);
        for id in items {
            let Some((p, e)) = p.and_then(|p| Some((p, p.entity(id)?))) else {
                ids.push(id);
                continue;
            };
            match p.kind(e) {
                EntityKind::DeploymentZone => ids.extend(&e.children),
                EntityKind::Bca(_) => {
                    ids.push(id);
                    let regions = one::zones_of(p, id).into_iter().filter_map(|z| p.entity(z)).flat_map(|z| &z.children);
                    followers.extend(regions.map(|&r| (r, id)));
                }
                _ => ids.push(id),
            }
        }
        ids.extend(followers.keys());
        (ids, followers)
    }

    /// The place of a deployment region moved by some metres, on the ground there.
    pub(crate) fn region_moved(&self, start: &crate::document::GestureStart, by: [f64; 2]) -> String {
        let (x, z) = (start.position[0] + by[0], start.position[2] + by[1]);
        let y = if by == [0.0; 2] { start.position[1] } else { self.lf_metres_at(x, z) };
        crate::document::texts([x, y, z])
    }

    /// The Inspector's rows of a battle area: what it is, where, and its deployment zones.
    pub(crate) fn inspect_area(&mut self, e: &TerryEntity, ins: &mut dyn Inspector) -> Asked {
        let mut asked = Asked::default();
        let (w, h) = (self.placed.width, self.placed.height);
        let Some(p) = self.project() else { return asked };
        let EntityKind::Bca(kind) = p.kind(e) else { return asked };
        let c = centre(p, e.id, w, h);
        let cell = (c.0.floor() as i32, c.1.floor() as i32);
        let region = e.children.iter().filter_map(|&k| p.entity(k)).find(|k| matches!(p.kind(k), EntityKind::CatchmentRegion));
        let region = region.and_then(|r| Some((r.id, p.rectangle(r)?)));
        let zones: Vec<(String, String)> = one::zones_of(p, e.id)
            .into_iter()
            .filter_map(|z| p.entity(z))
            .map(|z| {
                let of = |a: &str| p.component(z, "ECDeploymentZone").and_then(|c| p.doc.get(c, a)).unwrap_or_default();
                let points: usize = z.children.iter().filter_map(|&r| p.polyline(p.entity(r)?)).map(|l| l.0.len()).sum();
                let who = if of("alliance_id") == "1" { "magenta" } else { "green" };
                (z.name.clone(), format!("{who}, {}, {points} points", plain(&of("deployment_category"))))
            })
            .collect();

        ins.section("Battle catchment area");
        let mut types = self.area_types();
        if types.is_empty() {
            types = crate::document::choices_of("catchment_type").iter().map(|s| (*s).to_owned()).collect();
        }
        if !types.contains(&kind) {
            types.push(kind.clone());
        }
        let mut k = types.iter().position(|t| *t == kind).unwrap_or(0) as i32;
        if ins.edit_choice("ECBattleCatchmentArea.catchment_type", "type", &mut k, &types) {
            asked.kind = types.get(k.max(0) as usize).filter(|t| **t != kind).cloned();
        }
        ins.tooltip("The battles fought in it. Its deployment zones stay as they are: make them again after changing it.");

        let mut at = [c.0 as f32, c.1 as f32];
        if ins.edit_float2("cell", "cell", &mut at, 0.2) {
            asked.cell = Some((at[0].round() as i32, at[1].round() as i32));
        }
        ins.tooltip("Its centre, in cells from the map's north-west corner. Its deployment zones move with it.");
        if let Some((id, r)) = region {
            let mut cells = (r[0] / TERRY_CELL).round() as i64;
            if ins.edit_int("region", "region (cells)", &mut cells, 0.1) {
                asked.region = Some((id, cells.clamp(1, 64)));
            }
            ins.tooltip("A side of the part of the campaign map whose battles are fought here. The battle's own ground is always 8 cells.");
        }
        let tile = self.tile_under(cell);
        ins.text("tile", "tile", if tile.is_empty() { "none" } else { &tile });

        ins.section(&format!("Deployment zones ({})", zones.len()));
        for (name, what) in &zones {
            ins.text(name, name, what);
        }
        let can = self.area_rules.as_ref().is_some_and(|r| has_zones(&r.spec, &kind));
        asked.zones = self.inspect_zones_button(1, can, ins);
        asked
    }

    /// The Inspector's button that makes zones again. Whether it was pressed.
    pub(crate) fn inspect_zones_button(&self, n: usize, can: bool, ins: &mut dyn Inspector) -> bool {
        let label = if n == 1 { "Make its zones" } else { "Make their zones" };
        let tip = match (can, self.area_rules.is_some()) {
            (_, false) => "No Assembly Kit has the generator's rules (bca_generation_spec.xml)",
            (false, _) => "The generator gives this type none",
            _ => "By the generator's rules, from the tiles there, in the place of those it has",
        };
        ins.wide_buttons(&[("make_zones", label, tip, can && self.area_rules.is_some())]) == Some(0)
    }

    /// The Inspector's rows of a deployment zone.
    pub(crate) fn inspect_zone(&mut self, e: &TerryEntity, ins: &mut dyn Inspector) -> Asked {
        let mut asked = Asked::default();
        let Some(p) = self.project() else { return asked };
        let Some(c) = p.component(e, "ECDeploymentZone") else { return asked };
        let of = |a: &str| p.doc.get(c, a).unwrap_or_default();
        ins.section("Deployment zone");
        let area = p.parent_of(e.id).and_then(|a| p.entity(a)).map_or("none: the game doesn't use it", |a| a.name.as_str());
        ins.text("area", "battle area", area);
        let (alliance, category) = (of("alliance_id"), of("deployment_category"));
        let mut k = i32::from(alliance == "1");
        if ins.edit_choice("ECDeploymentZone.alliance_id", "side", &mut k, &[side("0"), side("1")]) && k.to_string() != alliance {
            asked.zone.push(("alliance_id", alliance, k.to_string()));
        }
        ins.tooltip("Which alliance deploys here: the colour its outline has on the map");
        let list = crate::document::choices_of("deployment_category");
        let mut names: Vec<String> = list.iter().map(|v| (*v).to_owned()).collect();
        if !names.contains(&category) {
            names.push(category.clone());
        }
        let mut k = names.iter().position(|v| *v == category).unwrap_or(0) as i32;
        let shown: Vec<String> = names.iter().map(|v| plain(v)).collect();
        if ins.edit_choice("ECDeploymentZone.deployment_category", "category", &mut k, &shown) {
            asked
                .zone
                .extend(names.get(k.max(0) as usize).filter(|v| **v != category).map(|v| ("deployment_category", category, v.clone())));
        }
        for (attr, label, tip) in [
            ("configuration", "configuration", "The pair of zones it is of: a battle uses one configuration's two"),
            ("facing_direction", "facing (degrees)", "The kit's zones all have 0"),
        ] {
            let was = of(attr);
            let mut v = was.trim().parse::<i64>().unwrap_or(0);
            if ins.edit_int(&format!("ECDeploymentZone.{attr}"), label, &mut v, 0.1) {
                asked.zone.push((attr, was, v.max(0).to_string()));
            }
            ins.tooltip(tip);
        }
        for (i, &r) in e.children.iter().enumerate() {
            let Some(r) = p.entity(r) else { continue };
            let cut =
                p.component(r, "ECDeploymentZoneRegion").and_then(|c| p.doc.get(c, "region_type")).as_deref() == Some("DZRT_SUBTRACTIVE");
            let points = p.polyline(r).map_or(0, |l| l.0.len());
            ins.text(&format!("region.{i}"), &r.name, &format!("{points} points{}", if cut { ", taken out" } else { "" }));
        }
        asked
    }

    /// Does what was asked for in the rows of an area or a zone.
    pub(crate) fn do_area_asked(&mut self, id: u64, asked: Asked) {
        let key = |what: u64| (id ^ what << 56) | 1 << 63 | 1;
        let of = |component: &str, attr: &str, before: String, after: String, revision: &TerryRevision| TerryAttrCommand {
            id,
            component: component.to_owned(),
            attr: attr.to_owned(),
            before,
            after,
            key: 0,
            revision: revision.clone(),
        };
        let revision = self.terry_revision.clone();
        if let Some(kind) = asked.kind
            && let Some(p) = self.project()
            && let Some(EntityKind::Bca(was)) = p.entity(id).map(|e| p.kind(e))
        {
            self.push_terry(Box::new(of("ECBattleCatchmentArea", "catchment_type", was, kind, &revision)));
        }

        if let Some(cell) = asked.cell {
            self.put_area(id, cell, key(1));
        }

        if let Some((region, cells)) = asked.region
            && let Some(p) = self.project()
            && let Some(c) = p.entity(region).and_then(|e| p.component(e, "ECRectangle"))
        {
            let side = wce_terrain::terry::number_text(cells as f64 * TERRY_CELL);
            let edits = ["width", "height"].map(|a| TerryAttrCommand {
                id: region,
                ..of("ECRectangle", a, p.doc.get(c, a).unwrap_or_default(), side.clone(), &revision)
            });
            if edits.iter().any(|e| e.before != e.after) {
                self.push_terry(Box::new(TerryAttrsCommand { edits: edits.into(), key: key(2) }));
            }
        }

        for (attr, before, after) in asked.zone.into_iter().filter(|(_, b, a)| b != a) {
            let mut edits = vec![];
            // Its name says which it is, as the kit's do.
            if let Some(p) = self.project()
                && let Some(e) = p.entity(id)
                && let Some(c) = p.component(e, "ECDeploymentZone")
            {
                let get = |a: &str| if a == attr { after.clone() } else { p.doc.get(c, a).unwrap_or_default() };
                let was = |a: &str| p.doc.get(c, a).unwrap_or_default();
                if e.name == format!("DZ {}/{}", was("configuration"), was("alliance_id")) {
                    let name = format!("DZ {}/{}", get("configuration"), get("alliance_id"));
                    edits.push(of("", "name", e.name.clone(), name, &revision));
                }
            }
            edits.push(of("ECDeploymentZone", attr, before, after, &revision));
            self.push_terry(Box::new(TerryAttrsCommand { edits, key: key(3) }));
        }

        if asked.zones {
            self.remake_zones_said(&[id]);
        }
    }

    /// Puts a battle area's centre on a corner of cells, its deployment zones with it (steps of one `gesture` merge).
    pub fn put_area(&mut self, id: u64, cell: (i32, i32), gesture: u64) {
        let (w, h) = (self.placed.width, self.placed.height);
        let cell = (cell.0.clamp(0, w as i32), cell.1.clamp(0, h as i32));
        let (x, z) = self.terry_frame.of_cell(f64::from(cell.0), f64::from(cell.1), w, h);
        let Some(start) = self.gesture_start(id) else { return };
        let by = [x - start.position[0], z - start.position[2]];
        if by == [0.0; 2] {
            return;
        }

        let (_, followers) = self.moved_with(std::iter::once(id));
        let mut sets = vec![(id, "position", self.region_moved(&start, by))];
        for region in followers.into_keys() {
            sets.extend(self.gesture_start(region).map(|s| (region, "position", self.region_moved(&s, by))));
        }
        self.set_transforms(sets, gesture);
    }

    /// The name of the tile at a cell.
    fn tile_under(&mut self, cell: (i32, i32)) -> String {
        if let Some((c, placed, name)) = &self.area_tile
            && *c == cell
            && std::sync::Arc::ptr_eq(placed, &self.placed)
        {
            return name.clone();
        }

        let there = self.placed.in_rect([cell.0, cell.1, cell.0 + 1, cell.1 + 1]);
        let name = there.last().map_or_else(String::new, |&i| {
            let p = &self.placed.placements[i];
            let location = p.location.replace('\\', "/");
            format!("{}/{}", location.trim_matches('/').trim_start_matches("terrain/tiles/battle/"), p.variation)
        });
        self.area_tile = Some((cell, self.placed.clone(), name.clone()));
        name
    }
}

/// The components of a battle area that its own rows show, or that never change.
pub(crate) const KNOWN: [&str; 6] =
    ["ECRectangle", "ECTransform", "ECLandscapeAbove", "ECTileAlignment", "ECBattleCatchmentArea", "ECProcedural"];

/// What the Inspector's rows of an area or a zone asked for.
#[derive(Default)]
pub(crate) struct Asked {
    kind: Option<String>,
    cell: Option<(i32, i32)>,

    /// The catchment region, a side in cells.
    region: Option<(u64, i64)>,
    zones: bool,

    /// Attributes of the zone: before, after.
    zone: Vec<(&'static str, String, String)>,
}

/// Whether the generator gives a type deployment zones.
fn has_zones(spec: &Spec, kind: &str) -> bool {
    spec.types.iter().any(|t| t.name == kind && t.deployment.as_ref().is_some_and(|d| !d.category.is_empty()))
}

/// An alliance, with the colour of its zones on the map.
fn side(alliance: &str) -> String {
    match alliance {
        "0" => "first side (green)".to_owned(),
        "1" => "second side (magenta)".to_owned(),
        a => format!("side {a}"),
    }
}

/// `DZC_RIVER` as `river`.
fn plain(category: &str) -> String {
    category.trim_start_matches("DZC_").to_lowercase()
}
