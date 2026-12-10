//! Procedural walls in a tile.ted scene (docs/plans/procedural_walls.md): what the editor and the exporter share. A `WceWallSpline` is
//! stored like the polygons (a `<points>` list, `polygon_closed="0"`) with `wall_base`, `wall_tolerance`, `wall_flip` and its points'
//! `sharp`. Scene units throughout (the models' units; the height map's metres are the scene's y).

use wce_foundation::math::Double3;
use wce_tile::properties::parse_bool;
use wce_tile::ted_scene::TedScene;
use wce_tile::world_transform::{euler_matrix, set_world_position, set_world_rotation, world_transform};

use crate::pieces::{Piece, door_pieces};
use crate::profile::{Profile, profile};
use crate::solver::{Plan, WallInput, solve};

pub use wce_tile::new_instances::WALL_SPLINE;

/// The base a wall without (or with an unknown) `wall_base` uses.
pub const DEFAULT_BASE: &str = "barbarian_fort_straight";

/// An end within this of a building's end is attached to it (scene units, horizontally).
pub const ATTACH: f64 = 0.5;

/// A fort building's end a wall can attach to: the building element and the end (its y is the level the building stands on); the
/// building's x axis (x, z: the normal of its end faces) and its outer side (its -z axis).
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    pub elem: usize,
    pub key: String,
    pub at: [f64; 3],
    pub axis: [f64; 2],
    pub outer: [f64; 2],
}

/// A wall's layout and what it was made from.
#[derive(Clone, Debug)]
pub struct WallLayout {
    pub plan: Plan,
    pub profile: &'static Profile,

    /// The building end each end of the wall is attached to.
    pub ends: [Option<Anchor>; 2],
}

/// The procedural walls of a scene (*Procedural* on), in document order: what the generator, the exports' lowering and Generate SiegeAI
/// read. A wall of kit pieces (*Procedural* off, docs/plans/kit_walls.md) is not one of them.
pub fn walls(scene: &TedScene) -> Vec<usize> {
    scene.find_all(WALL_SPLINE).into_iter().filter(|&e| is_procedural(scene, e)).collect()
}

/// Every wall of a scene, both kinds, in document order.
pub fn all_walls(scene: &TedScene) -> Vec<usize> {
    scene.find_all(WALL_SPLINE)
}

/// What a kit wall is known by (its height layer, its export): its `wall_id`, the n-th wall of an id after the first `<id>.<n>` in the
/// document's order (a copied wall keeps its id). `None` without an id.
pub fn wall_key(scene: &TedScene, elem: usize) -> Option<String> {
    let id_of = |e: usize| scene.get(e, wce_tile::new_instances::WALL_ID).and_then(|v| v.trim().parse::<u32>().ok()).filter(|&i| i > 0);
    let id = id_of(elem)?;
    let n = all_walls(scene).into_iter().take_while(|&e| e != elem).filter(|&e| id_of(e) == Some(id)).count();
    Some(if n == 0 { id.to_string() } else { format!("{id}.{n}") })
}

/// Whether a wall is procedural: its *Procedural* checkbox (`wall_procedural`), on when it does not say (a wall from before it).
pub fn is_procedural(scene: &TedScene, elem: usize) -> bool {
    wce_tile::new_instances::wall_procedural(scene.get(elem, wce_tile::new_instances::WALL_PROCEDURAL).as_deref())
}

/// The ends of the fort buildings (`*_fort_*` keys, not generated ones), through the instance's transform: their frame's x extent
/// (`extent(key)`: the logic file's box) at z = 0; but a building with a joint that does not face along its x axis (a corner, a corner
/// tower, a turn: `joints(key)`, `kit::joints`) has its joints, each with its own way out and outer side, set on the frame line as a
/// straight's are (as far across from its joint as the joint facing along x is from z = 0). A corner's ends are on two arms: its box's
/// x extent put one end on neither, and a wall coming in along the other arm could not reach its joint. `scale`: the building's own
/// scale as the game draws it (twdll's building scale hook; 1 on every axis without it), along its axes.
pub fn anchors(
    scene: &TedScene,
    extent: &dyn Fn(&str) -> Option<(f64, f64)>,
    joints: &dyn Fn(&str) -> Vec<crate::logic::PieceEnd>,
    scale: &dyn Fn(usize) -> [f64; 3],
) -> Vec<Anchor> {
    let mut out = vec![];
    for e in scene.find_all("BUILDING_INSTANCE") {
        let key = scene.get(e, "key").unwrap_or_default();
        let lower = key.to_lowercase();
        if !lower.contains("_fort_") || lower.starts_with("wce_") {
            continue;
        }

        let w = world_transform(scene, e);
        let s = scale(e).map(|v| v.abs().max(1e-6));
        let ends = joints(&key);
        if ends.len() >= 2 && ends.iter().any(|j| j.out[0].abs() < ALONG_X) {
            out.extend(turn_anchors(e, &key, &ends, &w, s));
            continue;
        }

        let Some((lo, hi)) = extent(&key) else { continue };
        let x_axis = w.rotation * Double3::new(1.0, 0.0, 0.0);
        let outer = w.rotation * Double3::new(0.0, 0.0, -1.0);
        for x in [lo, hi] {
            let p = w.position + w.rotation * Double3::new(x * s[0], 0.0, 0.0);
            out.push(Anchor {
                elem: e,
                key: key.clone(),
                at: [p.x, w.position.y, p.z],
                axis: [x_axis.x, x_axis.z],
                outer: [outer.x, outer.z],
            });
        }
    }

    out
}

