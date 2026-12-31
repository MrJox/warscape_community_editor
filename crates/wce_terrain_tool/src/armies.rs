//! The armies, navies and agents of a campaign map's start, edited on the map: a figure is picked with a click and moved by dragging it,
//! new ones are placed with a click. What they are is edited in the Inspector (`armies_ui`). Every edit is one of the start's tables
//! (`wce_terrain::campaign_characters`), a step of the map's history; the figures follow the tables (`start_figures`).

use std::collections::HashMap;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::pickers::Filters;
use wce_editor::unit_cards::Cards;
use wce_foundation::math::{Float3, Float4x4};
use wce_foundation::worker::{Poll, Worker};
use wce_game_lists::GameLists;
use wce_scene::render_scene::{DocumentId, EntityId, LayerId, Overlay, OverlayVertex, Payload, SourceRef};
use wce_terrain::campaign_characters::{
    CHARACTER_TABLES, FACTIONS, ForceKind, GENERAL, MAX_UNITS, NewCharacter, OWNER_TABLES, Place, TableCharacter,
};
use wce_terrain::campaign_families::Family;
use wce_terrain::campaign_start::CampaignTables;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::lore::Lore;
use wce_terrain_io::attila::places::{Places, Standing};
use wce_terrain_io::attila::roster::Roster;
use wce_terrain_io::attila::start::CampaignSource;
use wce_tile_editor::tile_document::context::Frame;

use crate::start_figures::StartFigures;

pub type Cell = (u32, u32);

/// How far the cursor goes from the press before a figure is dragged, pixels.
const DRAG_PIXELS: f32 = 5.0;

/// The marks on the map: the selected character's hex, one a character may start on, one it may not (0xAABBGGRR).
pub const SELECTED: u32 = 0xFFFF_FFFF;
pub const FITS: u32 = 0xFF5A_E63C;
const DOES_NOT_FIT: u32 = 0xFF32_3CF0;

/// The game's lists the characters are edited with.
#[derive(Default)]
pub struct Lists {
    pub roster: Roster,
    pub game: GameLists,
    pub lore: Lore,
}

/// The characters of the tables, as the panels and the map ask for them.
pub struct Shown {
    pub characters: Arc<Vec<TableCharacter>>,

    /// The factions' keys by their ids, and the settlements' regions and owners.
    pub factions: Arc<HashMap<String, String>>,
    pub settlements: Arc<HashMap<String, (String, String)>>,
    pub standing: Arc<Standing>,

    /// Whether the game's campaigns can start with navies, and with technologies.
    pub navies: bool,
    pub technologies: bool,

    /// Whether their characters have experience, skills, provinces and estates (`lords`).
    pub lords: bool,

    /// The states of the characters', factions' and settlements' tables they are of.
    of: [u64; 3],
}

impl Shown {
    /// As the tables have them now; what was read before (`was`) is kept where its tables did not change.
    fn read(t: &CampaignTables, of: [u64; 3], was: Option<&Self>) -> Self {
        let kept = |k: usize| was.filter(|w| w.of[k] == of[k]);
        let factions = kept(1).map_or_else(|| Arc::new(t.factions().into_iter().collect()), |w| w.factions.clone());
        let settlements = kept(2).map_or_else(|| Arc::new(t.settlements()), |w| w.settlements.clone());
        // The characters' tables have the settlements' among them.
        let (characters, standing) = kept(0).map_or_else(
            || {
                wce_foundation::wce_prof!("start.characters");
                let characters = t.characters();
                let standing = Standing::new(&characters, &settlements);
                (Arc::new(characters), Arc::new(standing))
            },
            |w| (w.characters.clone(), w.standing.clone()),
        );
        Self {
            characters,
            factions,
            settlements,
            standing,
            navies: t.has_navies(),
            technologies: t.has_technologies(),
            lords: t.has_lords(),
            of,
        }
    }

    pub fn character(&self, id: &str) -> Option<&TableCharacter> {
        self.characters.iter().find(|c| c.id == id)
    }

    pub fn faction(&self, c: &TableCharacter) -> &str {
        self.factions.get(&c.faction).map_or("", String::as_str)
    }

    /// The cell a character stands on; none off the map.
    pub fn cell(&self, c: &TableCharacter, places: &Places) -> Option<Cell> {
        match &c.place {
            Place::Cell(cell) => Some(*cell),
            Place::Settlement(s) => places.settlement_cell(&self.settlements.get(s)?.0),
            Place::OffMap => None,
        }
    }
}

