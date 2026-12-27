//! A campaign map's trees.

use wce_terrain::forest::TreeId;
use wce_terrain_editor::forest::{item_tree, tree_item};

use super::*;
use crate::trees::{Act, Land};

const USAGE: &str = "usage: terrain_trees [refused] [count | near <cell x> <y> <radius> | kinds [words] | choose <words, every kind that has them>|none | set <radius|spacing> <cells> | set <removable|chosen_only> <0|1> | set seasons <bits> | plant <cell x> <y> | paint|thin|clear <cell x> <y> [<x> <y> ...] | select <id> ... | delete <id> ... | move <id> <east> <north> | turn <id> <sixths> | model <id> <words> | ground <id> ... | look <id> | get <id> | act <select|plant|paint|thin|clear> | wait]";

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_trees",
        USAGE.trim_start_matches("usage: "),
        "the Terrain tool: the trees of the shown campaign map (places in map cells, x right and y down; ids as `near` prints them; refused: fails unless the edit is refused)",
        |e, a| with_terrain(e, |t, e| run(t, e, a).map_or_else(|err| CommandResult::fail(&err), CommandResult::success)),
    );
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
    let known = if let ["model", _, words @ ..] = &args[..] { kinds(t, e, words)? } else { vec![] };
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
        ["choose", "none"] => {
            t.trees.models.clear();
            Ok("no kinds chosen".to_owned())
        }
        ["choose", ref words @ ..] => {
            let found = kinds(t, e, words)?;
            let n = found.len();
            t.trees.models.extend(found);
            if n == 0 { Err("no kind has these words".to_owned()) } else { Ok(format!("{} kinds chosen", t.trees.models.len())) }
        }
        ["set", what, value] => {
            let v = number(value)?;
            match what {
                "radius" => t.trees.radius = v as f32,
                "spacing" => t.trees.spacing = (v as f32).max(0.1),
                "removable" => t.trees.removable = v != 0.0,
                "chosen_only" => t.trees.chosen_only = v != 0.0,
                "seasons" => t.trees.seasons = v as u8,
                _ => return Err(USAGE.to_owned()),
            }
            Ok(format!("{what} {value}"))
        }
        ["act", act] => {
            t.set_page(crate::tool::Page::Entities);
            t.trees.on = true;
            t.trees.act = match act {
                "select" => Act::Select,
                "plant" => Act::Plant,
                "paint" => Act::Paint,
                "thin" => Act::Thin,
                "clear" => Act::Clear,
                _ => return Err(USAGE.to_owned()),
            };
            Ok(format!("the trees' page: {act}"))
        }
        [act @ ("plant" | "paint" | "thin" | "clear"), ref at @ ..] if at.len() >= 2 && at.len() % 2 == 0 => {
            let at: Vec<f64> = at.iter().map(|v| number(v)).collect::<Result<_, _>>()?;
            let (frame, view) = (t.view.frame().ok_or("no map shown")?, &t.view);
            let ground = |x: f64, z: f64| view.ground_at(x, z);
            let trees = t.props.trees(doc).ok_or("the trees are not drawn yet")?;
            let land = Land { frame: &frame, trees, ground: &ground };
            if act == "plant" {
                let id = t.trees.plant(e, doc, &land, (at[0], at[1]))?;
                return line(e, id);
            }
            let was = std::mem::replace(
                &mut t.trees.act,
                match act {
                    "paint" => Act::Paint,
                    "thin" => Act::Thin,
                    _ => Act::Clear,
                },
            );
            t.trees.begin();
            let done = at.chunks(2).try_for_each(|c| t.trees.dab_to(e, doc, &land, (c[0], c[1])));
            t.trees.end(e, doc);
            t.trees.act = was;
            done?;
            Ok(format!("{} trees, {} before", document(e).map_or(0, |f| f.standing()), forest.standing()))
        }
        ["select", ref ids @ ..] => {
            let ids: Vec<u64> = ids.iter().map(|v| id_of(v).map(tree_item)).collect::<Result<_, _>>()?;
            crate::terry_ui::select(e, doc, &ids);
            Ok(format!("{} selected", ids.len()))
        }
        ["selected"] => {
            let ids: Vec<TreeId> = e.selection.items().iter().filter_map(|s| item_tree(s.item)).collect();
            Ok(ids.iter().map(|&id| line(e, id)).collect::<Result<Vec<_>, _>>()?.join("\n"))
        }
        ["delete", ref ids @ ..] => {
            let ids: Vec<TreeId> = ids.iter().map(|v| id_of(v)).collect::<Result<_, _>>()?;
            let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
            d.delete_trees(&ids).map(|n| format!("{n} deleted"))
        }
        ["ground", ref ids @ ..] => {
            let ids: Vec<u64> = ids.iter().map(|v| id_of(v).map(tree_item)).collect::<Result<_, _>>()?;
            let (view, d) = (&t.view, e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?);
            d.put_down(&ids, &|x, z| view.ground_at(x, z)).map(|n| format!("{n} on the ground"))
        }
        ["model", id, ..] => {
            let [model] = &known[..] else { return Err(format!("{} kinds have these words", known.len())) };
            let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
            let new = d.set_tree_models(&[id_of(id)?], model)?;
            line(e, new[0])
        }
        ["move", id, east, north] => {
            let (id, u) = (id_of(id)?, e.docs.find_as::<MapDocument>(doc).ok_or("no map shown")?.terry_frame);
            let mut m = wce_foundation::math::Float4x4::IDENTITY;
            (m.m[0][3], m.m[2][3]) = ((number(east)? / u.unit) as f32, (number(north)? / u.unit * u.z_stretch) as f32);
            transform(e, doc, id, &m)?;
            line(e, id)
        }
        ["turn", id, sixths] => {
            let id = id_of(id)?;
            let item = wce_scene::render_scene::SourceRef { doc, item: tree_item(id) };
            let at = e.docs.find(doc).and_then(|d| d.item_transform(item)).ok_or("no such tree")?;
            let (s, c) = (number(sixths)? * std::f64::consts::FRAC_PI_3).sin_cos();
            // About the tree itself, as the gizmo turns it.
            let place = |x: f32, y: f32, z: f32| {
                let mut m = wce_foundation::math::Float4x4::IDENTITY;
                (m.m[0][3], m.m[1][3], m.m[2][3]) = (x, y, z);
                m
            };
            let (x, y, z) = (at.m[0][3], at.m[1][3], at.m[2][3]);
            let mut turn = wce_foundation::math::Float4x4::IDENTITY;
            (turn.m[0][0], turn.m[0][2], turn.m[2][0], turn.m[2][2]) = (c as f32, s as f32, -s as f32, c as f32);
            transform(e, doc, id, &(place(x, y, z) * turn * place(-x, -y, -z)))?;
            line(e, id)
        }
        ["look", id] => {
            let item = tree_item(id_of(id)?);
            crate::terry_ui::select(e, doc, &[item]);
            t.terry.ui.look_at = Some(item);
            Ok("selected, the camera on it".to_owned())
        }
        ["get", id] => line(e, id_of(id)?),
        _ => Err(USAGE.to_owned()),
    }
}

/// One whole drag of the gizmo.
fn transform(
    e: &mut Editor,
    doc: wce_scene::render_scene::DocumentId,
    id: TreeId,
    m: &wce_foundation::math::Float4x4,
) -> Result<(), String> {
    static DRAGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0x7e57_0001_0000);
    let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
    let drag = DRAGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    wce_editor_core::document::Document::transform_items(d, &[wce_scene::render_scene::SourceRef { doc, item: tree_item(id) }], m, drag);
    d.end_forest_stroke();
    Ok(())
}
