//! A campaign's characters and forces at its start, from its startpos (Attila's, TDD's and Thrones' layout;
//! docs/plans/startpos_editing.md): who stands where on the campaign map, as what (a general and his army or navy, an agent), with which
//! art set and units.
//!
//! Records (`CAMPAIGN_STARTPOS/CAMPAIGN_ENV/CAMPAIGN_MODEL/WORLD/FACTION_ARRAY/FACTION`, its key `^+2`; leaf indices count records):
//! - `CHARACTER_ARRAY/CHARACTER`: [0] `LOCOMOTABLE` ([0] the world point (x east, y north), [1] / [2] the hex column / row, [3] the
//!   facing in radians), [1] its id, [2] `CHARACTER_DETAILS` (its `CHARACTER_DETAILS_ART_SET_INFO`: faction, culture, subculture, agent
//!   type, art set id), [3] the agent type (`general`, `colonel`: a garrison's commander, `spy`, `champion`, `dignitary`), [4] its
//!   force's id (0: none). A character off the map stands at (0, 0);
//! - `ARMY_ARRAY/MILITARY_FORCE`: [0] its id, [1] its commander's id, [6] `UNIT_CONTAINER/UNITS_ARRAY/UNIT` (each `UNIT_RECORD_KEY`'s
//!   first leaf its unit), [3] `MILITARY_FORCE_LEGACY` ([5] its emblem, Rome 2's [3]), [7] the garrison residence it stands in (0: none), [19] a
//!   navy. A force has no place of its own: its
//!   commander's.

use std::collections::HashMap;

use rpfm_lib::files::esf::{NodeType, RecordNode};

use wce_terrain::campaign_characters::{ForceKind, Place, TableCharacter};
use wce_terrain::campaign_start::CampaignTables;

use super::cities::startpos_slot_cells;
use super::esf::{self, STARTPOS, as_record, child, faction_key, record_in, records_named, str_of, u32_of};
use super::places::Places;

/// A character of the start.
#[derive(Clone, Debug, PartialEq)]
pub struct StartCharacter {
    pub id: u32,
    pub faction: String,

    /// `general`, `colonel`, `spy`, `champion`, `dignitary`...
    pub kind: String,

    /// Its art set (`campaign_character_art_sets`), empty when the startpos names none.
    pub art_set: String,
    pub culture: String,
    pub subculture: String,

    /// Its world point (x east, y north), hex cell and facing (radians).
    pub world: (f64, f64),
    pub cell: (u32, u32),
    pub facing: f32,

    /// Its force's id, when it leads one.
    pub force: Option<u32>,

    /// Whether it leads its faction: it holds the `faction_leader` post ([8] the post, [28] 4 and [29] true: RPFM's
    /// `world::government`; 60 of Attila's main campaign's 578).
    pub leader: bool,
}

/// A force of the start (an army, a navy, a garrison).
#[derive(Clone, Debug, PartialEq)]
pub struct StartForce {
    pub id: u32,
    pub faction: String,
    pub commander: u32,
    pub navy: bool,

    /// The garrison residence it stands in (a settlement's), when it does.
    pub residence: Option<u32>,

    /// Its units' keys (`main_units`).
    pub units: Vec<String>,

    /// Its legacy's emblem (`military_force_legacy_emblems`: its banner's decorator), empty for a garrison.
    pub emblem: String,
}

/// A campaign's characters and forces at its start.
#[derive(Clone, Debug, Default)]
pub struct StartCharacters {
    pub characters: Vec<StartCharacter>,
    pub forces: HashMap<u32, StartForce>,

    /// The cells of the settlements' slots (`cities::startpos_slot_cells`).
    pub settlement_cells: std::collections::HashSet<(u32, u32)>,
}