/// A building's own scale as written (1 on every axis without one): what the game applies with twdll's building scale hook, for
/// [`anchors`] where nothing else says how the building is drawn (the exports).
pub fn own_scale(scene: &TedScene, elem: usize) -> [f64; 3] {
    scene.scale(elem).map_or([1.0; 3], |s| [s.x, s.y, s.z])
}

/// A joint faces along a piece's x axis when its way out's x is at least this (the cosine of about 8 degrees).
const ALONG_X: f32 = 0.99;

/// The anchors of a building with a joint off its x axis ([`anchors`]): each joint on the frame line, through the instance's transform.
fn turn_anchors(
    elem: usize,
    key: &str,
    ends: &[crate::logic::PieceEnd],
    w: &wce_tile::world_transform::WorldTransform,
    s: [f64; 3],
) -> Vec<Anchor> {
    // How far a joint is from the frame line, towards the inside (against its outer side): the joint along x's z over z = 0, its outer
    // side being -z (a straight's: 1.75 for the roman set).
    let across = ends.iter().find(|j| j.out[0].abs() >= ALONG_X && j.side != [0.0, 0.0]).map_or(0.0, |j| f64::from(-j.at[2] * j.side[1]));
    // Directions through the scale too, so that a stretched corner's arms turn with it: a way out scales with the piece, a side (a normal
    // of its outline) against it.
    let flat = |v: Double3| {
        let r = w.rotation * v;
        let l = r.x.hypot(r.z);
        if l > 1e-9 { [r.x / l, r.z / l] } else { [0.0, 0.0] }
    };
    let along = |x: f64, z: f64| flat(Double3::new(x * s[0], 0.0, z * s[2]));
    let side = |x: f64, z: f64| flat(Double3::new(x / s[0], 0.0, z / s[2]));
    ends.iter()
        .map(|j| {
            let (sx, sz) = (f64::from(j.side[0]), f64::from(j.side[1]));
            let local = Double3::new((f64::from(j.at[0]) + sx * across) * s[0], 0.0, (f64::from(j.at[2]) + sz * across) * s[2]);
            let p = w.position + w.rotation * local;
            Anchor {
                elem,
                key: key.to_owned(),
                at: [p.x, w.position.y, p.z],
                axis: along(f64::from(j.out[0]), f64::from(j.out[1])),
                outer: side(sx, sz),
            }
        })
        .collect()
}

/// A wall's points (x, z) and their `sharp` marks.
pub fn wall_points(scene: &TedScene, elem: usize) -> (Vec<[f64; 2]>, Vec<bool>) {
    let w = world_transform(scene, elem);
    let pts = scene.polygon_points(elem);
    let points = pts
        .iter()
        .filter_map(|&p| scene.point_position(p))
        .map(|v| {
            let p = w.position + w.rotation * v;
            [p.x, p.z]
        })
        .collect();
    let sharp = pts.iter().map(|&p| scene.get(p, "sharp").is_some_and(|v| parse_bool(&v))).collect();
    (points, sharp)
}

/// A wall's handles where written (`controlIn`, `controlOut`; x, z in the world).
pub fn wall_handles(scene: &TedScene, elem: usize) -> Vec<[Option<[f64; 2]>; 2]> {
    let w = world_transform(scene, elem);
    wce_tile::splines::written(scene, elem)
        .into_iter()
        .map(|h| {
            h.map(|v| {
                v.map(|v| {
                    let p = w.position + w.rotation * v;
                    [p.x, p.z]
                })
            })
        })
        .collect()
}

