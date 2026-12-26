//! New instances of any type of tile.ted: their text in TEd's layout, from the type's defaults ([`crate::instance_templates`]) with the
//! attributes, contents and points of this one. The text is at column 0 with `\n` line ends, as [`crate::ted_scene::TedScene::insert_element_text`]
//! takes it.

use std::collections::BTreeMap;

use wce_foundation::math::Double3;

use crate::instance_templates::InstanceTemplate;
use crate::ted_scene::format_number;

/// The element of a procedural wall (docs/plans/procedural_walls.md): not TEd's, so named as tile.wce's convention asks
/// (`project_files`).
pub const WALL_SPLINE: &str = "WceWallSpline";

/// A wall's "Procedural" checkbox (the Inspector's; what it does is still to be defined, user 2026-11-12). A new wall has it off; a wall
/// saved before the checkbox has it on as it opens (`project_files::migrate_walls`), and one without it reads as on ([`wall_procedural`]).
pub const WALL_PROCEDURAL: &str = "wall_procedural";

/// A wall's id (a kit wall's height layer is its own by it, docs/plans/kit_walls.md phase 4): given when it is made, and to a wall saved
/// without one when it is opened (`project_files::migrate_walls`).
pub const WALL_ID: &str = "wall_id";

/// Which side a wall's `wall_flip` is of: [`WALL_SIDE_KIT`], the kit walls' (an unflipped wall's outer face on the kit pieces' outer side,
/// a procedural wall's turned to it, user 2026-12-10), on a wall made or opened since. A wall without it was saved before: a procedural one's
/// `wall_flip` is turned as it opens (`project_files::migrate_walls`), so that it faces as it did.
pub const WALL_SIDE: &str = "wall_side";
pub const WALL_SIDE_KIT: &str = "kit";

/// A wall's "Procedural" checkbox: on when it is not said (a wall from before the checkbox).
#[must_use]
pub fn wall_procedural(value: Option<&str>) -> bool {
    value.is_none_or(crate::properties::parse_bool)
}

/// The element of a procedural road (docs/plans/procedural_roads.md): as [`WALL_SPLINE`], TEd never sees it.
pub const ROAD_SPLINE: &str = "WceRoadSpline";

/// A height patch (docs/plans/tile_generator.md, P1; `height_patch`): a hill, plateau, ridge, escarpment or basin over a closed outline,
/// owning a height layer. As [`WALL_SPLINE`], TEd never sees it: its heights reach the kit through the height map.
pub const HEIGHT_PATCH: &str = "WceHeightPatch";

/// A height patch's id: its height layer is its own by it. Given when it is made.
pub const HEIGHT_PATCH_ID: &str = "patch_id";

/// The tile generator's stage that made an element (docs/plans/tile_generator.md): a reroll of the stage takes it away.
pub const GEN_STAGE: &str = "wce_gen_stage";

/// A guide of a road piece (`road_pieces`): where a piece's road, edges, verges and joins are. In the pieces' prefabs only, never in TEd's.
pub const ROAD_GUIDE: &str = "WceRoadGuide";

/// A tape measure (TEd's `TAPE_MEASURE_LINE`, `wce_tile::measure`): an open line whose lengths the editor shows. Saved in tile.wce only, as TEd
/// meant its own to be (TEd's never reach tile.ted); never in what the kit or the game gets.
pub const MEASURE_LINE: &str = "WceMeasureLine";

/// An angle finder (TEd's `ANGLE_FINDER_INSTANCE`, `wce_tile::measure::angle`): three points, the angle at the middle one. As
/// [`MEASURE_LINE`], in tile.wce only.
pub const ANGLE_FINDER: &str = "WceAngleFinder";

/// A tape measure's (and an angle finder's) attributes the editor keeps to itself (an open line, on the ground, not turned): not shown in the Inspector.
pub const MEASURE_KINDS: [&str; 2] = [MEASURE_LINE, ANGLE_FINDER];

/// What [`MEASURE_KINDS`] hide in the Inspector.
pub const MEASURE_HIDDEN_ATTRS: [&str; 3] = ["polygon_closed", "surface_mode", "orientation"];

