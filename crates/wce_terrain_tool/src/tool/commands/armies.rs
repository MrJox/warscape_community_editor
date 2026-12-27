//! The armies, navies and agents of a campaign's start.

use wce_terrain::campaign_characters::{ForceKind, Place};

use super::*;
use crate::armies::{New, What};

const USAGE: &str = "usage: terrain_army [refused] [list [words] | show <id> | select <id> | look <id> | new <army|navy|agent kind> <faction> <hex x> <hex y> [general id] | move <id> <x> <y> | settle <id> <region> | add <id> <unit>... | replace <id> <n> <unit> | remove <id> <n> | strength <id> <n> <percent> | own <id> [unit] | faction <id> <faction> | name <id> [name id] | duplicate <id> | disband <id> | delete <id> | drag <pixel x> <y> <to x> <to y> | hover|place <army|navy|agent kind> <faction> <pixel x> <y> | menu <pixel x> <y> | panel | units]";

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_army",
        USAGE.trim_start_matches("usage: "),
        "the Terrain tool: the armies, navies and agents of a campaign's start edited as tables, as its panels and the map do (n: a unit's place in the army, from 1, its commander's own unit not counted; refused: fails unless the edit is refused)",
        |e, a| with_terrain(e, |t, e| run(t, e, a).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)),
    );
}

