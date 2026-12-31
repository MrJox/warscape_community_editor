//! The settlements of a campaign map's start: picked on the map, edited in the Inspector (`settlements_ui`). Every edit is one of the
//! start's tables (`wce_terrain::campaign_settlements`), a step of the map's history.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::pickers::Filters;
use wce_foundation::worker::{Poll, Worker};
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_characters::{Place, TableCharacter};
use wce_terrain::campaign_settlements::{Number, SETTLEMENT_TABLES, Slot, TableSettlement};
use wce_terrain::campaign_start::CampaignTables;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::estates::{Builder, Estates};
use wce_terrain_io::attila::lands::Lands;
use wce_terrain_io::attila::places::Places;
use wce_terrain_io::attila::start::CampaignSource;

use crate::armies::{Cell, Shown};

/// The settlements of the tables, as the panels ask for them.
pub struct Table {
    pub campaign: String,
    pub all: Vec<TableSettlement>,

    /// The templates the campaign's slots have, by their kind.
    pub templates: HashMap<String, HashSet<String>>,
}

impl Table {
    pub fn of(&self, region: &str) -> Option<&TableSettlement> {
        self.all.iter().find(|s| s.region == region)
    }

    /// Who builds in a settlement: its owner, or who it was built by.
    pub fn builder<'a>(&'a self, shown: &'a Shown, s: &'a TableSettlement) -> Builder<'a> {
        let faction = shown.factions.get(&s.owner).map_or("", String::as_str);
        Builder { campaign: &self.campaign, faction, subculture: &s.originator }
    }
}

#[derive(Default)]
pub struct Settlements {
    /// The selected one's region.
    pub selected: Option<String>,

    /// One to bring the camera to.
    pub look_at: Option<String>,

    table: Option<((DocumentId, u64), Arc<Table>)>,
    pub estates: Arc<Estates>,

    /// The game's provinces and names, and as the map's tables have them.
    pub(crate) game_lands: Arc<Lands>,
    pub(crate) lands: Option<((DocumentId, u64), Arc<Lands>)>,
    reading: Option<Worker<Option<(Estates, Lands)>>>,
    mount: Option<u64>,
    pub filters: Filters,
    pub ui: crate::settlements_ui::UiState,

    /// The selected one's town on the map.
    pub towns: crate::towns::Towns,
    pub borders: crate::borders::Borders,
    pub making: crate::founding::Making,
}

/// The settlement of a slot at `cell` or beside one.
pub fn at(places: &Places, cell: Cell) -> Option<String> {
    const REACH: i64 = 2;
    let off = |c: Cell| (i64::from(c.0) - i64::from(cell.0)).pow(2) + (i64::from(c.1) - i64::from(cell.1)).pow(2);
    places.slots().map(|(c, r)| (off(c), r)).filter(|(d, _)| *d <= REACH * REACH).min().map(|(_, r)| r.to_owned())
}

impl Settlements {
    /// The settlements of a map's tables; none when its start is not read.
    pub fn table(&mut self, e: &Editor, doc: DocumentId) -> Option<Arc<Table>> {
        let d = e.docs.find_as::<MapDocument>(doc)?;
        let key = (doc, d.start_revision_of(&SETTLEMENT_TABLES));
        let tables = d.start_tables()?;
        if self.table.as_ref().is_none_or(|(k, _)| *k != key) {
            wce_foundation::wce_prof!("start.settlements");
            let all = tables.table_settlements();
            let mut templates: HashMap<String, HashSet<String>> = HashMap::new();
            for (kind, template) in all.iter().flat_map(|s| &s.templates) {
                templates.entry(kind.clone()).or_default().insert(template.clone());
            }
            self.table = Some((key, Arc::new(Table { campaign: tables.campaign.clone(), all, templates })));
        }
        self.table.as_ref().map(|(_, t)| t.clone())
    }

    /// The game's tables: asked for on a worker once per mount. `wait`: until they are read (scripts).
    pub fn poll_estates(&mut self, e: &Editor, wait: bool) {
        if let Some(files) = e.files()
            && self.mount != Some(files.mount_id())
        {
            self.mount = Some(files.mount_id());
            let (game, dir) = (e.game(), e.settings_ref().game_dir());
            self.reading = Some(Worker::spawn("campaign buildings", move || {
                let source = CampaignSource::open(files, game, dir).ok()?;
                Some((Estates::read(&source), Lands::read(&source)))
            }));
        }
        while let Some(w) = &self.reading {
            match w.poll() {
                Poll::Running if wait => std::thread::sleep(std::time::Duration::from_millis(20)),
                Poll::Running => return,
                Poll::Done(read) => {
                    let (estates, lands) = read.unwrap_or_default();
                    (self.estates, self.game_lands, self.lands) = (Arc::new(estates), Arc::new(lands), None);
                    self.reading = None;
                }
                Poll::Failed => self.reading = None,
            }
        }
    }

