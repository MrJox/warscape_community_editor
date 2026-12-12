//! A launch's battle setup (docs/plans/launch_in_game_rework.md, "The configuration"): the battle's type, the walls, the defences, the
//! weather's overrides and both sides' armies, kept per tile variation (`<projects>/launch/<game>/<location>/<variation>.toml`) so that
//! Launch in game (Quick) launches the last one again. Game-independent: the game's keys are strings, checked against the packs by the
//! caller. What the battle XML makes of it: [`crate::launch::battle_xml`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::LaunchArmy;

/// The file's version (written; a newer one is refused, not misread).
pub const VERSION: u32 = 1;

/// The most armies a side has (decision 1: two sides, each one to four armies; gate G1).
pub const MAX_ARMIES: usize = 4;

/// The most sides a battle has: the defenders, the attackers and up to six more ([`LaunchConfig::others`]; user, 2026-12-12: gate G7b
/// played four, each in a deployment zone of its own).
pub const MAX_SIDES: usize = 8;

/// The highest unit experience (gate G9).
pub const MAX_EXPERIENCE: u8 = 9;

/// The units an army takes in Attila's custom battles, and with *Big armies*, which allows at most [`BIG_MAX_FACTIONS`] factions in
/// the battle (user, 2026-12-11).
pub const UNIT_CAP: usize = 20;
pub const BIG_UNIT_CAP: usize = 40;
pub const BIG_MAX_FACTIONS: usize = 4;

/// A custom battle map's type (`map_info.xml`; To mod pack's *Type*, kept for the tile and shared with the launch: decision 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapType {
    Land,
    Siege,
    Naval,
}

impl MapType {
    pub const ALL: [Self; 3] = [Self::Land, Self::Siege, Self::Naval];

    pub fn label(self) -> &'static str {
        match self {
            Self::Land => "Land",
            Self::Siege => "Siege",
            Self::Naval => "Naval",
        }
    }

    /// `map_info.xml`'s `type`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Land => "land",
            Self::Siege => "siege",
            Self::Naval => "naval",
        }
    }

    pub fn of_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == key)
    }

    /// The battle types fought on a map of this type (decision 16).
    pub fn battle_types(self) -> impl Iterator<Item = BattleType> {
        BattleType::ALL.into_iter().filter(move |t| t.map_type() == self)
    }
}

/// Which units an army of a battle type takes (decision 17): ships, land units, or both (a hybrid battle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ships {
    None,
    Only,
    Both,
}

/// The battle's type: the battle XML's `<type>`, every one the engine knows (`empire.retail.dll`'s list beside `land_normal`, and
/// `naval_normal`), always the user's choice (decision 11: never guessed from the tile). Only `land_normal` and `settlement_standard` have
/// passed an in-game gate; the user chose to offer them all (decision 16). Older configurations' `land`, `siege` and `coastal` (a land
/// battle at a coast's placement) read as `land_normal`, `settlement_standard` and `land_normal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BattleType {
    #[serde(alias = "land", alias = "coastal")]
    LandNormal,
    LandAmbush,
    LandBridge,
    FortSally,
    FortRelief,
    BattleArena,
    CoastalBattle,
    #[serde(alias = "siege")]
    SettlementStandard,
    SettlementSally,
    SettlementRelief,
    SettlementUnfortified,
    TownNormal,
    PortAssault,
    NavalNormal,
    NavalBlockade,
    NavalBreakout,
}

