//! The settlements of a campaign's start.

use wce_terrain::campaign_settlements::{Number, Slot, TableSettlement};

use wce_terrain_io::attila::map_source::edits::Part;

use super::*;
use crate::provinces::Named;

const USAGE: &str = "usage: terrain_settlement [refused] [list [words] | show <region> | choices <region> <main|port|slot n> | select <region> | look <region> | owner <region> <faction|nobody> | capital <region> | building <region> <main|port|slot n> [building] | convert <region> | number <region> <order|growth|fertility|wealth|slaves> <value> | religion <region> <religion> <percent> | template <region> <secondary|port> <template> | rename <region> <settlement|region|province> [name] | province <region> <province> | new_province <region> [name] | provinces [words] | click <pixel x> <y> | where <region> | move <region> <town|port|slot n> <column> <row> | drag <region> <town|port|slot n> <column> <row> | paint <region> <column> <row> <radius> | at <column> <row> | create <column> <row> [port] [faction] [name] | place <column> <row> [name] | heirs <region> | delete <region> [heir] | wait]";

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_settlement",
        USAGE.trim_start_matches("usage: "),
        "the Terrain tool: the settlements of a campaign's start edited as tables, as its panels do (slot: from 1; wait: until the view shows the edits; move: on the map; drag: as with the gizmo; create: without a faction (-), whose the land is; place: as the panel's button and a click do; refused: fails unless the edit is refused)",
        |e, a| with_terrain(e, |t, e| run(t, e, a).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)),
    );
}

fn slot_of(name: &str) -> Result<Slot, String> {
    match name {
        "main" => Ok(Slot::Main),
        "port" => Ok(Slot::Port),
        n => n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|n| *n < 5).map(Slot::Other).ok_or_else(|| USAGE.to_owned()),
    }
}

fn part_of(name: &str) -> Result<Part, String> {
    match slot_of(if name == "town" { "main" } else { name })? {
        Slot::Main => Ok(Part::Town),
        Slot::Port => Ok(Part::Port),
        Slot::Other(i) => Ok(Part::Slot(i)),
    }
}