/// What a new figure is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Force(ForceKind),

    /// An agent of a kind (`spy`...).
    Agent(String),
}

impl What {
    pub fn name(&self) -> &str {
        match self {
            Self::Force(k) => k.name(),
            Self::Agent(k) => k,
        }
    }
}

/// What a click on the map makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct New {
    pub what: What,

    /// Its faction's id in the start.
    pub faction: String,

    /// The character that leads it; none: a new one.
    pub general: Option<String>,
}

struct Drag {
    id: String,

    /// The pixel it was pressed at.
    from: (i32, i32),

    /// The gizmo drags it: where the gizmo is, which goes with the mouse while the figure goes from hex to hex.
    gizmo: Option<Float4x4>,

    /// The cell under the cursor once it moved, and what it is for the character.
    over: Option<(Cell, Result<Place, String>)>,
}

impl Drag {
    fn over_cell(&mut self, shown: &Shown, places: &Places, figures: &mut StartFigures, cell: Option<Cell>) {
        let (Some(cell), Some(c)) = (cell, shown.character(&self.id)) else { return };
        self.over = Some((cell, places.at(cell, &self.id, &c.faction, c.force, &shown.standing)));
        figures.moved = self.id.parse().ok().map(|id| (id, places.grid().centre(cell)));
    }
}

/// Where the map was right-clicked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub cell: Cell,
    pub figure: Option<String>,

    /// The region of the settlement there, and whether it is a capital.
    pub settlement: Option<String>,
    pub capital: bool,
}

/// What the right-click menu asks of the settlements.
pub enum Asked {
    New(Cell),
    Delete(String),
}

#[derive(Default)]
pub struct Armies {
    /// The figures are picked and moved on the map.
    pub on: bool,
    pub selected: Option<String>,
    pub new: Option<New>,

    /// The next click on the map places `new`.
    pub placing: bool,
    drag: Option<Drag>,

    /// The cell under the cursor while placing, and whether `new` may start there.
    hover: Option<(Cell, Result<Place, String>)>,

    /// The right click whose menu is shown: the hex, the figure there; and whether it opens now.
    pub menu: Option<Menu>,
    pub menu_opens: bool,
    pub asked: Option<Asked>,

    /// A character to bring the camera to.
    pub look_at_character: Option<String>,

    shown: Option<(DocumentId, Arc<Shown>)>,
    pub lists: Arc<Lists>,
    reading: Option<Worker<Option<Lists>>>,
    mount: Option<u64>,
    pub cards: Option<Cards>,
    pub filters: Filters,
    pub ui: crate::armies_ui::UiState,

    /// A character's family and traits, of a state of the tables.
    pub(crate) kin: Option<((DocumentId, u64, String), Arc<(Family, Vec<String>)>)>,

    /// Moves with every name drawn.
    pub(crate) draws: u64,
    marks: (LayerId, EntityId),
}

impl Armies {
    /// The characters of a map's tables; none when its start is not edited as tables.
    pub fn shown(&mut self, e: &Editor, doc: DocumentId) -> Option<Arc<Shown>> {
        let d = e.docs.find_as::<MapDocument>(doc)?;
        let of = [&CHARACTER_TABLES[..], &[FACTIONS], &OWNER_TABLES].map(|t| d.start_revision_of(t));
        let tables = d.start_tables()?;
        let was = self.shown.as_ref().filter(|(k, _)| *k == doc).map(|(_, s)| s);
        if was.is_none_or(|s| s.of != of) {
            let shown = Shown::read(tables, of, was.map(AsRef::as_ref));
            self.shown = Some((doc, Arc::new(shown)));
        }
        self.shown.as_ref().map(|(_, s)| s.clone())
    }