impl BattleType {
    pub const ALL: [Self; 16] = [
        Self::LandNormal,
        Self::LandAmbush,
        Self::LandBridge,
        Self::FortSally,
        Self::FortRelief,
        Self::BattleArena,
        Self::CoastalBattle,
        Self::SettlementStandard,
        Self::SettlementSally,
        Self::SettlementRelief,
        Self::SettlementUnfortified,
        Self::TownNormal,
        Self::PortAssault,
        Self::NavalNormal,
        Self::NavalBlockade,
        Self::NavalBreakout,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LandNormal => "Land battle",
            Self::LandAmbush => "Ambush",
            Self::LandBridge => "Bridge battle",
            Self::FortSally => "Fort sally",
            Self::FortRelief => "Fort relief",
            Self::BattleArena => "Battle arena",
            Self::CoastalBattle => "Coastal battle",
            Self::SettlementStandard => "Settlement siege",
            Self::SettlementSally => "Settlement sally",
            Self::SettlementRelief => "Settlement relief",
            Self::SettlementUnfortified => "Unfortified settlement",
            Self::TownNormal => "Town battle",
            Self::PortAssault => "Port assault",
            Self::NavalNormal => "Naval battle",
            Self::NavalBlockade => "Naval blockade",
            Self::NavalBreakout => "Naval breakout",
        }
    }

    /// The battle XML's `<type>`.
    pub fn xml_type(self) -> &'static str {
        match self {
            Self::LandNormal => "land_normal",
            Self::LandAmbush => "land_ambush",
            Self::LandBridge => "land_bridge",
            Self::FortSally => "fort_sally",
            Self::FortRelief => "fort_relief",
            Self::BattleArena => "battle_arena",
            Self::CoastalBattle => "coastal_battle",
            Self::SettlementStandard => "settlement_standard",
            Self::SettlementSally => "settlement_sally",
            Self::SettlementRelief => "settlement_relief",
            Self::SettlementUnfortified => "settlement_unfortified",
            Self::TownNormal => "town_normal",
            Self::PortAssault => "port_assault",
            Self::NavalNormal => "naval_normal",
            Self::NavalBlockade => "naval_blockade",
            Self::NavalBreakout => "naval_breakout",
        }
    }

    pub fn of_xml_type(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.xml_type() == key)
    }

    /// The map type it is fought on (decision 16): the settlement types on a `siege` map, the naval ones on a `naval` map, the rest on a
    /// `land` map (a coastal battle too: a land map on a coast, gate G8).
    pub fn map_type(self) -> MapType {
        match self {
            Self::SettlementStandard
            | Self::SettlementSally
            | Self::SettlementRelief
            | Self::SettlementUnfortified
            | Self::TownNormal
            | Self::PortAssault => MapType::Siege,
            Self::NavalNormal | Self::NavalBlockade | Self::NavalBreakout => MapType::Naval,
            _ => MapType::Land,
        }
    }

    /// A settlement battle: the attackers to capture it, the tile's escalation loaded (gate G3x).
    pub fn settlement(self) -> bool {
        self.map_type() == MapType::Siege
    }

    /// A battle at walls: assault equipment for the attackers, wall artillery for the defenders (gates G5e, G6).
    pub fn walled(self) -> bool {
        matches!(self, Self::SettlementStandard | Self::SettlementSally | Self::SettlementRelief)
    }

    /// The units its armies take (decision 17, user 2026-12-12): the naval types ships only, the coastal battle and the port assault
    /// both, the rest land units only.
    pub fn ships(self) -> Ships {
        match self {
            Self::NavalNormal | Self::NavalBlockade | Self::NavalBreakout => Ships::Only,
            Self::CoastalBattle | Self::PortAssault => Ships::Both,
            _ => Ships::None,
        }
    }

    /// It needs the sea: fought at the tile's campaign placement, where the sea surface has its level (gate G8: a tile alone has none).
    pub fn needs_placement(self) -> bool {
        self == Self::CoastalBattle
    }
}

/// The side the player commands: alliance 0 of the battle XML (gates G0 to G9 had the defenders there; G11 the attackers).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Player {
    #[default]
    Defenders,
    Attackers,
}

/// A unit: its key (`main_units_tables`) and experience (0 to [`MAX_EXPERIENCE`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unit {
    pub key: String,
    pub experience: u8,
}

impl Unit {
    pub fn new(key: &str) -> Self {
        Self { key: key.to_owned(), experience: 0 }
    }
}

/// Assault equipment: its key (`battlefield_siege_vehicles_custom_battles`, e.g. `battering_ram_heavy`) and how many.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Equipment {
    pub key: String,
    pub count: u32,
}

