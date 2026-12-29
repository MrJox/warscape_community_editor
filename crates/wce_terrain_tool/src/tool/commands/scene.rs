//! The Scene and Create panels.

use wce_terrain_editor::forest::item_tree;

use super::*;
use crate::outline::{At, KINDS, heading_key};

const SCENE: &str =
    "usage: terrain_scene [rows [from] | filter [words] | open|close <words> | type <n> <0|1> | hide|show|lock|unlock <words> | selected]";

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_scene",
        SCENE.trim_start_matches("usage: "),
        "the Terrain tool's Scene panel: its rows, its search, what is hidden and locked (the words: the first row whose name has them)",
        |e, a| with_terrain(e, |t, e| scene(t, e, a).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)),
    );
    c.add(
        "terrain_make",
        "terrain_make stop | <words>",
        "the Terrain tool's Create panel: starts placing the one entry with the words (its path's or name's)",
        |e, a| {
            with_terrain(e, |t, e| {
                if a.first().is_some_and(|v| v == "stop") {
                    t.stop_making(e);
                    return CommandResult::success("");
                }
                t.give_rules(e);
                t.make_by_name(e, a).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)
            })
        },
    );
}

fn scene(t: &mut TerrainTool, e: &mut Editor, a: &[String]) -> Result<String, String> {
    let d = e.docs.find_as::<MapDocument>(t.shown).ok_or("no map shown")?;
    let o = &mut t.outline;
    o.follow(t.shown, d);
    o.arrange(d);
    let name = |o: &crate::outline::Outline, at: At| match at {
        At::Head(h) => (heading_key(h), o.head_name(h).to_owned()),
        At::Item(id) => (id, o.label(d, id).into_owned()),
    };
    let find = |o: &crate::outline::Outline, words: &[String]| {
        let words = words.join(" ").to_lowercase();
        let rows = (0..o.len()).filter_map(|i| o.at(i)).map(|(at, _)| name(o, at));
        rows.into_iter().find(|(_, n)| n.to_lowercase().contains(&words)).map(|r| r.0).ok_or("no row has these words")
    };
    match a {
        [] => Ok(format!("{} rows", o.len())),
        [what] if what == "selected" => {
            let ids = e.selection.items().iter().map(|s| match item_tree(s.item) {
                Some(id) => format!("{}:{}", id.kind, id.tree),
                None => format!("{:x}", s.item),
            });
            Ok(format!("{} selected: {}", e.selection.items().len(), ids.take(8).collect::<Vec<_>>().join(" ")))
        }
        [what, rest @ ..] if what == "rows" => {
            let from = rest.first().and_then(|v| v.parse().ok()).unwrap_or(0);
            let rows = (from..o.len()).take(30).filter_map(|i| o.at(i));
            let text = rows.map(|(at, depth)| {
                let (key, name) = name(o, at);
                let seen = if o.shows(key) { "" } else { "  hidden" };
                format!("{}{name} ({}){seen}", "  ".repeat(depth), o.holds(d, at))
            });
            Ok(format!("{} rows\n{}", o.len(), text.collect::<Vec<_>>().join("\n")))
        }
        [what, words @ ..] if what == "filter" => {
            o.filter = words.join(" ");
            o.arrange(d);
            Ok(format!("{} rows", o.len()))
        }
        [what, kind, on] if what == "type" => {
            let kind = kind.parse().ok().filter(|k| *k < KINDS.len()).ok_or(SCENE)?;
            o.show_type(kind, on != "0");
            Ok(format!("{} {}", KINDS[kind].name, if on == "0" { "hidden" } else { "shown" }))
        }
        [what, words @ ..] if ["open", "close", "hide", "show", "lock", "unlock"].contains(&what.as_str()) => {
            let key = find(o, words)?;
            match what.as_str() {
                "open" | "close" => o.open(key, what == "open"),
                "hide" | "show" => o.show(d, &[key], what == "show"),
                _ => o.unlock(d, &[key], what == "unlock"),
            }
            Ok(String::new())
        }
        _ => Err(SCENE.to_owned()),
    }
}