    /// The game's lists: asked for on a worker once per mount. `wait`: until they are read (scripts).
    pub fn poll_lists(&mut self, e: &Editor, wait: bool) {
        if let Some(files) = e.files()
            && self.mount != Some(files.mount_id())
        {
            self.mount = Some(files.mount_id());
            self.cards = Some(Cards::new(files.clone()));
            let (game, dir) = (e.game(), e.settings_ref().game_dir());
            self.reading = Some(Worker::spawn("campaign lists", move || {
                let game_lists = GameLists::load(files.as_ref());
                let source = CampaignSource::open(files, game, dir).ok()?;
                Some(Lists { roster: Roster::read(&source), lore: Lore::read(&source), game: game_lists })
            }));
        }

        while let Some(w) = &self.reading {
            match w.poll() {
                Poll::Running if wait => std::thread::sleep(std::time::Duration::from_millis(20)),
                Poll::Running => return,
                Poll::Done(lists) => {
                    self.lists = Arc::new(lists.unwrap_or_default());
                    self.reading = None;
                }
                Poll::Failed => self.reading = None,
            }
        }
    }

    pub fn loading(&self) -> bool {
        self.reading.is_some()
    }

    /// What a character is called: its name, or its kind and id.
    pub fn name(&self, c: &TableCharacter) -> String {
        let name = self.lists.roster.full_name(&c.names);
        if name.is_empty() { format!("{} {}", c.kind, c.id) } else { name }
    }

