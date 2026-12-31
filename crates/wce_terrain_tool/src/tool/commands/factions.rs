//! The factions of a campaign's start, and the families and traits of its characters.

use wce_terrain::campaign_factions::{Relation, Tie};
use wce_terrain::campaign_families::Birth;

use super::*;
use crate::factions::{Factions, tie_name, tree_of};
use crate::kin::{KinAct, NewKin, birth_name};

const USAGE: &str = "usage: terrain_start_faction [refused] [list [words] | show <faction> | select <faction> | treasury <faction> <sum> | religion <faction> <religion> | relation <faction> <faction> <neutral|war|military_allies|defensive_allies|vassal|master|client|protector> [trade] [pact] [access] | estrange <faction> <faction> | tree <faction> [words] | learn <faction> <technology> | forget <faction> <technology>]";
const KIN_USAGE: &str = "usage: terrain_kin [refused] [people <faction> [words] | show <id> | age <id> <years> | parent <id> <parent id> [own|adopted|bastard] | orphan <id> <father|mother> | marry <id> <id> | divorce <id> | new <id> <son|daughter|spouse> | traits <id> [words] | trait <id> <level> | untrait <id> <level>]";

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_start_faction",
        USAGE.trim_start_matches("usage: "),
        "the Terrain tool: the factions of a campaign's start edited as tables, as its panels do (relation: what the first is to the second; refused: fails unless the edit is refused)",
        |e, a| with_terrain(e, |t, e| refusable(t, e, a, run).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)),
    );
    c.add(
        "terrain_kin",
        KIN_USAGE.trim_start_matches("usage: "),
        "the Terrain tool: the ages, families and traits of the characters of a campaign's start, as the Inspector edits them (refused: fails unless the edit is refused)",
        |e, a| with_terrain(e, |t, e| refusable(t, e, a, kin).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)),
    );
}

type Run = fn(&mut TerrainTool, &mut Editor, &[&str]) -> Result<String, String>;

/// Runs a command; after `refused`, one that must fail.
pub(super) fn refusable(t: &mut TerrainTool, e: &mut Editor, a: &[String], run: Run) -> Result<String, String> {
    t.armies.poll_lists(e, true);
    let args: Vec<&str> = a.iter().map(String::as_str).collect();
    match args[..] {
        ["refused", ref rest @ ..] => match run(t, e, rest) {
            Ok(said) => Err(format!("it was not refused: {said}")),
            Err(why) => Ok(format!("refused: {why}")),
        },
        ref args => run(t, e, args),
    }
}

fn religions(t: &mut TerrainTool, e: &mut Editor) -> Vec<String> {
    t.settlements.poll_estates(e, true);
    t.settlements.estates.religions.iter().map(|(k, _)| k.clone()).collect()
}

fn run(t: &mut TerrainTool, e: &mut Editor, args: &[&str]) -> Result<String, String> {
    let doc = t.shown;
    let shown = t.armies.shown(e, doc).ok_or("the campaign's start is not edited as tables")?;
    let lists = t.armies.lists.clone();
    let id = |key: &str| {
        shown.factions.iter().find(|(_, k)| *k == key).map(|(id, _)| id.clone()).ok_or_else(|| format!("no faction {key} in the start"))
    };
    let campaign = e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables).map(|t| t.campaign.clone()).unwrap_or_default();
    match args {
        [] | ["list", ..] => {
            let words: Vec<String> = args.iter().skip(1).map(|w| w.to_lowercase()).collect();
            let all = t.factions.all(e, doc);
            let line =
                |f: &wce_terrain::campaign_factions::TableFaction| format!("{} {}: {}", f.key, lists.game.faction_name(&f.key), f.treasury);
            let found: Vec<String> = all.iter().map(line).filter(|l| wce_editor::pickers::matches(l, &words)).collect();
            Ok(format!("{} found\n{}", found.len(), found.join("\n")))
        }
        ["show", key] => {
            let id = id(key)?;
            let f = t.factions.all(e, doc).iter().find(|f| f.id == id).cloned().ok_or("no such faction")?;
            let page = t.factions.page(e, doc, &id);
            let relation = |r: &Relation| {
                let flags: Vec<&str> =
                    [(r.trade, "trade"), (r.pact, "pact"), (r.access, "access")].into_iter().filter(|f| f.0).map(|f| f.1).collect();
                let with = shown.factions.get(&r.with).map_or("?", String::as_str);
                format!("{with}: {} {}", tie_name(r.tie), flags.join(" "))
            };
            Ok(format!(
                "{key}: {} in the treasury, {}\n{}\ntechnologies: {}",
                f.treasury,
                f.religion,
                page.0.iter().map(relation).collect::<Vec<_>>().join("\n"),
                page.1.join(", ")
            ))
        }
        ["select", key] => {
            let id = id(key)?;
            t.set_page(Page::Campaign);
            (t.settlements.selected, t.armies.selected, t.factions.selected) = (None, None, Some(id));
            t.armies.ui.list = crate::armies_ui::Listed::Factions;
            Ok(format!("{key} selected"))
        }
        ["treasury", key, sum] => Factions::set_treasury(e, doc, &id(key)?, sum.parse().map_err(|_| USAGE)?),
        ["religion", _, religion] if !religions(t, e).iter().any(|k| k == religion) => Err(format!("the game has no religion {religion}")),
        ["religion", key, religion] => Factions::set_religion(e, doc, &id(key)?, religion),
        ["relation", key, other, tie, flags @ ..] => {
            let names = ["neutral", "war", "military_allies", "defensive_allies", "vassal", "master", "client", "protector"];
            let tie = names.iter().position(|n| n == tie).map(|i| Tie::ALL[i]).ok_or(USAGE)?;
            let has = |f: &str| flags.contains(&f);
            let to = Relation { with: id(other)?, tie, trade: has("trade"), pact: has("pact"), access: has("access") };
            Factions::relate(e, doc, &shown, &lists, &id(key)?, &to)
        }
        ["estrange", key, other] => Factions::estrange(e, doc, &id(key)?, &id(other)?),
        ["tree", key, words @ ..] => {
            let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
            let tree = tree_of(&lists, &campaign, key);
            let line =
                |t: &wce_terrain_io::attila::lore::Technology| format!("{} {} tier {}, needs {}", t.key, t.name, t.tier, t.needs.join(" "));
            let found: Vec<String> = tree.iter().map(line).filter(|l| wce_editor::pickers::matches(l, &words)).collect();
            Ok(format!("{} found\n{}", found.len(), found.join("\n")))
        }
        ["learn", key, technology] => Factions::learn(e, doc, &lists, &id(key)?, &tree_of(&lists, &campaign, key), technology),
        ["forget", key, technology] => Factions::forget(e, doc, &lists, &id(key)?, &tree_of(&lists, &campaign, key), technology),
        _ => Err(USAGE.to_owned()),
    }
}

