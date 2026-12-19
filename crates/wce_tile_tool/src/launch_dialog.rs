//! Tile > Launch in game...: the battle setup dialog (docs/plans/launch_in_game_rework.md, phase 3 and mockup 1). It edits the open
//! variation's [`LaunchConfig`] (its last launch, else the preset): the battle (map, type, walls, defences, duration, deployment), the
//! weather's overrides and both sides' armies with their units as cards, the checks shown live (an error disables Launch). Launch saves
//! the configuration as the variation's last one and launches it (`launch_prompt.rs`). Every action is also the `launch_dialog`
//! command's.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use wce_editor::editor::Editor;
use wce_editor::pickers::{Filters, item_picker, matches, search_combo};
use wce_editor::unit_cards::Cards;
use wce_editor::{gui, icons, theme};
use wce_game_lists::GameLists;
use wce_launch::config::{
    Army, BattleType, Equipment, LaunchConfig, MAX_ARMIES, MAX_EXPERIENCE, MAX_SIDES, MapType, OtherSide, Player, Problem, Ships, Unit,
};
use wce_launch::presets::{self, ArmyPreset};

use crate::launch_prompt::ConfigSource;
use crate::settings::{LaunchMap, SETTINGS_ID, TileSettings};
use crate::styled;
use crate::tool::{TileTool, document};

/// The popups' ids (their titles change: `###` keeps the id).
const TITLE: &str = "###launch_dialog";
const ADD_TITLE: &str = "###launch_add";
const EXTRAS_TITLE: &str = "###launch_extras";
const PRESET_TITLE: &str = "###launch_preset";

/// A unit card in an army, pixels.
const CARD_W: f32 = 46.0;
const CARD_H: f32 = 92.0;

/// The battle's lengths offered, minutes.
const DURATIONS: [u32; 4] = [20, 40, 60, 90];

const TIMES: [(&str, &str); 2] = [("day", "Day"), ("night", "Night")];
const PRECIPITATIONS: [(&str, &str); 3] = [("dry", "Dry"), ("rain", "Rain"), ("snow", "Snow")];
const SEASONS: [(&str, &str); 4] = [("Spring", "Spring"), ("Summer", "Summer"), ("Autumn", "Autumn"), ("Winter", "Winter")];

/// A side of the battle: the attackers or the defenders (*You play* says which is the player's, alliance 0), or a further side (the
/// non-vanilla features: [`LaunchConfig::others`]' index, alliance 2 and on).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Side {
    Attackers,
    Defenders,
    Other(usize),
}

impl Side {
    /// Every side of the configuration: the attackers, the defenders, then the further ones.
    fn all(c: &LaunchConfig) -> Vec<Self> {
        [Self::Attackers, Self::Defenders].into_iter().chain((0..c.others.len()).map(Self::Other)).collect()
    }

    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "attackers" | "attacker" => Ok(Self::Attackers),
            "defenders" | "defender" => Ok(Self::Defenders),
            _ => s
                .strip_prefix("side")
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| (3..=MAX_SIDES).contains(n))
                .map(|n| Self::Other(n - 3))
                .ok_or_else(|| format!("{s}: attackers, defenders or side3 to side{MAX_SIDES}")),
        }
    }

    /// The launch configuration's name of this side as the player's; None: a further side, never the player's.
    fn player(self) -> Option<Player> {
        match self {
            Self::Attackers => Some(Player::Attackers),
            Self::Defenders => Some(Player::Defenders),
            Self::Other(_) => None,
        }
    }

    fn label(self) -> String {
        match self {
            Self::Attackers => "Attackers".to_owned(),
            Self::Defenders => "Defenders".to_owned(),
            Self::Other(i) => format!("Side {}", i + 3),
        }
    }

    fn armies(self, c: &LaunchConfig) -> &[Army] {
        match self {
            Self::Attackers => &c.attackers,
            Self::Defenders => &c.defenders,
            Self::Other(i) => c.others.get(i).map_or(&[], |o| &o.armies),
        }
    }

    /// None: a further side that is gone.
    fn armies_mut(self, c: &mut LaunchConfig) -> Option<&mut Vec<Army>> {
        match self {
            Self::Attackers => Some(&mut c.attackers),
            Self::Defenders => Some(&mut c.defenders),
            Self::Other(i) => c.others.get_mut(i).map(|o| &mut o.armies),
        }
    }

    fn army_mut(self, c: &mut LaunchConfig, i: usize) -> Option<&mut Army> {
        self.armies_mut(c)?.get_mut(i)
    }
}

/// A unit in the dialog: its side, army and place in the army.
type CardId = (Side, usize, usize);

/// The Add units window: the army the units go to, their counts and experience.
struct Adding {
    side: Side,
    army: usize,

    /// Only the units the army's faction fields (custom battle permissions and unit variants), else every one.
    own_only: bool,
    experience: u8,
    counts: BTreeMap<String, u32>,
    filter: String,

    /// Replace unit...: the cards whose unit a row's click replaces (their experience kept); empty: adding.
    replace: Vec<CardId>,
}

/// A siege's extras an army has: assault equipment (attackers) or wall artillery (defenders).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExtraKind {
    Equipment,
    Artillery,
}

impl ExtraKind {
    /// None: a further side, which has no siege extras.
    fn of(side: Side) -> Option<Self> {
        match side {
            Side::Attackers => Some(Self::Equipment),
            Side::Defenders => Some(Self::Artillery),
            Side::Other(_) => None,
        }
    }
}

/// The siege extras window (mockup 3): the army edited, and for wall artillery the list shown and the experience of the ones added.
struct Extras {
    side: Side,
    army: usize,
    own_only: bool,
    experience: u8,
}

/// Sets how many of an assault equipment the army has (0: none).
fn set_equipment(a: &mut Army, key: &str, n: u32) {
    match a.assault_equipment.iter().position(|q| q.key == key) {
        Some(i) if n == 0 => {
            a.assault_equipment.remove(i);
        }
        Some(i) => a.assault_equipment[i].count = n,
        None if n > 0 => a.assault_equipment.push(Equipment { key: key.to_owned(), count: n }),
        None => {}
    }
}

/// Sets how many of a wall artillery unit the army has: the last ones removed, new ones added at `experience`.
fn set_artillery(a: &mut Army, key: &str, n: usize, experience: u8) {
    let mut have = a.wall_artillery.iter().filter(|u| u.key == key).count();
    while have > n {
        if let Some(i) = a.wall_artillery.iter().rposition(|u| u.key == key) {
            a.wall_artillery.remove(i);
        }

        have -= 1;
    }

    a.wall_artillery.extend(std::iter::repeat_n(Unit { key: key.to_owned(), experience: experience.min(MAX_EXPERIENCE) }, n - have));
}

/// The walls an assault equipment works against.
fn walls_of(q: &wce_game_lists::Equipment) -> &'static str {
    match (q.uses_8m_wall, q.uses_15m_wall) {
        (true, true) => "8 m and 15 m",
        (true, false) => "8 m",
        (false, true) => "15 m",
        (false, false) => "",
    }
}

/// The dialog's state while it is open.
pub(crate) struct LaunchDialog {
    /// Where the variation's last configuration is kept, and the one edited.
    path: PathBuf,
    pub(crate) config: LaunchConfig,

    /// A combined project's variation launched (none: the tile's own), and its variations.
    variation: Option<String>,
    variations: Vec<String>,

    /// The tile's bastions (one wall artillery piece each): in its exported layers, and in each escalation layer; the battle's count.
    bastion_counts: (usize, BTreeMap<String, usize>),
    bastions: usize,

    /// The `alliance_id`s of the tile's deployment zones (the variation's): a further side needs its own (user, 2026-12-12).
    zones: Vec<u32>,

    /// The tile's map type (To mod pack's, shared: decision 12), the battle types offered being its own (decision 16); None: not chosen.
    map_type: Option<MapType>,

    /// The tile alone or at the Map context's placement; whether a placement is there (none: alone).
    pub(crate) map: LaunchMap,
    placed: bool,

    /// The escalations offered: the tile's escalation layers and the packs'
    /// `bmd_data_escalation<n>`).
    escalations: Vec<String>,

    /// The weather offered: every `.environment` of the weather list, the editor's file, the winds with their sea surfaces.
    environments: Vec<String>,
    editor_environment: String,
    winds: Vec<(String, String)>,

    selected: BTreeSet<CardId>,
    /// The card a Shift-click selects from (the last one clicked).
    anchor: Option<CardId>,
    adding: Option<Adding>,
    add_open: bool,
    extras: Option<Extras>,
    extras_open: bool,

    /// The army presets' folder (`<projects>/armies/<game>/`) and the Save / Load preset window.
    presets_dir: PathBuf,
    preset: Option<PresetWindow>,
    preset_open: bool,
}

/// The Save as preset / Load preset window of an army (mockup 4).
struct PresetWindow {
    side: Side,
    army: usize,
    load: bool,

    /// Save: the name typed. Load: the search.
    name: String,
    filter: String,

    /// Load: every faction's presets, not only the army's; the one chosen; the one whose delete is armed (a second click deletes).
    all: bool,
    chosen: Option<PathBuf>,
    armed: Option<PathBuf>,
    found: Vec<(PathBuf, Result<ArmyPreset, String>)>,
}

/// How a card's click selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    One,
    Toggle,
    Range,
}

/// What a click in the dialog does, applied after the drawing.
enum Act {
    /// A card's click: alone, Ctrl (toggle), Shift (the range from the last clicked, in its army).
    Select(CardId, Pick),
    Experience(Vec<CardId>, u8),
    Duplicate(Vec<CardId>),
    Remove(Vec<CardId>),
    AddArmy(Side),
    RemoveArmy(Side, usize),
    ClearArmy(Side, usize),
    Faction(Side, usize, String),
    ArmyExperience(Side, usize, u8),
    OpenAdd(Side, usize),
    OpenReplace(Vec<CardId>),
    OpenExtras(Side, usize),
    OpenPreset(Side, usize, bool),
    AddSide,
    RemoveSide(usize),
}

/// The dialog and the game's lists it shows (read once per mount, on a worker).
#[derive(Default)]
pub(crate) struct LaunchUi {
    pub(crate) dialog: Option<LaunchDialog>,
    open_next: bool,
    lists: Arc<GameLists>,
    unit_keys: HashSet<String>,
    faction_keys: HashSet<String>,
    lists_mount: Option<u64>,
    lists_rx: Option<Receiver<GameLists>>,
    cards: Option<Cards>,
    filters: Filters,

    /// A combined project's variation chosen in the dialog: its configuration opened instead, after the frame.
    reopen_variation: Option<String>,
}

impl LaunchUi {
    /// The game's lists of the mounted packs: asked for on a worker when the mount changes; `wait`: until they are read (a script).
    fn poll_lists(&mut self, e: &Editor, wait: bool) {
        if let Some(files) = e.files()
            && self.lists_mount != Some(files.mount_id())
        {
            self.lists_mount = Some(files.mount_id());
            let (tx, rx) = channel();
            let f = files.clone();
            std::thread::spawn(move || {
                let _ = tx.send(GameLists::load(f.as_ref()));
            });
            self.lists_rx = Some(rx);
            self.cards = Some(Cards::new(files));
        }

        let Some(rx) = &self.lists_rx else { return };
        let got = if wait { rx.recv().map_err(|_| TryRecvError::Disconnected) } else { rx.try_recv() };
        match got {
            Ok(l) => {
                self.unit_keys = l.units.iter().map(|i| i.key.clone()).collect();
                self.faction_keys = l.factions.iter().map(|i| i.key.clone()).collect();
                self.lists = Arc::new(l);
                self.lists_rx = None;
            }
            Err(TryRecvError::Disconnected) => self.lists_rx = None,
            Err(TryRecvError::Empty) => {}
        }
    }

    /// Whether the lists are read (the key checks need them).
    fn loaded(&self) -> bool {
        self.lists_rx.is_none() && !self.lists.factions.is_empty()
    }