/// A wall's base (its `wall_base`, else the default).
pub fn wall_profile(scene: &TedScene, elem: usize) -> Option<&'static Profile> {
    let base = scene.get(elem, "wall_base").unwrap_or_default();
    profile(&base).or_else(|| profile(DEFAULT_BASE)).or_else(|| crate::profile::bases().first())
}

/// A wall's layout; `None` for an element that is not a wall or has fewer than 2 points.
pub fn layout(scene: &TedScene, elem: usize, anchors: &[Anchor], ground: &dyn Fn(f64, f64) -> f64) -> Option<WallLayout> {
    if scene.type_of(elem) != WALL_SPLINE || !is_procedural(scene, elem) {
        return None;
    }

    let profile = wall_profile(scene, elem)?;
    let tolerance = scene.get(elem, "wall_tolerance").and_then(|t| t.trim().parse::<f64>().ok()).unwrap_or(0.5).max(0.0);
    // The solver's flip: its pieces' outer face (-z) on the kit pieces' side (`kit::outer_of`, +z of the way from the first point to the
    // last) unless `wall_flip`, so that a wall keeps its side with Procedural on or off (user 2026-12-10).
    let flip = !scene.get(elem, "wall_flip").is_some_and(|v| parse_bool(&v));
    let every = |attr: &str, default: f64| scene.get(elem, attr).and_then(|t| t.trim().parse::<f64>().ok()).unwrap_or(default).max(0.0);
    let (points, sharp) = wall_points(scene, elem);
    if points.len() < 2 {
        return None;
    }

    let attached = |p: [f64; 2]| {
        anchors
            .iter()
            .filter(|a| (a.at[0] - p[0]).hypot(a.at[2] - p[1]) <= ATTACH)
            .min_by(|a, b| {
                let d = |x: &Anchor| (x.at[0] - p[0]).hypot(x.at[2] - p[1]);
                d(a).total_cmp(&d(b))
            })
            .cloned()
    };
    let ends = [attached(points[0]), attached(points[points.len() - 1])];

    // An attached end starts exactly on its joint, wherever its point was left within reach (the joints of TDD's gondor pieces moved
    // from their boxes' ends to their walkways' a quarter of a metre in, and walls snapped before kept a gap; user 2026-11-04).
    let mut points = points;
    let last = points.len() - 1;
    for (k, i) in [(0, 0), (1, last)] {
        if let Some(a) = &ends[k] {
            points[i] = [a.at[0], a.at[2]];
        }
    }

    let input = WallInput {
        points,
        sharp,
        handles: wall_handles(scene, elem),
        flip,
        tolerance,
        ends: [ends[0].as_ref().map(|a| a.at[1]), ends[1].as_ref().map(|a| a.at[1])],
        end_planes: [ends[0].as_ref().map(|a| a.axis), ends[1].as_ref().map(|a| a.axis)],
        access_every: every("wall_access_every", crate::pieces::DOOR_EVERY),
        defence_every: every("wall_defence_every", 0.0),
    };

    let mut plan = solve(&input, profile, ground);

    // An attached end whose outer side is the other way from the building's: the wall's outer face would meet its inner one.
    if let (Some(first), Some(last)) = (plan.samples.first().copied(), plan.samples.last().copied()) {
        // The plan runs from the last point when flipped.
        let (at_first, at_last) = if flip { (&ends[1], &ends[0]) } else { (&ends[0], &ends[1]) };
        for (sm, a) in [(first, at_first), (last, at_last)] {
            let Some(a) = a else { continue };
            let wall_outer = [sm.dir[1], -sm.dir[0]];
            if wall_outer[0] * a.outer[0] + wall_outer[1] * a.outer[1] < 0.0 {
                plan.warnings.push(format!("the end on {} has its outer side the other way from the building's: flip the wall", a.key));
            }
        }
    }

    Some(WallLayout { plan, profile, ends })
}

