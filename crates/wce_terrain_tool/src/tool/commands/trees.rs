//! A campaign map's trees.

use wce_terrain::forest::TreeId;
use wce_terrain::trees_image::{KindEdit, TreeColour};

use super::*;

const USAGE: &str = "usage: terrain_trees [refused] [count | near <cell x> <y> <radius> | kinds [words] | get <id> | ground | wait]";

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_trees",
        USAGE.trim_start_matches("usage: "),
        "the Terrain tool: the trees of the shown campaign map (places in map cells, x right and y down; ids as `near` prints them; refused: fails unless the edit is refused)",
        |e, a| with_terrain(e, |t, e| run(t, e, a).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)),
    );
    c.add(
        "terrain_tree_kinds",
        KINDS_USAGE.trim_start_matches("usage: "),
        "the Terrain tool: the kinds of tree of the shown campaign map (its tree_database.xml), edited with their trees and trees.png",
        |e, a| with_terrain(e, |t, e| run_kinds(t, e, a).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)),
    );
}

const KINDS_USAGE: &str = "usage: terrain_tree_kinds [refused] [list | add [folder] | paint <kind> | set <kind> <colour <rrggbb> | folder <folder> | snow <folder> | removable <0|1>> | delete <kind> [into <kind>]] (a kind: its colour, rrggbb; paint: the Trees layer is painted with it)";

fn colour_of(v: &str) -> Result<[u8; 3], String> {
    let n = u32::from_str_radix(v, 16).ok().filter(|_| v.len() == 6).ok_or_else(|| KINDS_USAGE.to_owned())?;
    Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// The kinds of tree of the map's image (its `tree_database.xml`).
fn run_kinds(t: &mut TerrainTool, e: &mut Editor, a: &[String]) -> Result<String, String> {
    let args: Vec<&str> = a.iter().map(String::as_str).collect();
    let d = e.docs.find_as::<MapDocument>(t.shown).ok_or("no map shown")?;
    let kinds = d.tree_colours().ok_or("this map has no image of its trees")?.clone();
    let find = |v: &str| -> Result<usize, String> {
        let c = colour_of(v)?;
        kinds.iter().position(|k| k.colour == c).ok_or_else(|| format!("no kind is {v}"))
    };
    match args[..] {
        ["refused", ..] => match run_kinds(t, e, &a[1..]) {
            Ok(said) => Err(format!("it was not refused: {said}")),
            Err(why) => Ok(format!("refused: {why}")),
        },
        [] | ["list"] => {
            let line = |(i, k): (usize, &TreeColour)| {
                let ([r, g, b], (hexes, trees)) = (k.colour, d.tree_kind_use(i));
                let folders: Vec<&str> = k.folders.iter().map(|f| f.0.as_str()).collect();
                format!(
                    "{r:02x}{g:02x}{b:02x} {} snow {} removable {}: {hexes} hexes, {trees} trees",
                    folders.join(" + "),
                    k.snow,
                    k.removable
                )
            };
            Ok(kinds.iter().enumerate().map(line).collect::<Vec<_>>().join("\n"))
        }
        ["add"] => t.add_tree_kind(e, None),
        ["add", folder] => t.add_tree_kind(e, Some(folder)),
        ["paint", kind] => {
            let [r, g, b] = kinds[find(kind)?].colour;
            t.follow_page(e);
            if !t.set_tiles(e, Some(TilesBy::Layer(wce_terrain::LayerRole::Trees))) {
                return Err("no trees' layer".to_owned());
            }
            t.cells.colour = [r, g, b, 255];
            Ok(format!("painting {kind}"))
        }
        ["set", kind, what, value] => {
            let k = find(kind)?;
            let mut new = kinds[k].clone();
            match what {
                "colour" => new.colour = colour_of(value)?,
                "folder" => new.folders = vec![(value.to_owned(), new.folders[0].1)],
                "snow" => new.snow = value.to_owned(),
                "removable" => new.removable = value != "0",
                _ => return Err(KINDS_USAGE.to_owned()),
            }
            t.edit_tree_kind(e, k, KindEdit::To(new))
        }
        ["delete", kind] => t.edit_tree_kind(e, find(kind)?, KindEdit::Remove),
        ["delete", kind, "into", other] => t.edit_tree_kind(e, find(kind)?, KindEdit::Into(find(other)?)),
        _ => Err(KINDS_USAGE.to_owned()),
    }
}

fn id_of(v: &str) -> Result<TreeId, String> {
    let (kind, tree) = v.split_once(':').ok_or_else(|| USAGE.to_owned())?;
    let number = |v: &str| v.parse().map_err(|_| USAGE.to_owned());
    Ok(TreeId { kind: number(kind)?, tree: number(tree)? })
}

/// The kinds that have every one of the words.
fn kinds(t: &mut TerrainTool, e: &Editor, words: &[&str]) -> Result<Vec<String>, String> {
    let forest = e.docs.find_as::<MapDocument>(t.shown).and_then(|d| d.forest()).ok_or("this map has no trees that can be edited")?;
    let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    Ok(t.trees.known_models(e, &forest.clone()).into_iter().filter(|m| wce_editor::pickers::matches(m, &words)).collect())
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
    let args: Vec<&str> = a.iter().map(String::as_str).collect();
    let number = |v: &str| v.parse::<f64>().map_err(|_| USAGE.to_owned());
    let document = |e: &Editor| e.docs.find_as::<MapDocument>(doc).and_then(|d| d.forest()).cloned();
    let forest = document(e).ok_or("this map has no trees that can be edited")?;
    let line = |e: &Editor, id: TreeId| -> Result<String, String> {
        let forest = document(e).ok_or("no trees")?;
        let tr = *forest.tree(id).ok_or_else(|| format!("no tree {}:{}", id.kind, id.tree))?;
        let d = e.docs.find_as::<MapDocument>(doc).ok_or("no map shown")?;
        let (x, z) = d.tree_in_view(&forest, tr.at);
        let shown = (f64::from(tr.at[1]) + d.lift_at(&forest, tr.at)) / d.terry_frame.unit;
        Ok(format!(
            "{}:{} {} at {:?}, turn {}, seasons {}, removable {}; {:.1} over the drawn ground",
            id.kind,
            id.tree,
            forest.kinds[id.kind as usize].model(),
            tr.at,
            tr.turn,
            tr.seasons,
            tr.removable,
            shown - f64::from(t.view.ground_at(x, z)),
        ))
    };

    match args[..] {
        [] | ["count"] => Ok(format!("{} trees of {} models; {} drawn", forest.standing(), forest.kinds.len(), t.props.tree_count())),
        ["wait"] => {
            t.props.follow_land(e, doc, true);
            Ok("the land under the trees is known".to_owned())
        }
        ["near", x, y, r] => {
            let trees = t.props.trees(doc).ok_or("the trees are not drawn yet")?;
            let found: Vec<TreeId> = trees.near(number(x)? as f32, number(y)? as f32, number(r)? as f32).collect();
            let lines: Result<Vec<String>, String> = found.iter().take(12).map(|&id| line(e, id)).collect();
            Ok(format!("{} trees\n{}", found.len(), lines?.join("\n")))
        }
        ["kinds", ref words @ ..] => {
            let found = kinds(t, e, words)?;
            Ok(format!("{} kinds\n{}", found.len(), found.iter().take(100).cloned().collect::<Vec<_>>().join("\n")))
        }
        ["ground"] => t.trees_to_ground(e),
        ["get", id] => line(e, id_of(id)?),
        _ => Err(USAGE.to_owned()),
    }
}