/// An army: one faction, its units, and a siege's extras (assault equipment for an attacker, wall artillery for a defender).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Army {
    pub faction: String,
    pub units: Vec<Unit>,
    pub assault_equipment: Vec<Equipment>,
    pub wall_artillery: Vec<Unit>,
}

/// A side beyond the defenders and the attackers (the game's non-vanilla features, gate G7b): alliance 2 and on, its armies deployed in
/// the tile's zone of that `alliance_id`, a plain side (no siege extras, no settlement to capture), fighting every other.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OtherSide {
    pub armies: Vec<Army>,
}

/// A siege's defences: health 0 to 1 (1 intact; gate G5e: below it the walls have holes and the AI attacker ignores its equipment), the
/// breaches, boiling oil.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Defences {
    pub wall_health: f32,
    pub building_health: f32,
    pub breaches: u32,
    pub boiling_oil: bool,
}

impl Default for Defences {
    fn default() -> Self {
        Self { wall_health: 1.0, building_health: 1.0, breaches: 0, boiling_oil: false }
    }
}

/// The weather's overrides; an empty value is the editor's (the tile's weather and its list's filters, the sea's wind).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherChoice {
    /// An `.environment` of the packs.
    pub environment: String,

    /// `day`, `night`.
    pub time_of_day: String,

    /// `dry`, `rain`, `snow`.
    pub precipitation: String,

    /// `Spring` .. `Winter`.
    pub season: String,

    /// A key of `sea_surfaces_tables` (`wind_level_2`).
    pub sea_surface: String,
}

/// A launch's battle setup.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchConfig {
    pub version: u32,

    /// None: not chosen yet; the launch refuses it (decision 11).
    pub battle: Option<BattleType>,

    /// The walls: the `tile_upgrade` keys written as they are (`level1`, `escalation1`: tile_upgrades.xml groups at a placement, the
    /// tile's `bmd_data_escalation<n>` alone; gates G4b, G3x). Empty: none chosen; a siege of a tile alone then takes its first escalation.
    pub tile_upgrades: Vec<String>,
    pub defences: Defences,

    /// The battle's subculture (the settlement's look); empty: the game's ([`wce_vfs::LaunchFacts`]).
    pub subculture: String,

    /// Seconds.
    pub duration: u32,
    pub skip_deployment: bool,

    /// Armies of up to [`BIG_UNIT_CAP`] units, at most [`BIG_MAX_FACTIONS`] factions in the battle.
    pub big_armies: bool,

    /// The side the player commands.
    pub player: Player,
    pub weather: WeatherChoice,

    /// Alliance 0, the player's, and alliance 1. Each 1 to [`MAX_ARMIES`] armies.
    pub defenders: Vec<Army>,
    pub attackers: Vec<Army>,

    /// More sides, alliances 2 to [`MAX_SIDES`] - 1 in order (the non-vanilla features only; each needs its zone: [`Self::sides_problems`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<OtherSide>,
}

impl Default for LaunchConfig {
    fn default() -> Self {
        Self {
            version: VERSION,
            battle: None,
            tile_upgrades: vec![],
            defences: Defences::default(),
            subculture: String::new(),
            duration: 3600,
            skip_deployment: false,
            big_armies: false,
            player: Player::Defenders,
            weather: WeatherChoice::default(),
            defenders: vec![],
            attackers: vec![],
            others: vec![],
        }
    }
}

/// A problem a configuration has; an error stops the launch, a warning does not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub error: bool,
    pub text: String,
}

impl LaunchConfig {
    /// Today's preset: an army of one unit a side (the settings' keys, every one given: [`LaunchArmy::resolved`]), no type chosen.
    pub fn preset(army: &LaunchArmy) -> Self {
        let one = |faction: &str, unit: &str| Army { faction: faction.to_owned(), units: vec![Unit::new(unit)], ..Army::default() };
        Self {
            tile_upgrades: army.tile_upgrades.split_whitespace().map(str::to_owned).collect(),
            subculture: army.subculture.clone(),
            defenders: vec![one(&army.defender_faction, &army.defender_unit)],
            attackers: vec![one(&army.attacker_faction, &army.attacker_unit)],
            ..Self::default()
        }
    }