    /// The configuration's problems: its own ([`LaunchConfig::problems`]), the map's (a coast needs its placement, a siege there its
    /// walls) and the keys against the packs' lists.
    fn problems(&self, d: &LaunchDialog, facts: &wce_vfs::LaunchFacts, non_vanilla: bool) -> Vec<Problem> {
        let mut p = d.config.problems(facts);
        p.extend(d.config.sides_problems(non_vanilla, facts.alliance_indices, (!d.placed).then_some(&d.zones[..])));
        let mut push = |error: bool, text: String| p.push(Problem { error, text });
        match d.config.battle {
            Some(t) if t.needs_placement() && !d.placed => {
                push(
                    true,
                    format!(
                        "a {} needs the Map context placement: place the tile in a campaign map in the Map context",
                        t.label().to_lowercase()
                    ),
                );
            }
            // Only where the battle XML takes a `tile_upgrade` (not Rome 2's).
            Some(t) if t.settlement() && d.placed && facts.tile_upgrades && d.config.tile_upgrades.is_empty() => {
                push(true, "a settlement battle at the Map context placement needs an escalation level, and this tile has none".to_owned());
            }
            _ => {}
        }

        // Wall artillery: one piece a bastion (user, 2026-12-12).
        let mounted: usize = d.config.defenders.iter().map(|a| a.wall_artillery.len()).sum();
        if d.config.battle.is_some_and(BattleType::walled) && mounted > d.bastions {
            push(true, format!("{mounted} wall artillery pieces: the walls have {} bastions, one piece each", d.bastions));
        }

        let ships = d.config.battle.map_or(Ships::None, BattleType::ships);

        if !self.loaded() {
            return p;
        }

        let l = &self.lists;
        for side in Side::all(&d.config) {
            for a in side.armies(&d.config) {
                let name = if a.faction.is_empty() { side.label() } else { l.faction_name(&a.faction) };
                if !a.faction.is_empty() && !self.faction_keys.contains(&a.faction) {
                    push(true, format!("{name}: no faction {} in the loaded packs", a.faction));
                }

                let own = l.units_of_faction.get(&a.faction);
                let mut foreign = vec![];
                let mut seen = HashSet::new();
                for u in a.units.iter().chain(&a.wall_artillery) {
                    // Each key once (an army of six of a missing unit is one line).
                    if u.key.is_empty() || !seen.insert(u.key.as_str()) {
                        continue;
                    }

                    if !self.unit_keys.contains(&u.key) {
                        push(true, format!("{name}: no unit {} in the loaded packs", u.key));
                    } else if ships == Ships::None && l.naval.contains(&u.key) && a.units.contains(u) {
                        push(true, format!("{name}: {} is a ship, and this battle takes land units", l.unit_name(&u.key)));
                    } else if ships == Ships::Only && !l.naval.contains(&u.key) && a.units.contains(u) {
                        push(true, format!("{name}: {} is not a ship, and this battle takes ships only", l.unit_name(&u.key)));
                    } else if own.is_some_and(|o| !o.contains(&u.key)) && !foreign.contains(&u.key) && a.units.contains(u) {
                        foreign.push(u.key.clone());
                    }
                }

                // Wall artillery: the faction's own list (`mountable_artillery_units_custom_battles`), not its field units.
                let walls = l.wall_artillery_of_faction.get(&a.faction);
                let mut other: Vec<String> = vec![];
                for u in a.wall_artillery.iter().filter(|u| walls.is_some_and(|w| !w.contains(&u.key))) {
                    if !other.contains(&u.key) {
                        other.push(u.key.clone());
                    }
                }

                if !other.is_empty() {
                    let names: Vec<String> = other.iter().map(|k| l.unit_name(k)).collect();
                    push(false, format!("{name} has no {} on its walls in custom battles (allowed)", names.join(", ")));
                }

                if !foreign.is_empty() {
                    let names: Vec<String> = foreign.iter().map(|k| l.unit_name(k)).collect();
                    push(false, format!("{name} does not field {} in custom battles (allowed)", names.join(", ")));
                }

                for q in &a.assault_equipment {
                    if !q.key.is_empty() && !l.equipment.iter().any(|x| x.key == q.key) {
                        push(true, format!("{name}: no assault equipment {} in the loaded packs", q.key));
                    }
                }
            }
        }

        p
    }

    /// A new army for `side`: the faction of its last army (none: no faction), led by the faction's general (decision 9).
    fn new_army(&self, c: &LaunchConfig, side: Side, faction: Option<&str>) -> Army {
        let faction = faction.map_or_else(|| side.armies(c).last().map(|a| a.faction.clone()).unwrap_or_default(), str::to_owned);
        // The faction's general is a land unit: a battle of ships only starts without one.
        let ships_only = c.battle.is_some_and(|b| b.ships() == Ships::Only);
        let units = self.lists.general_of(&faction).filter(|_| !ships_only).map(|g| vec![Unit::new(g)]).unwrap_or_default();
        Army { faction, units, ..Army::default() }
    }

    /// Applies a click.
    fn act(&mut self, d: &mut LaunchDialog, act: Act) {
        let c = &mut d.config;
        match act {
            Act::Select(id, pick) => match (pick, d.anchor) {
                (Pick::Range, Some((s, a, from))) if (s, a) == (id.0, id.1) => {
                    let (lo, hi) = if from <= id.2 { (from, id.2) } else { (id.2, from) };
                    d.selected.extend((lo..=hi).map(|u| (s, a, u)));
                }
                (Pick::Toggle | Pick::Range, _) => {
                    if !d.selected.remove(&id) {
                        d.selected.insert(id);
                    }

                    d.anchor = Some(id);
                }
                (Pick::One, _) => {
                    d.selected.clear();
                    d.selected.insert(id);
                    d.anchor = Some(id);
                }
            },
            Act::Experience(ids, xp) => {
                for (s, a, u) in ids {
                    if let Some(unit) = s.army_mut(c, a).and_then(|a| a.units.get_mut(u)) {
                        unit.experience = xp.min(MAX_EXPERIENCE);
                    }
                }
            }
            Act::Duplicate(ids) => {
                for (s, a, u) in ids.into_iter().rev() {
                    if let Some(army) = s.army_mut(c, a)
                        && let Some(unit) = army.units.get(u).cloned()
                    {
                        army.units.insert(u + 1, unit);
                    }
                }

                d.selected.clear();
            }
            Act::Remove(ids) => {
                for (s, a, u) in ids.into_iter().rev() {
                    if let Some(army) = s.army_mut(c, a)
                        && u < army.units.len()
                    {
                        army.units.remove(u);
                    }
                }

                d.selected.clear();
            }
            Act::AddArmy(side) => {
                if side.armies(c).len() < MAX_ARMIES {
                    let army = self.new_army(c, side, None);
                    if let Some(v) = side.armies_mut(c) {
                        v.push(army);
                    }
                }
            }
            Act::RemoveArmy(side, i) => {
                if let Some(v) = side.armies_mut(c).filter(|v| i < v.len()) {
                    v.remove(i);
                    d.selected.clear();
                }
            }
            Act::ClearArmy(side, i) => {
                if let Some(a) = side.army_mut(c, i) {
                    a.units.clear();
                    a.assault_equipment.clear();
                    a.wall_artillery.clear();
                    d.selected.clear();
                }
            }
            Act::Faction(side, i, faction) if c.battle.is_some_and(|b| b.ships() == Ships::Only) => {
                if let Some(a) = side.army_mut(c, i) {
                    a.faction = faction;
                }
            }
            Act::Faction(side, i, faction) => {
                let (old, new) = (
                    side.armies(c).get(i).and_then(|a| self.lists.general_of(&a.faction)).map(str::to_owned),
                    self.lists.general_of(&faction).map(str::to_owned),
                );
                if let Some(a) = side.army_mut(c, i) {
                    // The old faction's general, where the army has it, becomes the new one's (decision 9).
                    match (old, new) {
                        (Some(o), Some(n)) if o != n => {
                            if let Some(u) = a.units.iter_mut().find(|u| u.key == o) {
                                u.key = n;
                            } else if !a.units.iter().any(|u| u.key == n) {
                                a.units.insert(0, Unit::new(&n));
                            }
                        }
                        (None, Some(n)) if !a.units.iter().any(|u| u.key == n) => a.units.insert(0, Unit::new(&n)),
                        _ => {}
                    }

                    a.faction = faction;
                }
            }
            Act::ArmyExperience(side, i, xp) => {
                if let Some(a) = side.army_mut(c, i) {
                    for u in &mut a.units {
                        u.experience = xp.min(MAX_EXPERIENCE);
                    }
                }
            }
            Act::AddSide => {
                if 2 + c.others.len() < MAX_SIDES {
                    let army = self.new_army(c, Side::Other(c.others.len()), None);
                    c.others.push(OtherSide { armies: vec![army] });
                }
            }
            Act::RemoveSide(i) => {
                if i < c.others.len() {
                    c.others.remove(i);
                    d.selected.clear();
                    d.anchor = None;
                }
            }
            Act::OpenExtras(side, army) => {
                d.extras = Some(Extras { side, army, own_only: true, experience: 0 });
                d.extras_open = true;
            }
            Act::OpenPreset(side, army, load) => {
                let faction = side.armies(c).get(army).map(|a| self.lists.faction_name(&a.faction)).unwrap_or_default();
                let name = if load { String::new() } else { format!("{faction} {}", presets::today()) };
                let found = if load { presets::list(&d.presets_dir) } else { vec![] };
                d.preset =
                    Some(PresetWindow { side, army, load, name, filter: String::new(), all: false, chosen: None, armed: None, found });
                d.preset_open = true;
            }
            Act::OpenAdd(side, army) => {
                d.adding = Some(Adding {
                    side,
                    army,
                    own_only: true,
                    experience: 0,
                    counts: BTreeMap::new(),
                    filter: String::new(),
                    replace: vec![],
                });
                d.add_open = true;
            }
            Act::OpenReplace(ids) => {
                let Some(&(side, army, _)) = ids.first() else { return };
                d.adding = Some(Adding {
                    side,
                    army,
                    own_only: true,
                    experience: 0,
                    counts: BTreeMap::new(),
                    filter: String::new(),
                    replace: ids,
                });
                d.add_open = true;
            }
        }
    }
}

/// The tile's bastions, where wall artillery is mounted (one piece each: user, 2026-12-12): the building pieces whose key has `bastion` in
/// the layers a launch exports, those of an escalation layer by its key (`escalation<n>`). *Don't Export* layers are left out.
fn bastions(d: &wce_tile_editor::tile_document::TileDocument) -> (usize, BTreeMap<String, usize>) {
    fn walk(sc: &wce_tile::ted_scene::TedScene, el: usize, esc: Option<&str>, out: &mut (usize, BTreeMap<String, usize>)) {
        if !sc.in_variation(el) && !sc.is_layer(el) {
            return;
        }

        let mut esc = esc.map(str::to_owned);
        if sc.type_of(el) == "LayerInstance"
            && let Some(t) = sc.get(el, "export_type")
        {
            let t = t.trim_start_matches("LayerExportType_");
            if t == "Off" {
                return;
            }

            if let Some(n) = t.strip_prefix("Escalation").and_then(|n| n.parse::<u32>().ok()) {
                esc = Some(format!("escalation{n}"));
            }
        }

        if sc.type_of(el) == "BUILDING_INSTANCE" && sc.get(el, "key").is_some_and(|k| k.to_lowercase().contains("bastion")) {
            match &esc {
                Some(k) => *out.1.entry(k.clone()).or_default() += 1,
                None => out.0 += 1,
            }
        }

        for c in sc.children(el) {
            walk(sc, c, esc.as_deref(), out);
        }
    }

    let sc = d.tile().tscene();
    let mut out = (0, BTreeMap::new());
    if let Some(root) = sc.scene_graph() {
        walk(sc, root, None, &mut out);
    }

    out
}

/// The tile's escalations: its layers exported as `Escalation<n>` (TEd's layer export types).
fn layer_escalations(d: &wce_tile_editor::tile_document::TileDocument) -> Vec<String> {
    let sc = d.tile().tscene();
    sc.find_all("LayerInstance")
        .into_iter()
        .filter_map(|el| sc.get(el, "export_type"))
        .filter_map(|t| t.trim_start_matches("LayerExportType_").strip_prefix("Escalation")?.parse::<u32>().ok())
        .map(|n| format!("escalation{n}"))
        .collect()
}

/// A siege's escalation: the configuration keeps only the tile's escalations (the walls are the variation's own: no `tile_upgrades.xml`
/// group), one of them, the first when none is chosen (gate G3x: without one the walls stand without gates or towers).
fn settle_escalation(d: &mut LaunchDialog) {
    let c = &mut d.config;
    if !c.battle.is_some_and(BattleType::settlement) {
        return;
    }

    c.tile_upgrades.retain(|k| d.escalations.contains(k));
    c.tile_upgrades.truncate(1);
    if c.tile_upgrades.is_empty()
        && let Some(first) = d.escalations.first()
    {
        c.tile_upgrades.push(first.clone());
    }
}

/// The width of segmented chips whose labels all fit: as many chips as labels, each as wide as the longest.
fn chips_width(labels: &[&str]) -> f32 {
    let widest = labels.iter().map(|l| gui::calc_text_width(l)).fold(0.0_f32, f32::max) + gui::style_frame_padding().x * 2.0 + 8.0;
    widest * labels.len() as f32 + styled::GAP * labels.len().saturating_sub(1) as f32
}

/// A column of the dialog: a child window `width` wide (0: the rest of the line), as tall as what it holds. End it with
/// `gui::end_child` whatever this returns.
fn begin_column(id: &str, width: f32) -> bool {
    gui::begin_child(id, gui::v2(width, 0.0), gui::CHILD_AUTO_RESIZE_Y, 0)
}

/// Whether one of the dialog's own windows (Add units, the siege extras, a preset) is open over it.
fn sub_window_open() -> bool {
    gui::is_popup_open(ADD_TITLE) || gui::is_popup_open(EXTRAS_TITLE) || gui::is_popup_open(PRESET_TITLE)
}