fn run(t: &mut TerrainTool, e: &mut Editor, a: &[String]) -> Result<String, String> {
    // What must be refused, in a script that goes on.
    if let [first, rest @ ..] = a
        && first == "refused"
    {
        return match run(t, e, rest) {
            Ok(said) => Err(format!("it was not refused: {said}")),
            Err(why) => Ok(format!("refused: {why}")),
        };
    }

    let doc = t.shown;
    t.armies.poll_lists(e, true);
    if !t.figures.wait(std::time::Duration::from_secs(60)) {
        return Err("the campaign's start is still being read".to_owned());
    }
    let shown = t.armies.shown(e, doc).ok_or("the campaign's start is not edited as tables")?;
    let places = t.figures.places().ok_or("the map's places are not read")?;
    let args: Vec<&str> = a.iter().map(String::as_str).collect();
    let cell = |x: &str, y: &str| Some((x.parse::<u32>().ok()?, y.parse::<u32>().ok()?));
    let faction = |key: &str| {
        shown.factions.iter().find(|(_, k)| *k == key).map(|(id, _)| id.clone()).ok_or_else(|| format!("no faction {key} in the start"))
    };
    let unit = |id: &str, n: &str| {
        let c = shown.character(id).ok_or_else(|| format!("no character {id}"))?;
        n.parse::<usize>().ok().and_then(|n| c.units.get(n.checked_sub(1)?)).map(|u| u.id.clone()).ok_or_else(|| format!("no unit {n}"))
    };

    let tell = |t: &TerrainTool, c: &wce_terrain::campaign_characters::TableCharacter| {
        let place = match &c.place {
            Place::Cell((x, y)) => format!("hex {x}, {y}"),
            Place::Settlement(s) => shown.settlements.get(s).map(|(r, _)| r.clone()).unwrap_or_default(),
            Place::OffMap => "off the map".to_owned(),
        };
        let kind = c.force.map_or(c.kind.clone(), |k| k.name().to_owned());
        format!("{} {kind} of {} ({}), {} units, {place}", c.id, t.armies.name(c), shown.faction(c), c.units.len())
    };

    match args[..] {
        [] | ["list", ..] => {
            let words: Vec<String> = args.iter().skip(1).map(|w| w.to_lowercase()).collect();
            let all = shown.characters.iter().filter(|c| c.alive && (c.force.is_some() || c.kind != "general")).map(|c| tell(t, c));
            let found: Vec<String> = all.filter(|l| wce_editor::pickers::matches(l, &words)).collect();
            Ok(format!("{} found\n{}", found.len(), found.join("\n")))
        }
        ["show", id] => {
            let c = shown.character(id).ok_or_else(|| format!("no character {id}"))?;
            let units: Vec<String> = c.units.iter().map(|u| format!("{} {} %", u.key, u.strength)).collect();
            Ok(format!("{}; own unit '{}'; {}", tell(t, c), c.own_unit, units.join(", ")))
        }
        ["select", id] => {
            shown.character(id).ok_or_else(|| format!("no character {id}"))?;
            t.set_page(Page::Campaign);
            t.armies.selected = Some(id.to_owned());
            Ok(format!("{id} selected"))
        }
        ["look", id] => {
            t.armies.look_at_character = Some(id.to_owned());
            t.look_at_character(e);
            Ok(String::new())
        }
        ["new", what, key, x, y, ref general @ ..] => {
            let new = New { what: what_of(what), faction: faction(key)?, general: general.first().map(|g| (*g).to_owned()) };
            t.armies.create(e, doc, &places, &new, cell(x, y).ok_or(USAGE)?)
        }
        ["move", id, x, y] => t.armies.move_to(e, doc, &places, id, cell(x, y).ok_or(USAGE)?),
        ["settle", id, region] => {
            let cell = places.settlement_cell(region).ok_or_else(|| format!("no settlement of {region}"))?;
            t.armies.move_to(e, doc, &places, id, cell)
        }
        ["add", id, ref units @ ..] if !units.is_empty() => {
            t.armies.add_units(e, doc, id, &units.iter().map(|u| (*u).to_owned()).collect::<Vec<_>>())
        }
        ["replace", id, n, key] => t.armies.replace_unit(e, doc, id, &unit(id, n)?, key),
        ["remove", id, n] => t.armies.remove_unit(e, doc, id, &unit(id, n)?),
        ["strength", id, n, percent] => t.armies.set_strength(e, doc, &unit(id, n)?, percent.parse().map_err(|_| USAGE)?),
        ["own", id] => t.armies.set_own_unit(e, doc, id, ""),
        ["own", id, key] => t.armies.set_own_unit(e, doc, id, key),
        ["faction", id, key] => t.armies.give(e, doc, &places, id, &faction(key)?),
        ["name", id, ref name @ ..] => t.armies.rename(e, doc, id, 0, name.first().copied()),
        ["duplicate", id] => t.armies.duplicate(e, doc, &places, id),
        ["disband", id] => t.armies.disband(e, doc, id),
        ["delete", id] => t.armies.delete(e, doc, id),
        ["drag", x0, y0, x1, y1] => {
            use wce_editor::tool::{ViewportEvent, ViewportEventKind as K};
            let at = |x: &str, y: &str| Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?));
            let (from, to) = (at(x0, y0).ok_or(USAGE)?, at(x1, y1).ok_or(USAGE)?);
            t.set_page(Page::Campaign);
            for (kind, (x, y)) in [(K::Hover, from), (K::Press, from), (K::Drag, to), (K::Release, to)] {
                let taken = t.viewport_input(e, &ViewportEvent { kind, x, y, ..Default::default() });
                if kind == K::Press && !taken {
                    return Err(format!("no figure at pixel {x}, {y}"));
                }
            }
            let id = t.armies.selected.clone().unwrap_or_default();
            let shown = t.armies.shown(e, doc).ok_or("no start")?;
            Ok(shown.character(&id).map(|c| tell(t, c)).unwrap_or_default())
        }
        // The panel's "Place on the map", then the cursor over a pixel, or a click there.
        [how @ ("hover" | "place"), what, key, x, y] => {
            use wce_editor::tool::{ViewportEvent, ViewportEventKind as K};
            let (x, y) = x.parse().ok().zip(y.parse().ok()).ok_or(USAGE)?;
            t.armies.new = Some(New { what: what_of(what), faction: faction(key)?, general: None });
            t.set_page(Page::Campaign);
            t.armies.placing = true;
            let before = shown.characters.len();
            t.viewport_input(e, &ViewportEvent { kind: K::Hover, x, y, ..Default::default() });
            if how == "hover" {
                return Ok(String::new());
            }
            t.viewport_input(e, &ViewportEvent { kind: K::Press, x, y, ..Default::default() });
            let shown = t.armies.shown(e, doc).ok_or("no start")?;
            let made = shown.characters.iter().find(|c| Some(&c.id) == t.armies.selected.as_ref() && shown.characters.len() > before);
            made.map(|c| tell(t, c)).ok_or_else(|| "it may not start there".to_owned())
        }
        ["menu", x, y] => {
            use wce_editor::tool::{ViewportEvent, ViewportEventKind as K};
            let (x, y) = x.parse().ok().zip(y.parse().ok()).ok_or(USAGE)?;
            t.set_page(Page::Campaign);
            t.viewport_input(e, &ViewportEvent { kind: K::ContextMenu, x, y, button: 1, ..Default::default() });
            Ok(String::new())
        }
        ["panel"] => {
            t.set_page(Page::Campaign);
            Ok(String::new())
        }
        ["units"] => {
            t.armies.ui.open_units = true;
            Ok(String::new())
        }
        _ => Err(USAGE.to_owned()),
    }
}

fn what_of(kind: &str) -> What {
    match kind {
        "army" => What::Force(ForceKind::Army),
        "navy" => What::Force(ForceKind::Navy),
        kind => What::Agent(kind.to_owned()),
    }
}