    /// Each army led by its faction's general (decision 9; `general_of`: the game's lists, `wce_game_lists::GameLists::general_of`): put
    /// first, as the gates' armies have it (G0, G9), unless the army has it already.
    pub fn with_generals(mut self, general_of: impl Fn(&str) -> Option<String>) -> Self {
        for a in self.defenders.iter_mut().chain(self.attackers.iter_mut()) {
            if let Some(g) = general_of(&a.faction)
                && !a.units.iter().any(|u| u.key == g)
            {
                a.units.insert(0, Unit::new(&g));
            }
        }

        self
    }

    /// The map type kept by To mod pack, which both tools share (decision 12): a configuration's own type stays when it is fought on
    /// that map type; another, or any when the tile has none, is unset, to be chosen again (decision 11: never guessed).
    pub fn take_map_type(&mut self, map_type: Option<&str>) {
        let kept = map_type.and_then(MapType::of_key);
        if self.battle.is_some_and(|b| Some(b.map_type()) != kept) {
            self.battle = None;
        }
    }

    /// What stops a launch or deserves a word: the type, the armies, a siege's extras where they don't belong. Keys are the caller's to
    /// check against the packs.
    pub fn problems(&self, facts: &wce_vfs::LaunchFacts) -> Vec<Problem> {
        let mut p = vec![];
        let mut error = |text: String| p.push(Problem { error: true, text });
        if self.version > VERSION {
            error(format!("a configuration of version {} (this editor reads {VERSION})", self.version));
        }

        if self.battle.is_none() {
            error("choose the battle's type".to_owned());
        }

        let siege = self.battle.is_some_and(BattleType::walled);
        if 2 + self.others.len() > MAX_SIDES {
            error(format!("{} sides: a battle has at most {MAX_SIDES}", 2 + self.others.len()));
        }

        let others: Vec<String> = (0..self.others.len()).map(|i| format!("side {}", i + 3)).collect();
        let sides = [("the defenders", &self.defenders), ("the attackers", &self.attackers)]
            .into_iter()
            .chain(others.iter().map(String::as_str).zip(self.others.iter().map(|o| &o.armies)));
        for (side, armies) in sides {
            if armies.is_empty() || armies.len() > MAX_ARMIES {
                error(format!("{side}: {} armies (1 to {MAX_ARMIES})", armies.len()));
            }

            for (i, a) in armies.iter().enumerate() {
                let name = if a.faction.is_empty() { format!("{side}, army {}", i + 1) } else { a.faction.clone() };
                if a.faction.trim().is_empty() {
                    error(format!("{name} has no faction"));
                }

                if a.units.is_empty() {
                    error(format!("{name} has no units"));
                }

                if a.units.len() > self.unit_cap() {
                    let big = if self.big_armies { " with big armies" } else { "" };
                    error(format!("{name} has {} units: an army takes {}{big}", a.units.len(), self.unit_cap()));
                }

                if a.units.iter().chain(&a.wall_artillery).any(|u| u.key.trim().is_empty()) {
                    error(format!("{name} has a unit without a key"));
                }

                if let Some(u) = a.units.iter().chain(&a.wall_artillery).find(|u| u.experience > MAX_EXPERIENCE) {
                    error(format!("{name}: {} at experience {} (0 to {MAX_EXPERIENCE})", u.key, u.experience));
                }

                if !a.assault_equipment.is_empty() && !(siege && side == "the attackers") {
                    error(format!("{name} has assault equipment: only the attackers of a battle at walls have it"));
                }

                if !a.wall_artillery.is_empty() && !(siege && side == "the defenders") {
                    error(format!("{name} has wall artillery: only the defenders of a battle at walls have it"));
                }

                if (!a.assault_equipment.is_empty() || !a.wall_artillery.is_empty()) && !facts.siege_extras {
                    error(format!("{name}: assault equipment and wall artillery are untested in this game"));
                }

                if a.assault_equipment.iter().any(|q| q.key.trim().is_empty() || q.count == 0) {
                    error(format!("{name} has assault equipment without a key or a count"));
                }
            }
        }

        if self.player == Player::Attackers && !facts.alliance_indices {
            p.push(Problem { error: true, text: "in this game the player commands the defenders".to_owned() });
        }

        let factions: std::collections::BTreeSet<&str> = self.armies().map(|a| a.faction.as_str()).filter(|f| !f.is_empty()).collect();
        if self.big_armies && factions.len() > BIG_MAX_FACTIONS {
            p.push(Problem {
                error: true,
                text: format!("{} factions: big armies allow {BIG_MAX_FACTIONS} in the battle", factions.len()),
            });
        }

        let equipped = self.player == Player::Defenders && self.attackers.iter().any(|a| !a.assault_equipment.is_empty());
        if equipped && self.skip_deployment {
            p.push(Problem { error: false, text: "without deployment the AI attackers don't use their assault equipment".to_owned() });
        }

        if equipped && self.defences.wall_health < 1.0 {
            p.push(Problem { error: false, text: "with walls below 100 % the AI attackers don't use their assault equipment".to_owned() });
        }

        p
    }

