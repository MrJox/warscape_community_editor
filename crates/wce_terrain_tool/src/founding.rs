//! Settlements made on a campaign map and deleted from it, with their regions. A new one stands where a click puts it: it takes the land
//! around it, starts like the nearest of its faction's villages and is in the province it stands in, or one of its own when that is full.
//! The land of a deleted one goes to a neighbour. Either is one step of the map's history, of its hexes
//! (`wce_terrain_io::attila::map_source::founding`) and its start's tables (`wce_terrain::campaign_founding`).

use std::cmp::Reverse;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::pickers::{Filters, Item};
use wce_editor::tool::{ViewportEvent, ViewportEventKind};
use wce_editor::{gui, icons, styled};
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_characters::Place;
use wce_terrain::campaign_founding::NewSettlement;
use wce_terrain::campaign_provinces::MOST_REGIONS;
use wce_terrain::campaign_settlements::{Slot, TableSettlement};
use wce_terrain::campaign_start::CampaignTables;
use wce_terrain::map_hex::MapHex;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::estates::Builder;
use wce_terrain_io::attila::lands::{Lands, battle_text, province_text, rebels_text, region_text, settlement_text};
use wce_terrain_io::attila::map_source::edits;
use wce_terrain_io::attila::map_source::founding::{self, Founded, New};
use wce_terrain_io::attila::places::{Places, Standing};

use crate::armies::{Cell, Lists, Shown};
use crate::armies_ui::{faction_items, picker};
use crate::new_window::{NewWindow, Texts};
use crate::provinces::{key_words, new_key, settlements_of};
use crate::settlements::{Settlements, Table};
use crate::tool::map_kind;
use crate::towns::step_aside;

const UNNAMED: &str = "New settlement";
const LANDS_OWNER: &str = "Whose the land is";

/// How many slots besides its main one a town that is no province's main one has, a port taking the place of one.
const SLOTS: usize = 3;

/// What a new settlement is to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,

    /// `start_pos_factions.ID`; none: whose the land is.
    pub owner: Option<String>,
    pub port: bool,
}

impl Default for Wanted {
    fn default() -> Self {
        Self { name: String::new(), owner: None, port: true }
    }
}

/// Where the town would stand, of which state of the map, and the hexes to mark or why it can't.
type Hover = ((DocumentId, u64, bool, Cell), Result<Vec<Cell>, String>);

/// Who may have the land of a region, the best first, of a state of the map.
type Heirs = ((DocumentId, u64, u64, String), Arc<Vec<String>>);

#[derive(Default)]
pub struct Making {
    pub wanted: Wanted,

    /// The next click on the map puts it there.
    pub placing: bool,
    window: NewWindow,
    hover: Option<Hover>,
    heirs: Option<Heirs>,

    /// Who gets the land of the region shown, when not the first of its heirs.
    heir: Option<(String, String)>,
}

/// What a new settlement is made with.
struct Plan {
    /// The one it starts like.
    like: TableSettlement,
    owner: String,
    main: String,

    /// Its port's building and template.
    port: Option<(String, String)>,

    /// A province with room for it, and the one a new province is made like when there is none.
    province: Option<String>,
    province_like: Option<String>,
}

fn new_on(m: &MapHex, region: &str, colour: [u8; 3], at: Cell, stacked: bool, port: bool) -> Result<(MapHex, Founded), String> {
    if at.0 >= m.width || at.1 >= m.height {
        return Err("off the map".to_owned());
    }
    let mut after = m.clone();
    let at = (at.1 * m.width + at.0) as usize;
    let said = founding::found(&mut after, &New { region, colour, at, slots: if stacked { 0 } else { SLOTS }, port })?;
    Ok((after, said))
}