    /// Whether the left button is the tool's now.
    pub fn claims(&self) -> bool {
        self.placing || self.dragging()
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The gizmo at the selected figure.
    pub fn gizmo(&self, figures: &StartFigures) -> Option<Float4x4> {
        if let Some(d) = &self.drag {
            return d.gizmo;
        }
        let at = figures.at(self.selected.as_ref()?.parse().ok()?)?;
        let mut m = Float4x4::IDENTITY;
        (m.m[0][3], m.m[1][3], m.m[2][3]) = (at.x, at.y, at.z);
        Some(m)
    }

    /// The gizmo was dragged to `at`, over `cell`.
    pub fn gizmo_moved(&mut self, e: &Editor, doc: DocumentId, figures: &mut StartFigures, at: &Float4x4, cell: Option<Cell>) {
        let (Some(shown), Some(places), Some(id)) = (self.shown(e, doc), figures.places(), self.selected.clone()) else { return };
        let drag = self.drag.get_or_insert(Drag { id, from: (0, 0), gizmo: None, over: None });
        drag.gizmo = Some(*at);
        drag.over_cell(&shown, &places, figures, cell);
    }

    /// The gizmo's drag is over: the figure is where it was left. What was done, when it was dragged.
    pub fn gizmo_let_go(&mut self, e: &mut Editor, doc: DocumentId, figures: &mut StartFigures) -> Option<Result<String, String>> {
        self.drag.as_ref()?.gizmo?;
        self.drop_figure(e, doc, figures)
    }

    fn drop_figure(&mut self, e: &mut Editor, doc: DocumentId, figures: &mut StartFigures) -> Option<Result<String, String>> {
        let drag = self.drag.take()?;
        let (_, place) = drag.over?;
        let shown = self.shown(e, doc)?;
        let same = shown.character(&drag.id).zip(place.as_ref().ok()).is_some_and(|(c, p)| c.place == *p);
        let said = place.and_then(|p| if same { Ok(String::new()) } else { self.put(e, doc, &drag.id, &p) });
        // Until the figures are read with the move, the figure stays where it was dropped.
        if said.is_err() || same {
            figures.moved = None;
        }
        Some(said).filter(|s| s.as_ref().map_or(true, |m| !m.is_empty()))
    }

    pub fn stop(&mut self) {
        (self.placing, self.drag, self.hover) = (false, None, None);
    }

    pub fn edit<R>(
        e: &mut Editor,
        doc: DocumentId,
        name: &str,
        f: impl FnOnce(&mut CampaignTables) -> Result<R, String>,
    ) -> Result<R, String> {
        e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?.edit_start(name, f)
    }

    pub(crate) fn known(&mut self, e: &Editor, doc: DocumentId, id: &str) -> Result<(Arc<Shown>, TableCharacter), String> {
        let shown = self.shown(e, doc).ok_or("the campaign's start is not edited as tables")?;
        let c = shown.character(id).cloned().ok_or_else(|| format!("no character {id} in the start"))?;
        Ok((shown, c))
    }

    /// Moves a character to a cell (the settlement there, when it is one). What it did.
    pub fn move_to(&mut self, e: &mut Editor, doc: DocumentId, places: &Places, id: &str, cell: Cell) -> Result<String, String> {
        let (shown, c) = self.known(e, doc, id)?;
        let place = places.at(cell, id, &c.faction, c.force, &shown.standing)?;
        self.put(e, doc, id, &place)
    }

    fn put(&mut self, e: &mut Editor, doc: DocumentId, id: &str, place: &Place) -> Result<String, String> {
        let (shown, c) = self.known(e, doc, id)?;
        let name = self.name(&c);
        Self::edit(e, doc, &format!("move {name}"), |t| t.place_character(id, place))?;
        Ok(match place {
            Place::Cell((x, y)) => format!("{name} starts at hex {x}, {y}"),
            Place::Settlement(s) => format!("{name} starts in the settlement of {}", shown.settlements.get(s).map_or("", |(r, _)| r)),
            Place::OffMap => format!("{name} starts off the map"),
        })
    }

    /// Makes a new army, navy or agent on a cell. Its character's id.
    pub fn create(&mut self, e: &mut Editor, doc: DocumentId, places: &Places, new: &New, cell: Cell) -> Result<String, String> {
        let shown = self.shown(e, doc).ok_or("the campaign's start is not edited as tables")?;
        let faction = shown.factions.get(&new.faction).ok_or_else(|| format!("no faction {} in the start", new.faction))?;
        if self.loading() {
            return Err("the game's lists are still being read".to_owned());
        }
        let lists = self.lists.clone();
        let facts = lists.roster.faction(faction).ok_or_else(|| format!("the game has no faction {faction}"))?;
        let force = if let What::Force(k) = &new.what { Some(*k) } else { None };
        let place = places.at(cell, new.general.as_deref().unwrap_or_default(), &new.faction, force, &shown.standing)?;

        // An army is its general's own unit alone; a navy needs a ship besides the admiral's.
        let recruit = |naval: bool| {
            let has = |u: &&wce_game_lists::Item| lists.roster.naval.contains(&u.key) == naval && lists.roster.recruits(faction, &u.key);
            let own = if naval { &facts.admiral_unit } else { &facts.general_unit };
            let of = || lists.game.units.iter().filter(has).map(|u| u.key.clone());
            let other = of().find(|u| Some(u) != own.as_ref());
            other.or_else(|| of().next())
        };
        let own_unit = facts.general_unit.clone().filter(|_| force == Some(ForceKind::Army));
        let units: Vec<String> = match force {
            Some(ForceKind::Army) if own_unit.is_some() => vec![],
            Some(k) => {
                let none = || format!("{} can recruit no unit of a {}", lists.game.faction_name(faction), k.name());
                vec![recruit(k == ForceKind::Navy).ok_or_else(none)?]
            }
            None => vec![],
        };

        self.draws += 1;
        let seed = self.draws.wrapping_add(shown.characters.len() as u64);
        let character = NewCharacter {
            faction: new.faction.clone(),
            kind: if let What::Agent(k) = &new.what { k.clone() } else { GENERAL.to_owned() },
            names: [lists.roster.draw_forename(faction, true, seed), String::new(), String::new(), String::new()],
            age: 25 + (seed % 20) as u32,
            party: if force.is_some() { facts.party.clone() } else { String::new() },
            ..Default::default()
        };
        let general = new.general.clone();
        let id = Self::edit(e, doc, &format!("new {}", new.what.name()), move |t| {
            let id = match general {
                Some(id) => {
                    if t.character(&id)?.force.is_some() {
                        return Err("the general chosen leads a force already".to_owned());
                    }
                    id
                }
                None => t.add_character(&character)?,
            };
            if let Some(unit) = &own_unit {
                t.set_own_unit(&id, unit)?;
            }
            if let Some(k) = force.filter(|_| !units.is_empty()) {
                t.add_units(&id, k, &units)?;
            }
            t.place_character(&id, &place)?;
            Ok(id)
        })?;
        self.selected = Some(id.clone());
        Ok(id)
    }

    /// Whether the game has a unit and a force of `kind` may have it.
    fn fits(&self, unit: &str, kind: ForceKind) -> Result<(), String> {
        if !self.lists.game.units.iter().any(|u| u.key == unit) {
            return Err(format!("the game has no unit {unit}"));
        }
        if self.lists.roster.naval.contains(unit) != (kind == ForceKind::Navy) {
            return Err(format!("{} is no unit of a {}", self.lists.game.unit_name(unit), kind.name()));
        }
        Ok(())
    }

    /// Adds units to a character's force.
    pub fn add_units(&mut self, e: &mut Editor, doc: DocumentId, id: &str, units: &[String]) -> Result<String, String> {
        let (_, c) = self.known(e, doc, id)?;
        let kind = c.force.ok_or("it leads no army or navy")?;
        units.iter().try_for_each(|u| self.fits(u, kind))?;
        let what = if let [one] = units { self.lists.game.unit_name(one) } else { format!("{} units", units.len()) };
        Self::edit(e, doc, &format!("add {what}"), |t| t.add_units(id, kind, units))?;
        Ok(format!("{what} added to {}", self.name(&c)))
    }

    pub fn replace_unit(&mut self, e: &mut Editor, doc: DocumentId, id: &str, unit: &str, key: &str) -> Result<String, String> {
        let (_, c) = self.known(e, doc, id)?;
        let kind = c.force.ok_or("it leads no army or navy")?;
        self.fits(key, kind)?;
        let name = self.lists.game.unit_name(key);
        Self::edit(e, doc, &format!("replace with {name}"), |t| t.replace_unit(kind, unit, key))?;
        Ok(format!("{name} in its place"))
    }

    pub fn remove_unit(&mut self, e: &mut Editor, doc: DocumentId, id: &str, unit: &str) -> Result<String, String> {
        let (shown, c) = self.known(e, doc, id)?;
        let usual = self.lists.roster.faction(shown.faction(&c)).and_then(|f| f.general_unit.clone());
        Self::edit(e, doc, "remove a unit", |t| t.remove_unit(id, unit, usual.as_deref()))?;
        Ok(format!("a unit of {} removed", self.name(&c)))
    }

    pub fn set_strength(&mut self, e: &mut Editor, doc: DocumentId, unit: &str, percent: u32) -> Result<String, String> {
        Self::edit(e, doc, "a unit's men", |t| t.set_strength(unit, percent))?;
        Ok(format!("the unit starts with {percent} % of its men"))
    }

    pub fn set_own_unit(&mut self, e: &mut Editor, doc: DocumentId, id: &str, unit: &str) -> Result<String, String> {
        Self::edit(e, doc, "the general's own unit", |t| t.set_own_unit(id, unit))?;
        Ok("the general's own unit changed".to_owned())
    }

    /// Changes one of a character's names (`which`: its column); `name` empty takes it away; none: another forename of its faction's.
    pub fn rename(&mut self, e: &mut Editor, doc: DocumentId, id: &str, which: usize, name: Option<&str>) -> Result<String, String> {
        let (shown, c) = self.known(e, doc, id)?;
        self.draws += 1;
        let mut names = c.names.clone();
        names[which] = match name {
            Some(n) => n.to_owned(),
            None => self.lists.roster.draw_forename(shown.faction(&c), c.male, self.draws.wrapping_add(id.parse().unwrap_or(0))),
        };
        Self::edit(e, doc, "a character's name", |t| t.rename_character(id, &names))?;
        Ok(format!("renamed {}", self.lists.roster.full_name(&names)))
    }

    pub fn set_looks(&mut self, e: &mut Editor, doc: DocumentId, id: &str, art_set: &str) -> Result<String, String> {
        Self::edit(e, doc, "a character's looks", |t| t.set_art_set(id, art_set))?;
        Ok("looks changed".to_owned())
    }

    /// Gives a character to another faction; one in a settlement leaves it for the nearest free cell.
    pub fn give(&mut self, e: &mut Editor, doc: DocumentId, places: &Places, id: &str, faction: &str) -> Result<String, String> {
        let (shown, c) = self.known(e, doc, id)?;
        let key = shown.factions.get(faction).ok_or_else(|| format!("no faction {faction} in the start"))?;
        let party = match self.lists.roster.faction(key) {
            Some(f) if c.kind == GENERAL => f.party.clone(),
            _ => String::new(),
        };
        let place = match &c.place {
            Place::Settlement(_) => {
                let cell = shown.cell(&c, places).ok_or("its settlement is not on the map")?;
                Some(places.near(cell, id, faction, c.force, &shown.standing).ok_or("no free cell near its settlement")?)
            }
            _ => None,
        };
        // His old faction's bodyguard gives way to the new one's; a unit chosen for him stays.
        let usual = |key: &str| self.lists.roster.faction(key).and_then(|f| f.general_unit.clone());
        let own = usual(key).filter(|_| !c.own_unit.is_empty() && usual(shown.faction(&c)).as_ref() == Some(&c.own_unit));
        Self::edit(e, doc, "a character's faction", |t| {
            t.give_to_faction(id, faction, &party)?;
            if let Some(own) = &own {
                t.set_own_unit(id, own)?;
            }
            place.as_ref().map_or(Ok(()), |p| t.place_character(id, p))
        })?;
        Ok(format!("{} is of {} now", self.name(&c), self.lists.game.faction_name(key)))
    }

    /// Another like it on the nearest free hex: its kind, faction, age, looks and units, a name of its own.
    pub fn duplicate(&mut self, e: &mut Editor, doc: DocumentId, places: &Places, id: &str) -> Result<String, String> {
        let (shown, c) = self.known(e, doc, id)?;
        let faction = shown.faction(&c).to_owned();
        let facts = self.lists.roster.faction(&faction).cloned().ok_or("the game's lists are still being read")?;
        let cell = shown.cell(&c, places).ok_or("it is not on the map")?;
        let place = places.near(cell, "", &c.faction, c.force, &shown.standing).ok_or("no free hex near it")?;
        self.draws += 1;
        let new = NewCharacter {
            faction: c.faction.clone(),
            kind: c.kind.clone(),
            names: [self.lists.roster.draw_forename(&faction, true, self.draws), String::new(), String::new(), String::new()],
            age: c.age.max(16),
            party: if c.force.is_some() { facts.party.clone() } else { String::new() },
            ..Default::default()
        };
        let name = self.name(&c);
        let made = Self::edit(e, doc, &format!("duplicate {name}"), |t| {
            let made = t.add_character(&new)?;
            if !c.own_unit.is_empty() {
                t.set_own_unit(&made, &c.own_unit)?;
            }
            if let Some(k) = c.force.filter(|_| !c.units.is_empty()) {
                t.add_units(&made, k, &c.units.iter().map(|u| u.key.clone()).collect::<Vec<_>>())?;
                for (unit, of) in t.character(&made)?.units.iter().zip(&c.units) {
                    t.set_strength(&unit.id, of.strength)?;
                }
            }
            t.place_character(&made, &place)?;
            Ok(made)
        })?;
        self.selected = Some(made);
        Ok(format!("{name} duplicated"))
    }

    /// Takes a character's force from it, and it off the map.
    pub fn disband(&mut self, e: &mut Editor, doc: DocumentId, id: &str) -> Result<String, String> {
        let (_, c) = self.known(e, doc, id)?;
        Self::edit(e, doc, "disband", |t| t.disband(id))?;
        Ok(format!("{} starts off the map, leading nothing", self.name(&c)))
    }

    /// Deletes a character with its force.
    pub fn delete(&mut self, e: &mut Editor, doc: DocumentId, id: &str) -> Result<String, String> {
        let (_, c) = self.known(e, doc, id)?;
        Self::edit(e, doc, &format!("delete {}", self.name(&c)), |t| t.remove_character(id))?;
        self.selected = self.selected.take().filter(|s| s != id);
        Ok(format!("{} deleted", self.name(&c)))
    }

    /// The left button and the cursor over the view (`cell`: the hex under it, `ray` the cursor's). Whether it was taken, and what to say.
    pub fn input(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        figures: &mut StartFigures,
        ev: &wce_editor::tool::ViewportEvent,
        cell: Option<Cell>,
    ) -> (bool, Option<Result<String, String>>) {
        use wce_editor::tool::ViewportEventKind as K;
        let (Some(shown), Some(places)) = (self.shown(e, doc), figures.places()) else { return (false, None) };
        if self.placing {
            let Some(new) = self.new.clone() else {
                self.placing = false;
                return (false, None);
            };
            let force = if let What::Force(k) = &new.what { Some(*k) } else { None };
            let general = new.general.as_deref().unwrap_or_default();
            self.hover = cell.map(|c| (c, places.at(c, general, &new.faction, force, &shown.standing)));
            if ev.kind != K::Press || ev.button != 0 {
                return (ev.button == 0 && matches!(ev.kind, K::Drag | K::Release), None);
            }
            let Some(cell) = cell else { return (true, None) };
            let made = self.create(e, doc, &places, &new, cell).map(|id| {
                self.stop();
                let name = self.shown(e, doc).and_then(|s| s.character(&id).map(|c| self.name(c))).unwrap_or_default();
                format!("new {} of {name} at hex {}, {}", new.what.name(), cell.0, cell.1)
            });
            return (true, Some(made));
        }

        if ev.kind == K::ContextMenu {
            let id = e.viewport.ray(ev.x, ev.y).and_then(|r| figures.pick(r)).map(|id| id.to_string());
            let figure = id.filter(|id| shown.character(id).is_some());
            let Some(cell) = cell.or_else(|| shown.cell(shown.character(figure.as_ref()?)?, &places)) else { return (false, None) };
            if figure.is_some() {
                self.selected.clone_from(&figure);
            }
            (self.menu, self.menu_opens) = (Some(Menu { cell, figure, settlement: None, capital: false }), true);
            return (true, None);
        }
        if ev.button != 0 {
            return (false, None);
        }
        match ev.kind {
            // Off every figure: none is selected.
            K::Click => {
                self.selected = None;
                (false, None)
            }

            K::Press => {
                let id = e.viewport.ray(ev.x, ev.y).and_then(|r| figures.pick(r)).map(|id| id.to_string());
                let Some(id) = id.filter(|id| shown.character(id).is_some()) else { return (false, None) };
                self.selected = Some(id.clone());
                self.drag = Some(Drag { id, from: (ev.x, ev.y), gizmo: None, over: None });
                (true, None)
            }

            K::Drag => {
                let Some(drag) = self.drag.as_mut().filter(|d| d.gizmo.is_none()) else { return (false, None) };
                let moved = ((ev.x - drag.from.0) as f32).hypot((ev.y - drag.from.1) as f32);
                if moved > DRAG_PIXELS || drag.over.is_some() {
                    drag.over_cell(&shown, &places, figures, cell);
                }
                (true, None)
            }

            K::Release => {
                if self.drag.as_ref().is_none_or(|d| d.gizmo.is_some()) {
                    return (false, None);
                }
                (true, self.drop_figure(e, doc, figures))
            }

            _ => (false, None),
        }
    }

    /// The marks on the ground: the hexes of the selected character or town, and the one something would be put on.
    pub fn update(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        figures: &StartFigures,
        frame: Option<&Frame>,
        ground: &dyn Fn(f64, f64) -> f32,
        town: &crate::towns::Marks,
    ) {
        let marks = (|| {
            let (frame, places) = (frame.filter(|_| self.on)?, figures.places()?);
            let shown = self.shown(e, doc)?;
            let over = self.drag.as_ref().map_or(&self.hover, |d| &d.over);
            let mut out = Overlay { depth_test: false, ..Default::default() };
            let selected = self.selected.as_ref().and_then(|id| shown.cell(shown.character(id)?, &places));
            if let Some(cell) = selected {
                hexagon(&mut out, &places, frame, ground, cell, SELECTED);
            }
            let town = [(&town.selected[..], SELECTED), (&town.planned, FITS), (town.refused.as_slice(), DOES_NOT_FIT)];
            for (cell, colour) in town.into_iter().flat_map(|(cells, colour)| cells.iter().map(move |c| (*c, colour))) {
                hexagon(&mut out, &places, frame, ground, cell, colour);
            }
            if let Some((cell, place)) = over {
                hexagon(&mut out, &places, frame, ground, *cell, if place.is_ok() { FITS } else { DOES_NOT_FIT });
            }
            (!out.lines.is_empty()).then_some(out)
        })();

        let (layer, id) = self.marks;
        let Some(marks) = marks else {
            if layer != 0 {
                e.scene.remove_layer(layer);
                self.marks = (0, 0);
            }
            return;
        };
        if e.scene.layer(layer).is_none() {
            let layer = e.scene.add_layer(doc, "campaign figures' marks");
            let source = SourceRef { doc, item: u64::MAX };
            self.marks = (layer, e.scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(marks), source));
        } else if e.scene.find(id).is_some_and(|en| en.payload != Payload::Overlay(marks.clone())) {
            e.scene.update_payload(id, Payload::Overlay(marks));
        }
    }