    /// Every army of every side.
    pub fn armies(&self) -> impl Iterator<Item = &Army> {
        self.defenders.iter().chain(&self.attackers).chain(self.others.iter().flat_map(|o| &o.armies))
    }

    /// The sides beyond two ([`Self::others`]): only with the game's non-vanilla features on (`non_vanilla`), in a game whose battle XML
    /// has alliance indices, on the tile alone (`zones`: the `alliance_id`s of the tile's deployment zones; None: at a placement, whose
    /// campaign map has zones for two sides), each with a zone of its own (user, 2026-12-12).
    pub fn sides_problems(&self, non_vanilla: bool, alliance_indices: bool, zones: Option<&[u32]>) -> Vec<Problem> {
        let n = self.others.len();
        let error = |text: String| vec![Problem { error: true, text }];
        if n == 0 {
            return vec![];
        }

        if !non_vanilla {
            return error(format!(
                "{} sides: more than two need Settings > Enable non-vanilla features (the game colours the extra sides as the attackers)",
                n + 2
            ));
        }

        if !alliance_indices {
            return error("this game's battle XML has no alliance indices: two sides only".to_owned());
        }

        let Some(zones) = zones else {
            return error(format!("{} sides need the tile alone: the campaign map has deployment zones for two sides", n + 2));
        };

        (0..n)
            .map(|i| i as u32 + 2)
            .filter(|k| !zones.contains(k))
            .map(|k| Problem {
                error: true,
                text: format!("side {} has no deployment zone: the tile needs a deployment zone group with alliance_id {k}", k + 1),
            })
            .collect()
    }

    /// The units an army takes: [`BIG_UNIT_CAP`] with big armies, else [`UNIT_CAP`].
    pub fn unit_cap(&self) -> usize {
        if self.big_armies { BIG_UNIT_CAP } else { UNIT_CAP }
    }

    /// The errors, one line; None: it launches.
    pub fn refusal(&self, facts: &wce_vfs::LaunchFacts) -> Option<String> {
        let e: Vec<String> = self.problems(facts).into_iter().filter(|p| p.error).map(|p| p.text).collect();
        (!e.is_empty()).then(|| e.join("; "))
    }

    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string(self).map_err(|e| e.to_string())
    }

    pub fn from_toml(text: &str) -> Result<Self, String> {
        let c: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if c.version > VERSION {
            return Err(format!("a launch configuration of version {} (this editor reads {VERSION})", c.version));
        }

        Ok(c)
    }

    /// Read from a file; None: there is none.
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => Self::from_toml(&t).map(Some).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }

        std::fs::write(path, self.to_toml()?).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// Where a variation's last configuration is kept: `<projects>/launch/<game>/<location>/<variation>.toml`, the location as under