/// The key of a region called `name` in a province: `att_reg_italia_ostia` in `att_prov_italia`.
fn region_key(lands: &Lands, m: &MapHex, province: &str, name: &str) -> String {
    let base = match province.split_once("_prov_") {
        Some((game, land)) => format!("{game}_reg_{land}"),
        None => "wce_reg".to_owned(),
    };
    let key = format!("{base}_{}", key_words(name));
    let taken = |k: &str| lands.has_region(k) || m.regions().any(|r| r == k);
    let numbered = (2..).map(|n| format!("{key}_{n}"));
    std::iter::once(key.clone()).chain(numbered).find(|k| !taken(k)).unwrap_or(key)
}

/// The keys of the names a region has.
fn names_of(region: &str, region_id: &str, campaign: &str) -> [String; 4] {
    [region_text(region), battle_text(region), settlement_text(region, region_id), rebels_text(region, campaign)]
}

impl Making {
    pub fn stop(&mut self) {
        (self.placing, self.hover) = (false, None);
    }

    /// The hexes the town would take and the edge of its land; where it can't stand.
    pub fn marks(&self) -> (Vec<Cell>, Option<Cell>) {
        match self.hover.as_ref().filter(|_| self.placing) {
            Some((_, Ok(cells))) => (cells.clone(), None),
            Some(((.., at), Err(_))) => (vec![], Some(*at)),
            None => (vec![], None),
        }
    }

    /// Follows the cursor while placing.
    fn hover_at(&mut self, d: &MapDocument, doc: DocumentId, at: Option<Cell>) {
        let Some((at, (m, game))) = at.zip(d.hexes().zip(d.game_map())) else {
            self.hover = None;
            return;
        };
        let of = (doc, d.hexes_revision(), self.wanted.port, at);
        if self.hover.as_ref().is_some_and(|h| h.0 == of) {
            return;
        }
        // Any key none has: it names nothing yet.
        let made = new_on(m, "\u{0}", [0; 3], at, game.is_stacked("\u{0}"), self.wanted.port).map(|(after, _)| {
            let index = Some(after.land_regions.len() as u32 - 1);
            let grid = wce_terrain::hex_grid::Grid { width: after.width, height: after.height };
            let mine = |h: usize| after.cells[h].region() == index;
            let edge = |h: usize| grid.around(h).into_iter().any(|n| n.is_none_or(|n| !mine(n)));
            let shown = |h: &usize| mine(*h) && (after.cells[*h].slot().is_some() || edge(*h));
            (0..after.cells.len()).filter(shown).map(|h| (grid.column(h), grid.row(h))).collect()
        });
        self.hover = Some((of, made));
    }
}

impl Settlements {
    /// The button over the list that asks for a new settlement's name and owner, in a window, and has the next click on the map found it.
    pub(crate) fn new_button(&mut self, e: &Editor, doc: DocumentId, shown: &Shown, lists: &Lists) {
        const TEXTS: Texts = Texts {
            title: "New settlement",
            button: "New settlement",
            tip: "Its name, whose it is and whether it has a port; then a click on the map puts its town there",
            waiting: "Click where it stands",
            place: "The next click on the map puts its town there. It takes the land around it, which its borders' brush refines, and is put \
                in the province it stands in, or in one of its own when that has 4 regions already",
        };
        let ready = e.docs.find_as::<MapDocument>(doc).is_some_and(|d| d.hexes().is_some()) && !self.loading();
        let (mut window, placing) = (std::mem::take(&mut self.making.window), self.making.placing);
        let place = window.draw(&TEXTS, placing, ready, || {
            self.new_rows(shown, lists);
            if !ready {
                gui::text_disabled("Reading the map's towns...");
            }
        });
        self.making.window = window;
        if let Some(start) = place {
            self.making.stop();
            self.making.placing = start;
        }
        if let Some((_, Err(why))) = self.making.hover.as_ref().filter(|_| self.making.placing) {
            gui::text_wrapped(&format!("It can't stand there: {why}"));
        }
    }