    pub fn loading(&self) -> bool {
        self.reading.is_some()
    }

    pub(crate) fn known(&mut self, e: &Editor, doc: DocumentId, region: &str) -> Result<(Arc<Table>, TableSettlement), String> {
        let table = self.table(e, doc).ok_or("the campaign's start is not read")?;
        let s = table.of(region).cloned().ok_or_else(|| format!("{region} has no settlement in the start"))?;
        Ok((table, s))
    }

    /// What a settlement's slots become with another owner: ruins and nothing else when it is nobody's, as the game's own campaigns have
    /// them; a town in place of ruins when it is somebody's again.
    fn rebuilt(&self, table: &Table, shown: &Shown, s: &TableSettlement, faction: &str) -> Result<Vec<(Slot, String)>, String> {
        let mut out = vec![];
        if faction.is_empty() {
            let abandoned = table.all.iter().filter(|o| o.owner.is_empty());
            let used: HashSet<&str> = abandoned.flat_map(|o| [o.main.as_str(), o.port.as_str()]).collect();
            for slot in [Slot::Main, Slot::Port] {
                let key = s.building(slot);
                if key.is_empty() || self.estates.is_ruin(key) {
                    continue;
                }
                let ruin = self.estates.ruin_of(key, &used).ok_or_else(|| format!("{} leaves no ruins", self.estates.name(key)))?;
                out.push((slot, ruin.key.clone()));
            }
            out.extend((0..s.others.len()).filter(|i| !s.others[*i].is_empty()).map(|i| (Slot::Other(i), String::new())));
            return Ok(out);
        }

        let ruined = |slot: &Slot| self.estates.is_ruin(s.building(*slot));
        if ruined(&Slot::Main) || ruined(&Slot::Port) {
            let key = shown.factions.get(faction).map_or("", String::as_str);
            let builder = Builder { campaign: &table.campaign, faction: key, subculture: &s.originator };
            let people = self.estates.subculture_of(key);
            let like = |o: &&TableSettlement| {
                o.owner == faction || shown.factions.get(&o.owner).is_some_and(|k| self.estates.subculture_of(k) == people)
            };
            for slot in [Slot::Main, Slot::Port].into_iter().filter(ruined) {
                let theirs: Vec<&str> = table.all.iter().filter(like).map(|o| o.building(slot)).collect();
                let template = s.templates.get(slot.kind()).map_or("", String::as_str);
                match self.estates.town_on(builder, template, s.building(slot), &theirs) {
                    Some(b) => out.push((slot, b.key.clone())),
                    None if slot == Slot::Main => return Err(format!("{key} can't build a town there")),
                    None => {}
                }
            }
        }
        Ok(out)
    }

    /// Gives a settlement to a faction (its id; empty: nobody, which leaves it in ruins). Those of its old owner's who started in it start
    /// on the nearest free hexes.
    pub fn give(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        shown: &Shown,
        places: &Places,
        region: &str,
        faction: &str,
    ) -> Result<String, String> {
        let (table, s) = self.known(e, doc, region)?;
        let rebuilt = if s.owner == faction { vec![] } else { self.rebuilt(&table, shown, &s, faction)? };
        let name = self.lands(e, doc).region(region);
        let cell = places.settlement_cell(region);
        let mut out = 0;
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start(&format!("give {name}"), |t| {
            let ids = t.give_settlement(region, faction)?;
            out = crate::founding::beside(t, places, cell, &ids)?;
            rebuilt.iter().try_for_each(|(slot, key)| t.set_building(region, *slot, key))
        })?;
        let mut whose = shown.factions.get(faction).map_or("nobody's".to_owned(), |k| format!("{k}'s"));
        match rebuilt.first() {
            Some((_, key)) if !faction.is_empty() => whose += &format!(", with {} on its ruins", self.estates.name(key)),
            Some(_) => whose += ", in ruins",
            None => {}
        }
        let turned_out = if out == 0 { String::new() } else { format!("; {out} who started in it start beside it") };
        Ok(format!("{name} is now {whose}{turned_out}"))
    }

    pub fn make_capital(&mut self, e: &mut Editor, doc: DocumentId, region: &str) -> Result<String, String> {
        let name = self.lands(e, doc).region(region);
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start("a faction's capital", |t| t.make_capital(region))?;
        Ok(format!("{name} is its faction's capital"))
    }

