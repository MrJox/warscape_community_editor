//! What the objects of a building's scene are, by their names (the building scripts of 3ds Max and the Blender add-on give them these):
//!
//! | Name | What it is |
//! |---|---|
//! | `piece01_destruct01_lod01` | the drawn model: a letter after the piece's number (`piece01a`) is a part of the same piece; `gate_closed_lod01` and `gate_open_lod01` are the gate's |
//! | `piece01_destruct01_collision3d` | what can be hit and climbed; `collision3d_gate_closed`, `collision3d_gate_ajar` the gate's |
//! | `piece01_destruct01_<anything else>` | lines, platforms and the like ([`super::logic`]) |
//! | `EFline_piece01_destruct01_line01`, `DockingLine_...` | where soldiers stand and ladders dock, in the object's properties |
//! | `building_piece01_destruct01_anim` | a part of a collapse or of a moving gate ([`super::clip`]) |
//! | `region_zone01` | a line around a defence zone |
//! | `flag` | the capture flag's place |

use std::collections::BTreeMap;

use wce_formats::cas2::{Cas2File, Cas2Lines, Cas2Mesh, Cas2Object};

use crate::geometry::{Matrix, world};
use crate::problem::Problem;

#[derive(Clone, Copy)]
pub enum Shape<'a> {
    Mesh(&'a Cas2Mesh),
    Lines(&'a Cas2Lines),
}

/// An object of the scene.
pub struct Item<'a> {
    /// Its scene node; also its number in the logic file.
    pub node: usize,
    pub name: &'a str,

    /// The name after the piece and level, in lower case (`outline01_hard`).
    pub role: String,
    pub object: &'a Cas2Object,
    pub shape: Shape<'a>,

    /// Its transform in the scene.
    pub place: Matrix,
}

impl<'a> Item<'a> {
    pub fn mesh(&self) -> Option<&'a Cas2Mesh> {
        match self.shape {
            Shape::Mesh(m) => Some(m),
            Shape::Lines(_) => None,
        }
    }
}

/// A piece at a damage level.
#[derive(Default)]
pub struct Level<'a> {
    pub items: Vec<Item<'a>>,

    /// The levels of detail of the drawn models: by the model's ending (``, `_gate_closed`), then the level's number.
    pub models: BTreeMap<&'static str, BTreeMap<u32, Vec<Item<'a>>>>,
}

/// The scene, sorted.
#[derive(Default)]
pub struct Parts<'a> {
    /// Each piece (`piece01`) and its levels (`destruct01`), the pieces in the order they come in.
    pub pieces: Vec<(String, BTreeMap<String, Level<'a>>)>,

    /// Each clip (`piece01_destruct01_anim`) and its moving parts.
    pub clips: Vec<(String, Vec<Item<'a>>)>,
    pub zones: Vec<Item<'a>>,
    pub flag: Option<Item<'a>>,
}

/// Takes `word` and the digits after it off a text.
fn numbered<'t>(text: &'t str, word: &str) -> Option<(&'t str, &'t str)> {
    let digits = text.strip_prefix(word)?;
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    (end > 0).then(|| (&text[..word.len() + end], &digits[end..]))
}

/// The piece and the level of a name in lower case, and what is after them.
pub fn split(name: &str) -> Option<(&str, &str, &str)> {
    let (piece, rest) = numbered(name, "piece")?;
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_lowercase()).strip_prefix('_')?;
    let (level, rest) = numbered(rest, "destruct")?;
    Some((piece, level, rest.strip_prefix('_').unwrap_or(rest)))
}

/// The ending of the model file and the level of detail of a drawn mesh.
fn drawn(role: &str) -> Option<(&'static str, u32)> {
    let (what, number) = role.rsplit_once("lod")?;
    let ending = match what {
        "" | "boiling_oil_" => "",
        "gate_closed_" => "_gate_closed",
        "gate_open_" => "_gate_open",
        _ => return None,
    };
    Some((ending, number.parse().ok()?))
}