    fn new_rows(&mut self, shown: &Shown, lists: &Lists) {
        let w = &mut self.making.wanted;
        let row = styled::row("Name", "The settlement's and its region's");
        gui::set_next_item_width(row.width);
        gui::input_text("##new_settlement_name", Some(UNNAMED), &mut w.name, 128, 0);

        let row = styled::row("Faction", "Whose it is");
        let name = w.owner.as_ref().and_then(|o| shown.factions.get(o)).map_or(LANDS_OWNER.to_owned(), |k| lists.game.faction_name(k));
        let items = || {
            let mut items = faction_items(shown, lists);
            items.insert(0, Item { key: String::new(), name: LANDS_OWNER.to_owned() });
            items
        };
        if let Some(f) = picker(&mut self.filters, "new_settlement_faction", &name, items, row.width) {
            w.owner = Some(f).filter(|f| !f.is_empty());
        }
        crate::rows::switch("With a port", "On the nearest shore of its land, when it has one", &mut w.port);
    }

    /// The left button and the cursor over the view while a settlement is being placed. What was done, on the click.
    pub fn placing_input(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        shown: &Shown,
        places: &Places,
        ev: &ViewportEvent,
        hex: Option<Cell>,
    ) -> Option<Result<String, String>> {
        if let Some(d) = e.docs.find_as::<MapDocument>(doc) {
            self.making.hover_at(d, doc, hex);
        }
        if ev.kind != ViewportEventKind::Press || ev.button != 0 {
            return None;
        }
        let (at, wanted) = (hex?, self.making.wanted.clone());
        let said = self.create(e, doc, shown, places, &wanted, at);
        if said.is_ok() {
            self.making.stop();
            self.making.wanted.name.clear();
        }
        Some(said)
    }

    /// What a settlement at a hex is made with.
    fn plan(
        &self,
        table: &Table,
        shown: &Shown,
        lands: &Lands,
        places: &Places,
        under: &str,
        at: Cell,
        w: &Wanted,
    ) -> Result<Plan, String> {
        let estates = &self.estates;
        let off = |s: &TableSettlement| {
            let c = places.settlement_cell(&s.region)?;
            Some((i64::from(c.0) - i64::from(at.0)).pow(2) + (i64::from(c.1) - i64::from(at.1)).pow(2))
        };
        let lived_in = |s: &&TableSettlement| !s.owner.is_empty() && !estates.is_ruin(&s.main);
        let here = table.of(under).filter(lived_in);
        let nearest = || table.all.iter().filter(lived_in).filter_map(|s| Some((off(s)?, s))).min_by_key(|s| s.0).map(|s| s.1);
        let owner = match &w.owner {
            Some(o) => o.clone(),
            None => here.or_else(nearest).ok_or("the start has no settlement of a faction's")?.owner.clone(),
        };
        let faction = shown.factions.get(&owner).ok_or_else(|| format!("no faction {owner} in the start"))?;
        let people = estates.subculture_of(faction);
        let same_people = |s: &TableSettlement| shown.factions.get(&s.owner).is_some_and(|k| estates.subculture_of(k) == people);

        // The nearest of its owner's, else of its people's, else of anyone's.
        let rank = |s: &TableSettlement| Some((s.owner != owner, !same_people(s), off(s)?));
        let villages = table.all.iter().filter(lived_in).filter(|s| !estates.is_major(&s.main));
        let like = villages.filter_map(|s| Some((rank(s)?, s))).min_by_key(|s| s.0).map(|s| s.1);
        let like = like.ok_or("the start has no settlement for it to be like")?.clone();

        // What it starts with: the first town its owner builds.
        let theirs = |slot: Slot| table.all.iter().filter(|s| same_people(s)).map(|s| s.building(slot)).collect::<Vec<_>>();
        let first = |from: &TableSettlement, slot: Slot| {
            let builder = Builder { campaign: &table.campaign, faction, subculture: &from.originator };
            let template = from.templates.get(slot.kind()).map_or("", String::as_str);
            estates.town_on(builder, template, from.building(slot), &theirs(slot)).map(|b| (b.key.clone(), template.to_owned()))
        };
        let (main, _) = first(&like, Slot::Main).ok_or_else(|| format!("{faction} can't build a town there"))?;
        let ports = table.all.iter().filter(|s| !s.port.is_empty() && !s.owner.is_empty() && !estates.is_major(&s.main));
        let port = ports.filter_map(|s| Some((rank(s)?, s))).min_by_key(|s| s.0).and_then(|(_, s)| first(s, Slot::Port));

        let of = [lands.province_of(under), lands.province_of(&like.region)];
        let room = |p: &&str| settlements_of(table, lands, p).len() < MOST_REGIONS;
        let province_like = of.into_iter().flatten().next().map(str::to_owned);
        let province = province_like.as_deref().filter(room).map(str::to_owned);
        Ok(Plan { like, owner, main, port: port.filter(|_| w.port), province, province_like })
    }