/// Which pieces of a wall are door sections, and the doors skipped (`pieces::door_pieces`): a landing is free when no point of a 5 x 5
/// grid over it is in a shown no-go polygon and no shown building stands in it (within its `radius(key)`, scene units).
pub fn doors(
    scene: &TedScene,
    layout: &WallLayout,
    ps: &[Piece],
    ground: &dyn Fn(f64, f64) -> f64,
    radius: &dyn Fn(&str) -> f64,
) -> (Vec<usize>, Vec<String>) {
    if layout.profile.door.is_empty() {
        return (vec![], vec![]);
    }

    let shown = |e: usize| scene.visible(e) && scene.active(e);
    let nogo = scene
        .find_all("NOGO_REGION_POLYGON_INSTANCE")
        .into_iter()
        .filter(|&e| shown(e))
        .map(|e| wall_points(scene, e).0)
        .collect::<Vec<_>>();
    let buildings = scene
        .find_all("BUILDING_INSTANCE")
        .into_iter()
        .filter(|&e| shown(e))
        .map(|e| {
            let p = world_transform(scene, e).position;
            ([p.x, p.z], radius(&scene.get(e, "key").unwrap_or_default()))
        })
        .collect::<Vec<_>>();

    let landing_ok = |sq: &[[f64; 2]; 4]| {
        let inside = |p: [f64; 2], poly: &[[f64; 2]]| {
            let mut c = false;
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
                    c = !c;
                }
            }
            c
        };

        let lerp = |a: [f64; 2], b: [f64; 2], t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let grid = (0..5)
            .flat_map(|i| (0..5).map(move |j| (f64::from(i) / 4.0, f64::from(j) / 4.0)))
            .map(|(s, t)| lerp(lerp(sq[0], sq[1], s), lerp(sq[3], sq[2], s), t))
            .collect::<Vec<_>>();
        let in_nogo = grid.iter().any(|&p| nogo.iter().any(|poly| inside(p, poly)));
        let centre = lerp(lerp(sq[0], sq[1], 0.5), lerp(sq[3], sq[2], 0.5), 0.5);
        let half = (sq[0][0] - sq[2][0]).hypot(sq[0][1] - sq[2][1]) / 2.0;
        let blocked = buildings.iter().any(|&(p, r)| (p[0] - centre[0]).hypot(p[1] - centre[1]) < half + r * 0.5);
        !in_nogo && !blocked
    };

    door_pieces(&layout.plan, layout.profile, ps, ground, &landing_ok)
}

/// What a generated piece's instance carries (TEd's attributes of a placed fort wall: breachable, dockable, intact).
const INSTANCE_ATTRS: [(&str, &str); 15] = [
    ("ai_breachable", "true"),
    ("surface_mode", "MSM_FREEFORM"),
    ("opacity", "1"),
    ("burn_amount", "1"),
    ("destruction_level", "0"),
    ("bounds_colour", "argb(1.0,0.0,0.0,1.0)"),
    ("indestructible", "false"),
    ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
    ("burn", "false"),
    ("toggleable", "false"),
    ("glow_amount", "1"),
    ("weak_wall", "false"),
    ("building_tech_level", "TL_TECH_LEVEL1"),
    ("dirt_level", "1"),
    ("dockable", "true"),
];

/// Replaces a wall by the buildings of its pieces (`place_pieces`) in the wall's layer, or in the top layer named `into` (made when there
/// is none), the wall removed; `rome2`: the pieces take Rome 2's burn amount (`place_pieces`). Returns the new elements' count.
///
/// # Errors
///
/// The wall's layer has no children element, or the text can't be spliced.
pub fn lower(
    scene: &mut TedScene,
    wall: usize,
    placed: &[(String, Piece)],
    into: Option<&str>,
    captures: &[crate::towers::TowerCapture],
    rome2: bool,
) -> Result<usize, String> {
    let layer = match into {
        Some(name) => top_layer(scene, name)?,
        None => holder(scene, wall).or(scene.scene_graph()).ok_or("the wall is in no layer")?,
    };
    let name = scene.name(wall);
    place_pieces(scene, layer, &name, placed, captures, rome2)?;

    // The layer comes after the wall (it is made at the end): its index stays.
    scene.remove(wall)?;
    Ok(placed.len())
}

/// The layer or group an element is in (the parent of its `children`).
pub fn holder(scene: &TedScene, elem: usize) -> Option<usize> {
    let els = scene.doc().elements();
    els[elem].parent.and_then(|c| els[c].parent)
}