    /// Sets a slot's building (empty: none). `slots`: how many of the others the map has.
    pub fn build(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        shown: &Shown,
        places: &Places,
        region: &str,
        slot: Slot,
        building: &str,
    ) -> Result<String, String> {
        let (table, s) = self.known(e, doc, region)?;
        let (port, others) = places.slot_counts(region);
        match slot {
            Slot::Port if !port => return Err("the settlement has no port on the map".to_owned()),
            Slot::Other(i) if i >= others => return Err(format!("the settlement has {others} slots on the map")),
            _ => {}
        }
        if !building.is_empty() {
            let template = s.templates.get(slot.kind()).map_or("", String::as_str);
            if !s.owner.is_empty() {
                self.estates.fits(table.builder(shown, &s), template, building)?;
            } else if !self.estates.ruins(template).iter().any(|b| b.key == building) {
                return Err("a settlement nobody has is in ruins: give it to a faction to build in it".to_owned());
            }
        }
        let name = if building.is_empty() { "nothing".to_owned() } else { self.estates.name(building) };
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start(&format!("build {name}"), |t| {
            t.set_building(region, slot, building)?;
            keep_estates(t, &self.estates, region)
        })?;
        Ok(format!("{name} in {}", self.lands(e, doc).region(region)))
    }

    /// The buildings of a settlement its owner can't have; none of nobody's.
    pub fn foreign(&self, table: &Table, shown: &Shown, s: &TableSettlement) -> Vec<Slot> {
        if s.owner.is_empty() {
            return vec![];
        }
        let slots = [Slot::Main, Slot::Port].into_iter().chain((0..s.others.len()).map(Slot::Other));
        slots
            .filter(|slot| {
                let template = s.templates.get(slot.kind()).map_or("", String::as_str);
                let key = s.building(*slot);
                !key.is_empty() && self.estates.fits(table.builder(shown, s), template, key).is_err()
            })
            .collect()
    }

    /// Puts its owner's own in place of the buildings it can't have: of the same kind and level; none where it has no such.
    pub fn convert(&mut self, e: &mut Editor, doc: DocumentId, shown: &Shown, region: &str) -> Result<String, String> {
        let (table, s) = self.known(e, doc, region)?;
        let (estates, builder) = (self.estates.clone(), table.builder(shown, &s));
        let changes: Vec<(Slot, String)> = self
            .foreign(&table, shown, &s)
            .into_iter()
            .map(|slot| {
                let template = s.templates.get(slot.kind()).map_or("", String::as_str);
                (slot, estates.as_built_by(builder, template, s.building(slot)).map(|b| b.key.clone()).unwrap_or_default())
            })
            .filter(|(slot, key)| *slot != Slot::Main || !key.is_empty())
            .collect();
        let n = changes.len();
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start("its owner's buildings", |t| {
            changes.iter().try_for_each(|(slot, key)| t.set_building(region, *slot, key))?;
            keep_estates(t, &estates, region)
        })?;
        Ok(format!("{n} buildings of {} are its owner's own now", self.lands(e, doc).region(region)))
    }

    pub fn set_number(&mut self, e: &mut Editor, doc: DocumentId, region: &str, number: Number, value: i32) -> Result<String, String> {
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start(&crate::settlements_ui::number_name(number).to_lowercase(), |t| t.set_number(region, number, value))?;
        Ok(String::new())
    }

    pub fn set_religion(&mut self, e: &mut Editor, doc: DocumentId, region: &str, religion: &str, percent: u32) -> Result<String, String> {
        if !self.estates.religions.iter().any(|(k, _)| k == religion) {
            return Err(format!("the game has no religion {religion}"));
        }
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start("a region's religion", |t| t.set_religion(region, religion, percent))?;
        Ok(String::new())
    }

    /// Sets what a kind of slot is for; the buildings its slots can't have any more go.
    pub fn set_template(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        shown: &Shown,
        region: &str,
        kind: &str,
        template: &str,
    ) -> Result<String, String> {
        let (table, mut s) = self.known(e, doc, region)?;
        if !table.templates.get(kind).is_some_and(|t| t.contains(template)) {
            return Err(format!("no {kind} slot of the campaign is {template}"));
        }
        let was = self.foreign(&table, shown, &s);
        s.templates.insert(kind.to_owned(), template.to_owned());
        let gone: Vec<Slot> =
            self.foreign(&table, shown, &s).into_iter().filter(|slot| *slot != Slot::Main && !was.contains(slot)).collect();
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        d.edit_start("what the slots are for", |t| {
            t.set_template(region, kind, template)?;
            gone.iter().try_for_each(|slot| t.set_building(region, *slot, ""))
        })?;
        Ok(match gone.len() {
            0 => String::new(),
            n => format!("{n} buildings the slots can't have any more are gone"),
        })
    }