fn run(t: &mut TerrainTool, e: &mut Editor, a: &[String]) -> Result<String, String> {
    if let [first, rest @ ..] = a
        && first == "refused"
    {
        return match run(t, e, rest) {
            Ok(said) => Err(format!("it was not refused: {said}")),
            Err(why) => Ok(format!("refused: {why}")),
        };
    }

    let doc = t.shown;
    t.settlements.poll_estates(e, true);
    if !t.figures.wait(std::time::Duration::from_secs(60)) {
        return Err("the campaign's start is still being read".to_owned());
    }
    let shown = t.armies.shown(e, doc).ok_or("the campaign's start is not edited as tables")?;
    let places = t.figures.places().ok_or("the map's places are not read")?;
    let table = t.settlements.table(e, doc).ok_or("the campaign's start is not read")?;
    let args: Vec<&str> = a.iter().map(String::as_str).collect();
    let known = |region: &str| table.of(region).ok_or_else(|| format!("no settlement of {region}"));
    let lands = t.settlements.lands(e, doc);
    let line = |s: &TableSettlement| {
        let owner = shown.factions.get(&s.owner).map_or("nobody", String::as_str);
        let province = lands.province_of(&s.region).map_or("no province".to_owned(), |p| lands.province(p));
        let capital = if s.capital { ", its capital" } else { "" };
        format!("{} {} ({province}) of {owner}{capital}", s.region, lands.settlement(&s.region, &s.region_id))
    };

    match args[..] {
        [] | ["list", ..] => {
            let words: Vec<String> = args.iter().skip(1).map(|w| w.to_lowercase()).collect();
            let found: Vec<String> = table.all.iter().map(&line).filter(|l| wce_editor::pickers::matches(l, &words)).collect();
            Ok(format!("{} found\n{}", found.len(), found.join("\n")))
        }
        ["show", region] => {
            let s = known(region)?;
            let (port, others) = places.slot_counts(region);
            let numbers: Vec<String> =
                Number::ALL.iter().zip(s.numbers).map(|(n, v)| format!("{} {v}", crate::settlements_ui::number_name(*n))).collect();
            let religions: Vec<String> = s.religions.iter().map(|(r, p)| format!("{r} {p} %")).collect();
            let others_built: Vec<&str> = s.others.iter().take(others).map(String::as_str).collect();
            let mut templates: Vec<String> = s.templates.iter().map(|(k, v)| format!("{k} {v}")).collect();
            templates.sort();
            Ok(format!(
                "{}; main {}; port {}; slots {others_built:?}; {} its owner can't have; {}; {}; {}",
                line(s),
                s.main,
                if port { s.port.as_str() } else { "none on the map" },
                t.settlements.foreign(&table, &shown, s).len(),
                numbers.join(", "),
                religions.join(", "),
                templates.join(", ")
            ))
        }
        ["choices", region, slot] => {
            let s = known(region)?;
            let template = s.templates.get(slot_of(slot)?.kind()).map_or("", String::as_str);
            let found = t.settlements.estates.for_slot(table.builder(&shown, s), template);
            Ok(format!("{} found\n{}", found.len(), found.iter().map(|b| b.key.as_str()).collect::<Vec<_>>().join("\n")))
        }
        ["select", region] => {
            known(region)?;
            t.set_page(Page::Campaign);
            (t.settlements.selected, t.armies.selected) = (Some(region.to_owned()), None);
            t.armies.ui.list = crate::armies_ui::Listed::Settlements;
            Ok(format!("{region} selected"))
        }
        ["look", region] => {
            known(region)?;
            t.settlements.look_at = Some(region.to_owned());
            t.look_at_character(e);
            Ok(String::new())
        }
        ["owner", region, "nobody"] => t.settlements.give(e, doc, &shown, &places, region, ""),
        ["owner", region, key] => {
            let id = shown.factions.iter().find(|(_, k)| *k == key).map(|(id, _)| id.clone());
            t.settlements.give(e, doc, &shown, &places, region, &id.ok_or_else(|| format!("no faction {key} in the start"))?)
        }
        ["capital", region] => t.settlements.make_capital(e, doc, region),
        ["building", region, slot] => t.settlements.build(e, doc, &shown, &places, region, slot_of(slot)?, ""),
        ["building", region, slot, key] => t.settlements.build(e, doc, &shown, &places, region, slot_of(slot)?, key),
        ["convert", region] => t.settlements.convert(e, doc, &shown, region),
        ["number", region, number, value] => {
            let names = ["order", "growth", "fertility", "wealth", "slaves"];
            let all = [Number::PublicOrder, Number::Growth, Number::Fertility, Number::Wealth, Number::Slaves];
            let n = names.iter().position(|n| *n == number).ok_or(USAGE)?;
            t.settlements.set_number(e, doc, region, all[n], value.parse().map_err(|_| USAGE)?)
        }
        ["religion", region, religion, percent] => {
            t.settlements.set_religion(e, doc, region, religion, percent.parse().map_err(|_| USAGE)?)
        }
        ["template", region, kind, template] => t.settlements.set_template(e, doc, &shown, region, kind, template),
        ["rename", region, what, ref name @ ..] => {
            let what = match what {
                "settlement" => Named::Settlement,
                "region" => Named::Region,
                "province" => Named::Province,
                _ => return Err(USAGE.to_owned()),
            };
            t.settlements.rename(e, doc, region, what, &name.join(" "))
        }
        ["province", region, province] => t.settlements.move_to_province(e, doc, region, province),
        ["new_province", region, ref name @ ..] => t.settlements.make_province(e, doc, region, &name.join(" ")),
        ["provinces", ..] => {
            let words: Vec<String> = args.iter().skip(1).map(|w| w.to_lowercase()).collect();
            let regions = |p: &str| {
                let of = crate::provinces::settlements_of(&table, &lands, p);
                of.iter().map(|s| lands.region(&s.region)).collect::<Vec<_>>().join(", ")
            };
            let all = crate::provinces::provinces_of(&table, &lands);
            let found: Vec<String> = all
                .keys()
                .map(|p| format!("{p} {}: {}", lands.province(p), regions(p)))
                .filter(|l| wce_editor::pickers::matches(l, &words))
                .collect();
            Ok(format!("{} found\n{}", found.len(), found.join("\n")))
        }
        ["click", x, y] => {
            use wce_editor::tool::{ViewportEvent, ViewportEventKind as K};
            let (x, y) = x.parse().ok().zip(y.parse().ok()).ok_or(USAGE)?;
            t.set_page(Page::Campaign);
            t.viewport_input(e, &ViewportEvent { kind: K::Click, x, y, ..Default::default() });
            Ok(t.settlements.selected.clone().unwrap_or_else(|| "no settlement there".to_owned()))
        }
        ["where", region] => {
            t.settle_hexes(e, std::time::Duration::from_secs(100))?;
            let parts = crate::settlements::Settlements::parts_on_map(e, doc, region);
            let said = parts.iter().map(|(p, at)| format!("{} {}, {}", crate::towns::part_name(*p), at.0, at.1));
            Ok(said.collect::<Vec<_>>().join("; "))
        }
        ["at", x, y] => {
            t.settle_hexes(e, std::time::Duration::from_secs(100))?;
            let (x, y): (u32, u32) = x.parse().ok().zip(y.parse().ok()).ok_or(USAGE)?;
            let m = e.docs.find_as::<MapDocument>(doc).and_then(|d| d.hexes()).ok_or("no map")?;
            let region = (x < m.width && y < m.height).then(|| m.cells[(y * m.width + x) as usize].region()).flatten();
            Ok(region.and_then(|r| m.regions().nth(r as usize)).map_or("no region", String::as_str).to_owned())
        }
        // One stroke of the brush, with its events.
        ["paint", region, x, y, radius] => {
            use wce_editor::tool::{ViewportEvent, ViewportEventKind as K};
            t.settle_hexes(e, std::time::Duration::from_secs(100))?;
            let to = x.parse().ok().zip(y.parse().ok()).ok_or(USAGE)?;
            let b = &mut t.settlements.borders;
            (b.on, b.radius) = (true, radius.parse().map_err(|_| USAGE)?);
            let mut send = |kind| b.input(e, doc, &ViewportEvent { kind, ..Default::default() }, Some(to), Some(region), &lands);
            send(K::Press).or_else(|| send(K::Drag)).or_else(|| send(K::Release)).unwrap_or_else(|| Ok("nothing changed".to_owned()))
        }
        [how @ ("move" | "drag"), region, part, x, y] => {
            t.settle_hexes(e, std::time::Duration::from_secs(100))?;
            let to = x.parse().ok().zip(y.parse().ok()).ok_or(USAGE)?;
            if how == "move" {
                return t.settlements.move_part(e, doc, &shown, &places, region, part_of(part)?, to);
            }
            t.drag_town(e, region, part_of(part)?, to)
        }
        ["create", x, y, ref rest @ ..] => {
            use crate::founding::Wanted;
            t.settle_hexes(e, std::time::Duration::from_secs(100))?;
            let at = x.parse().ok().zip(y.parse().ok()).ok_or(USAGE)?;
            let port = rest.first() == Some(&"port");
            let rest = &rest[usize::from(port)..];
            let owner = match rest.first() {
                None | Some(&"-") => None,
                Some(key) => {
                    let id = shown.factions.iter().find(|(_, k)| k == key).map(|(id, _)| id.clone());
                    Some(id.ok_or_else(|| format!("no faction {key} in the start"))?)
                }
            };
            let wanted = Wanted { name: rest.iter().skip(1).copied().collect::<Vec<_>>().join(" "), owner, port };
            t.settlements.create(e, doc, &shown, &places, &wanted, at)
        }
        ["place", x, y, ref name @ ..] => {
            use wce_editor::tool::{ViewportEvent, ViewportEventKind as K};
            t.settle_hexes(e, std::time::Duration::from_secs(100))?;
            let at = x.parse().ok().zip(y.parse().ok()).ok_or(USAGE)?;
            t.set_page(Page::Campaign);
            t.armies.ui.list = crate::armies_ui::Listed::Settlements;
            (t.settlements.making.placing, t.settlements.making.wanted.name) = (true, name.join(" "));
            let mut send =
                |kind| t.settlements.placing_input(e, doc, &shown, &places, &ViewportEvent { kind, ..Default::default() }, Some(at));
            send(K::Hover).or_else(|| send(K::Press)).ok_or("nothing was placed")?
        }
        ["heirs", region] => {
            t.settle_hexes(e, std::time::Duration::from_secs(100))?;
            Ok(t.settlements.heirs(e, doc, region).join(", "))
        }
        ["delete", region, ref heir @ ..] => {
            t.settle_hexes(e, std::time::Duration::from_secs(100))?;
            known(region)?;
            let heir = heir.first().map(|h| (*h).to_owned()).or_else(|| t.settlements.heir(e, doc, region));
            t.settlements.delete(e, doc, &places, region, &heir.ok_or("no region to have its land")?)
        }
        ["wait"] => t.settle_settlements(e, std::time::Duration::from_secs(60)),
        _ => Err(USAGE.to_owned()),
    }
}