    /// Makes a settlement at a hex, with its region, and selects it. What was done.
    pub fn create(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        shown: &Shown,
        places: &Places,
        w: &Wanted,
        at: Cell,
    ) -> Result<String, String> {
        let table = self.table(e, doc).ok_or("the campaign's start is not read")?;
        let lands = self.lands(e, doc);
        if self.loading() || !lands.is_read() {
            return Err("the game's buildings are still being read".to_owned());
        }
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        let (m, game) = d.hexes().zip(d.game_map()).ok_or("the map's hexes are still being read")?;
        let under = (at.0 < m.width && at.1 < m.height).then(|| m.cells[(at.1 * m.width + at.0) as usize].region()).flatten();
        let under = under.and_then(|r| m.regions().nth(r as usize)).ok_or("off the map")?.clone();
        let plan = self.plan(&table, shown, &lands, places, &under, at, w)?;

        let name = if w.name.trim().is_empty() { UNNAMED } else { w.name.trim() };
        let in_province = plan.province.as_ref().or(plan.province_like.as_ref()).cloned().unwrap_or_default();
        let new_province = plan.province.is_none().then(|| new_key(&lands, &in_province, name));
        let key = region_key(&lands, m, new_province.as_deref().unwrap_or(&in_province), name);
        let (stacked, colour, map) = (game.is_stacked(&key), lands.free_colour(), map_kind(&d.name).1.to_owned());

        let (notes, out) = d.edit_land(&format!("new settlement {name}"), |m, t| {
            let (after, said) = new_on(m, &key, colour, at, stacked, plan.port.is_some())?;
            *m = after;
            t.make_region(&key, colour, &lands.region_rows_like(&plan.like.region, &key, name, &map, t));
            t.add_settlement(&NewSettlement {
                region: key.clone(),
                like: plan.like.region.clone(),
                owner: plan.owner.clone(),
                main: plan.main.clone(),
                port: plan.port.clone().filter(|_| said.port),
            })?;
            let campaign = t.campaign.clone();
            let id = t.table_settlement(&key)?.region_id;
            let [region, battle, settlement, rebels] = names_of(&key, &id, &campaign);
            [region, battle, settlement].iter().for_each(|k| t.rename(k, Some(name)));
            if let Some(theirs) = lands.text(&rebels_text(&plan.like.region, &campaign)) {
                t.rename(&rebels, Some(theirs));
            }
            if let Some(province) = &new_province {
                let rows = lands.rows_like(&in_province, t);
                t.make_province(province, &rows);
                t.rename(&province_text(province), Some(name));
            }
            t.move_region(&key, Some(new_province.as_ref().unwrap_or(&in_province)));

            let town = edits::town(m, edits::region_index(m, &key)?).ok_or("the town would be lost")?;
            Ok((said.notes, step_aside(t, shown, places, &key, m, &town)?))
        })?;

        self.selected = Some(key.clone());
        let lands = self.lands(e, doc);
        let faction = shown.factions.get(&plan.owner).map_or("", String::as_str);
        let mut said = vec![format!("{name} ({key}) is {faction}'s, in {}", lands.province(lands.province_of(&key).unwrap_or_default()))];
        if new_province.is_some() {
            said.push(format!("a province of its own: the one there has {MOST_REGIONS} regions"));
        }
        if w.port && plan.port.is_none() {
            said.push("its faction builds no ports".to_owned());
        }
        said.extend(notes);
        if out > 0 {
            said.push(format!("{out} who stood there start beside it"));
        }
        Ok(said.join("; "))
    }