/// Puts a preset's army into an army of the configuration (decision 2: any army). The extras the side can't use are left out (assault
/// equipment is the attackers', wall artillery the defenders'). What was done, or why not.
fn load_preset(c: &mut LaunchConfig, side: Side, army: usize, preset: &ArmyPreset) -> Result<String, String> {
    let slot = side.army_mut(c, army).ok_or_else(|| format!("no army {army}"))?;
    let mut a = preset.army.clone();
    let mut left = vec![];
    if side != Side::Attackers && !a.assault_equipment.is_empty() {
        a.assault_equipment.clear();
        left.push("its assault equipment (the attackers')");
    }

    if side != Side::Defenders && !a.wall_artillery.is_empty() {
        a.wall_artillery.clear();
        left.push("its wall artillery (the defenders')");
    }

    *slot = a;
    let mut msg = format!("{} loaded", preset.name);
    if !left.is_empty() {
        msg += &format!(", without {}", left.join(" and "));
    }

    Ok(msg)
}

/// Saves an army as a preset (decision 2); `replace`: over a preset of that name. Its file, or why not.
fn save_preset(dir: &Path, name: &str, army: &Army, replace: bool) -> Result<PathBuf, String> {
    if name.trim().is_empty() {
        return Err("a preset needs a name".to_owned());
    }

    let path = presets::preset_path(dir, name);
    if !replace && path.exists() {
        return Err(format!("a preset named {} exists", name.trim()));
    }

    ArmyPreset::new(name, army.clone()).save(&path)?;
    Ok(path)
}

/// A preset's extras, said shortly (none: empty).
fn extras_summary(a: &Army) -> String {
    let equipment: u32 = a.assault_equipment.iter().map(|q| q.count).sum();
    let mut parts = vec![];
    if equipment > 0 {
        parts.push(format!("{equipment} assault equipment"));
    }

    if !a.wall_artillery.is_empty() {
        parts.push(format!("{} wall artillery", a.wall_artillery.len()));
    }

    parts.join(", ")
}

/// A short line of what the configuration launches (the summary under the sides' titles).
fn side_summary(armies: &[Army]) -> String {
    let units: usize = armies.iter().map(|a| a.units.len()).sum();
    format!("{} arm{}, {units} unit{}", armies.len(), if armies.len() == 1 { "y" } else { "ies" }, if units == 1 { "" } else { "s" })
}

impl TileTool {
    /// Opens Tile > Launch in game...: the variation's (`variation`, else the tile's) last configuration, else the preset.
    ///
    /// # Errors
    ///
    /// No tile open, or the kept configuration can't be read.
    pub(crate) fn open_launch_dialog(&mut self, e: &mut Editor, variation: Option<&str>) -> Result<(), String> {
        let (path, config, _) = self.launch_config(e, variation)?;
        let d = document(e).ok_or("no tile is open")?;
        let info = d.project().info.clone();
        let variations = d.tile().variations().to_vec();
        let variation = variation.filter(|v| variations.iter().any(|x| x == v)).map(str::to_owned);
        let bastion_counts = bastions(d);
        let zones = crate::launch_prompt::tile_zones(d, variation.as_deref(), (info.cells_x, info.cells_y))
            .map(|z| crate::launch_prompt::zone_alliances(&z))
            .unwrap_or_default();
        let mut escalations = layer_escalations(d);
        let location = info.location.replace('\\', "/").to_lowercase();
        if let Some(files) = e.files() {
            let shown = variation.clone().unwrap_or_else(|| info.variation.clone());
            escalations.extend(wce_game_lists::tile_upgrades::escalations(files.as_ref(), &format!("{location}/{shown}")));
        }

        escalations.sort_by_key(|x| x.trim_start_matches("escalation").parse::<u32>().unwrap_or(u32::MAX));
        escalations.dedup();
        let environments = self.weather.environments();
        let editor_environment = self.weather.choice().file.clone();
        let winds = e
            .renderer()
            .map(|r| {
                let states = r.sea_states();
                states.into_iter().map(|w| (r.sea_surface_of(&w).unwrap_or_default(), w)).map(|(s, w)| (w, s)).collect()
            })
            .unwrap_or_default();
        let map = e.tool_settings::<TileSettings>(SETTINGS_ID).launch.map;
        let map_type = config.battle.map(BattleType::map_type).or_else(|| {
            let id = crate::tool::document_id(e)?;
            crate::launch_prompt::kept_map_type(e, id).and_then(MapType::of_key)
        });
        self.launch.setup.dialog = Some(LaunchDialog {
            path,
            bastion_counts,
            bastions: 0,
            zones,
            map_type,
            config,
            variation,
            variations,
            map,
            placed: false,
            escalations,
            environments,
            editor_environment,
            winds,
            selected: BTreeSet::new(),
            anchor: None,
            adding: None,
            add_open: false,
            extras: None,
            extras_open: false,
            presets_dir: presets::presets_dir(&e.projects_dir(), e.game().key),
            preset: None,
            preset_open: false,
        });
        self.launch.setup.open_next = true;
        self.launch.setup.poll_lists(e, e.scripted_input());
        Ok(())
    }

    /// Where the dialog's battle is: at the Map context's placement or alone.
    fn update_launch_place(&self, e: &mut Editor, d: &mut LaunchDialog) {
        let Some(t) = document(e) else { return };
        let info = t.project().info.clone();
        let location = info.location.replace('\\', "/").to_lowercase();
        let (position, _) = self.launch_position(e.game(), &location, (info.cells_x, info.cells_y), d.map);
        d.placed = position.is_some();
        let (base, by_escalation) = &d.bastion_counts;
        d.bastions = base + d.config.tile_upgrades.iter().filter_map(|k| by_escalation.get(k)).sum::<usize>();
    }

    /// Launch: the configuration kept as the variation's last one, its type as the tile's (decision 12), then Launch in game with it.
    /// `dry_run`: everything but the game. The message, or why not.
    fn launch_from_dialog(&mut self, e: &mut Editor, dry_run: bool, ask: bool) -> Result<String, String> {
        if let Some(d) = self.launch.setup.dialog.as_mut() {
            settle_escalation(d);
        }

        let d = self.launch.setup.dialog.as_ref().ok_or("the Launch in game dialog is not open")?;
        if let Some(t) = d.config.battle {
            Self::remember_map_type(e, t.map_type().key());
        }

        let problems = self.launch.setup.problems(d, &e.game().launch, e.settings().non_vanilla_features());
        if let Some(p) = problems.iter().find(|p| p.error) {
            return Err(p.text.clone());
        }

        d.config.save(&d.path)?;
        let d = self.launch.setup.dialog.take().ok_or("the Launch in game dialog is not open")?;
        self.launch.config = Some(ConfigSource::File(d.path.clone()));
        self.launch.variation = d.variation.clone();
        self.launch.map = Some(d.map);
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| s.launch.map = d.map);
        if ask && self.terrain_blocked(e, crate::terrain_prompt::Then::Launch) {
            return Ok("the terrain can't be compiled: the question is open".to_owned());
        }