/// A soldier standing in the tile to measure the scale against (docs/plans/units.md). Not TEd's, nor the game's: it is saved in tile.wce and goes no
/// further.
pub const REF_HUMAN: &str = "WceRefHuman";

/// A whole unit standing in the tile, of the size the game is set to.
pub const REF_UNIT: &str = "WceRefUnit";

/// A ship of a naval unit with its men aboard, afloat on the tile's water.
pub const REF_SHIP: &str = "WceRefShip";

/// A sight point (`crate::sight`): what an eye there sees of the tile, shaded on the ground. As the references, saved in tile.wce and no
/// further.
pub const SIGHT_POINT: &str = "WceSightPoint";

/// A sight point's eye over the ground (or the wall or roof it stands on), the height of the men it looks for, and how far it looks: metres.
pub const SIGHT_EYE: &str = "sight_eye_height";
pub const SIGHT_TARGET: &str = "sight_target_height";
pub const SIGHT_RANGE: &str = "sight_range";

/// A sight point's unit (`main_units` key; empty: none): when it shoots, the point shows what it can shoot from there, as far as its
/// projectile goes. The Tile tool's combo edits it.
pub const SIGHT_UNIT: &str = "sight_unit";

/// A sight point's number (`SIGHT_EYE` ...): its own, else the type's default (a man on foot looking for men on foot, 500 m out).
#[must_use]
pub fn sight_value(attr: &str, value: Option<&str>) -> f32 {
    let default = || template(SIGHT_POINT).and_then(|t| t.attrs.iter().find(|(k, _)| *k == attr)).and_then(|(_, v)| v.parse().ok());
    value.and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).or_else(default).unwrap_or(0.0)
}

/// A reference's attributes the Tile tool edits, with lists of the game's units, not as properties. `rowing` (a ship's, "1": its oars row) is
/// absent until set.
pub const REF_TOOL_ATTRS: [&str; 6] = ["unit", "faction", "seed", "slot", "colours", "rowing"];

/// `unit`, `faction`, `slot` empty: the game's default unit, standing. `colours`: three faction colours, nine numbers, over the faction's.
const REF_ATTRS: &[(&str, &str)] = &[
    ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
    ("surface_mode", "MSM_LANDSCAPE"),
    ("position", "vector(0,0,0)"),
    ("orientation", "euler(0,0,0)"),
    ("name", "Reference"),
    ("unit", ""),
    ("faction", ""),
    ("seed", "0"),
    ("slot", ""),
    ("colours", ""),
];