    /// What is wrong with the start's armies, navies and agents: errors the game would not start with, and what it takes but may not be
    /// meant. Each with where.
    pub fn check(&mut self, e: &Editor, doc: DocumentId, places: Option<&Places>) -> Vec<(bool, String, Option<Cell>)> {
        let Some(shown) = self.shown(e, doc) else { return vec![] };
        let mut out = vec![];
        for c in shown.characters.iter().filter(|c| c.alive) {
            let cell = places.and_then(|p| shown.cell(c, p));
            let (name, faction) = (self.name(c), shown.faction(c));
            let what = c.force.map_or(c.kind.clone(), |k| k.name().to_owned());
            if let (Some(p), Place::Cell(at)) = (places, &c.place)
                && c.force.is_some()
                && let Err(why) = p.at(*at, &c.id, &c.faction, c.force, &shown.standing)
            {
                out.push((false, format!("the {what} of {name} ({faction}): {why}"), cell));
            }
            if c.units.len() + 1 > MAX_UNITS {
                out.push((false, format!("the {what} of {name} ({faction}) has {} units: over {MAX_UNITS}", c.units.len() + 1), cell));
            }
            if self.loading() || self.lists.game.units.is_empty() {
                continue;
            }
            let mut seen = std::collections::BTreeSet::new();
            for u in c.units.iter().filter(|u| seen.insert(&u.key)) {
                if !self.lists.game.units.iter().any(|i| i.key == u.key) {
                    out.push((true, format!("the {what} of {name} ({faction}): the game has no unit {}", u.key), cell));
                } else if !self.lists.roster.recruits(faction, &u.key) {
                    let unit = self.lists.game.unit_name(&u.key);
                    out.push((false, format!("the {what} of {name} ({faction}): its faction can't recruit {unit} ({})", u.key), cell));
                }
            }
        }
        out.extend(self.check_kin(e, doc, &shown));
        out
    }
}