        self.launch_in_game(e, dry_run, false, ask)
    }

    /// Launch in game (Quick, decision 5): the variation's (`variation`, else the tile's) last configuration launched again. Without one,
    /// or with an error in it now (a mod not loaded, a unit gone), the dialog opens instead, its checks showing why. `dry_run`: everything
    /// but the game. The message, or why not.
    pub(crate) fn launch_quick(&mut self, e: &mut Editor, variation: Option<&str>, dry_run: bool, ask: bool) -> Result<String, String> {
        let (_, _, kept) = self.launch_config(e, variation)?;
        self.open_launch_dialog(e, variation)?;
        if !kept {
            return Ok("this variation has no last launch yet: set the battle up in the dialog".to_owned());
        }

        self.launch.setup.poll_lists(e, true);
        let Some(mut d) = self.launch.setup.dialog.take() else { return Err("no tile is open".to_owned()) };
        self.update_launch_place(e, &mut d);
        settle_escalation(&mut d);
        let problem = self.launch.setup.problems(&d, &e.game().launch, e.settings().non_vanilla_features()).into_iter().find(|p| p.error);
        self.launch.setup.dialog = Some(d);
        if let Some(p) = problem {
            return Ok(format!("the last launch can't start now ({}): the dialog is open", p.text));
        }

        self.launch.setup.open_next = false;
        self.launch_from_dialog(e, dry_run, ask)
    }

    /// Whether a launch can start: a tile open, no launch being prepared or running, the dialog not open.
    pub(crate) fn can_launch(&self, e: &mut Editor) -> bool {
        document(e).is_some() && self.launch.launched.is_none() && self.launch.job.is_none() && self.launch.setup.dialog.is_none()
    }

    /// Launch in game (Quick) from the menu or its key (`variation`: a combined project's), the outcome in the status bar.
    pub(crate) fn quick_launch(&mut self, e: &mut Editor, variation: Option<&str>) {
        self.launch.variation = variation.map(str::to_owned);
        match self.launch_quick(e, variation, false, true) {
            Ok(m) => e.status(&m, false),
            Err(m) => e.status(&format!("launch failed: {m}"), true),
        }
    }

    /// Launch in game (Quick)'s tooltip: what the variation's last launch was, and when. None: it has none. The factions' names once the
    /// game's lists are read (asked for here; a script waits for them).
    pub(crate) fn quick_summary(&mut self, e: &mut Editor, variation: Option<&str>) -> Option<String> {
        let (path, c, kept) = self.launch_config(e, variation).ok()?;
        if !kept {
            return None;
        }

        self.launch.setup.poll_lists(e, e.scripted_input());
        let lists = &self.launch.setup.lists;
        let side = |armies: &[Army]| {
            let mut names: Vec<(String, usize)> = vec![];
            for a in armies {
                let n = if lists.factions.is_empty() { a.faction.clone() } else { lists.faction_name(&a.faction) };
                match names.iter_mut().find(|(x, _)| *x == n) {
                    Some((_, k)) => *k += 1,
                    None => names.push((n, 1)),
                }
            }

            names.iter().map(|(n, k)| if *k > 1 { format!("{n} x{k}") } else { n.clone() }).collect::<Vec<_>>().join(", ")
        };
        let mut parts = vec![c.battle.map_or("No type", BattleType::label).to_owned()];
        if c.battle.is_some_and(BattleType::settlement)
            && let Some(x) = c.tile_upgrades.first()
        {
            parts.push(format!("escalation {}", x.trim_start_matches("escalation")));
        }

        let sides: Vec<String> = Side::all(&c).into_iter().map(|s| side(s.armies(&c))).collect();
        parts.push(sides.join(" vs "));
        let when = std::fs::metadata(&path).and_then(|m| m.modified()).map(presets::date_of).unwrap_or_default();
        Some(format!("{}; last launched {when}.", parts.join(", ")))
    }

    pub(crate) fn draw_launch_dialog(&mut self, e: &mut Editor) {
        if std::mem::take(&mut self.launch.setup.open_next) {
            gui::open_popup(TITLE);
        }

        let Some(mut d) = self.launch.setup.dialog.take() else { return };
        self.launch.setup.poll_lists(e, false);
        self.update_launch_place(e, &mut d);
        let title = document(e).map(|t| {
            let info = &t.project().info;
            let tile = info.location.replace('\\', "/");
            let tile = tile.rsplit('/').next().unwrap_or_default().to_owned();
            format!("Launch in game: {tile} / {}{TITLE}", d.variation.clone().unwrap_or_else(|| info.variation.clone()))
        });
        let Some(title) = title else { return };
        gui::set_next_window_size(gui::v2(1100.0, 720.0), gui::COND_APPEARING);
        let mut open = true;
        if !gui::begin_popup_modal(&title, Some(&mut open), gui::WINDOW_NO_SAVED_SETTINGS) {
            return;
        }

        let mut close = !open;
        let mut launch = false;
        let mut reset = false;
        let mut acts = vec![];
        let footer = gui::frame_height_with_spacing() * 2.0 + gui::item_spacing().y * 2.0;
        let problems = self.launch.setup.problems(&d, &e.game().launch, e.settings().non_vanilla_features());
        let problems_h = problems.len().min(4) as f32 * gui::text_line_height_with_spacing();
        if gui::begin_child("##launch_body", gui::v2(0.0, -(footer + problems_h)), 0, 0) {
            self.draw_battle_and_weather(&mut d);
            gui::spacing();
            self.draw_sides(e, &mut d, &mut acts);
        }

        gui::end_child();

        // The checks, live: errors first.
        let mut sorted = problems.clone();
        sorted.sort_by_key(|p| !p.error);
        gui::push_text_wrap_pos(0.0);
        for p in sorted.iter().take(4) {
            let (icon, colour) = if p.error { (icons::CIRCLE_X, theme::error()) } else { (icons::TRIANGLE_ALERT, theme::warning()) };
            gui::text_colored(colour, &format!("{icon}  {}", p.text));
        }

        if sorted.len() > 4 {
            gui::same_line();
            gui::text_disabled(&format!("(and {} more)", sorted.len() - 4));
            if gui::is_item_hovered() {
                gui::set_tooltip(&sorted[4..].iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n"));
            }
        }

        gui::pop_text_wrap_pos();
        gui::separator();
        if styled::wide_button(
            &format!("{}  Reset to defaults", icons::UNDO_2),
            0.0,
            true,
            "The preset: one army a side, led by its general; no type.",
        ) {
            reset = true;
        }

        let errors = problems.iter().any(|p| p.error);
        let launch_label = format!("{}  Launch", icons::PLAY);
        let w = gui::button_width("Cancel") + gui::button_width(&launch_label) + gui::item_spacing().x * 2.0;
        gui::same_line_at(gui::window_width() - w - gui::style_frame_padding().x * 2.0);
        if gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, false) && !gui::is_any_item_active() && !sub_window_open() {
            close = true;
        }

        gui::same_line();
        let tip = if errors {
            "Fix the errors above first."
        } else {
            "Keeps this setup as the variation's last (Launch in game (Quick) launches it again) and starts the game in the battle."
        };
        if styled::primary_button(&launch_label, 0.0, !errors && self.launch.job.is_none() && self.launch.launched.is_none(), tip) {
            launch = true;
        }

        // The keys 0 to 9 set the selected units' experience (not while typing).
        if !gui::is_any_item_active() && !sub_window_open() && !d.selected.is_empty() {
            for xp in 0..=MAX_EXPERIENCE {
                if gui::is_key_pressed(gui::KEY_0 + i32::from(xp), false) {
                    acts.push(Act::Experience(d.selected.iter().copied().collect(), xp));
                }
            }
        }

        // The Delete key removes the selected units (not while typing).
        if !gui::is_any_item_active() && !sub_window_open() && gui::is_key_pressed(gui::KEY_DELETE, false) && !d.selected.is_empty() {
            acts.push(Act::Remove(d.selected.iter().copied().collect()));
        }

        self.draw_add_units(&mut d);
        self.draw_extras(&mut d);
        self.draw_preset(e, &mut d);
        if close || launch {
            gui::close_current_popup();
        }

        gui::end_popup();
        for a in acts {
            self.launch.setup.act(&mut d, a);
        }

        if reset {
            d.config = crate::launch_prompt::launch_preset(e);
            d.selected.clear();
        }

        if close {
            return;
        }

        self.launch.setup.dialog = Some(d);
        if let Some(v) = self.launch.setup.reopen_variation.take()
            && let Err(m) = self.open_launch_dialog(e, Some(&v))
        {
            e.status(&format!("launch dialog: {m}"), true);
        }

        if launch {
            let msg = self.launch_from_dialog(e, false, true).unwrap_or_else(|m| format!("launch failed: {m}"));
            e.status(&msg, false);
        }
    }

    /// The battle (left) and the weather (right).
    fn draw_battle_and_weather(&mut self, d: &mut LaunchDialog) {
        // Child windows, not a table: a table's cell offsets `same_line_at`, which the styled rows use.
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        if !begin_column("##launch_battle", half) {
            gui::end_child();
            return;
        }

        gui::separator_text("Battle");
        let c = &mut d.config;

        // A combined project's variation: its own configuration (decision 7).
        if !d.variations.is_empty() {
            let r = styled::row("Variation", "The variation launched; each keeps its own last setup.");
            gui::set_next_item_width(r.width);
            let shown = d.variation.clone().unwrap_or_else(|| "(the first shown)".to_owned());
            if gui::begin_combo("##launch_variation", &shown) {
                for v in &d.variations {
                    if gui::selectable(v, d.variation.as_ref() == Some(v), 0) {
                        self.launch.setup.reopen_variation = Some(v.clone());
                    }
                }

                gui::end_combo();
            }
        }

        let r = styled::row("Map", "Where the battle is fought.");
        let maps = ["Tile alone", "Map context placement"];
        let tips = [
            "The tile as its own custom battle map, in the editor's climate.",
            "The tile at the Map context's placement in its campaign map (its neighbours, the map's climate); alone without one.",
        ];
        let current = usize::from(d.map == LaunchMap::MapContext);
        if let Some(i) = styled::segmented_tips("launch_map", &maps, &tips, Some(current), r.width) {
            d.map = if i == 1 { LaunchMap::MapContext } else { LaunchMap::Tile };
        }

        // The map type and the battle type: always the user's (decision 11), the second among the first's (decision 16).
        let r = styled::row("Map type", "The tile's custom battle map type. Export to mod pack uses it too.");
        let labels: Vec<&str> = MapType::ALL.iter().map(|m| m.label()).collect();
        let at = d.map_type.and_then(|m| MapType::ALL.iter().position(|x| *x == m));
        if let Some(i) = styled::segmented("launch_map_type", &labels, at, r.width) {
            d.map_type = Some(MapType::ALL[i]);
            if c.battle.is_some_and(|b| b.map_type() != MapType::ALL[i]) {
                c.battle = None;
            }
        }

        let r = styled::row("Battle type", "The kind of battle fought on that map.");
        gui::set_next_item_width(r.width);
        let shown = match (c.battle, d.map_type) {
            (Some(b), _) => b.label(),
            (None, Some(_)) => "Choose...",
            (None, None) => "Choose the map type first",
        };
        gui::begin_disabled(d.map_type.is_none());
        if gui::begin_combo("##launch_type", shown) {
            for t in d.map_type.into_iter().flat_map(MapType::battle_types) {
                if gui::selectable(t.label(), c.battle == Some(t), 0) {
                    c.battle = Some(t);
                }

                if gui::is_item_hovered() {
                    let units = match t.ships() {
                        Ships::None => "Land units.",
                        Ships::Only => "Ships only.",
                        Ships::Both => "Ships and land units.",
                    };
                    let mut tip = units.to_owned();
                    if t.walled() {
                        tip += " Walls: assault equipment and wall artillery.";
                    }

                    if t.needs_placement() {
                        tip += " Fought at the tile's Map context placement, where the sea has its level.";
                    }

                    gui::set_tooltip(&tip);
                }
            }

            gui::end_combo();
        }

        gui::end_disabled();

        let r = styled::row("You play", "The side you command; the AI commands the other.");
        let refs = ["Defenders", "Attackers"];
        if let Some(i) = styled::segmented("launch_player", &refs, Some(usize::from(c.player == Player::Attackers)), r.width) {
            c.player = if i == 1 { Player::Attackers } else { Player::Defenders };
        }

        if d.config.battle.is_some_and(BattleType::settlement) {
            Self::draw_walls(d);
        }

        let c = &mut d.config;
        let r = styled::row("Duration", "How long the battle lasts.");
        let labels: Vec<String> = DURATIONS.iter().map(|m| format!("{m} min")).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let at = DURATIONS.iter().position(|m| m * 60 == c.duration);
        if let Some(i) = styled::segmented("launch_duration", &refs, at, r.width) {
            c.duration = DURATIONS[i] * 60;
        }

        styled::toggle_row(
            "launch_skip_deployment",
            "Skip deployment",
            &mut c.skip_deployment,
            "Starts the battle with the armies where they stand. Without deployment the AI attackers don't use their assault equipment.",
        );
        gui::new_line();
        styled::toggle_row(
            "launch_big_armies",
            "Big armies",
            &mut c.big_armies,
            "Armies of up to 40 units instead of 20; at most 4 factions in the battle.",
        );
        gui::new_line();
        gui::end_child();
        gui::same_line();
        if begin_column("##launch_weather", 0.0) {
            gui::separator_text("Weather");
            Self::draw_weather(&mut self.launch.setup.filters, d);
        }

        gui::end_child();
    }

    /// A siege's escalation level (the one `tile_upgrade` written: the tile's layer of gates and towers) and its defences. The walls
    /// are the variation's own (user 2026-12-11): no `tile_upgrades.xml` group is offered.
    fn draw_walls(d: &mut LaunchDialog) {
        settle_escalation(d);
        let c = &mut d.config;
        let r = styled::row("Escalation", "Which of the tile's escalation layers the battle loads.");
        if d.escalations.is_empty() {
            gui::text_colored(theme::dim(), "The tile has no escalation layers.");
        } else {
            let labels: Vec<String> = d.escalations.iter().map(|k| format!("Level {}", k.trim_start_matches("escalation"))).collect();
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            let at = d.escalations.iter().position(|k| c.tile_upgrades.contains(k));
            if let Some(i) = styled::segmented("launch_escalation", &refs, at, r.width) {
                c.tile_upgrades = vec![d.escalations[i].clone()];
            }
        }

        if !c.battle.is_some_and(BattleType::walled) {
            return;
        }

        let r = styled::row("Defences", "Health of the walls and the buildings (100 %: intact), boiling oil on the gates.");
        let third = (r.width - gui::item_spacing().x * 2.0) / 3.0;
        let mut walls = c.defences.wall_health * 100.0;
        gui::set_next_item_width(third);
        if gui::slider_float("##launch_wall_health", &mut walls, 0.0, 100.0, "Walls %.0f %%") {
            c.defences.wall_health = (walls / 100.0).clamp(0.0, 1.0);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Below 100 % the walls have holes, and the AI attackers don't use their assault equipment.");
        }

        gui::same_line();
        let mut buildings = c.defences.building_health * 100.0;
        gui::set_next_item_width(third);
        if gui::slider_float("##launch_building_health", &mut buildings, 0.0, 100.0, "Buildings %.0f %%") {
            c.defences.building_health = (buildings / 100.0).clamp(0.0, 1.0);
        }

        gui::same_line();
        let mut oil = c.defences.boiling_oil;
        if styled::toggle_chip("launch_oil", "Boiling oil", oil, third, "The gates pour boiling oil on the attackers.") {
            oil = !oil;
            c.defences.boiling_oil = oil;
        }
    }

    /// The weather's overrides: each the editor's unless chosen.
    fn draw_weather(filters: &mut Filters, d: &mut LaunchDialog) {
        let w = &mut d.config.weather;
        let editor = |what: &str| format!("Editor's ({what})");
        let r = styled::row("Environment", "The battle's .environment file; the editor's: the one the tile is lit with.");
        gui::set_next_item_width(r.width - gui::frame_height() - gui::item_spacing().x);
        let shown = if w.environment.is_empty() {
            editor(d.editor_environment.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("the game's"))
        } else {
            w.environment.clone()
        };
        if let Some(p) = search_combo(
            "##launch_environment",
            "The battle's .environment file.",
            filters.get_mut("launch_environment"),
            &shown,
            &d.environments,
        ) {
            w.environment = p;
        }

        gui::same_line();
        if gui::reset_button("launch_environment", w.environment.is_empty(), "Back to the editor's weather.") {
            w.environment.clear();
        }

        let choice = |id: &str, label: &str, tip: &str, value: &mut String, options: &[(&str, &str)]| {
            let r = styled::row(label, tip);
            let mut names = vec!["Editor's"];
            names.extend(options.iter().map(|o| o.1));
            let at = if value.is_empty() { Some(0) } else { options.iter().position(|o| o.0 == value.as_str()).map(|i| i + 1) };
            if let Some(i) = styled::segmented(id, &names, at, r.width) {
                *value = if i == 0 { String::new() } else { options[i - 1].0.to_owned() };
            }
        };
        choice("launch_time", "Time of day", "Day or night; the editor's: its weather list's filter.", &mut w.time_of_day, &TIMES);
        choice(
            "launch_precipitation",
            "Rain or snow",
            "The precipitation; the editor's: its weather list's filter.",
            &mut w.precipitation,
            &PRECIPITATIONS,
        );
        choice("launch_season", "Season", "The season; the editor's: its terrain look's.", &mut w.season, &SEASONS);

        let r = styled::row("Wind", "The battle's wind: the sea's surface (a coast's waves).");
        gui::set_next_item_width(r.width);
        let shown = if w.sea_surface.is_empty() {
            "Editor's".to_owned()
        } else {
            d.winds.iter().find(|(_, s)| *s == w.sea_surface).map_or_else(|| w.sea_surface.clone(), |(k, _)| k.clone())
        };
        if gui::begin_combo("##launch_wind", &shown) {
            if gui::selectable("Editor's", w.sea_surface.is_empty(), 0) {
                w.sea_surface.clear();
            }

            for (wind, surface) in &d.winds {
                if !surface.is_empty() && gui::selectable(wind, *surface == w.sea_surface, 0) {
                    w.sea_surface = surface.clone();
                }
            }

            gui::end_combo();
        }
    }

    /// The sides, two to a row: the attackers and the defenders, then the further ones (the non-vanilla features, gate G7b); their
    /// armies as cards.
    fn draw_sides(&mut self, e: &mut Editor, d: &mut LaunchDialog, acts: &mut Vec<Act>) {
        let half = (gui::content_region_avail().x - gui::item_spacing().x) * 0.5;
        for (n, side) in Side::all(&d.config).into_iter().enumerate() {
            let left = n % 2 == 0;
            if !left {
                gui::same_line();
            }

            let open = begin_column(&format!("##launch_{}", side.label()), if left { half } else { 0.0 });
            if !open {
                gui::end_child();
                continue;
            }

            gui::push_id(&side.label());
            let armies = side.armies(&d.config).to_vec();
            let player = side.player() == Some(d.config.player);
            let icon = if player { format!("{}  ", icons::USER) } else { String::new() };
            gui::separator_text(&format!("{icon}{}  ({})", side.label(), side_summary(&armies)));
            if player && gui::is_item_hovered() {
                gui::set_tooltip("Your side.");
            }

            for i in 0..armies.len() {
                gui::push_id_int(i as i32);
                self.draw_army(e, d, side, i, acts);
                gui::pop_id();
            }

            let full = armies.len() >= MAX_ARMIES;
            let tip = if full { "A side has at most four armies." } else { "Another army on this side, led by its faction's general." };
            if styled::wide_button(&format!("{}  Add army", icons::PLUS), 0.0, !full, tip) {
                acts.push(Act::AddArmy(side));
            }

            if let Side::Other(i) = side
                && styled::wide_button(&format!("{}  Remove side", icons::TRASH_2), 0.0, true, "Removes this side and its armies.")
            {
                acts.push(Act::RemoveSide(i));
            }

            gui::pop_id();
            gui::end_child();
        }

        // More sides (the non-vanilla features): each fights every other, in the tile's deployment zone of its alliance.
        if e.settings().non_vanilla_features() {
            let sides = 2 + d.config.others.len();
            let room = sides < MAX_SIDES;
            let tip = if room {
                format!(
                    "Another side, fighting every other. It deploys in the tile's deployment zone with alliance_id {sides} (the tile alone \
                     only). The game colours it as the attackers."
                )
            } else {
                format!("A battle has at most {MAX_SIDES} sides.")
            };
            if styled::wide_button(&format!("{}  Add side", icons::PLUS), 0.0, room, &tip) {
                acts.push(Act::AddSide);
            }
        }
    }

    /// An army: its faction, count and menu, its units as cards, then [+].
    fn draw_army(&mut self, e: &mut Editor, d: &LaunchDialog, side: Side, i: usize, acts: &mut Vec<Act>) {
        let Some(a) = side.armies(&d.config).get(i) else { return };
        let siege = d.config.battle.is_some_and(BattleType::walled);
        let ui = &mut self.launch.setup;
        let lists = ui.lists.clone();
        let loaded = ui.loaded();
        gui::push_style_color(gui::COL_CHILD_BG, theme::v4(theme::pill_background()));
        let open = gui::begin_child("##army", gui::v2(0.0, 0.0), gui::CHILD_AUTO_RESIZE_Y, 0);
        gui::pop_style_color(1);
        if !open {
            gui::end_child();
            return;
        }

        // The header: the faction, the count, the menu.
        gui::align_text_to_frame_padding();
        gui::text(icons::FLAG);
        gui::same_line();
        let cap = d.config.unit_cap();
        let count = format!("{}/{cap}", a.units.len());
        let right = gui::calc_text_width(&count) + gui::button_width("...") + gui::item_spacing().x * 3.0;
        let width = (gui::content_region_avail().x - right).max(80.0);
        let shown = if a.faction.is_empty() { "Choose a faction...".to_owned() } else { lists.faction_name(&a.faction) };
        if let Some(f) = item_picker(&mut ui.filters, &format!("launch_faction_{side:?}_{i}"), &shown, &lists.factions, width) {
            acts.push(Act::Faction(side, i, f));
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(&format!("The army's faction ({}). Changing it swaps the army's general for the new faction's.", a.faction));
        }

        gui::same_line();
        let over = a.units.len() > cap;
        gui::text_colored(if over { theme::warning() } else { theme::dim() }, &count);
        gui::same_line();
        if gui::small_button("...##armymenu") {
            gui::open_popup("##army_menu");
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("The army's menu.");
        }

        if gui::begin_popup("##army_menu") {
            if gui::begin_menu("Set experience for all") {
                for xp in 0..=MAX_EXPERIENCE {
                    if gui::menu_item(&xp.to_string(), None, false, true) {
                        acts.push(Act::ArmyExperience(side, i, xp));
                    }
                }

                gui::end_menu();
            }

            if gui::menu_item(&format!("{}  Save as preset...", icons::SAVE), None, false, true) {
                acts.push(Act::OpenPreset(side, i, false));
            }

            if gui::menu_item(&format!("{}  Load preset...", icons::FOLDER_OPEN), None, false, true) {
                acts.push(Act::OpenPreset(side, i, true));
            }

            gui::separator();
            if gui::menu_item("Clear", None, false, !a.units.is_empty()) {
                acts.push(Act::ClearArmy(side, i));
            }

            let last = side.armies(&d.config).len() <= 1;
            if gui::menu_item(&format!("{}  Remove army", icons::TRASH_2), None, false, !last) {
                acts.push(Act::RemoveArmy(side, i));
            }

            gui::end_popup();
        }

        // The cards, wrapped, then [+].
        let spacing = gui::item_spacing().x;
        let across = (((gui::content_region_avail().x + spacing) / (CARD_W + spacing)) as usize).max(1);
        let images = &mut e.images;
        for (u, unit) in a.units.iter().enumerate() {
            if u % across != 0 {
                gui::same_line();
            }

            let id = (side, i, u);
            let at = gui::cursor_screen_pos();
            let clicked = gui::invisible_button(&format!("##card{u}"), gui::v2(CARD_W, CARD_H), 0);
            let hovered = gui::is_item_hovered();
            if clicked {
                let io = gui::io();
                let pick = if io.KeyShift {
                    Pick::Range
                } else if io.KeyCtrl {
                    Pick::Toggle
                } else {
                    Pick::One
                };
                acts.push(Act::Select(id, pick));
            }

            let known = !loaded || ui.unit_keys.contains(&unit.key);
            if hovered {
                let caste = lists.caste.get(&unit.key).cloned().unwrap_or_default();
                let men = lists.men.get(&unit.key).map(|m| format!(", {m} men")).unwrap_or_default();
                let missing = if known { "" } else { "\nNot in the loaded packs." };
                let pack = lists.pack_of.get(&unit.key).map(|p| format!("\nFrom {p}")).unwrap_or_default();
                gui::set_tooltip(&format!(
                    "{}\n{}\n{caste}{men}, experience {}{pack}{missing}\nClick: select (Ctrl: several, Shift: a range); Delete: remove; right-click: more.",
                    lists.unit_name(&unit.key),
                    unit.key,
                    unit.experience
                ));
            }

            if gui::begin_popup_context_item(&format!("##cardmenu{u}")) {
                let targets: Vec<CardId> = if d.selected.contains(&id) { d.selected.iter().copied().collect() } else { vec![id] };
                if gui::begin_menu("Experience") {
                    for xp in 0..=MAX_EXPERIENCE {
                        if gui::menu_item(&xp.to_string(), None, unit.experience == xp, true) {
                            acts.push(Act::Experience(targets.clone(), xp));
                        }
                    }

                    gui::end_menu();
                }

                let n = targets.len();
                if gui::menu_item(&format!("{}  Replace unit{}...", icons::REPEAT, if n > 1 { "s" } else { "" }), None, false, true) {
                    acts.push(Act::OpenReplace(targets.clone()));
                }

                if gui::menu_item(&format!("{}  Duplicate", icons::COPY), None, false, true) {
                    acts.push(Act::Duplicate(targets.clone()));
                }

                if gui::menu_item(&format!("{}  Remove", icons::TRASH_2), Some("Delete"), false, true) {
                    acts.push(Act::Remove(targets));
                }

                gui::end_popup();
            }

            let dl = gui::window_draw_list();
            let hi = gui::v2(at.x + CARD_W, at.y + CARD_H);
            let pic = lists.card(&unit.key, &a.faction).and_then(|c| ui.cards.as_mut()?.get(images, &c));
            match pic {
                Some(img) if img.w > 0 && img.h > 0 => {
                    let k = (CARD_W / img.w as f32).min(CARD_H / img.h as f32);
                    let (w, h) = (img.w as f32 * k, img.h as f32 * k);
                    let o = gui::v2(at.x + (CARD_W - w) * 0.5, at.y + (CARD_H - h) * 0.5);
                    dl.image(img.id, o, gui::v2(o.x + w, o.y + h), gui::v2(0.0, 0.0), gui::v2(1.0, 1.0), gui::col32(255, 255, 255, 255));
                }
                _ => {
                    dl.rect_filled(at, hi, theme::u32(styled::frame_bg()), styled::ROUNDING);
                    styled::centred_text(dl, at, hi, theme::dim(), icons::USERS);
                }
            }

            // The experience in a corner, the frame: red for a key the packs lack, the accent when selected.
            if unit.experience > 0 {
                let label = unit.experience.to_string();
                let s = gui::text_line_height();
                let (b0, b1) = (gui::v2(hi.x - s - 2.0, at.y + 2.0), gui::v2(hi.x - 2.0, at.y + 2.0 + s));
                dl.rect_filled(b0, b1, theme::u32(theme::pill_background()), styled::ROUNDING);
                styled::centred_text(dl, b0, b1, styled::accent(), &label);
            }

            let (frame, thick) = if !known {
                (theme::error(), 2.0)
            } else if d.selected.contains(&id) {
                (styled::accent(), 2.5)
            } else if hovered {
                (theme::text(), 1.5)
            } else {
                (theme::mix(styled::frame_bg(), theme::text(), 0.2), 1.0)
            };
            dl.rect(at, hi, theme::u32(frame), styled::ROUNDING, thick);
        }

        if !a.units.is_empty() && a.units.len() % across != 0 {
            gui::same_line();
        }

        let add = format!("{}##addunits", icons::PLUS);
        gui::begin_disabled(a.faction.is_empty() && !loaded);
        if gui::button_sized(&add, gui::v2(CARD_W, CARD_H)) {
            acts.push(Act::OpenAdd(side, i));
        }

        gui::end_disabled();
        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip("Add units to this army.");
        }

        // The experience of the units selected in this army (also the keys 0 to 9, or a card's right-click menu).
        let mine: Vec<CardId> = d.selected.iter().copied().filter(|&(s, n, _)| s == side && n == i).collect();
        if !mine.is_empty() {
            let r = styled::row("Experience", "The experience of the selected units. The keys 0 to 9 set it too.");
            let xps: Vec<String> = (0..=MAX_EXPERIENCE).map(|x| x.to_string()).collect();
            let refs: Vec<&str> = xps.iter().map(String::as_str).collect();
            let levels: BTreeSet<u8> = mine.iter().filter_map(|&(_, _, u)| a.units.get(u)).map(|u| u.experience).collect();
            let at = (levels.len() == 1).then(|| levels.first().map(|&x| usize::from(x))).flatten();
            if let Some(x) = styled::segmented("launch_selected_xp", &refs, at, r.width.min(360.0)) {
                acts.push(Act::Experience(mine.clone(), x as u8));
            }

            gui::same_line();
            gui::text_colored(theme::dim(), &format!("{} selected", mine.len()));
        }

        // A siege's extras: assault equipment for the attackers, wall artillery for the defenders (also shown elsewhere when the army
        // has them, so that they can be removed).
        let Some(kind) = ExtraKind::of(side) else {
            gui::end_child();
            return;
        };
        let here = siege;
        let (label, tip, list): (&str, &str, Vec<String>) = match kind {
            ExtraKind::Equipment => (
                "Equipment",
                "The assault equipment the army brings: rams, siege towers, ladders.",
                a.assault_equipment.iter().map(|q| format!("{} x{}", lists.equipment_name(&q.key), q.count)).collect(),
            ),
            ExtraKind::Artillery => {
                let mut counts: Vec<(String, usize)> = vec![];
                for u in &a.wall_artillery {
                    match counts.iter_mut().find(|(k, _)| *k == u.key) {
                        Some((_, n)) => *n += 1,
                        None => counts.push((u.key.clone(), 1)),
                    }
                }

                (
                    "Wall artillery",
                    "The artillery the army mounts on the walls.",
                    counts.into_iter().map(|(k, n)| format!("{} x{n}", lists.unit_name(&k))).collect(),
                )
            }
        };
        if here || !list.is_empty() {
            styled::row(label, tip);
            if styled::icon_button(icons::SQUARE_PEN, "extras", &format!("Choose the {}.", label.to_lowercase())) {
                acts.push(Act::OpenExtras(side, i));
            }

            gui::same_line();
            gui::push_text_wrap_pos(0.0);
            let colour = if here { theme::dim() } else { theme::error() };
            gui::text_colored(colour, &if list.is_empty() { "None".to_owned() } else { list.join(", ") });
            gui::pop_text_wrap_pos();
        }

        gui::end_child();
    }

    /// The Add units window (mockup 2): the units with counts, the experience they get.
    fn draw_add_units(&mut self, d: &mut LaunchDialog) {
        if std::mem::take(&mut d.add_open) {
            gui::open_popup(ADD_TITLE);
        }

        let Some(mut add) = d.adding.take() else { return };
        let ui = &mut self.launch.setup;
        let lists = ui.lists.clone();
        let Some(army) = add.side.armies(&d.config).get(add.army).cloned() else { return };
        let faction = lists.faction_name(&army.faction);
        let replacing = !add.replace.is_empty();
        let title = if replacing {
            let n = add.replace.len();
            format!("Replace {n} unit{} of {faction}{ADD_TITLE}", if n == 1 { "" } else { "s" })
        } else {
            format!("Add units to {faction}{ADD_TITLE}")
        };
        gui::set_next_window_size(gui::v2(820.0, 560.0), gui::COND_APPEARING);
        let mut open = true;
        if !gui::begin_popup_modal(&title, Some(&mut open), gui::WINDOW_NO_SAVED_SETTINGS) {
            return;
        }

        gui::set_next_item_width(260.0);
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }

        gui::input_text("##launch_add_filter", Some(&format!("{}  search: name or key", icons::SEARCH)), &mut add.filter, 128, 0);
        gui::same_line();
        let own = lists.units_of_faction.get(&army.faction);
        let labels = [format!("{faction} only"), "All factions".to_owned()];
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        if let Some(i) = styled::segmented("launch_add_own", &refs, Some(usize::from(!add.own_only)), chips_width(&refs)) {
            add.own_only = i == 0;
        }

        let words: Vec<String> = add.filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let ships = d.config.battle.map_or(Ships::None, BattleType::ships);
        let rows: Vec<&wce_game_lists::Item> = lists
            .units
            .iter()
            // Ships or land units, as the battle takes them (decision 17).
            .filter(|u| match ships {
                Ships::None => !lists.naval.contains(&u.key),
                Ships::Only => lists.naval.contains(&u.key),
                Ships::Both => true,
            })
            .filter(|u| !add.own_only || own.is_some_and(|o| o.contains(&u.key)))
            .filter(|u| matches(&format!("{} {}", u.name, u.key), &words))
            .collect();
        let footer_rows = if replacing { 1.0 } else { 2.0 };
        let list_h = -(gui::frame_height_with_spacing() * footer_rows + gui::item_spacing().y * 2.0);
        let flags = gui::TABLE_ROW_BG | gui::TABLE_SCROLL_Y | gui::TABLE_BORDERS_INNER_V;
        let mut picked: Option<String> = None;
        if gui::begin_table("##launch_add_units", 5, flags, gui::v2(0.0, list_h)) {
            gui::table_setup_scroll_freeze(0, 1);
            gui::table_setup_column("Unit", gui::COLUMN_WIDTH_STRETCH, 2.0);
            gui::table_setup_column("Key", gui::COLUMN_WIDTH_STRETCH, 2.0);
            gui::table_setup_column("Class", gui::COLUMN_WIDTH_STRETCH, 1.0);
            gui::table_setup_column("Pack", gui::COLUMN_WIDTH_STRETCH, 1.5);
            gui::table_setup_column(if replacing { "##use" } else { "Count" }, gui::COLUMN_WIDTH_FIXED, 110.0);
            gui::table_headers_row();
            gui::clipped(rows.len(), |k| {
                let u = rows[k];
                gui::table_next_row();
                gui::table_next_column();
                gui::align_text_to_frame_padding();
                gui::text(&u.name);
                gui::table_next_column();
                gui::text_colored(theme::dim(), &u.key);
                gui::table_next_column();
                gui::text_colored(theme::dim(), lists.caste.get(&u.key).map_or("", String::as_str));
                gui::table_next_column();
                gui::text_colored(theme::dim(), lists.pack_of.get(&u.key).map_or("", String::as_str));
                gui::table_next_column();
                gui::push_id_int(k as i32);
                if replacing {
                    if styled::wide_button(
                        &format!("{}  Use", icons::REPEAT),
                        0.0,
                        true,
                        "Replaces the units with this one (their experience kept).",
                    ) {
                        picked = Some(u.key.clone());
                    }

                    gui::pop_id();
                    return;
                }

                let n = add.counts.get(&u.key).copied().unwrap_or(0);
                if styled::icon_button_enabled(icons::MINUS, "less", n > 0, "One fewer.") {
                    if n <= 1 {
                        add.counts.remove(&u.key);
                    } else {
                        add.counts.insert(u.key.clone(), n - 1);
                    }
                }

                gui::same_line();
                gui::text(&format!("{n:>2}"));
                gui::same_line();
                if styled::icon_button(icons::PLUS, "more", "One more.") {
                    add.counts.insert(u.key.clone(), n + 1);
                }

                gui::pop_id();
            });
            gui::end_table();
        }

        if lists.units.is_empty() {
            gui::text_disabled("Reading the game's units...");
        } else if rows.is_empty() && add.own_only {
            gui::text_disabled("None of this faction's units matches: try All factions.");
        }

        let mut close = !open;
        if replacing {
            gui::separator();
            let w = gui::button_width("Cancel");
            gui::same_line_at(gui::window_width() - w - gui::style_frame_padding().x * 2.0);
            close |= gui::button("Cancel##launch_add") || gui::is_key_pressed(gui::KEY_ESCAPE, false) && !gui::is_any_item_active();
            if let Some(key) = picked {
                for &(s, a, u) in &add.replace {
                    if let Some(unit) = s.army_mut(&mut d.config, a).and_then(|a| a.units.get_mut(u)) {
                        unit.key = key.clone();
                    }
                }

                close = true;
            }

            if close {
                gui::close_current_popup();
            } else {
                d.adding = Some(add);
            }

            gui::end_popup();
            return;
        }

        let r = styled::row("Experience", "The experience of the units added.");
        let xps: Vec<String> = (0..=MAX_EXPERIENCE).map(|x| x.to_string()).collect();
        let refs: Vec<&str> = xps.iter().map(String::as_str).collect();
        if let Some(i) = styled::segmented("launch_add_xp", &refs, Some(usize::from(add.experience)), r.width.min(360.0)) {
            add.experience = i as u8;
        }

        let adding: u32 = add.counts.values().sum();
        let total = army.units.len() + adding as usize;
        gui::same_line();
        gui::text_colored(
            if total > d.config.unit_cap() { theme::warning() } else { theme::dim() },
            &format!("Army: {} + {adding} = {total} / {}", army.units.len(), d.config.unit_cap()),
        );
        gui::separator();
        let label = format!("{}  Add {adding} unit{}", icons::PLUS, if adding == 1 { "" } else { "s" });
        let w = gui::button_width("Cancel") + gui::button_width(&label) + gui::item_spacing().x * 2.0;
        gui::same_line_at(gui::window_width() - w - gui::style_frame_padding().x * 2.0);
        if gui::button("Cancel##launch_add") || gui::is_key_pressed(gui::KEY_ESCAPE, false) && !gui::is_any_item_active() {
            close = true;
        }

        gui::same_line();
        if styled::primary_button(&label, 0.0, adding > 0, "Adds the units at the end of the army.") {
            if let Some(a) = add.side.army_mut(&mut d.config, add.army) {
                for (key, n) in &add.counts {
                    for _ in 0..*n {
                        a.units.push(Unit { key: key.clone(), experience: add.experience });
                    }
                }
            }

            close = true;
        }

        if close {
            gui::close_current_popup();
        } else {
            d.adding = Some(add);
        }

        gui::end_popup();
    }

    /// The siege extras window (mockup 3): assault equipment with counts for an attacking army, wall artillery with counts and the
    /// experience of the ones added for a defending one. Edits the army as it goes.
    fn draw_extras(&mut self, d: &mut LaunchDialog) {
        if std::mem::take(&mut d.extras_open) {
            gui::open_popup(EXTRAS_TITLE);
        }

        let Some(mut x) = d.extras.take() else { return };
        let lists = self.launch.setup.lists.clone();
        let Some(army) = x.side.armies(&d.config).get(x.army).cloned() else { return };
        let faction = lists.faction_name(&army.faction);
        let Some(kind) = ExtraKind::of(x.side) else { return };
        let title = match kind {
            ExtraKind::Equipment => format!("Assault equipment: {faction}{EXTRAS_TITLE}"),
            ExtraKind::Artillery => format!("Wall artillery: {faction}{EXTRAS_TITLE}"),
        };
        gui::set_next_window_size(gui::v2(680.0, 460.0), gui::COND_APPEARING);
        let mut open = true;
        if !gui::begin_popup_modal(&title, Some(&mut open), gui::WINDOW_NO_SAVED_SETTINGS) {
            return;
        }

        // The rows: key, name, a note (the walls it works against), how many the army has.
        let rows: Vec<(String, String, String, usize)> = match kind {
            ExtraKind::Equipment => lists
                .equipment
                .iter()
                .map(|q| {
                    let n = army.assault_equipment.iter().find(|h| h.key == q.key).map_or(0, |h| h.count as usize);
                    (q.key.clone(), q.name.clone(), walls_of(q).to_owned(), n)
                })
                .collect(),
            ExtraKind::Artillery => {
                let labels = [format!("{faction} only"), "All factions".to_owned()];
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                if let Some(i) = styled::segmented("launch_extras_own", &refs, Some(usize::from(!x.own_only)), chips_width(&refs)) {
                    x.own_only = i == 0;
                }

                let own = lists.wall_artillery_of_faction.get(&army.faction);
                lists
                    .wall_artillery
                    .iter()
                    .filter(|u| !x.own_only || own.is_some_and(|o| o.contains(&u.key)))
                    .map(|u| {
                        let n = army.wall_artillery.iter().filter(|h| h.key == u.key).count();
                        (u.key.clone(), u.name.clone(), String::new(), n)
                    })
                    .collect()
            }
        };
        let footer = gui::frame_height_with_spacing() * if kind == ExtraKind::Artillery { 2.0 } else { 1.0 }
            + if kind == ExtraKind::Artillery { gui::text_line_height_with_spacing() } else { 0.0 }
            + gui::item_spacing().y * 2.0;
        let mut set: Option<(String, usize)> = None;
        // Wall artillery: one piece a bastion, the defenders' armies together (user, 2026-12-12).
        let mounted: usize = d.config.defenders.iter().map(|a| a.wall_artillery.len()).sum();
        let flags = gui::TABLE_ROW_BG | gui::TABLE_SCROLL_Y | gui::TABLE_BORDERS_INNER_V;
        let columns = if kind == ExtraKind::Equipment { 4 } else { 3 };
        if gui::begin_table("##launch_extras", columns, flags, gui::v2(0.0, -footer)) {
            gui::table_setup_scroll_freeze(0, 1);
            gui::table_setup_column("Name", gui::COLUMN_WIDTH_STRETCH, 2.0);
            gui::table_setup_column("Key", gui::COLUMN_WIDTH_STRETCH, 2.0);
            if kind == ExtraKind::Equipment {
                gui::table_setup_column("Walls", gui::COLUMN_WIDTH_STRETCH, 1.0);
            }

            gui::table_setup_column("Count", gui::COLUMN_WIDTH_FIXED, 110.0);
            gui::table_headers_row();
            for (k, (key, name, note, n)) in rows.iter().enumerate() {
                gui::table_next_row();
                gui::table_next_column();
                gui::align_text_to_frame_padding();
                gui::text(name);
                gui::table_next_column();
                gui::text_colored(theme::dim(), key);
                if kind == ExtraKind::Equipment {
                    gui::table_next_column();
                    gui::text_colored(theme::dim(), note);
                    if gui::is_item_hovered() && !note.is_empty() {
                        gui::set_tooltip(&format!("Works against {note} walls."));
                    }
                }

                gui::table_next_column();
                gui::push_id_int(k as i32);
                if styled::icon_button_enabled(icons::MINUS, "less", *n > 0, "One fewer.") {
                    set = Some((key.clone(), n - 1));
                }

                gui::same_line();
                gui::text(&format!("{n:>2}"));
                gui::same_line();
                let room = kind == ExtraKind::Equipment || mounted < d.bastions;
                let tip = if room { "One more." } else { "Every bastion has a piece: one each." };
                if styled::icon_button_enabled(icons::PLUS, "more", room, tip) {
                    set = Some((key.clone(), n + 1));
                }

                gui::pop_id();
            }

            gui::end_table();
        }

        if rows.is_empty() {
            gui::text_disabled(if lists.factions.is_empty() {
                "Reading the game's lists..."
            } else if kind == ExtraKind::Artillery && x.own_only {
                "This faction has no wall artillery of its own: try All factions."
            } else {
                "The loaded packs have none."
            });
        }

        if kind == ExtraKind::Artillery {
            let r = styled::row("Experience", "The experience of the artillery added.");
            let xps: Vec<String> = (0..=MAX_EXPERIENCE).map(|v| v.to_string()).collect();
            let refs: Vec<&str> = xps.iter().map(String::as_str).collect();
            if let Some(i) = styled::segmented("launch_extras_xp", &refs, Some(usize::from(x.experience)), r.width.min(360.0)) {
                x.experience = i as u8;
            }

            let over = mounted > d.bastions;
            gui::text_colored(
                if over { theme::error() } else { theme::dim() },
                &format!("On the walls: {mounted} / {} bastions", d.bastions),
            );
            if gui::is_item_hovered() {
                gui::set_tooltip("Each bastion of the walls the battle loads (its escalation's included) mounts one piece.");
            }
        }

        if let Some((key, n)) = set
            && let Some(a) = x.side.army_mut(&mut d.config, x.army)
        {
            match kind {
                ExtraKind::Equipment => set_equipment(a, &key, u32::try_from(n).unwrap_or(u32::MAX)),
                ExtraKind::Artillery => set_artillery(a, &key, n, x.experience),
            }
        }

        gui::separator();
        let done = format!("{}  Done", icons::CHECK);
        gui::same_line_at(gui::window_width() - gui::button_width(&done) - gui::style_frame_padding().x * 2.0);
        let close = !open || gui::button(&done) || gui::is_key_pressed(gui::KEY_ESCAPE, false) && !gui::is_any_item_active();
        if close {
            gui::close_current_popup();
        } else {
            d.extras = Some(x);
        }

        gui::end_popup();
    }

    /// The Save as preset / Load preset window of an army (mockup 4).
    fn draw_preset(&mut self, e: &mut Editor, d: &mut LaunchDialog) {
        if std::mem::take(&mut d.preset_open) {
            gui::open_popup(PRESET_TITLE);
        }

        let Some(mut w) = d.preset.take() else { return };
        let ui = &self.launch.setup;
        let lists = ui.lists.clone();
        let Some(army) = w.side.armies(&d.config).get(w.army).cloned() else { return };
        let faction = lists.faction_name(&army.faction);
        let title = if w.load {
            format!("Load army preset into {faction}{PRESET_TITLE}")
        } else {
            format!("Save {faction} as a preset{PRESET_TITLE}")
        };
        gui::set_next_window_size(if w.load { gui::v2(820.0, 460.0) } else { gui::v2(520.0, 0.0) }, gui::COND_APPEARING);
        let mut open = true;
        if !gui::begin_popup_modal(&title, Some(&mut open), gui::WINDOW_NO_SAVED_SETTINGS) {
            return;
        }

        let mut close = !open;
        let escape = gui::is_key_pressed(gui::KEY_ESCAPE, false) && !gui::is_any_item_active();
        if w.load {
            close |= self.draw_preset_list(e, d, &mut w, &faction, escape);
        } else {
            if gui::is_window_appearing() {
                gui::set_keyboard_focus_here(0);
            }

            let r = styled::row("Name", "The preset's name; its file is under the projects folder's armies folder.");
            gui::set_next_item_width(r.width);
            let enter = gui::input_text("##launch_preset_name", Some("a name"), &mut w.name, 128, gui::INPUT_ENTER_RETURNS_TRUE);
            let exists = !w.name.trim().is_empty() && presets::preset_path(&d.presets_dir, &w.name).exists();
            if exists {
                gui::text_colored(
                    theme::warning(),
                    &format!("{}  A preset of this name exists: saving replaces it.", icons::TRIANGLE_ALERT),
                );
            }

            gui::separator();
            let label = format!("{}  {}", icons::SAVE, if exists { "Replace" } else { "Save" });
            let bw = gui::button_width("Cancel") + gui::button_width(&label) + gui::item_spacing().x * 2.0;
            gui::same_line_at(gui::window_width() - bw - gui::style_frame_padding().x * 2.0);
            if gui::button("Cancel##launch_preset") || escape {
                close = true;
            }

            gui::same_line();
            let named = !w.name.trim().is_empty();
            let tip = "Saves the army (faction, units, experience, assault equipment, wall artillery), to load into any army later.";
            if (styled::primary_button(&label, 0.0, named, tip) || enter && named) && !close {
                match save_preset(&d.presets_dir, &w.name, &army, true) {
                    Ok(_) => e.status(&format!("army preset {} saved", w.name.trim()), false),
                    Err(m) => e.status(&format!("army preset: {m}"), true),
                }

                close = true;
            }
        }

        if close {
            gui::close_current_popup();
        } else {
            d.preset = Some(w);
        }

        gui::end_popup();
    }

    /// The Load preset list: search, this faction or all, a row each (a mark for keys the loaded packs lack), delete in two clicks.
    /// Whether the window closes.
    fn draw_preset_list(&self, e: &mut Editor, d: &mut LaunchDialog, w: &mut PresetWindow, faction: &str, escape: bool) -> bool {
        let ui = &self.launch.setup;
        let lists = ui.lists.clone();
        let army_faction = w.side.armies(&d.config).get(w.army).map(|a| a.faction.clone()).unwrap_or_default();
        gui::set_next_item_width(260.0);
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }

        gui::input_text("##launch_preset_filter", Some(&format!("{}  search: name or faction", icons::SEARCH)), &mut w.filter, 128, 0);
        gui::same_line();
        let labels = [format!("{faction} only"), "All factions".to_owned()];
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        if let Some(i) = styled::segmented("launch_preset_all", &refs, Some(usize::from(w.all)), chips_width(&refs)) {
            w.all = i == 1;
        }

        let words: Vec<String> = w.filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let missing = |a: &Army| -> Vec<String> {
            if !ui.loaded() {
                return vec![];
            }

            let mut m = vec![];
            if !a.faction.is_empty() && !ui.faction_keys.contains(&a.faction) {
                m.push(a.faction.clone());
            }

            for u in a.units.iter().chain(&a.wall_artillery).filter(|u| !u.key.is_empty() && !ui.unit_keys.contains(&u.key)) {
                if !m.contains(&u.key) {
                    m.push(u.key.clone());
                }
            }

            m
        };
        let rows: Vec<usize> = (0..w.found.len())
            .filter(|&k| match &w.found[k].1 {
                Ok(p) => {
                    (w.all || p.army.faction == army_faction)
                        && matches(&format!("{} {} {}", p.name, lists.faction_name(&p.army.faction), p.army.faction), &words)
                }
                Err(_) => w.all,
            })
            .collect();
        let mut load = None;
        let mut delete = None;
        let list_h = -(gui::frame_height_with_spacing() + gui::item_spacing().y * 2.0);
        let flags = gui::TABLE_ROW_BG | gui::TABLE_SCROLL_Y | gui::TABLE_BORDERS_INNER_V;
        if gui::begin_table("##launch_presets", 6, flags, gui::v2(0.0, list_h)) {
            gui::table_setup_scroll_freeze(0, 1);
            gui::table_setup_column("Name", gui::COLUMN_WIDTH_STRETCH, 2.0);
            gui::table_setup_column("Faction", gui::COLUMN_WIDTH_STRETCH, 1.5);
            gui::table_setup_column("Units", gui::COLUMN_WIDTH_FIXED, 60.0);
            gui::table_setup_column("Extras", gui::COLUMN_WIDTH_STRETCH, 1.5);
            gui::table_setup_column("Saved", gui::COLUMN_WIDTH_FIXED, 90.0);
            gui::table_setup_column("##delete", gui::COLUMN_WIDTH_FIXED, 60.0);
            gui::table_headers_row();
            for &k in &rows {
                let (path, preset) = &w.found[k];
                gui::push_id_int(k as i32);
                gui::table_next_row();
                gui::table_next_column();
                gui::align_text_to_frame_padding();
                match preset {
                    Ok(p) => {
                        let gone = missing(&p.army);
                        let label = if gone.is_empty() { p.name.clone() } else { format!("{}  {}", icons::TRIANGLE_ALERT, p.name) };
                        let chosen = w.chosen.as_ref() == Some(path);
                        if gui::selectable(&label, chosen, gui::SELECTABLE_SPAN_ALL_COLUMNS | gui::SELECTABLE_ALLOW_DOUBLE_CLICK) {
                            w.chosen = Some(path.clone());
                            if gui::is_mouse_double_clicked(0) {
                                load = Some(k);
                            }
                        }

                        if !gone.is_empty() && gui::is_item_hovered() {
                            gui::set_tooltip(&format!(
                                "Not in the loaded packs: {}. Load the mods it was made with, or the checks will show these in red.",
                                gone.join(", ")
                            ));
                        }

                        gui::table_next_column();
                        gui::text(&lists.faction_name(&p.army.faction));
                        gui::table_next_column();
                        gui::text(&p.army.units.len().to_string());
                        gui::table_next_column();
                        gui::text_colored(theme::dim(), &extras_summary(&p.army));
                        gui::table_next_column();
                        gui::text_colored(theme::dim(), &p.saved);
                    }
                    Err(m) => {
                        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        gui::text_colored(theme::error(), &format!("{}  {name}", icons::CIRCLE_X));
                        if gui::is_item_hovered() {
                            gui::set_tooltip(&format!("Can't be read: {m}"));
                        }

                        for _ in 0..4 {
                            gui::table_next_column();
                        }
                    }
                }

                gui::table_next_column();
                if w.armed.as_ref() == Some(path) {
                    gui::push_style_color(gui::COL_BUTTON, theme::error().into());
                    if gui::small_button("Delete") {
                        delete = Some(k);
                    }

                    gui::pop_style_color(1);
                    if gui::is_item_hovered() {
                        gui::set_tooltip("Deletes the preset's file.");
                    }
                } else if styled::icon_button(icons::TRASH_2, "delete", "Delete this preset (click Delete to confirm).") {
                    w.armed = Some(path.clone());
                }

                gui::pop_id();
            }

            gui::end_table();
        }

        if rows.is_empty() {
            gui::text_disabled(if w.found.is_empty() {
                "No army presets yet: Save as preset... in an army's menu makes one."
            } else if w.all {
                "No preset matches the search."
            } else {
                "No preset of this faction: try All factions."
            });
        }

        if let Some(k) = delete {
            let path = w.found[k].0.clone();
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    e.status(&format!("army preset {} deleted", path.display()), false);
                    drop(w.found.remove(k));
                }
                Err(m) => e.status(&format!("army preset: {}: {m}", path.display()), true),
            }

            w.armed = None;
            w.chosen = None;
        }

        gui::separator();
        let label = format!("{}  Load into {faction}", icons::FOLDER_OPEN);
        let bw = gui::button_width("Cancel") + gui::button_width(&label) + gui::item_spacing().x * 2.0;
        gui::same_line_at(gui::window_width() - bw - gui::style_frame_padding().x * 2.0);
        let mut close = gui::button("Cancel##launch_preset") || escape;
        gui::same_line();
        let chosen = w.chosen.as_ref().and_then(|c| w.found.iter().position(|(p, x)| p == c && x.is_ok()));
        if styled::primary_button(&label, 0.0, chosen.is_some(), "Replaces this army with the preset's.") {
            load = chosen;
        }

        if let Some(k) = load
            && let Some((_, Ok(p))) = w.found.get(k)
        {
            match load_preset(&mut d.config, w.side, w.army, p) {
                Ok(m) => e.status(&m, false),
                Err(m) => e.status(&format!("army preset: {m}"), true),
            }

            d.selected.clear();
            close = true;
        }

        close
    }

    /// The `launch_dialog` command: opens, edits, shows, checks, launches or closes the dialog, as its clicks do.
    pub(crate) fn launch_dialog_command(&mut self, e: &mut Editor, a: &[String]) -> Result<String, String> {
        let arg = |i: usize| a.get(i).map(String::as_str).unwrap_or_default();
        let num = |i: usize| arg(i).parse::<usize>().map_err(|_| format!("{}: a number", arg(i)));
        let variation = a.iter().position(|x| x == "--variation").and_then(|i| a.get(i + 1)).cloned();
        if arg(0) == "open" {
            self.open_launch_dialog(e, variation.as_deref())?;
            return Ok("Launch in game's dialog is open".to_owned());
        }

        if arg(0) == "quick" {
            let dry = a.iter().any(|x| x == "--dry-run");
            return self.launch_quick(e, variation.as_deref(), dry, false);
        }

        if arg(0) == "summary" {
            return Ok(self.quick_summary(e, variation.as_deref()).unwrap_or_else(|| "no last launch".to_owned()));
        }

        self.launch.setup.poll_lists(e, true);
        if self.launch.setup.dialog.is_none() {
            return Err("the Launch in game dialog is not open (launch_dialog open)".to_owned());
        }

        if let Some(mut d) = self.launch.setup.dialog.take() {
            self.update_launch_place(e, &mut d);
            self.launch.setup.dialog = Some(d);
        }

        let ui = &mut self.launch.setup;
        let Some(mut d) = ui.dialog.take() else { return Err("the Launch in game dialog is not open".to_owned()) };
        settle_escalation(&mut d);
        let r = (|| -> Result<String, String> {
            let c = &mut d.config;
            match arg(0) {
                "show" => c.to_toml(),
                "problems" => {
                    let p = ui.problems(&d, &e.game().launch, e.settings().non_vanilla_features());
                    Ok(if p.is_empty() {
                        "no problems".to_owned()
                    } else {
                        p.iter()
                            .map(|p| format!("{}: {}", if p.error { "error" } else { "warning" }, p.text))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                }
                "map_type" => {
                    let m = MapType::of_key(arg(1)).ok_or_else(|| format!("map_type {}: land, siege or naval", arg(1)))?;
                    d.map_type = Some(m);
                    if c.battle.is_some_and(|b| b.map_type() != m) {
                        c.battle = None;
                    }

                    Ok(format!("map type {}", m.key()))
                }
                "type" => {
                    let types = || {
                        let m = d.map_type.map_or_else(|| BattleType::ALL.to_vec(), |m| m.battle_types().collect());
                        m.iter().map(|t| t.xml_type()).collect::<Vec<_>>().join(", ")
                    };
                    let t = BattleType::of_xml_type(arg(1)).ok_or_else(|| format!("type {}: {}", arg(1), types()))?;
                    if d.map_type.is_some_and(|m| m != t.map_type()) {
                        return Err(format!("type {}: a {} map takes {}", arg(1), d.map_type.map_or("", MapType::key), types()));
                    }

                    d.map_type = Some(t.map_type());
                    c.battle = Some(t);
                    Ok(format!("type {} ({} map)", t.xml_type(), t.map_type().key()))
                }
                "map" => {
                    d.map = match arg(1) {
                        "tile" => LaunchMap::Tile,
                        "context" => LaunchMap::MapContext,
                        m => return Err(format!("map {m}: tile or context")),
                    };
                    Ok(format!("map {}", arg(1)))
                }
                "escalation" => {
                    let key = format!("escalation{}", arg(1).trim_start_matches("escalation"));
                    if !d.escalations.contains(&key) {
                        return Err(format!("escalation {}: the tile has {}", arg(1), d.escalations.join(", ")));
                    }

                    c.tile_upgrades = vec![key.clone()];
                    Ok(key)
                }
                "defences" => {
                    let pct = |i: usize| {
                        arg(i).parse::<f32>().map(|v| (v / 100.0).clamp(0.0, 1.0)).map_err(|_| "defences <walls %> <buildings %> [oil]")
                    };
                    c.defences.wall_health = pct(1)?;
                    c.defences.building_health = pct(2)?;
                    c.defences.boiling_oil = arg(3) == "oil";
                    Ok("defences set".to_owned())
                }
                "duration" => {
                    c.duration = u32::try_from(num(1)?).map_err(|e| e.to_string())? * 60;
                    Ok(format!("duration {} min", c.duration / 60))
                }
                "big_armies" => {
                    c.big_armies = arg(1) == "on";
                    Ok(format!("big armies {}: {} units an army", if c.big_armies { "on" } else { "off" }, c.unit_cap()))
                }
                "player" => {
                    c.player = match arg(1) {
                        "attackers" => Player::Attackers,
                        "defenders" => Player::Defenders,
                        _ => return Err("player attackers|defenders".to_owned()),
                    };
                    Ok(format!("you play the {}", arg(1)))
                }
                "skip_deployment" => {
                    c.skip_deployment = arg(1) == "on";
                    Ok(format!("skip deployment {}", if c.skip_deployment { "on" } else { "off" }))
                }
                "weather" => {
                    let v = if arg(2) == "editor" { String::new() } else { arg(2).to_owned() };
                    let w = &mut c.weather;
                    match arg(1) {
                        "environment" => w.environment = v,
                        "time" => w.time_of_day = v,
                        "precipitation" => w.precipitation = v,
                        "season" => w.season = v,
                        "wind" => {
                            w.sea_surface = if v.is_empty() {
                                v
                            } else {
                                d.winds.iter().find(|(k, _)| *k == v).map(|(_, s)| s.clone()).ok_or(format!("no wind {v}"))?
                            }
                        }
                        x => return Err(format!("weather {x}: environment, time, precipitation, season or wind")),
                    }

                    Ok(format!("weather {} {}", arg(1), arg(2)))
                }
                "side" => {
                    match arg(1) {
                        "add" => {
                            if 2 + c.others.len() >= MAX_SIDES {
                                return Err(format!("a battle has at most {MAX_SIDES} sides"));
                            }

                            let army = ui.new_army(c, Side::Other(c.others.len()), a.get(2).map(String::as_str));
                            c.others.push(OtherSide { armies: vec![army] });
                        }
                        "remove" => {
                            let Ok(Side::Other(i)) = Side::parse(arg(2)) else { return Err("side remove side3..".to_owned()) };
                            if i >= d.config.others.len() {
                                return Err(format!("no {}", arg(2)));
                            }

                            ui.act(&mut d, Act::RemoveSide(i));
                        }
                        x => return Err(format!("side {x}: add [faction] or remove <side3..>")),
                    }

                    Ok(format!("{} sides", 2 + d.config.others.len()))
                }
                "army" => {
                    let side = Side::parse(arg(2))?;
                    let act = match arg(1) {
                        "add" => {
                            if side.armies(c).len() >= MAX_ARMIES {
                                return Err(format!("{} has {MAX_ARMIES} armies already", side.label()));
                            }

                            let army = ui.new_army(c, side, a.get(3).map(String::as_str));
                            side.armies_mut(c).ok_or_else(|| format!("no {}", arg(2)))?.push(army);
                            return Ok(format!("{} armies", side.armies(c).len()));
                        }
                        "remove" => Act::RemoveArmy(side, num(3)?),
                        "clear" => Act::ClearArmy(side, num(3)?),
                        "faction" => Act::Faction(side, num(3)?, arg(4).to_owned()),
                        "experience" => Act::ArmyExperience(side, num(3)?, num(4)? as u8),
                        x => return Err(format!("army {x}: add, remove, clear, faction or experience")),
                    };
                    ui.act(&mut d, act);
                    Ok(format!("{} armies", side.armies(&d.config).len()))
                }
                "unit" => {
                    let (side, army) = (Side::parse(arg(2))?, num(3)?);
                    let Some(units) = side.armies(c).get(army).map(|a| a.units.len()) else { return Err(format!("no army {army}")) };
                    let act = match arg(1) {
                        "add" => {
                            let xp = a.get(5).and_then(|x| x.parse::<u8>().ok()).unwrap_or(0).min(MAX_EXPERIENCE);
                            let n = a.get(6).and_then(|x| x.parse::<usize>().ok()).unwrap_or(1);
                            let key = arg(4);
                            if key.is_empty() {
                                return Err("unit add <side> <army> <key> [experience] [count]".to_owned());
                            }

                            if let Some(a) = side.army_mut(c, army) {
                                a.units.extend(std::iter::repeat_n(Unit { key: key.to_owned(), experience: xp }, n));
                            }

                            return Ok(format!("{} units", units + n));
                        }
                        "replace" => {
                            let (i, key) = (num(4)?, arg(5));
                            let unit = side.army_mut(c, army).and_then(|a| a.units.get_mut(i)).ok_or(format!("no unit {i}"))?;
                            if key.is_empty() {
                                return Err("unit replace <side> <army> <i> <key>".to_owned());
                            }

                            unit.key = key.to_owned();
                            return Ok(format!("unit {i}: {key}"));
                        }
                        "select" => {
                            let pick = match arg(5) {
                                "toggle" => Pick::Toggle,
                                "range" => Pick::Range,
                                _ => Pick::One,
                            };
                            ui.act(&mut d, Act::Select((side, army, num(4)?), pick));
                            return Ok(format!("{} selected", d.selected.len()));
                        }
                        "remove" => Act::Remove(vec![(side, army, num(4)?)]),
                        "duplicate" => Act::Duplicate(vec![(side, army, num(4)?)]),
                        "experience" => Act::Experience(vec![(side, army, num(4)?)], num(5)? as u8),
                        x => return Err(format!("unit {x}: add, replace, select, remove, duplicate or experience")),
                    };
                    ui.act(&mut d, act);
                    Ok(format!("{} units", side.armies(&d.config).get(army).map_or(0, |a| a.units.len())))
                }
                "equipment" | "artillery" => {
                    let side = if arg(0) == "equipment" { Side::Attackers } else { Side::Defenders };
                    let (army, key, n) = (num(1)?, arg(2), num(3)?);
                    if key.is_empty() {
                        return Err(format!("{} <army> <key> <count>{}", arg(0), if arg(0) == "artillery" { " [experience]" } else { "" }));
                    }

                    let xp = a.get(4).and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
                    let Some(army) = side.army_mut(c, army) else { return Err(format!("no army {army}")) };
                    if side == Side::Attackers {
                        set_equipment(army, key, u32::try_from(n).unwrap_or(u32::MAX));
                    } else {
                        set_artillery(army, key, n, xp);
                    }

                    Ok(format!("{key} x{n}"))
                }
                "extras_window" => {
                    let (side, army) = (Side::parse(arg(1))?, num(2)?);
                    if side.armies(c).get(army).is_none() {
                        return Err(format!("no army {army}"));
                    }

                    ui.act(&mut d, Act::OpenExtras(side, army));
                    Ok("the siege extras window is open".to_owned())
                }
                "replace_window" => {
                    let side = Side::parse(arg(1))?;
                    let army = num(2)?;
                    let ids: Vec<CardId> = a[3..].iter().filter_map(|x| x.parse().ok()).map(|u| (side, army, u)).collect();
                    if ids.is_empty() || ids.iter().any(|&(s, a, u)| s.armies(c).get(a).is_none_or(|a| u >= a.units.len())) {
                        return Err("replace_window <side> <army> <unit>...".to_owned());
                    }

                    ui.act(&mut d, Act::OpenReplace(ids));
                    Ok("the Replace units window is open".to_owned())
                }
                "add_window" => {
                    let (side, army) = (Side::parse(arg(1))?, num(2)?);
                    if side.armies(c).get(army).is_none() {
                        return Err(format!("no army {army}"));
                    }

                    ui.act(&mut d, Act::OpenAdd(side, army));
                    Ok("the Add units window is open".to_owned())
                }
                "preset" => {
                    let rest = |from: usize| a.iter().skip(from).filter(|x| !x.starts_with("--")).cloned().collect::<Vec<_>>().join(" ");
                    let find = |name: &str| {
                        presets::list(&d.presets_dir)
                            .into_iter()
                            .find(|(p, x)| {
                                x.as_ref().is_ok_and(|x| x.name.eq_ignore_ascii_case(name.trim()))
                                    || *p == presets::preset_path(&d.presets_dir, name)
                            })
                            .ok_or_else(|| format!("no army preset {name}"))
                    };
                    match arg(1) {
                        "list" => {
                            let found = presets::list(&d.presets_dir);
                            if found.is_empty() {
                                return Ok("no army presets".to_owned());
                            }

                            Ok(found
                                .iter()
                                .map(|(p, x)| match x {
                                    Ok(x) => format!("{}: {}, {} units, {}", x.name, x.army.faction, x.army.units.len(), x.saved),
                                    Err(m) => format!("{}: {m}", p.display()),
                                })
                                .collect::<Vec<_>>()
                                .join("\n"))
                        }
                        "save" => {
                            let (side, army) = (Side::parse(arg(2))?, num(3)?);
                            let army = side.armies(c).get(army).ok_or_else(|| format!("no army {army}"))?;
                            let path = save_preset(&d.presets_dir, &rest(4), army, a.iter().any(|x| x == "--replace"))?;
                            Ok(format!("saved {}", path.display()))
                        }
                        "load" => {
                            let (side, army) = (Side::parse(arg(2))?, num(3)?);
                            let (_, preset) = find(&rest(4))?;
                            let msg = load_preset(c, side, army, &preset?)?;
                            d.selected.clear();
                            Ok(msg)
                        }
                        "delete" => {
                            let (path, _) = find(&rest(2))?;
                            std::fs::remove_file(&path).map_err(|m| format!("{}: {m}", path.display()))?;
                            Ok(format!("deleted {}", path.display()))
                        }
                        "window" => {
                            let (side, army) = (Side::parse(arg(3))?, num(4)?);
                            if side.armies(c).get(army).is_none() {
                                return Err(format!("no army {army}"));
                            }

                            ui.act(&mut d, Act::OpenPreset(side, army, arg(2) == "load"));
                            Ok("the preset window is open".to_owned())
                        }
                        x => Err(format!(
                            "preset {x}: list | save <side> <army> <name> [--replace] | load <side> <army> <name> | delete <name> | window save|load <side> <army>"
                        )),
                    }
                }
                "reset" => {
                    *c = crate::launch_prompt::launch_preset(e);
                    Ok("the preset".to_owned())
                }
                x => Err(format!(
                    "launch_dialog {x}: open|quick|summary|show|problems|map_type|type|map|escalation|defences|duration|skip_deployment|big_armies|weather|army|unit|equipment|artillery|add_window|replace_window|extras_window|preset|reset|launch|close"
                )),
            }
        })();

        match arg(0) {
            "close" => Ok("closed".to_owned()),
            "launch" => {
                ui.dialog = Some(d);
                let dry = a.iter().any(|x| x == "--dry-run");
                self.launch_from_dialog(e, dry, false)
            }
            _ => {
                ui.dialog = Some(d);
                r
            }
        }
    }
}