/// The defaults of the editor's own types, which the kit has none of (`instance_templates` is generated from its tiles): a procedural
/// wall is an open polyline with the polygons' attributes and its own.
pub const EDITOR_TEMPLATES: &[InstanceTemplate] = &[
    InstanceTemplate { kind: REF_HUMAN, attrs: REF_ATTRS, wrappers: &[], point_attrs: &[] },
    InstanceTemplate { kind: REF_UNIT, attrs: REF_ATTRS, wrappers: &[], point_attrs: &[] },
    InstanceTemplate { kind: REF_SHIP, attrs: REF_ATTRS, wrappers: &[], point_attrs: &[] },
    InstanceTemplate {
        kind: SIGHT_POINT,
        attrs: &[
            ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
            ("surface_mode", "MSM_LANDSCAPE"),
            ("position", "vector(0,0,0)"),
            ("orientation", "euler(0,0,0)"),
            ("name", "Sight point"),
            (SIGHT_EYE, "1.7"),
            (SIGHT_TARGET, "1.8"),
            (SIGHT_RANGE, "500"),
            (SIGHT_UNIT, ""),
        ],
        wrappers: &[],
        point_attrs: &[],
    },
    InstanceTemplate {
        kind: WALL_SPLINE,
        attrs: &[
            ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
            ("recenter_polygon", "0"),
            ("lf_offset", "0"),
            ("line_colour", "argb(1.0,0.8,0.0,1.0)"),
            ("polygon_closed", "0"),
            ("position", "vector(0,0,0)"),
            ("selected_line_colour", "argb(1.0,0.0,0.0,1.0)"),
            ("name", "Wall"),
            ("polygon_shape", "PS_POLYGON"),
            ("area", "0"),
            ("surface_mode", "MSM_LANDSCAPE"),
            ("orientation", "euler(0,0,0)"),
            (WALL_PROCEDURAL, "false"),
            (WALL_ID, "0"),
            ("wall_base", "barbarian_fort_straight"),
            ("wall_tolerance", "0.5"),
            ("wall_flip", "false"),
            (WALL_SIDE, WALL_SIDE_KIT),
            ("wall_access_every", "200"),
            ("wall_defence_every", "0"),
        ],
        wrappers: &["points"],
        point_attrs: &[("position", "0,0,0")],
    },
    InstanceTemplate {
        kind: ROAD_SPLINE,
        attrs: &[
            ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
            ("recenter_polygon", "0"),
            ("lf_offset", "0"),
            ("line_colour", "argb(1.0,0.8,0.62,0.4)"),
            ("polygon_closed", "0"),
            ("position", "vector(0,0,0)"),
            ("selected_line_colour", "argb(1.0,0.0,0.0,1.0)"),
            ("name", "Road"),
            ("polygon_shape", "PS_POLYGON"),
            ("area", "0"),
            ("surface_mode", "MSM_LANDSCAPE"),
            ("orientation", "euler(0,0,0)"),
            ("road_id", "0"),
            ("road_width", "6"),
            ("road_shoulder", "3"),
            ("road_bump", "0.25"),
            ("road_max_grade", "10"),
            ("road_max_side", "30"),
            ("road_group", "0"),
            ("road_variation", "0"),
            ("road_ground", "road"),
            ("road_feather", "2"),
            ("road_seed", "1"),
            ("road_type", "dirt"),
            ("road_bridges", "true"),
            ("road_bridge_clearance", "2"),
            ("road_bridge", "wood"),
            ("road_fences", "none"),
            ("road_fence_type", "fence"),
            ("road_fence_joiners", ""),
            ("road_fence_joiner_ends", "false"),
            ("road_fence_damage", "0"),
            ("road_detail_density", "0.5"),
            ("road_irregularity", "0.3"),
        ],
        wrappers: &["points"],
        point_attrs: &[("position", "0,0,0")],
    },
    InstanceTemplate {
        kind: HEIGHT_PATCH,
        attrs: &[
            ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
            ("recenter_polygon", "0"),
            ("lf_offset", "0"),
            ("line_colour", "argb(1.0,0.75,0.55,0.25)"),
            ("polygon_closed", "1"),
            ("position", "vector(0,0,0)"),
            ("selected_line_colour", "argb(1.0,0.0,0.0,1.0)"),
            ("name", "Height patch"),
            ("polygon_shape", "PS_POLYGON"),
            ("area", "0"),
            ("surface_mode", "MSM_LANDSCAPE"),
            ("orientation", "euler(0,0,0)"),
            (HEIGHT_PATCH_ID, "0"),
            ("patch_shape", "dome"),
            ("patch_height", "10"),
            ("patch_rim", "smooth"),
            ("patch_rim_width", "30"),
            ("patch_facing", "0"),
            ("patch_roughness", "0.3"),
            ("patch_seed", "1"),
        ],
        wrappers: &["points"],
        point_attrs: &[("position", "0,0,0")],
    },
    InstanceTemplate {
        kind: crate::building_spline::BUILDING_SPLINE,
        attrs: &[
            ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
            ("recenter_polygon", "0"),
            ("lf_offset", "0"),
            ("line_colour", "argb(1.0,0.85,0.55,0.3)"),
            ("polygon_closed", "0"),
            ("position", "vector(0,0,0)"),
            ("selected_line_colour", "argb(1.0,0.0,0.0,1.0)"),
            ("name", "Building spline"),
            ("polygon_shape", "PS_POLYGON"),
            ("area", "0"),
            ("surface_mode", "MSM_LANDSCAPE"),
            ("orientation", "euler(0,0,0)"),
            (crate::building_spline::KEYS, ""),
            (crate::building_spline::JOINERS, ""),
            ("bspline_joiner_ends", "false"),
            ("bspline_random", "false"),
            ("bspline_seed", "1"),
            ("bspline_gap", "0"),
            ("bspline_align", "true"),
            ("bspline_tilt_across", "false"),
            ("bspline_closed", "false"),
            ("bspline_offset", "0"),
            ("bspline_damage", "0"),
            ("bspline_flip", "0"),
            ("bspline_yaw_jitter", "0"),
            ("bspline_side_jitter", "0"),
        ],
        wrappers: &["points"],
        point_attrs: &[("position", "0,0,0")],
    },
    InstanceTemplate {
        kind: MEASURE_LINE,
        attrs: &[
            ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
            ("polygon_closed", "0"),
            ("position", "vector(0,0,0)"),
            ("name", "Tape measure"),
            ("surface_mode", "MSM_LANDSCAPE"),
            ("orientation", "euler(0,0,0)"),
        ],
        wrappers: &["points"],
        point_attrs: &[("position", "0,0,0")],
    },
    InstanceTemplate {
        kind: ANGLE_FINDER,
        attrs: &[
            ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
            ("polygon_closed", "0"),
            ("position", "vector(0,0,0)"),
            ("name", "Angle finder"),
            ("surface_mode", "MSM_LANDSCAPE"),
            ("orientation", "euler(0,0,0)"),
        ],
        wrappers: &["points"],
        point_attrs: &[("position", "0,0,0")],
    },
    InstanceTemplate {
        kind: ROAD_GUIDE,
        attrs: &[
            ("flags", " OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE"),
            ("recenter_polygon", "0"),
            ("lf_offset", "0"),
            ("line_colour", "argb(1.0,1.0,0.3,0.8)"),
            ("polygon_closed", "0"),
            ("position", "vector(0,0,0)"),
            ("selected_line_colour", "argb(1.0,0.0,0.0,1.0)"),
            ("name", "Guide"),
            ("polygon_shape", "PS_POLYGON"),
            ("area", "0"),
            ("surface_mode", "MSM_LANDSCAPE"),
            ("orientation", "euler(0,0,0)"),
            ("guide_role", "centre"),
        ],
        wrappers: &["points"],
        point_attrs: &[("position", "0,0,0")],
    },
];