impl StartCharacters {
    /// The characters the campaign map shows: on the map, not a garrison's commander, and leading a force or standing alone: not in
    /// a settlement (`settlement_cells`) nor with an army (a horde's family stands on its army's cell: Attila's Visigoths, Alans,
    /// Vandals). Capture T2 (TDD, Rohan): Dunland's army at its capital stands there, drawn; its four generals without a force on the
    /// same cell are not; Theodred's army and an Isengard spy in the open are.
    pub fn on_map(&self) -> impl Iterator<Item = &StartCharacter> {
        let armies: std::collections::HashSet<(u32, u32)> =
            self.characters.iter().filter(|c| c.force.is_some() && c.kind != "colonel").map(|c| c.cell).collect();
        self.characters.iter().filter(move |c| {
            let placed = c.world != (0.0, 0.0);
            let alone = !self.settlement_cells.contains(&c.cell) && !armies.contains(&c.cell);
            placed && c.kind != "colonel" && (c.force.is_some() || alone)
        })
    }

    /// The force a character leads.
    pub fn force_of(&self, c: &StartCharacter) -> Option<&StartForce> {
        c.force.and_then(|f| self.forces.get(&f))
    }
}

/// The characters and forces of a startpos.
pub fn read(startpos: &[u8]) -> Result<StartCharacters, String> {
    let sp = esf::decode(STARTPOS, startpos)?;
    let world = esf::world(esf::root(STARTPOS, &sp)?)?;
    let factions = child(world, "FACTION_ARRAY").ok_or("startpos.esf: no FACTION_ARRAY")?;
    let mut out = StartCharacters::default();
    let regions = child(world, "REGION_MANAGER").and_then(|m| child(m, "REGIONS_ARRAY"));
    for region in regions.into_iter().flat_map(|a| records_named(a, "REGION")) {
        for settlement in records_named(region, "SETTLEMENT") {
            out.settlement_cells.extend(startpos_slot_cells(settlement).into_values().map(|(c, r)| (u32::from(c), u32::from(r))));
        }
    }
    for faction in records_named(factions, "FACTION") {
        let Some(fg) = faction.children().first() else { continue };
        let key = faction_key(fg).unwrap_or_default().to_owned();
        if let Some(chars) = child(faction, "CHARACTER_ARRAY") {
            out.characters.extend(records_named(chars, "CHARACTER").filter_map(|c| character(c, &key)));
        }
        if let Some(forces) = child(faction, "ARMY_ARRAY") {
            for f in records_named(forces, "MILITARY_FORCE").filter_map(|f| force(f, &key)) {
                out.forces.insert(f.id, f);
            }
        }
    }
    Ok(out)
}

/// What a startpos drew for a character of the tables it was made of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    faction: String,
    art_set: String,
    emblem: String,
}

/// The facing of the characters at a campaign's start: south.
const FACING: f32 = std::f32::consts::PI;

/// Where a character of the tables stands (none: off the map).
fn table_cell(c: &TableCharacter, settlements: &HashMap<String, (String, String)>, places: &Places) -> Option<(u32, u32)> {
    match &c.place {
        Place::Cell(cell) => Some(*cell),
        Place::Settlement(s) => places.settlement_cell(&settlements.get(s)?.0),
        Place::OffMap => None,
    }
}

/// What `made`, the startpos of `tables`, drew for each of their characters, by its id: the one of its faction and kind on its cell.
#[must_use]
pub fn drawn(tables: &CampaignTables, made: &StartCharacters, places: &Places) -> HashMap<String, Drawn> {
    let factions: HashMap<String, String> = tables.factions().into_iter().collect();
    let settlements = tables.settlements();
    let mut there: HashMap<(&str, &str, (u32, u32), bool), Vec<&StartCharacter>> = HashMap::new();
    for c in made.characters.iter().rev() {
        there.entry((&c.faction, &c.kind, c.cell, c.force.is_some())).or_default().push(c);
    }

    let characters = tables.characters();
    let mut out = HashMap::new();
    for c in characters.iter().filter(|c| c.alive) {
        let (Some(faction), Some(cell)) = (factions.get(&c.faction), table_cell(c, &settlements, places)) else { continue };
        let Some(m) = there.get_mut(&(faction.as_str(), c.kind.as_str(), cell, c.force.is_some())).and_then(Vec::pop) else { continue };
        let emblem = made.force_of(m).map(|f| f.emblem.clone()).unwrap_or_default();
        out.insert(c.id.clone(), Drawn { faction: faction.clone(), art_set: m.art_set.clone(), emblem });
    }
    out
}