fn kin(t: &mut TerrainTool, e: &mut Editor, args: &[&str]) -> Result<String, String> {
    let doc = t.shown;
    let shown = t.armies.shown(e, doc).ok_or("the campaign's start is not edited as tables")?;
    let lists = t.armies.lists.clone();
    let tables = e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables).ok_or("no start")?;
    let one = |id: &str| shown.character(id).ok_or_else(|| format!("no character {id} in the start"));
    let line = |t: &TerrainTool, id: &str| {
        shown.character(id).map_or(format!("? {id}"), |c| format!("{id} {}", crate::factions_ui::person(&t.armies.name(c), c)))
    };
    let act = match args {
        ["people", key, words @ ..] => {
            let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
            let found: Vec<String> = shown
                .characters
                .iter()
                .filter(|c| shown.faction(c) == *key)
                .map(|c| line(t, &c.id))
                .filter(|l| wce_editor::pickers::matches(l, &words))
                .collect();
            return Ok(format!("{} found\n{}", found.len(), found.join("\n")));
        }
        ["show", id] => {
            one(id)?;
            let f = tables.family(id, &shown.characters);
            let kin = |r: &wce_terrain::campaign_families::Relative| format!("{} ({})", line(t, &r.id), birth_name(r.birth));
            let or = |r: Option<String>| r.unwrap_or_else(|| "nobody".to_owned());
            return Ok(format!(
                "{}\nfather {}\nmother {}\nspouse {}\nchildren {}\ntraits {}",
                line(t, id),
                or(f.father.as_ref().map(kin)),
                or(f.mother.as_ref().map(kin)),
                or(f.spouse.as_ref().map(|s| line(t, s))),
                f.children.iter().map(kin).collect::<Vec<_>>().join("; "),
                tables.traits(id).join(", ")
            ));
        }
        ["traits", id, words @ ..] => {
            let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
            let all = lists.lore.traits_of(&one(id)?.kind).into_iter().map(|l| format!("{} {}", l.key, l.name));
            let found: Vec<String> = all.filter(|l| wce_editor::pickers::matches(l, &words)).collect();
            return Ok(format!("{} found\n{}", found.len(), found.join("\n")));
        }
        ["age", _, years] => KinAct::Age(years.parse().map_err(|_| KIN_USAGE)?),
        ["parent", _, parent, birth @ ..] => KinAct::Parent(
            (*parent).to_owned(),
            match birth {
                [] | ["own"] => Birth::Own,
                ["adopted"] => Birth::Adopted,
                ["bastard"] => Birth::Bastard,
                _ => return Err(KIN_USAGE.to_owned()),
            },
        ),
        ["orphan", _, which @ ("father" | "mother")] => KinAct::NoParent(*which == "father"),
        ["marry", _, other] => KinAct::Marry((*other).to_owned()),
        ["divorce", _] => KinAct::Divorce,
        ["new", _, "son"] => KinAct::New(NewKin::Son),
        ["new", _, "daughter"] => KinAct::New(NewKin::Daughter),
        ["new", _, "spouse"] => KinAct::New(NewKin::Spouse),
        ["trait", _, level] => KinAct::Trait((*level).to_owned()),
        ["untrait", _, level] => KinAct::NoTrait((*level).to_owned()),
        _ => return Err(KIN_USAGE.to_owned()),
    };
    let id = args.get(1).ok_or(KIN_USAGE)?;
    one(id)?;
    t.armies.do_kin(e, doc, id, act)
}