/// A new Rome 2 building's `burn_amount`. Rome 2's building list keeps the amount (docs/formats/rome2_tiles.md) and the game chars the
/// building by it even when it is not burning, so TEd's default 1 (Attila's TEd: Attila's list has no such field) showed new buildings
/// burnt in game (user 2026-12-03). Rome 2's own buildings have 0, as Rome 2's EmpireUtility starts the field.
pub const ROME2_BURN_AMOUNT: &str = "0";

/// Gives the buildings under `layer` (the generated ones an export adds) Rome 2's [`ROME2_BURN_AMOUNT`].
pub fn rome2_burn_amounts(scene: &mut crate::ted_scene::TedScene, layer: usize) {
    let under = scene.find_all("BUILDING_INSTANCE").into_iter().filter(|&b| scene.is_descendant(b, layer)).collect::<Vec<_>>();
    for b in under {
        scene.set_attr(b, "burn_amount", ROME2_BURN_AMOUNT);
    }
}

/// The defaults of a type: the kit's, else the editor's own.
pub fn template(kind: &str) -> Option<&'static InstanceTemplate> {
    crate::instance_templates::template(kind).or_else(|| EDITOR_TEMPLATES.iter().find(|t| t.kind == kind))
}

/// A point of a polygon or a spline: its local position and attributes other than the template's (`controlIn`, `width`, ...).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewPoint {
    pub position: Double3,
    pub attrs: BTreeMap<String, String>,
}

impl NewPoint {
    pub fn at(position: Double3) -> Self {
        Self { position, attrs: BTreeMap::new() }
    }
}

/// What a new instance is made of: its type, the attributes that are not the type's defaults (raw values), the elements it holds (texts at
/// column 0) and its points (local to it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewInstance {
    pub kind: String,
    pub attrs: BTreeMap<String, String>,
    pub children: Vec<Vec<u8>>,
    pub points: Vec<NewPoint>,
}