/// The scene's objects by what their names say. Those that say nothing are left out, with a warning.
pub fn sort<'a>(scene: &'a Cas2File, problems: &mut Vec<Problem>) -> Parts<'a> {
    let meshes = scene.meshes.iter().map(|m| (&m.object, Shape::Mesh(m)));
    let lines = scene.lines.iter().map(|l| (&l.object, Shape::Lines(l)));
    let skinned = scene.skinned.iter().map(|s| (&s.mesh.object, Shape::Mesh(&s.mesh)));
    let mut items: Vec<Item<'a>> = vec![];
    for (object, shape) in meshes.chain(lines).chain(skinned) {
        // The object's number is its node's; an exporter that numbers otherwise still has the names.
        let id = object.id as usize;
        let named = |i: usize| scene.nodes.get(i).is_some_and(|n| n.name == object.name);
        let node = if named(id) { id } else { (0..scene.nodes.len()).find(|&i| named(i)).unwrap_or(0) };
        items.push(Item { node, name: &object.name, role: String::new(), object, shape, place: world(&scene.nodes, node) });
    }

    items.sort_by_key(|i| i.node);
    let mut out = Parts::default();
    let mut unknown = vec![];
    for mut item in items {
        let name = item.name.trim().to_ascii_lowercase();
        if let Some(clip) = name.strip_prefix("building_").filter(|c| c.ends_with("_anim") && split(c).is_some()) {
            match out.clips.iter_mut().find(|c| c.0 == clip) {
                Some(c) => c.1.push(item),
                None => out.clips.push((clip.to_owned(), vec![item])),
            }

            continue;
        }

        if name == "flag" {
            out.flag.get_or_insert(item);
            continue;
        }

        if name.starts_with("region_zone") {
            out.zones.push(item);
            continue;
        }

        let (prefix, rest) = ["efline_", "dockingline_"].iter().find_map(|p| Some((*p, name.strip_prefix(p)?))).unwrap_or(("", &name));
        let Some((piece, level, role)) = split(rest) else {
            unknown.push(item.name);
            continue;
        };
        item.role = format!("{prefix}{role}");
        if !out.pieces.iter().any(|p| p.0 == piece) {
            out.pieces.push((piece.to_owned(), BTreeMap::new()));
        }

        let levels = &mut out.pieces.iter_mut().find(|p| p.0 == piece).expect("just added").1;
        let level = levels.entry(level.to_owned()).or_default();
        match drawn(&item.role) {
            Some((ending, number)) => level.models.entry(ending).or_default().entry(number).or_default().push(item),
            None => level.items.push(item),
        }
    }

    // A piece comes in with its collision and its lines, not with what is drawn.
    let first = |levels: &BTreeMap<String, Level<'a>>| levels.values().flat_map(|l| &l.items).map(|i| i.node).min().unwrap_or(usize::MAX);
    out.pieces.sort_by_key(|p| first(&p.1));
    if !unknown.is_empty() {
        let more = if unknown.len() > 5 { format!(" and {} more", unknown.len() - 5) } else { String::new() };
        unknown.truncate(5);
        problems.push(Problem::warning(format!(
            "left out, as their names don't say what they are: {}{more}. A building's drawn mesh is called piece01_destruct01_lod01.",
            unknown.join(", ")
        )));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_piece_level_and_role() {
        assert_eq!(split("piece01a_destruct02_lod03"), Some(("piece01", "destruct02", "lod03")));
        assert_eq!(split("piece1_destruct1"), Some(("piece1", "destruct1", "")));
        assert_eq!(split("piece_destruct01_lod01"), None);
        assert_eq!(split("box01"), None);
        assert_eq!(drawn("lod01"), Some(("", 1)));
        assert_eq!(drawn("gate_open_lod02"), Some(("_gate_open", 2)));
        assert_eq!(drawn("collision3d"), None);
        assert_eq!(drawn("explod"), None);
    }
}