/// The characters and forces of the tables, as the startpos made of them would have them, with what one drew before for the ones it had.
/// `cultures`: a faction's culture and subculture.
#[must_use]
pub fn of_tables(
    tables: &CampaignTables,
    places: &Places,
    drawn: &HashMap<String, Drawn>,
    cultures: &dyn Fn(&str) -> (String, String),
) -> StartCharacters {
    let factions: HashMap<String, String> = tables.factions().into_iter().collect();
    let settlements = tables.settlements();
    let mut out = StartCharacters::default();
    for c in tables.characters().into_iter().filter(|c| c.alive && !c.in_pool) {
        let (Some(faction), Some(cell), Ok(id)) = (factions.get(&c.faction), table_cell(&c, &settlements, places), c.id.parse::<u32>())
        else {
            continue;
        };
        let before = drawn.get(&c.id).filter(|d| d.faction == *faction);
        // The game gives a new army an emblem of its faction's: here, one of another army of it.
        let emblem = before
            .map(|d| &d.emblem)
            .filter(|e| !e.is_empty())
            .or_else(|| drawn.values().filter(|d| d.faction == *faction && !d.emblem.is_empty()).map(|d| &d.emblem).min());
        if let Some(kind) = c.force {
            let force = StartForce {
                id,
                faction: faction.clone(),
                commander: id,
                navy: kind == ForceKind::Navy,
                residence: None,
                units: c.units.iter().map(|u| u.key.clone()).collect(),
                emblem: emblem.cloned().unwrap_or_default(),
            };
            out.forces.insert(id, force);
        }

        let (culture, subculture) = cultures(faction);
        out.characters.push(StartCharacter {
            id,
            faction: faction.clone(),
            kind: c.kind,
            art_set: if c.art_set.is_empty() { before.map(|d| d.art_set.clone()).unwrap_or_default() } else { c.art_set },
            culture,
            subculture,
            world: places.grid().centre(cell),
            cell,
            facing: FACING,
            force: c.force.map(|_| id),
            leader: c.leader,
        });
    }
    out
}

fn f32_of(n: &NodeType) -> Option<f32> {
    match n {
        NodeType::F32(v) => Some(*v.value()),
        NodeType::F64(v) => Some(*v as f32),
        _ => None,
    }
}

fn character(c: &RecordNode, faction: &str) -> Option<StartCharacter> {
    let g = c.children().first()?;
    let loco = g.first().and_then(as_record).filter(|r| r.name() == "LOCOMOTABLE")?;
    let lg = loco.children().first()?;
    let world = match lg.first()? {
        NodeType::Coord2d(p) => (f64::from(*p.x()), f64::from(*p.y())),
        _ => return None,
    };
    let cell = (lg.get(1).and_then(u32_of).unwrap_or(0), lg.get(2).and_then(u32_of).unwrap_or(0));
    let facing = lg.get(3).and_then(f32_of).unwrap_or(std::f32::consts::PI);
    let id = g.get(1).and_then(u32_of)?;
    let kind = g.get(3).and_then(str_of).unwrap_or_default().to_owned();
    let force = g.get(4).and_then(u32_of).filter(|&f| f != 0);
    // The art set: `CHARACTER_DETAILS/CHARACTER_DETAILS_ART_SET_INFO` (faction, culture, subculture, agent type, art set).
    let art: Vec<&str> = g
        .get(2)
        .and_then(as_record)
        .and_then(|d| child(d, "CHARACTER_DETAILS_ART_SET_INFO"))
        .and_then(|a| a.children().first())
        .map(|ag| ag.iter().filter_map(str_of).collect())
        .unwrap_or_default();
    let text = |i: usize| art.get(i).copied().unwrap_or_default().to_owned();
    Some(StartCharacter {
        id,
        faction: faction.to_owned(),
        kind,
        art_set: text(4),
        culture: text(1),
        subculture: text(2),
        world,
        cell,
        facing,
        force,
        leader: matches!(g.get(28).and_then(u32_of), Some(4)) && esf::is_true(g.get(29)),
    })
}