    /// Who may have the land of a settlement that goes, the best first: the neighbours of its province by the border they share, then the
    /// others with a settlement, then the rest; on an island, the nearest settlements.
    pub fn heirs(&mut self, e: &Editor, doc: DocumentId, region: &str) -> Arc<Vec<String>> {
        let (Some(table), Some(d)) = (self.table(e, doc), e.docs.find_as::<MapDocument>(doc)) else { return Arc::default() };
        let of = (doc, d.hexes_revision(), d.start_revision(), region.to_owned());
        if let Some((k, heirs)) = &self.making.heirs
            && *k == of
        {
            return heirs.clone();
        }
        let lands = self.lands(e, doc);
        let Some(m) = d.hexes() else { return Arc::default() };
        let province = lands.province_of(region);
        let mut found: Vec<(bool, bool, Reverse<usize>, String)> = founding::neighbours(m, region)
            .into_iter()
            .map(|(n, edges)| (table.of(&n).is_none(), lands.province_of(&n) != province, Reverse(edges), n))
            .collect();
        if found.is_empty() {
            let grid = wce_terrain::hex_grid::Grid { width: m.width, height: m.height };
            let town = |r: &str| Some(edits::town(m, edits::region_index(m, r).ok()?)?.ui_hex());
            let near = town(region).into_iter().flat_map(|at| {
                let others = table.all.iter().filter(|s| s.region != region);
                others.filter_map(move |s| Some((s.region.clone(), grid.distance(town(&s.region)?, at) as usize)))
            });
            let mut near: Vec<(String, usize)> = near.collect();
            near.sort_by_key(|n| n.1);
            found.extend(near.into_iter().take(8).map(|(n, off)| (false, false, Reverse(usize::MAX - off), n)));
        }
        found.sort();
        let heirs = Arc::new(found.into_iter().map(|f| f.3).collect::<Vec<_>>());
        self.making.heirs = Some((of, heirs.clone()));
        heirs
    }

    /// Who gets the land of a settlement: the one picked, or the first of its heirs.
    pub fn heir(&mut self, e: &Editor, doc: DocumentId, region: &str) -> Option<String> {
        let heirs = self.heirs(e, doc, region);
        let picked = self.making.heir.as_ref().filter(|(of, h)| of == region && heirs.contains(h)).map(|(_, h)| h.clone());
        picked.or_else(|| heirs.first().cloned())
    }

    /// The Inspector's rows to delete a settlement. Whether it was asked for, with who gets its land.
    pub(crate) fn delete_rows(&mut self, e: &Editor, doc: DocumentId, lands: &Lands, region: &str) -> Option<String> {
        let heirs = self.heirs(e, doc, region);
        let heir = self.heir(e, doc, region)?;
        gui::separator_text("Delete");
        let name = |key: &str| format!("{}  {key}", lands.region(key));
        let row = styled::inspector_row("Land goes to", "Who gets its land: the neighbour of its province that shares the longest border");
        let items = || heirs.iter().map(|h| Item { key: h.clone(), name: name(h) }).collect();
        let mut filters: Filters = std::mem::take(&mut self.filters);
        if let Some(h) = picker(&mut filters, "settlement_heir", &name(&heir), items, row.width) {
            self.making.heir = Some((region.to_owned(), h));
        }
        self.filters = filters;
        let tip = "The settlement and its region go from the map and from the start. Undo brings them back";
        styled::wide_button(&format!("{}  Delete the settlement", icons::TRASH_2), gui::content_region_avail().x, true, tip).then_some(heir)
    }