/// The world point of a map in its view's frame.
pub fn frame_point(frame: &Frame, world: (f64, f64), at: (f64, f64)) -> (f64, f64) {
    frame.from_map.apply(at.0 / world.0 * f64::from(frame.map.width), (1.0 - at.1 / world.1) * f64::from(frame.map.height))
}

/// A hex's corners in the grid's raw units, from the east against the clock: 8 across, 8 up (`attila::hex`).
const CORNERS: [(f64, f64); 6] = [(4.0, 0.0), (2.0, 4.0), (-2.0, 4.0), (-4.0, 0.0), (-2.0, -4.0), (2.0, -4.0)];

/// Points `steps` to a part of a hex's outline on the ground, from a corner on.
fn along(
    places: &Places,
    frame: &Frame,
    ground: &dyn Fn(f64, f64) -> f32,
    cell: Cell,
    from: usize,
    sides: usize,
    steps: usize,
) -> Vec<Float3> {
    let grid = places.grid();
    let ((sx, sy), centre) = (grid.scale(), grid.centre(cell));
    (0..=sides * steps)
        .map(|k| {
            let (a, b) = (CORNERS[(from + k / steps) % 6], CORNERS[(from + k / steps + 1) % 6]);
            let t = (k % steps) as f64 / steps as f64;
            let at = (centre.0 + (a.0 + (b.0 - a.0) * t) * sx, centre.1 + (a.1 + (b.1 - a.1) * t) * sy);
            let (x, z) = frame_point(frame, grid.world, at);
            Float3::new(x as f32, ground(x, z).max(frame.sea_y()) + 1.0, z as f32)
        })
        .collect()
}

/// A side of a hex on the ground, as a line; the sides clockwise from the north, as `Grid::around`'s hexes.
pub fn hex_edge(places: &Places, frame: &Frame, ground: &dyn Fn(f64, f64) -> f32, cell: Cell, side: usize) -> [Float3; 2] {
    let p = along(places, frame, ground, cell, (7 - side % 6) % 6, 1, 1);
    [p[0], p[1]]
}

/// A hex's outline on the ground.
fn hexagon(out: &mut Overlay, places: &Places, frame: &Frame, ground: &dyn Fn(f64, f64) -> f32, cell: Cell, rgba: u32) {
    /// Points a side, for the ground's relief.
    const STEPS: usize = 4;
    let points = along(places, frame, ground, cell, 0, 6, STEPS);
    out.lines.extend(points.windows(2).flat_map(|w| [w[0], w[1]]).map(|p| OverlayVertex { p, rgba }));
}