impl NewInstance {
    pub fn new(kind: &str) -> Self {
        Self { kind: kind.to_owned(), ..Default::default() }
    }

    pub fn attr(mut self, name: &str, value: impl Into<String>) -> Self {
        self.attrs.insert(name.to_owned(), value.into());
        self
    }

    pub fn position(self, p: Double3) -> Self {
        self.attr("position", vector(p))
    }
}

/// `vector(x,y,z)` (full precision: tile.wce's).
pub fn vector(p: Double3) -> String {
    format!("vector({},{},{})", format_number(p.x), format_number(p.y), format_number(p.z))
}

/// `x,y,z` of a point (full precision: tile.wce's).
pub fn point_text(p: Double3) -> String {
    format!("{},{},{}", format_number(p.x), format_number(p.y), format_number(p.z))
}

/// The area a polygon's points enclose on the ground (x, z).
pub fn polygon_area(points: &[Double3]) -> f64 {
    let mut area = 0.0;
    for i in 0..points.len() {
        let (p, q) = (points[i], points[(i + 1) % points.len()]);
        area += p.x * q.z - q.x * p.z;
    }

    area.abs() / 2.0
}

/// A circle as TEd makes one (`PS_CIRCLE`, a capture location's boundary): 20 points every 18 degrees, the first on +z, clockwise seen
/// from above.
pub fn circle_points(radius: f64) -> Vec<Double3> {
    (0..20)
        .map(|i| {
            let a = f64::from(i) * std::f64::consts::TAU / 20.0;
            Double3::new(radius * a.sin(), 0.0, radius * a.cos())
        })
        .collect()
}

/// A type's default flags with draggable on: a new instance can be moved with the mouse (the kit's most common flags of some types, the
/// buildings' among them, are without it: placed and then locked in TEd).
fn draggable(flags: &str) -> String {
    if flags.split('|').any(|f| f.trim() == "OIF_DRAGGABLE") {
        return flags.to_owned();
    }

    if flags.trim().is_empty() { " OIF_DRAGGABLE".to_owned() } else { format!("{flags}|OIF_DRAGGABLE") }
}

fn attr_text(out: &mut Vec<u8>, name: &str, value: &str) {
    out.push(b' ');
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b"=\"");
    out.extend_from_slice(value.as_bytes());
    out.push(b'"');
}