/// A `BUILDING_INSTANCE` per piece of a wall named `name` (key, the piece's frame as its world transform: scene units, its yaw) in `layer`
/// (a layer or a group), as a placed fort wall is (breachable, dockable, intact, freeform), and its towers' capture locations
/// (`towers::tower_captures`: each tower naming its own, `capture_location`); `rome2`: the buildings take Rome 2's burn amount
/// (`wce_tile::new_instances::ROME2_BURN_AMOUNT`, not TEd's 1). The new elements, in order (the buildings, then the captures).
///
/// # Errors
///
/// The layer has no children element, or the text can't be spliced.
pub fn place_pieces(
    scene: &mut TedScene,
    layer: usize,
    name: &str,
    placed: &[(String, Piece)],
    captures: &[crate::towers::TowerCapture],
    rome2: bool,
) -> Result<Vec<usize>, String> {
    let mut out = vec![];
    for (i, (key, piece)) in placed.iter().enumerate() {
        let value = |k: &str, v: &str| if rome2 && k == "burn_amount" { wce_tile::new_instances::ROME2_BURN_AMOUNT } else { v }.to_owned();
        let mut attrs = INSTANCE_ATTRS.iter().map(|(k, v)| ((*k).to_owned(), value(k, v))).collect::<Vec<_>>();
        attrs.push(("key".to_owned(), key.clone()));
        attrs.push(("name".to_owned(), format!("{name}: {key}")));
        if let Some(c) = captures.iter().find(|c| c.piece == i) {
            attrs.push(("capture_location".to_owned(), c.name.clone()));
        }

        let e = scene.add_instance(Some(layer), "BUILDING_INSTANCE", &attrs)?;
        set_world_position(scene, e, Double3::new(piece.origin[0], piece.origin[1], piece.origin[2]));
        set_world_rotation(scene, e, &euler_matrix(Double3::new(-piece.yaw, 0.0, 0.0)));
        out.push(e);
    }

    for c in captures {
        let text = wce_tile::new_instances::element_text(&crate::towers::capture_element(c)?)?;
        let e = scene.insert_element_text(layer, &text).map_err(|e| e.to_string())?;
        set_world_position(scene, e, Double3::new(c.at[0], c.at[1], c.at[2]));
        out.push(e);
    }

    Ok(out)
}

/// A layer's export type that leaves it out of the game (TEd's *Don't Export*).
pub const EXPORT_OFF: &str = "LayerExportType_Off";

/// Whether an element goes into the game: no layer it is in is *Don't Export* (a wall converted to buildings is kept in one).
pub fn exported(scene: &TedScene, elem: usize) -> bool {
    let els = scene.doc().elements();
    let mut p = els[elem].parent;
    while let Some(q) = p {
        if scene.get(q, "export_type").as_deref() == Some(EXPORT_OFF) {
            return false;
        }

        p = els[q].parent;
    }

    true
}

/// The layer of this name right under the scene graph, made at its end when there is none.
///
/// # Errors
///
/// The scene has no scene graph, or the text can't be spliced.
pub fn top_layer(scene: &mut TedScene, name: &str) -> Result<usize, String> {
    let graph = scene.scene_graph().ok_or("the scene has no SCENE_GRAPH")?;
    match scene.children(graph).into_iter().find(|&c| scene.is_layer(c) && scene.name(c) == name) {
        Some(l) => Ok(l),
        None => scene.add_layer(Some(graph), name),
    }
}

#[cfg(test)]
mod tests {
    use wce_foundation::math::{Double3, Double3x3};
    use wce_tile::world_transform::WorldTransform;

    use super::turn_anchors;
    use crate::logic::PieceEnd;

    #[test]
    fn a_corners_anchors_are_its_joints_on_its_frame_line() {
        // TDD's gondorean_fort_tower_b_corner_with_extension: an arm out along +x, the other out along +z, the outer face -z then -x.
        let ends = [
            PieceEnd { at: [0.0, 15.0, 1.75], out: [1.0, 0.0], side: [0.0, -1.0] },
            PieceEnd { at: [-18.25, 15.0, 20.0], out: [0.0, 1.0], side: [-1.0, 0.0] },
        ];
        let w = WorldTransform { position: Double3::new(100.0, 5.0, 200.0), rotation: Double3x3::IDENTITY };
        let a = turn_anchors(7, "corner", &ends, &w, [1.0; 3]);
        let near = |p: [f64; 3], q: [f64; 3]| (p[0] - q[0]).abs() < 1e-6 && (p[1] - q[1]).abs() < 1e-6 && (p[2] - q[2]).abs() < 1e-6;
        assert!(near(a[0].at, [100.0, 5.0, 200.0]), "{:?}", a[0]);
        assert!(near(a[1].at, [80.0, 5.0, 220.0]), "the other arm's end, as far out as the first's: {:?}", a[1]);
        assert_eq!((a[0].axis, a[1].axis), ([1.0, 0.0], [0.0, 1.0]));
        assert_eq!((a[0].outer, a[1].outer), ([0.0, -1.0], [-1.0, 0.0]));

        // Scaled (twdll's building scale hook): its joints go with its axes, its arms' directions stay along them.
        let a = turn_anchors(7, "corner", &ends, &w, [2.0, 1.0, 0.5]);
        assert!(near(a[1].at, [60.0, 5.0, 210.0]), "{:?}", a[1]);
        assert_eq!((a[0].axis, a[1].axis), ([1.0, 0.0], [0.0, 1.0]));
        assert_eq!((a[0].outer, a[1].outer), ([0.0, -1.0], [-1.0, 0.0]));
    }
}
