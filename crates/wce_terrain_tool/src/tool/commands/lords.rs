//! What only the characters of Thrones of Britannia start with: experience, skills, governors and estates.

use wce_editor::pickers::matches;
use wce_terrain::campaign_lords::Estate;

use super::factions::refusable;
use super::*;
use crate::lords::{LordAct, give_estate};

const USAGE: &str = "usage: terrain_lords [refused] [show <id> | xp <id> <points> | skills <id> [words] | skill <id> <skill> [level] | unskill <id> <skill> | governors | provinces <faction> | govern <id> <province|none> | estates <region> | estate <region> <estate> <number> <id|leader>]";

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_lords",
        USAGE.trim_start_matches("usage: "),
        "the Terrain tool: the experience, skills, governors and estates of a campaign's start (Thrones of Britannia), as the Inspector edits them (refused: fails unless the edit is refused)",
        |e, a| with_terrain(e, |t, e| refusable(t, e, a, run).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)),
    );
}

fn found(all: impl Iterator<Item = String>, words: &[&str]) -> String {
    let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let all: Vec<String> = all.filter(|l| matches(l, &words)).collect();
    format!("{} found\n{}", all.len(), all.join("\n"))
}

fn run(t: &mut TerrainTool, e: &mut Editor, args: &[&str]) -> Result<String, String> {
    let doc = t.shown;
    t.settlements.poll_estates(e, true);
    let shown = t.armies.shown(e, doc).ok_or("the campaign's start is not edited as tables")?;
    if !shown.lords {
        return Err("this game's characters start with no skills, provinces or estates".to_owned());
    }
    let land = t.settlements.land(e, doc).ok_or("the game's lists of its land are not read")?;
    let lists = t.armies.lists.clone();
    let tables = e.docs.find_as::<MapDocument>(doc).and_then(MapDocument::start_tables).ok_or("no start")?;
    let one = |id: &str| shown.character(id).ok_or_else(|| format!("no character {id} in the start"));
    let line = |id: &str| shown.character(id).map_or(format!("? {id}"), |c| format!("{id} {}", t.armies.name(c)));
    let held = tables.held_estates();
    let estate_line = |estate: &Estate| {
        let who = held.iter().find(|(h, _)| h == estate).map_or("its owner's leader".to_owned(), |(_, id)| line(id));
        format!("{} {} {}: {who}", estate.region, estate.kind, estate.number)
    };
    let (id, act) = match args {
        ["show", id] => {
            let c = one(id)?;
            let xp = tables.experience(id);
            let rank = lists.lore.ranks(&tables.campaign, &c.kind).iter().filter(|r| **r <= xp).count();
            let skills: Vec<String> = tables.skills(id).iter().map(|(k, l)| format!("{k} {l}")).collect();
            let governs: Vec<String> = tables.governors().into_iter().filter(|g| g.0 == *id).map(|g| g.1).collect();
            let has: Vec<String> = held.iter().filter(|h| h.1 == *id).map(|h| estate_line(&h.0)).collect();
            return Ok(format!(
                "{}\nexperience {xp}, rank {rank}\nskills {}\ngoverns {}\nestates {}",
                line(id),
                skills.join(", "),
                governs.join(", "),
                has.join("; ")
            ));
        }
        ["skills", id, words @ ..] => {
            let c = one(id)?;
            let all = lists.lore.skills_of(&c.kind, shown.faction(c), c.male);
            let kind = |background: bool| if background { "background" } else { "follower" };
            return Ok(found(all.iter().map(|s| format!("{} {}: {}, {} levels", s.key, s.name, kind(s.background), s.levels)), words));
        }
        ["governors"] => return Ok(found(tables.governors().iter().map(|(id, p)| format!("{p}: {}", line(id))), &[])),
        ["provinces", key] => {
            let id = shown.factions.iter().find(|(_, k)| *k == key).map(|(id, _)| id.as_str()).ok_or("no such faction")?;
            return Ok(found(land.provinces(id).into_iter().map(|p| p.name), &[]));
        }
        ["estates", region] => return Ok(found(land.estates_in(region).iter().map(estate_line), &[])),
        ["estate", region, kind, number, to] => {
            let number = number.parse().map_err(|_| USAGE)?;
            let estate = Estate { region: (*region).to_owned(), kind: (*kind).to_owned(), number };
            if *to == "leader" {
                return give_estate(e, doc, &land, &estate, "");
            }
            (*to, LordAct::Hold(estate))
        }
        ["xp", id, points] => (*id, LordAct::Experience(points.parse().map_err(|_| USAGE)?)),
        ["skill", id, skill] => (*id, LordAct::Skill((*skill).to_owned(), 1)),
        ["skill", id, skill, level] => (*id, LordAct::Skill((*skill).to_owned(), level.parse().map_err(|_| USAGE)?)),
        ["unskill", id, skill] => (*id, LordAct::NoSkill((*skill).to_owned())),
        ["govern", id, "none"] => (*id, LordAct::Govern(String::new())),
        ["govern", id, province] => (*id, LordAct::Govern((*province).to_owned())),
        _ => return Err(USAGE.to_owned()),
    };
    one(id)?;
    t.armies.do_lord(e, doc, Some(&land), id, act)
}