    /// Deletes a settlement and its region, whose land is `heir`'s from then on. What was done.
    pub fn delete(&mut self, e: &mut Editor, doc: DocumentId, places: &Places, region: &str, heir: &str) -> Result<String, String> {
        let (table, s) = self.known(e, doc, region)?;
        if table.all.len() == 1 {
            return Err("the start has no other settlement".to_owned());
        }
        let lands = self.lands(e, doc);
        let (name, cell) = (lands.region(region), places.settlement_cell(region));
        let alone = |p: &&str| lands.is_made(p) && settlements_of(&table, &lands, p).len() == 1;
        let emptied = lands.province_of(region).filter(alone).map(str::to_owned);
        let without = places.with_town(region, &[]);
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        let removed = d.edit_land(&format!("delete {name}"), |m, t| {
            founding::unfound(m, region, heir)?;
            let removed = t.remove_settlement(region)?;
            beside(t, &without, cell, &removed.turned_out)?;
            if let Some(p) = &emptied {
                t.unmake_province(p, &province_text(p));
            }
            let texts = names_of(region, &s.region_id, &t.campaign);
            t.drop_region(region, &texts);
            Ok(removed)
        })?;

        self.selected = self.selected.take().filter(|r| r != region);
        let mut said = vec![format!("{name} is gone: its land is {}'s", lands.region(heir))];
        if !removed.turned_out.is_empty() {
            said.push(format!("{} who started in it start beside where it was", removed.turned_out.len()));
        }
        if removed.conditions > 0 {
            said.push(format!("{} victory conditions no longer ask for it", removed.conditions));
        }
        let named = lands.named_in(region).count();
        if named > 0 {
            said.push(format!("{named} of the game's scripts and events still name it: Check the map lists them"));
        }
        Ok(said.join("; "))
    }

    /// The regions that are gone and are still named somewhere.
    pub(crate) fn check_gone(&self, tables: &CampaignTables, lands: &Lands) -> Vec<String> {
        const MOST: usize = 4;
        let objectives = String::from_utf8_lossy(&tables.victory_objectives).into_owned();
        let mut gone: Vec<String> = tables.gone_regions().into_iter().collect();
        gone.sort();
        gone.into_iter()
            .filter_map(|region| {
                let named = objectives.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == region);
                let own = named.then_some("the campaign's victory objectives");
                let places: Vec<&str> = own.into_iter().chain(lands.named_in(&region)).collect();
                let more = if places.len() > MOST { format!(" and {} more", places.len() - MOST) } else { String::new() };
                let first = places.iter().take(MOST).copied().collect::<Vec<_>>().join(", ");
                (!places.is_empty()).then(|| format!("{} is gone, and is still named in {first}{more} ({region})", lands.region(&region)))
            })
            .collect()
    }
}

/// Puts those who leave a settlement on the free hexes nearest to `cell`, or off the map where there is none. How many.
pub fn beside(t: &mut CampaignTables, places: &Places, cell: Option<Cell>, ids: &[String]) -> Result<usize, String> {
    let mut out = 0;
    for id in ids {
        let characters = t.characters();
        let Some(c) = characters.iter().find(|c| c.id == *id && c.alive).cloned() else { continue };
        let standing = Standing::new(&characters, &t.settlements());
        let near = cell.and_then(|cell| places.near(cell, &c.id, &c.faction, c.force, &standing));
        t.place_character(&c.id, &near.unwrap_or(Place::OffMap))?;
        out += 1;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_regions_key_says_its_province() {
        let m = MapHex { land_regions: vec!["att_reg_italia_ostia".to_owned()], ..MapHex::default() };
        let lands = Lands::default();
        assert_eq!(region_key(&lands, &m, "att_prov_italia", "Ostia"), "att_reg_italia_ostia_2");
        assert_eq!(region_key(&lands, &m, "att_prov_raetia_et_noricum", "Villa Félix"), "att_reg_raetia_et_noricum_villa_felix");
        assert_eq!(region_key(&lands, &m, "other", ""), "wce_reg_new");
    }
}