/// `terrain/tiles/battle/` (decision 7: one per variation).
pub fn config_path(projects: &Path, game: &str, location: &str, variation: &str) -> PathBuf {
    let mut p = projects.join("launch").join(game);
    for part in location.split(['/', '\\']).filter(|s| !s.is_empty()) {
        p.push(part);
    }

    p.join(format!("{variation}.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> wce_vfs::LaunchFacts {
        wce_vfs::GameProfile::ATTILA.launch
    }

    fn preset() -> LaunchConfig {
        LaunchConfig::preset(&LaunchArmy::default().resolved(&facts()))
    }

    #[test]
    fn the_preset_needs_a_type() {
        let mut c = preset();
        assert_eq!(c.refusal(&facts()).as_deref(), Some("choose the battle's type"));
        c.battle = Some(BattleType::LandNormal);
        assert_eq!(c.refusal(&facts()), None);
        assert_eq!(c.defenders[0].units[0].key, "att_rom_legio_comitatenses");
    }

    #[test]
    fn generals_lead_their_armies() {
        let c = preset().with_generals(|f| (f == "att_fact_saxones").then(|| "att_nor_chieftain_with_gedriht".to_owned()));
        assert_eq!(
            c.attackers[0].units.iter().map(|u| u.key.as_str()).collect::<Vec<_>>(),
            ["att_nor_chieftain_with_gedriht", "att_nor_saxon_spears"]
        );
        assert_eq!(c.defenders[0].units.len(), 1, "a faction without a general keeps its army");
        let again = c.clone().with_generals(|_| Some("att_nor_chieftain_with_gedriht".to_owned()));
        assert_eq!(again.attackers, c.attackers, "not twice");
    }

    #[test]
    fn big_armies_take_40_units_and_4_factions() {
        let mut c = preset();
        c.battle = Some(BattleType::LandNormal);
        c.attackers[0].units = vec![Unit::new("att_nor_saxon_spears"); 25];
        assert!(c.refusal(&facts()).unwrap().contains("25 units: an army takes 20"));
        c.big_armies = true;
        assert_eq!(c.refusal(&facts()), None);
        for f in ["att_fact_franci", "att_fact_gothi", "att_fact_ostrogothi"] {
            c.attackers.push(Army { faction: f.to_owned(), units: vec![Unit::new("att_nor_saxon_spears")], ..Army::default() });
        }

        assert!(c.refusal(&facts()).unwrap().contains("5 factions: big armies allow 4"));
        c.attackers.pop();
        assert_eq!(c.refusal(&facts()), None);
    }

    #[test]
    fn map_type_is_shared() {
        let mut c = preset();
        c.battle = Some(BattleType::CoastalBattle);
        c.take_map_type(Some("land"));
        assert_eq!(c.battle, Some(BattleType::CoastalBattle), "a coastal battle is fought on a land map");
        c.take_map_type(Some("siege"));
        assert_eq!(c.battle, None, "another map type: chosen again");
        c.battle = Some(BattleType::PortAssault);
        c.take_map_type(Some("siege"));
        assert_eq!(c.battle, Some(BattleType::PortAssault));
        c.take_map_type(None);
        assert_eq!(c.battle, None, "no type kept: none chosen");
    }

    #[test]
    fn older_types_read_as_their_xml_types() {
        let read = |t: &str| LaunchConfig::from_toml(&format!("battle = \"{t}\"")).unwrap().battle;
        assert_eq!(read("land"), Some(BattleType::LandNormal));
        assert_eq!(read("coastal"), Some(BattleType::LandNormal), "it wrote land_normal");
        assert_eq!(read("siege"), Some(BattleType::SettlementStandard));
        assert_eq!(read("port_assault"), Some(BattleType::PortAssault));
        for t in BattleType::ALL {
            assert_eq!(BattleType::of_xml_type(t.xml_type()), Some(t));
            assert_eq!(read(t.xml_type()), Some(t), "written as its XML type");
        }

        let siege: Vec<BattleType> = MapType::Siege.battle_types().collect();
        assert!(siege.contains(&BattleType::PortAssault) && !siege.contains(&BattleType::NavalNormal));
    }

    #[test]
    fn siege_extras_where_they_belong() {
        let mut c = preset();
        c.battle = Some(BattleType::LandNormal);
        c.attackers[0].assault_equipment.push(Equipment { key: "battering_ram_heavy".to_owned(), count: 1 });
        c.defenders[0].wall_artillery.push(Unit::new("att_rom_onager_bastion"));
        let r = c.refusal(&facts()).unwrap();
        assert!(r.contains("assault equipment: only") && r.contains("wall artillery: only"), "{r}");
        c.battle = Some(BattleType::SettlementStandard);
        assert_eq!(c.refusal(&facts()), None);
        c.skip_deployment = true;
        assert!(c.problems(&facts()).iter().any(|p| !p.error && p.text.contains("without deployment")));
        assert!(c.refusal(&wce_vfs::GameProfile::ROME_2.launch).unwrap().contains("untested"));
    }

    #[test]
    fn armies_per_side() {
        let mut c = preset();
        c.battle = Some(BattleType::LandNormal);
        c.attackers = vec![c.attackers[0].clone(); 5];
        assert!(c.refusal(&facts()).unwrap().contains("the attackers: 5 armies"));
        c.attackers.truncate(4);
        c.defenders.clear();
        assert!(c.refusal(&facts()).unwrap().contains("the defenders: 0 armies"));
    }

    #[test]
    fn more_sides_need_the_setting_and_their_zones() {
        let mut c = preset();
        c.battle = Some(BattleType::LandNormal);
        assert!(c.sides_problems(false, true, None).is_empty(), "two sides: nothing to check");
        c.others = vec![OtherSide { armies: vec![c.attackers[0].clone()] }; 2];
        assert_eq!(c.refusal(&facts()), None, "the configuration itself is fine");
        let text = |p: Vec<Problem>| p.into_iter().map(|p| p.text).collect::<Vec<_>>().join("; ");
        assert!(text(c.sides_problems(false, true, Some(&[0, 1, 2, 3]))).contains("non-vanilla"));
        assert!(text(c.sides_problems(true, false, Some(&[0, 1, 2, 3]))).contains("two sides only"));
        assert!(text(c.sides_problems(true, true, None)).contains("the tile alone"));
        assert!(c.sides_problems(true, true, Some(&[0, 1, 2, 3])).is_empty());
        let missing = text(c.sides_problems(true, true, Some(&[0, 1, 2])));
        assert!(missing.contains("side 4") && missing.contains("alliance_id 3") && !missing.contains("side 3"), "{missing}");
        c.others[1].armies.clear();
        assert!(c.refusal(&facts()).unwrap().contains("side 4: 0 armies"));
        c.others = vec![OtherSide { armies: vec![c.attackers[0].clone()] }; 7];
        assert!(c.refusal(&facts()).unwrap().contains("9 sides"));
    }

    #[test]
    fn extra_sides_round_trip_and_stay_out_of_two_sided_files() {
        let mut c = preset();
        assert!(!c.to_toml().unwrap().contains("others"));
        c.others = vec![OtherSide { armies: vec![c.attackers[0].clone()] }];
        assert_eq!(LaunchConfig::from_toml(&c.to_toml().unwrap()).unwrap(), c);
    }

    #[test]
    fn file_round_trip() {
        let mut c = preset();
        c.battle = Some(BattleType::SettlementStandard);
        c.tile_upgrades = vec!["escalation1".to_owned()];
        c.attackers[0].units[0].experience = 9;
        c.attackers[0].assault_equipment.push(Equipment { key: "siege_ladder_8m".to_owned(), count: 2 });
        let dir = tempfile::tempdir().unwrap();
        let path = config_path(dir.path(), "attila", "settlement_western_cities/western_city_a", "small");
        assert!(path.ends_with("launch/attila/settlement_western_cities/western_city_a/small.toml"));
        assert_eq!(LaunchConfig::load(&path).unwrap(), None);
        c.save(&path).unwrap();
        assert_eq!(LaunchConfig::load(&path).unwrap(), Some(c.clone()));
        let newer = c.to_toml().unwrap().replace("version = 1", "version = 2");
        assert!(LaunchConfig::from_toml(&newer).is_err());
    }
}