/// The instance's text: the type's attributes in TEd's order (its own values where given; attributes the type does not have, after
/// them), then its wrappers, as the type holds them, with its contents and points.
///
/// # Errors
///
/// A type without defaults.
pub fn element_text(n: &NewInstance) -> Result<Vec<u8>, String> {
    let t = template(&n.kind).ok_or_else(|| format!("no defaults for {}", n.kind))?;
    let mut out = format!("<{}", n.kind).into_bytes();
    for (k, v) in t.attrs {
        match n.attrs.get(*k) {
            Some(own) => attr_text(&mut out, k, own),
            None if *k == "flags" => attr_text(&mut out, k, &draggable(v)),
            None => attr_text(&mut out, k, v),
        }
    }

    for (k, v) in &n.attrs {
        if !t.attrs.iter().any(|(a, _)| a == k) {
            attr_text(&mut out, k, v);
        }
    }

    if t.wrappers.is_empty() {
        out.extend_from_slice(b"/>\n");
        return Ok(out);
    }

    out.extend_from_slice(b">\n");
    for w in t.wrappers {
        out.extend_from_slice(format!("    <{w}>\n").as_bytes());
        match *w {
            "points" => {
                for p in &n.points {
                    out.extend_from_slice(b"        <point");
                    for (k, v) in t.point_attrs {
                        let v = if *k == "position" {
                            point_text(p.position)
                        } else {
                            p.attrs.get(*k).cloned().unwrap_or_else(|| (*v).to_owned())
                        };
                        attr_text(&mut out, k, &v);
                    }

                    out.extend_from_slice(b"/>\n");
                }
            }

            _ => {
                for child in &n.children {
                    for line in child.split_inclusive(|&c| c == b'\n') {
                        out.extend_from_slice(b"        ");
                        out.extend_from_slice(line);
                    }
                }
            }
        }

        out.extend_from_slice(format!("    </{w}>\n").as_bytes());
    }

    out.extend_from_slice(format!("</{}>\n", n.kind).as_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rome2_burn_amounts_reach_only_the_layer_s_buildings() {
        let text = "<project version=\"16\">
    <scene>
        <SCENE_GRAPH name=\"root\" position=\"vector(0,0,0)\">
            <children>
            </children>
        </SCENE_GRAPH>
    </scene>
</project>
";
        let mut scene = crate::ted_scene::TedScene::parse(text.as_bytes().to_vec()).unwrap();
        let building = |key: &str| element_text(&NewInstance::new("BUILDING_INSTANCE").attr("key", key).attr("name", key)).unwrap();
        let root = scene.scene_graph();
        let user = scene.add_layer(root, "user").unwrap();
        scene.insert_element_text(user, &building("mine")).unwrap();
        let made = scene.add_layer(root, "generated").unwrap();
        scene.insert_element_text(made, &building("rock")).unwrap();

        rome2_burn_amounts(&mut scene, made);
        let amount = |key: &str| {
            let b = scene.find_all("BUILDING_INSTANCE").into_iter().find(|&b| scene.get(b, "key").as_deref() == Some(key)).unwrap();
            scene.get(b, "burn_amount").unwrap()
        };
        assert_eq!((amount("mine").as_str(), amount("rock").as_str()), ("1", ROME2_BURN_AMOUNT));
    }

    #[test]
    fn a_new_wall_is_written_with_its_points_and_defaults() {
        let mut n = NewInstance::new(WALL_SPLINE).position(Double3::new(1.0, 0.0, 2.0)).attr("wall_base", "roman_fort_straight");
        n.points = vec![NewPoint::at(Double3::new(-5.0, 0.0, 0.0)), NewPoint::at(Double3::new(5.0, 0.0, 0.0))];
        let text = String::from_utf8(element_text(&n).unwrap()).unwrap();
        assert!(
            text.starts_with("<WceWallSpline flags=")
                && text.contains("wall_base=\"roman_fort_straight\"")
                && text.contains("wall_tolerance=\"0.5\""),
            "{text}"
        );
        assert!(text.contains("<points>") && text.matches("<point ").count() == 2 && text.ends_with("</WceWallSpline>\n"), "{text}");
    }

    #[test]
    fn a_new_instance_is_written_in_teds_layout() {
        let light =
            element_text(&NewInstance::new("POINT_LIGHT_INSTANCE").position(Double3::new(1.0, 2.0, 3.0)).attr("name", "Torch")).unwrap();
        let text = String::from_utf8(light).unwrap();
        assert!(text.starts_with("<POINT_LIGHT_INSTANCE random_offset=\"0\" flags=\" OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE\""), "{text}");
        assert!(text.contains("position=\"vector(1,2,3)\"") && text.contains("name=\"Torch\"") && text.ends_with("/>\n"), "{text}");

        let mut zone = NewInstance::new("ZONE_POLYGON_INSTANCE");
        zone.points = [Double3::new(0.0, 0.0, 0.0), Double3::new(10.0, 0.0, 0.0), Double3::new(0.0, 0.0, 10.0)]
            .into_iter()
            .map(NewPoint::at)
            .collect();
        let text = String::from_utf8(element_text(&zone).unwrap()).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(
            &lines[1..],
            [
                "    <children>",
                "    </children>",
                "    <points>",
                "        <point position=\"0,0,0\"/>",
                "        <point position=\"10,0,0\"/>",
                "        <point position=\"0,0,10\"/>",
                "    </points>",
                "</ZONE_POLYGON_INSTANCE>"
            ]
        );
        assert!(
            (polygon_area(&[Double3::new(0.0, 0.0, 0.0), Double3::new(10.0, 0.0, 0.0), Double3::new(0.0, 0.0, 10.0)]) - 50.0).abs() < 1e-9
        );
        let c = circle_points(15.0);
        assert!((c[1].x - 4.63531).abs() < 1e-4 && (c[1].z - 14.2659).abs() < 1e-4, "TEd's second point of a 15 m circle");
    }
}