    /// What is wrong with the start's settlements: errors, and what may not be meant. Each with the settlement's hex.
    pub fn check(
        &mut self,
        e: &Editor,
        doc: DocumentId,
        shown: Option<&Shown>,
        places: Option<&Places>,
    ) -> Vec<(bool, String, Option<Cell>)> {
        let (Some(table), Some(shown)) = (self.table(e, doc), shown) else { return vec![] };
        let lands = self.lands(e, doc);
        let mut out = vec![];
        if lands.is_read() {
            let objectives = e.docs.find_as::<MapDocument>(doc).and_then(|d| Some(&d.start_tables()?.victory_objectives));
            let found = self.check_provinces(&table, &lands, objectives.map_or(&[], Vec::as_slice));
            let cell = |region: Option<String>| places.zip(region).and_then(|(p, r)| p.settlement_cell(&r));
            out.extend(found.into_iter().map(|(text, region)| (false, text, cell(region))));
            let tables = e.docs.find_as::<MapDocument>(doc).and_then(|d| d.start_tables());
            out.extend(tables.into_iter().flat_map(|t| self.check_gone(t, &lands)).map(|text| (false, text, None)));
        }
        for s in &table.all {
            let (name, cell) = (lands.region(&s.region), places.and_then(|p| p.settlement_cell(&s.region)));
            if !s.owner.is_empty() && !shown.factions.contains_key(&s.owner) {
                out.push((true, format!("{name}: its owner is not in the start"), cell));
            }
            if s.main.is_empty() {
                out.push((true, format!("{name} has no main building"), cell));
            }
            if s.religions.iter().map(|r| r.1).sum::<u32>() == 0 {
                out.push((false, format!("{name} has no religion"), cell));
            }
            if let Some(p) = places {
                let (port, others) = p.slot_counts(&s.region);
                if !port && !s.port.is_empty() {
                    out.push((false, format!("{name} has a port building and no port on the map: the game leaves it out"), cell));
                }
                if s.others.iter().skip(others).any(|b| !b.is_empty()) {
                    out.push((
                        false,
                        format!("{name} has more buildings than slots on the map ({others}): the game leaves them out"),
                        cell,
                    ));
                }
            }
            if self.loading() || self.estates.religions.is_empty() {
                continue;
            }
            if s.owner.is_empty() {
                if !self.estates.is_ruin(&s.main) || s.others.iter().any(|b| !b.is_empty()) {
                    out.push((false, format!("{name} is nobody's and not in ruins"), cell));
                }
                continue;
            }
            if self.estates.is_ruin(&s.main) {
                out.push((false, format!("{name} has an owner and is in ruins"), cell));
            }
            for slot in self.foreign(&table, shown, s) {
                let building = self.estates.name(s.building(slot));
                out.push((false, format!("{name}: its owner can't have {building} there ({})", s.building(slot)), cell));
            }
        }
        out.extend(
            landless(&table, shown)
                .into_iter()
                .map(|f| (false, format!("{f} starts with no settlement and no army on the map: it is dead from the first turn"), None)),
        );
        out
    }
}

/// Drops who holds the estates that the buildings of a region give no more.
fn keep_estates(t: &mut CampaignTables, estates: &Estates, region: &str) -> Result<(), String> {
    let left = estates.estates_of(&t.table_settlement(region)?);
    t.drop_estates(region, |e| left.contains(e));
    Ok(())
}

/// The factions that own nothing and have nobody on the map, but had someone alive: their keys.
fn landless(table: &Table, shown: &Shown) -> Vec<String> {
    let owners: HashSet<&str> = table.all.iter().map(|s| s.owner.as_str()).collect();
    let on_map = |c: &&TableCharacter| c.alive && c.place != Place::OffMap;
    let standing: HashSet<&str> = shown.characters.iter().filter(on_map).map(|c| c.faction.as_str()).collect();
    let alive: HashSet<&str> = shown.characters.iter().filter(|c| c.alive).map(|c| c.faction.as_str()).collect();
    let gone = alive.into_iter().filter(|f| !owners.contains(f) && !standing.contains(f));
    let mut out: Vec<String> = gone.filter_map(|f| shown.factions.get(f).cloned()).collect();
    out.sort();
    out
}