fn force(f: &RecordNode, faction: &str) -> Option<StartForce> {
    let g = f.children().first()?;
    // `UNIT_CONTAINER` by its name: [6] on Attila, elsewhere on Rome 2.
    let units = record_in(g, "UNIT_CONTAINER")
        .and_then(|c| child(c, "UNITS_ARRAY"))
        .map(|a| {
            records_named(a, "UNIT")
                .filter_map(|u| {
                    let ug = u.children().first()?;
                    let key = ug.get(1).and_then(as_record).filter(|r| r.name() == "UNIT_RECORD_KEY")?;
                    key.children().first()?.first().and_then(str_of).map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default();
    Some(StartForce {
        id: g.first().and_then(u32_of)?,
        faction: faction.to_owned(),
        commander: g.get(1).and_then(u32_of).unwrap_or(0),
        navy: esf::is_true(g.get(19)),
        residence: g.get(7).and_then(u32_of).filter(|&r| r != 0),
        units,
        // [3] `MILITARY_FORCE_LEGACY`: [5] the emblem on Attila, [3] on Rome 2 (its [5] a record).
        emblem: g
            .get(3)
            .and_then(as_record)
            .filter(|r| r.name() == "MILITARY_FORCE_LEGACY")
            .and_then(|r| {
                let l = r.children().first()?;
                l.get(5).and_then(str_of).or_else(|| l.get(3).and_then(str_of)).map(str::to_owned)
            })
            .unwrap_or_default(),
    })
}

/// A rebel army a campaign's script raises at its start for the human player (Thrones' `vik_starting_rebellions.lua`:
/// `faction_by_key("<player>"):is_human()` then `CreateStartingRebels("<region>", "<culture>", <column>, <row>)`, which forces a
/// rebellion in the region with an army at that hex; capture V2, Gwined's: at (400, 339), beside the faction leader's army).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptedRebels {
    pub player: String,
    pub region: String,
    pub culture: String,
    pub cell: (u32, u32),
}

/// The starting rebel armies a campaign script raises (`ScriptedRebels`), read from its text: each `CreateStartingRebels` call with
/// the player whose `is_human()` test comes before it.
#[must_use]
pub fn scripted_rebels(lua: &str) -> Vec<ScriptedRebels> {
    let quoted = |s: &str| -> Vec<String> { s.split('"').skip(1).step_by(2).map(str::to_owned).collect() };
    let mut player: Option<String> = None;
    let mut out = vec![];
    for line in lua.lines() {
        let line = line.split("--").next().unwrap_or("");
        if let Some(at) = line.find("faction_by_key(")
            && line[at..].contains("is_human()")
        {
            player = quoted(&line[at..]).into_iter().next();
        }
        let Some(at) = line.find("CreateStartingRebels(") else { continue };
        let args = &line[at + "CreateStartingRebels(".len()..];
        let Some(args) = args.split(')').next() else { continue };
        let strings = quoted(args);
        let numbers: Vec<u32> = args.split(',').filter_map(|a| a.trim().parse().ok()).collect();
        if let (Some(p), [region, culture], [c, r]) = (&player, strings.as_slice(), numbers.as_slice()) {
            out.push(ScriptedRebels { player: p.clone(), region: region.clone(), culture: culture.clone(), cell: (*c, *r) });
        }
    }
    out
}

#[cfg(test)]
mod rebels_tests {
    use super::{ScriptedRebels, scripted_rebels};

    #[test]
    fn reads_the_players_and_their_rebels() {
        let lua = r#"
            if cm:model():world():faction_by_key("vik_fact_gwined"):is_human() then
                CreateStartingRebels("vik_reg_aberffro", "welsh", 400, 339)
                cm:trigger_mission("vik_fact_gwined", "vik_starting_rebels", true);
            end
        function CreateStartingRebels(region, culture, x, y)
        "#;
        assert_eq!(
            scripted_rebels(lua),
            vec![ScriptedRebels {
                player: "vik_fact_gwined".to_owned(),
                region: "vik_reg_aberffro".to_owned(),
                culture: "welsh".to_owned(),
                cell: (400, 339)
            }]
        );
    }
}
