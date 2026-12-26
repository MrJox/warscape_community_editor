//! The properties TEd's Property Editor shows for each kind of instance of tile.ted, and how a value is read and written.
//!
//! Read from TEd.AssemblyKit.exe (docs/formats/tile_ted.md, "Property Editor"): every `Ted::*_INSTANCE` class has a property list (names, in the
//! order of the grid), a type per property, and a `property_flags` function that hides (8), disables (1 / 2) a property, sometimes by a condition.
//! The types decide the widget: a ranged float is a spin box with a slider (`TRANGED_VALUE<float>`: the float type `[0, 1]` of opacity, dirt_level,
//! burn_amount and glow_amount; others are `[0, 5]`, `[0, 100]`, `[0, 1000]`, an angle in radians shown in degrees ...), a bool a check box, an enum
//! a combo box (its entries are TEd's own tables, [`crate::property_enums`]), a colour a colour button, a string a line edit, `destruction_level` an
//! int slider whose maximum is the building's number of destruction levels - 1. A property whose type has no widget (`behaviour_delegate`, a mesh
//! handle, a command like `recenter_polygon`) is not in the grid.
//!
//! The file stores a property as an attribute of the same name (`name`, `lf_offset` and a few helper attributes are not properties).

use crate::property_enums as en;
use crate::ted_scene::{format_ted_number, parse_vec3};

/// How a property is edited, and what its text looks like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// ` OIF_VISIBLE|OIF_ACTIVE|OIF_DRAGGABLE` as three check boxes.
    Flags,

    /// ` SEASON_BF_WINTER|SEASON_BF_SPRING|SEASON_BF_SUMMER|SEASON_BF_AUTUMN` as four check boxes.
    Seasons,

    /// `MSM_LANDSCAPE` / `MSM_FREEFORM`: "Landscape: Above" / "Freeform"; the edit snaps the instance (the placement rules of the tool).
    Placement,

    /// `vector(x,y,z)`: the instance's position, in the scene's units (the tool's own row edits the world position in metres).
    Position,

    /// `euler(a,b,c)` in radians, shown in degrees.
    Orientation,

    Bool,

    /// A float in `[min, max]` with a slider (`TRANGED_VALUE<float>`).
    Slider(f32, f32),

    /// A float without a range.
    Float,

    /// `vector(x,y,z)`, three number boxes.
    Vec3,

    /// `vector(x,y)`.
    Vec2,

    /// A float in radians in `[0, max]`, shown in degrees (a slider).
    Angle(f32),

    /// `argb(r,g,b,a)` (the order is r, g, b, a in spite of the name).
    Colour,

    /// One of TEd's enum entries (file name, display name).
    Enum(&'static [(&'static str, &'static str)]),

    /// A line edit.
    Text,

    /// An int in `[min, max]`.
    Int(i32, i32),

    /// The building's destruction level: an int slider in `[0, levels - 1]`.
    DestructionLevel,

    /// A float the grid shows but does not let anyone change (`area`).
    ReadOnlyFloat,
}

/// When a property is in the grid (TEd's `property_flags`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Normal,

    /// Greyed out, the value is shown.
    ReadOnly,

    /// Never in the grid (`lf_offset`, `behaviour_delegate`, and what only a command changes). Also wce's choice for what TEd shows but
    /// nothing uses: `dirt_level` (never reaches the renderer), `glow_amount` (read by nothing) and `building_tech_level` (no effect, not exported);
    /// docs/re/buildings.md.
    Hidden,

    /// Only for a building of the category `fort_wall` (`BUILDING_INSTANCE::property_flags` of TEd: `weak_wall`, `ai_breachable`).
    FortWall,

    /// For `fort_wall` and `unbreachable_fort_wall` (`dockable`).
    FortWallOrUnbreachable,

    /// `radius` of a polygon: in the grid for a circle or semicircle, hidden for the other shapes (`+0x13c` is `polygon_shape`).
    CircleShape,

    /// Export as prop: greyed out, and off, for a building with a capture location, which has to stay a building (`export_as_prop`).
    NoCaptureLocation,

    /// A building's `scale`: edited while the game can apply it (the non-vanilla features: twdll's building scale hook,
    /// `RuleContext::building_scale`) or the building exports as a prop; otherwise not in the grid (a value it has stays in the file).
    WhenExportedAsProp,
}

impl Prop {
    /// The name the Inspector shows: TEd's, its attribute, or the editor's own for what TEd lacks.
    pub fn label(&self) -> &'static str {
        match self.attr {
            crate::export_as_prop::EXPORT_AS_PROP_ATTR => "Export as prop",
            crate::new_instances::WALL_PROCEDURAL => "Procedural",
            crate::building_spline::KEYS => "Buildings",
            crate::building_spline::JOINERS => "Joiners",
            "bspline_joiner_ends" => "Joiners at the ends",
            "bspline_random" => "Random",
            "bspline_seed" => "Seed",
            "bspline_gap" => "Gap",
            "bspline_align" => "Align to ground",
            "bspline_tilt_across" => "Tilt across slope",
            "bspline_closed" => "Closed loop",
            "bspline_offset" => "Side offset",
            "bspline_damage" => "Damage chance",
            "bspline_flip" => "Flip chance",
            "bspline_yaw_jitter" => "Turn jitter",
            "bspline_side_jitter" => "Side jitter",
            "destruction_preview" => "Destruction (preview)",
            "patch_shape" => "Shape",
            "patch_height" => "Height (m)",
            "patch_rim" => "Sides",
            "patch_rim_width" => "Side width (m)",
            "patch_facing" => "Face direction (deg)",
            "patch_roughness" => "Roughness",
            "patch_seed" => "Seed",
            crate::new_instances::SIGHT_EYE => "Eye height (m)",
            crate::new_instances::SIGHT_TARGET => "Men's height (m)",
            crate::new_instances::SIGHT_RANGE => "Range (m)",
            attr => attr,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Prop {
    /// The attribute, and the name TEd shows.
    pub attr: &'static str,
    pub kind: Kind,
    pub rule: Rule,

    /// The attribute `attr` is the same property as (`generated` and `is_generated` in an AI hint polygon: the file keeps both).
    pub twin: Option<&'static str>,
}

const fn p(attr: &'static str, kind: Kind) -> Prop {
    Prop { attr, kind, rule: Rule::Normal, twin: None }
}

const fn ro(attr: &'static str, kind: Kind) -> Prop {
    Prop { attr, kind, rule: Rule::ReadOnly, twin: None }
}

const fn ruled(attr: &'static str, kind: Kind, rule: Rule) -> Prop {
    Prop { attr, kind, rule, twin: None }
}

/// Flags, surface_mode, position and orientation of a `BASE_3D_INSTANCE`.
macro_rules! base3d {
    ($($rest:expr),* $(,)?) => {
        &[
            p("flags", Kind::Flags), p("surface_mode", Kind::Placement), p("position", Kind::Position), p("orientation", Kind::Orientation),
            $($rest),*
        ]
    };
}

/// The polygon family (`POLYGON_LIST_INSTANCE_BASE`): `polygon_shape`, `area` and `orientation` are read-only, `radius` is for circles only.
macro_rules! polygon {
    ($($rest:expr),* $(,)?) => {
        &[
            p("flags", Kind::Flags), p("surface_mode", Kind::Placement), p("position", Kind::Position), ro("orientation", Kind::Orientation),
            ro("polygon_shape", Kind::Enum(en::POLYGON_SHAPE)), p("selected_line_colour", Kind::Colour), p("line_colour", Kind::Colour),
            ruled("radius", Kind::Float, Rule::CircleShape), ro("area", Kind::ReadOnlyFloat),
            $($rest),*
        ]
    };
}

// Every type's scale is right under its position and orientation (TEd lists a building's, a tree's and a VFX's further down).
const BUILDING: &[Prop] = base3d![
    ruled("scale", Kind::Vec3, Rule::WhenExportedAsProp),
    p("key", Kind::Text),
    p("opacity", Kind::Slider(0.0, 1.0)),
    ruled("dirt_level", Kind::Slider(0.0, 1.0), Rule::Hidden),
    p("bounds_colour", Kind::Colour),
    p("burn", Kind::Bool),
    p("burn_amount", Kind::Slider(0.0, 1.0)),
    ruled("glow_amount", Kind::Slider(0.0, 1.0), Rule::Hidden),
    p("destruction_level", Kind::DestructionLevel),
    ruled("building_tech_level", Kind::Enum(en::TECH_LEVEL), Rule::Hidden),
    ruled("weak_wall", Kind::Bool, Rule::FortWall),
    ruled("ai_breachable", Kind::Bool, Rule::FortWall),
    p("indestructible", Kind::Bool),
    ruled(crate::export_as_prop::EXPORT_AS_PROP_ATTR, Kind::Bool, Rule::NoCaptureLocation),
    ruled("dockable", Kind::Bool, Rule::FortWallOrUnbreachable),
    p("toggleable", Kind::Bool),
    // The capture location it belongs to (its name): the document gives the map's (`Tile::game_choices`); none leaves it out of the file.
    p("capture_location", Kind::Enum(&[])),
];

const SIMPLE_MESH: &[Prop] = base3d![
    p("scale", Kind::Vec3),
    p("key", Kind::Text),
    p("opacity", Kind::Slider(0.0, 1.0)),
    p("burn", Kind::Bool),
    p("burn_amount", Kind::Slider(0.0, 1.0)),
    ruled("glow_amount", Kind::Slider(0.0, 1.0), Rule::Hidden),
    ruled("dirt_level", Kind::Slider(0.0, 1.0), Rule::Hidden),
    p("bounds_colour", Kind::Colour),
    p("show_collision", Kind::Bool),
    p("seasons", Kind::Seasons),
    p("visible_inside_snow_zone", Kind::Bool),
    p("visible_outside_snow_zone", Kind::Bool),
    p("visible_inside_destruction_zone", Kind::Bool),
    p("visible_outside_destruction_zone", Kind::Bool),
];

const DECAL: &[Prop] = base3d![p("scale", Kind::Vec3), p("parallax_scale", Kind::Float), p("tiled", Kind::Bool)];

// The scale of a tree is a byte in the tree lists, times 127 (`ListTree::scale_byte`): past 2 it wraps. TEd's grid does not show it.
const VEGETATION: &[Prop] = base3d![p("scale", Kind::Slider(0.0, 2.0)), p("key", Kind::Text)];

const VFX: &[Prop] = base3d![
    p("scale", Kind::Float),
    p("vfx", Kind::Text),
    p("name", Kind::Text),
    p("autoplay", Kind::Bool),
    p("use_in_outfield", Kind::Bool),
    p("seasons", Kind::Seasons),
];

const POINT_LIGHT: &[Prop] = base3d![
    p("colour", Kind::Colour),
    p("colour_scale", Kind::Slider(0.0, 5.0)),
    p("radius", Kind::Slider(0.0, 1000.0)),
    p("animation_type", Kind::Enum(en::LIGHT_ANIMATION)),
    p("animation_speed_scale", Kind::Vec2),
    p("colour_min", Kind::Slider(0.0, 100.0)),
    p("random_offset", Kind::Slider(0.0, 100.0)),
    p("falloff_type", Kind::Enum(en::LIGHT_FALLOFF)),
];

const GROUP: &[Prop] = base3d![p("low_frequency_change_effect", Kind::Enum(en::LOW_FREQUENCY_CHANGE))];

/// A layer: only the flags, the position and the export type are in the grid (`LayerInstance::property_flags`).
const LAYER: &[Prop] = &[p("flags", Kind::Flags), p("position", Kind::Position), p("export_type", Kind::Enum(en::EXPORT_TYPE))];

const CAPTURE_LOCATION: &[Prop] = base3d![
    p("type", Kind::Enum(en::CAPTURE_TYPE)),
    // The game's capture point types (`capture_point_types_tables`): the document gives the list (`Tile::game_choices`).
    p("database_type", Kind::Enum(&[])),
    p("flag_position", Kind::Vec3),
    p("min_num_players", Kind::Int(0, 100)),
    p("max_num_players", Kind::Int(0, 100)),
    p("flag_facing", Kind::Angle(std::f32::consts::TAU)),
];

const SIEGE_EDGE: &[Prop] = base3d![p("type", Kind::Enum(en::SIEGE_EDGE_TYPE))];
const SIEGE_NODE: &[Prop] = base3d![p("type", Kind::Enum(en::SIEGE_NODE_TYPE))];

const DEPLOYMENT_GROUP: &[Prop] = base3d![
    p("facing_direction", Kind::Angle(std::f32::consts::TAU)),
    p("deployment_category", Kind::Enum(en::DEPLOYMENT_CATEGORY)),
    p("deployment_type", Kind::Enum(en::DEPLOYMENT_TYPE)),
    p("deployment_zone_id", Kind::Int(0, 100)),
    p("alliance_id", Kind::Int(0, 1)),
    p("new_polygon_type", Kind::Enum(en::NEW_POLYGON_TYPE)),
];

const TERRAIN_LINE: &[Prop] = base3d![p("colour_1", Kind::Colour), p("colour_2", Kind::Colour), p("target", Kind::Vec3)];

const SPLINE: &[Prop] = base3d![p("step_size", Kind::Slider(1.0, 100.0)), ro("select_all_points", Kind::ReadOnlyFloat)];

const POLYGON: &[Prop] = polygon![p("subdivision_length", Kind::Slider(0.0, 100.0)), p("max_subdivisions", Kind::Int(0, 100))];

/// Not TEd's: a procedural wall (docs/plans/procedural_walls.md), an open polyline whose points may be `sharp` (a corner). TEd does not
/// know the class; the editor and the wall generator do.
/// The rest of a reference is the tool's: combos of the game's units, not lines of text.
const REFERENCE: &[Prop] =
    &[p("flags", Kind::Flags), p("surface_mode", Kind::Placement), p("position", Kind::Position), p("orientation", Kind::Orientation)];

/// A tape measure (`new_instances::MEASURE_LINE`): its points are edited in the viewport, its lengths shown below the grid.
const MEASURE: &[Prop] = &[p("flags", Kind::Flags), p("position", Kind::Position)];

/// A sight point (`new_instances::SIGHT_POINT`, `crate::sight`): what it sees is shaded on the ground, its share of the tile below the grid.
const SIGHT: &[Prop] = &[
    p("flags", Kind::Flags),
    p("position", Kind::Position),
    p(crate::new_instances::SIGHT_EYE, Kind::Slider(0.0, 60.0)),
    p(crate::new_instances::SIGHT_TARGET, Kind::Slider(0.0, 10.0)),
    p(crate::new_instances::SIGHT_RANGE, Kind::Slider(10.0, 2000.0)),
];

/// The tooltip of a sight point's (`WceSightPoint`) Inspector row. `None` for a row without one.
#[must_use]
pub fn sight_tip(attr: &str) -> Option<&'static str> {
    Some(match attr {
        "flags" => {
            "visible: its view is shaded on the ground (the views of all the visible sight points as one)\nactive: it can be selected\n\
            draggable: the gizmo and the grab (G) move it"
        }
        "position" => "Where the eye stands: on the ground, or on the top of the wall or roof under it",
        crate::new_instances::SIGHT_EYE => {
            "How high the eye is over the ground (or the wall's or roof's top) under the point, in metres: 1.7 a man on foot, 2.5 on a horse"
        }
        crate::new_instances::SIGHT_TARGET => {
            "How tall the men it looks for are, in metres: a cell is seen whole when a man standing there shows from his shins to his \
            head, partly when only his head shows"
        }
        crate::new_instances::SIGHT_RANGE => {
            "How far it looks, in metres (no further than the tile: what is past its edges is not known). A point whose unit shoots goes \
            as far as its projectile instead"
        }
        _ => return None,
    })
}

const WALL: &[Prop] = &[
    p("flags", Kind::Flags),
    p("position", Kind::Position),
    p(crate::new_instances::WALL_PROCEDURAL, Kind::Bool),
    p("line_colour", Kind::Colour),
    p("selected_line_colour", Kind::Colour),
    p("wall_base", Kind::Enum(en::WALL_BASE)),
    p("wall_tolerance", Kind::Slider(0.0, 5.0)),
    p("wall_flip", Kind::Bool),
    p("wall_access_every", Kind::Slider(0.0, 1000.0)),
    p("wall_defence_every", Kind::Slider(0.0, 1000.0)),
    p("destruction_preview", Kind::Int(0, 3)),
];

/// The tooltip of a wall's (`WceWallSpline`) Inspector row: what it does, for which kind of wall, in what units. `None` for a row without
/// one. (Only the walls have them for now; docs/plans/kit_walls.md, follow-up 6.)
#[must_use]
pub fn wall_tip(attr: &str) -> Option<&'static str> {
    Some(match attr {
        "flags" => {
            "visible: drawn in the editor (a hidden wall has no pieces, and a kit wall's ground goes with them)\nactive: it can be selected\n\
            draggable: the gizmo and the grab (G) move it; off, it can be selected without moving it by mistake"
        }
        "position" => "Where the wall's line is (its points are relative to it): moving it moves the whole line",
        crate::new_instances::WALL_PROCEDURAL => {
            "On: the wall is generated from its base piece, bent and stretched along the line, stepped where the \
            ground changes level (any shape, any slope). Off: it is laid with its culture's own fort pieces, whole (straights, curves, \
            steps, towers, caps), with a ground layer of its own under them; an end the pieces can't meet gets a short generated stretch"
        }
        "line_colour" => "The colour of the wall's line in the viewport",
        "selected_line_colour" => "The colour of the wall's line while it is selected",
        "wall_base" => {
            "The wall's culture: its straight piece (8 m or 15 m high walls). A procedural wall is made from it; a kit wall is laid \
            with the pieces of the same culture"
        }
        "wall_tolerance" => {
            "How far the ground may rise or fall under a level stretch of a procedural wall before it steps (scene units). \
            A kit wall uses it for its generated stretches only"
        }
        "wall_flip" => {
            "Which side of the line is the wall's outer face: off, the left going from the first point to the last; on, the right"
        }
        "wall_access_every" => {
            "The spacing of the door sections along the wall, the first at half of it (scene units: 2 a metre on battle maps, \
            200 = 100 m; 0 = none). Only cultures with a door section (the 15 m walls) have them"
        }
        "wall_defence_every" => {
            "The spacing of the towers and bastions along the wall, the first at half of it (scene units: 2 a metre on \
            battle maps; 0 = none): a tower and a bastion in turn, the tower first (only bastions for the 8 m walls, which have no towers). \
            Each tower gets a capture point over the wall behind it, which whoever holds it makes the tower fire for. A procedural wall \
            puts them only where it is straight and level"
        }
        "destruction_preview" => {
            "The editor only, not saved for the game: the destruction level the wall's pieces show (0, intact). Raising it plays their             collapses, as a building's level does; each piece goes as far as its own levels"
        }
        _ => return None,
    })
}

const ROAD: &[Prop] = &[
    p("flags", Kind::Flags),
    p("position", Kind::Position),
    p("line_colour", Kind::Colour),
    p("selected_line_colour", Kind::Colour),
    p("road_width", Kind::Slider(0.5, 40.0)),
    p("road_shoulder", Kind::Slider(0.5, 30.0)),
    p("road_bump", Kind::Slider(-2.0, 4.0)),
    p("road_max_grade", Kind::Slider(0.5, 45.0)),
    p("road_max_side", Kind::Slider(1.0, 80.0)),
    p("road_group", Kind::Int(0, 3)),
    p("road_variation", Kind::Int(0, 3)),
    p("road_ground", Kind::Enum(en::ROAD_GROUND)),
    p("road_feather", Kind::Slider(0.0, 20.0)),
    p("road_seed", Kind::Int(0, 9999)),
    p("road_type", Kind::Enum(en::ROAD_TYPE)),
    p("road_bridges", Kind::Bool),
    p("road_bridge_clearance", Kind::Slider(0.0, 10.0)),
    p("road_bridge", Kind::Enum(en::ROAD_BRIDGE)),
    p("road_fences", Kind::Enum(en::ROAD_FENCES)),
    p("road_fence_type", Kind::Enum(en::ROAD_FENCE_TYPE)),
    p("road_fence_joiners", Kind::Enum(en::ROAD_FENCE_JOINERS)),
    p("road_fence_joiner_ends", Kind::Bool),
    p("road_fence_damage", Kind::Slider(0.0, 1.0)),
    p("road_detail_density", Kind::Slider(0.0, 1.0)),
    p("road_irregularity", Kind::Slider(0.0, 1.0)),
    p("destruction_preview", Kind::Int(0, 3)),
];

/// Not TEd's: a height patch (`height_patch`, docs/plans/tile_generator.md P1).
const HEIGHT_PATCH: &[Prop] = &[
    p("flags", Kind::Flags),
    p("position", Kind::Position),
    p("line_colour", Kind::Colour),
    p("selected_line_colour", Kind::Colour),
    p("patch_shape", Kind::Enum(en::HEIGHT_PATCH_SHAPE)),
    p("patch_height", Kind::Slider(0.0, 80.0)),
    p("patch_rim", Kind::Enum(en::HEIGHT_PATCH_RIM)),
    p("patch_rim_width", Kind::Slider(1.0, 150.0)),
    p("patch_facing", Kind::Slider(0.0, 360.0)),
    p("patch_roughness", Kind::Slider(0.0, 1.0)),
    p("patch_seed", Kind::Int(0, 9999)),
];

/// Not TEd's: a building spline (`building_spline`): buildings laid along a line. The list of buildings is edited below the grid.
const BUILDING_SPLINE: &[Prop] = &[
    p("flags", Kind::Flags),
    p("position", Kind::Position),
    p("line_colour", Kind::Colour),
    p("selected_line_colour", Kind::Colour),
    p(crate::building_spline::KEYS, Kind::Text),
    p(crate::building_spline::JOINERS, Kind::Text),
    p("bspline_joiner_ends", Kind::Bool),
    p("bspline_random", Kind::Bool),
    p("bspline_seed", Kind::Int(0, 9999)),
    p("bspline_gap", Kind::Slider(-5.0, 20.0)),
    p("bspline_align", Kind::Bool),
    p("bspline_tilt_across", Kind::Bool),
    p("bspline_closed", Kind::Bool),
    p("bspline_offset", Kind::Slider(-20.0, 20.0)),
    p("bspline_damage", Kind::Slider(0.0, 1.0)),
    p("bspline_flip", Kind::Slider(0.0, 1.0)),
    p("bspline_yaw_jitter", Kind::Slider(0.0, 45.0)),
    p("bspline_side_jitter", Kind::Slider(0.0, 5.0)),
];

/// The tooltip of a height patch's (`WceHeightPatch`) Inspector row. `None` for a row without one.
#[must_use]
pub fn height_patch_tip(attr: &str) -> Option<&'static str> {
    Some(match attr {
        "patch_shape" => {
            "Dome: a round hill; ridge: a hill along the outline's long middle; plateau: sides rising to a flat top; escarpment: a \
             plateau steep on the side it faces and gentle behind; basin: a hollow"
        }
        "patch_height" => "How high it rises over the ground under it (a basin: how deep it goes), metres",
        "patch_rim" => "How its sides fall: smooth, steep (straight, the height over the side width) or in three terraces",
        "patch_rim_width" => {
            "How wide its sides are (a plateau, an escarpment's face, a basin), metres: narrower is steeper; over 30 degrees units \
             cannot climb"
        }
        "patch_facing" => "An escarpment: the way its steep face looks (0 east along x, 90 along z)",
        "patch_roughness" => "How much its foot wanders inside the outline and its top is ruffled (0 to 1)",
        "patch_seed" => "The roughness's pattern",
        _ => return None,
    })
}

/// The tooltip of a building spline's (`WceBuildingSpline`) Inspector row. `None` for a row without one.
#[must_use]
pub fn building_spline_tip(attr: &str) -> Option<&'static str> {
    Some(match attr {
        "flags" => "visible: drawn in the editor (a hidden spline lays nothing); active: in the game; draggable: moved with the mouse",
        "position" => "Where the line is (its points are relative to it): moving it moves the whole line",
        "line_colour" => "The colour of the line in the viewport",
        "selected_line_colour" => "The colour of the line while it is selected",
        crate::building_spline::KEYS => {
            "The buildings laid along the line, separated by commas (edit the list below the grid). Each is laid with its x along \
            the line, as long as its model"
        }
        crate::building_spline::JOINERS => {
            "Optional: buildings laid on each joint between two of the others (a post, a pillar), to hide the gap and break the \
            line up; separated by commas (edit the list below the grid). Picked as the buildings are: in order, or by the seed"
        }
        "bspline_joiner_ends" => "A joiner at each end of the line too (an open line; a closed one has one on every joint already)",
        "bspline_random" => "On: each building is picked from the list at random, by the seed. Off: the list repeats in order",
        "bspline_seed" => "The seed of everything random here: the picks, the damage, the flips and the jitter",
        "bspline_gap" => "The space between one building and the next (metres; below 0 they overlap)",
        "bspline_align" => {
            "Tilts each building to the slope under it, end to end, so a fence follows the ground (across too with Tilt across slope). \
            Off: upright, its pivot on the ground"
        }
        "bspline_tilt_across" => {
            "With Align to ground: each building also leans with the slope across it (on a hillside, sideways). Off: it follows the \
            slope along the line only and stays level across"
        }
        "bspline_closed" => "Closes the line back to its first point (a ring: a pen, an enclosure)",
        "bspline_offset" => "How far to the right of the line the buildings stand, as it runs from its first point (metres; below 0: left)",
        "bspline_damage" => "The chance (0 to 1) that each building is laid destroyed, at a random damaged level",
        "bspline_flip" => "The chance (0 to 1) that each building is turned end for end",
        "bspline_yaw_jitter" => "How far each building may be turned about its middle, either way (degrees)",
        "bspline_side_jitter" => "How far each building may be moved across the line, either way (metres)",
        _ => return None,
    })
}

const AI_HINT: &[Prop] = polygon![
    p("subdivision_length", Kind::Slider(0.0, 100.0)),
    p("max_subdivisions", Kind::Int(0, 100)),
    Prop { attr: "generated", kind: Kind::Bool, rule: Rule::Normal, twin: Some("is_generated") },
    p("hint_type", Kind::Enum(en::AI_HINT_TYPE)),
];

const DEPLOYMENT_POLYGON: &[Prop] = polygon![
    p("subdivision_length", Kind::Slider(0.0, 100.0)),
    p("max_subdivisions", Kind::Int(0, 100)),
    p("deployment_polygon_type", Kind::Enum(en::DEPLOYMENT_POLYGON_TYPE)),
];

const ZONE_POLYGON: &[Prop] = polygon![
    p("subdivision_length", Kind::Slider(0.0, 100.0)),
    p("max_subdivisions", Kind::Int(0, 100)),
    p("locked", Kind::Bool),
    p("rank_count", Kind::Int(0, 100)),
    p("rank_distance", Kind::Slider(0.0, 100.0)),
    p("zone_skirt_distance", Kind::Slider(0.0, 100.0)),
    p("purpose", Kind::Enum(en::ZONE_PURPOSE)),
];

const SEPARATOR: &[Prop] = polygon![
    p("subdivision_length", Kind::Slider(0.0, 100.0)),
    p("max_subdivisions", Kind::Int(0, 100)),
    p("type", Kind::Enum(en::SEPARATOR_TYPE)),
];

const CIVILIAN_ZONE: &[Prop] = polygon![p("civilian_type", Kind::Text), p("civilian_amount", Kind::Text)];

/// The properties of an element of `tag`, in the order of TEd's grid; `None` for elements the grid does not edit.
pub fn schema(tag: &str) -> Option<&'static [Prop]> {
    Some(match tag {
        "BUILDING_INSTANCE" => BUILDING,
        "SIMPLE_MESH_INSTANCE" => SIMPLE_MESH,
        "ProjectedDecalInstance" => DECAL,
        "VEGETATION_INSTANCE" => VEGETATION,
        "VFXInstance" => VFX,
        "POINT_LIGHT_INSTANCE" => POINT_LIGHT,
        "UserInstanceGroup" | "INSTANCE_GROUP" => GROUP,
        "LayerInstance" => LAYER,
        "CaptureLocationInstance" => CAPTURE_LOCATION,
        "SiegeAIEdgeInstance" => SIEGE_EDGE,
        "SiegeAINodeInstance" => SIEGE_NODE,
        "DeploymentZonePolygonInstanceGroup" => DEPLOYMENT_GROUP,
        "CivilianShelter" => TERRAIN_LINE,
        "SEGMENTED_SPLINE_INSTANCE" | "SplineRiverInstance" => SPLINE,
        "AI_HINT_POLYGON_INSTANCE" => AI_HINT,
        "WceWallSpline" => WALL,
        "WceRoadSpline" => ROAD,
        "WceHeightPatch" => HEIGHT_PATCH,
        "WceBuildingSpline" => BUILDING_SPLINE,
        "WceRefHuman" | "WceRefUnit" | "WceRefShip" => REFERENCE,
        "WceMeasureLine" | "WceAngleFinder" => MEASURE,
        "WceSightPoint" => SIGHT,
        "DEPLOYMENT_ZONE_POLYGON_INSTANCE" => DEPLOYMENT_POLYGON,
        "ZONE_POLYGON_INSTANCE" => ZONE_POLYGON,
        "AISeparatorInstance" => SEPARATOR,
        "CivilianDeploymentZone" => CIVILIAN_ZONE,

        // The polygon family that has nothing of its own in TEd (no-go, go region, siege AI, vegetation exclusion, lite building zone, capture
        // location boundaries): `POLYGON_LIST_INSTANCE_SUBDIVIDED_PROJECTED`.
        "NOGO_REGION_POLYGON_INSTANCE"
        | "GO_REGION_POLYGON_INSTANCE"
        | "SIEGE_AI_POLYGON_INSTANCE"
        | "VegetationExclusionPolygonInstance"
        | "LiteBuildingZone"
        | "CaptureLocationPolygonInstance"
        | "EF_POLYGON_INSTANCE" => POLYGON,
        _ => return None,
    })
}

/// What decides a rule: the building's category (`battlefield_buildings` of the kit's database) and the polygon's shape.
#[derive(Clone, Debug, Default)]
pub struct RuleContext<'a> {
    pub category: Option<&'a str>,
    pub shape: Option<&'a str>,

    /// The element has this attribute already (a file written by TEd has `weak_wall` for the buildings that TEd shows it for, and no other).
    pub present: bool,

    /// The building's `capture_location` is set.
    pub capture_location: bool,

    /// The building exports as a prop (`export_as_prop::exports_as_prop`).
    pub export_as_prop: bool,

    /// The game applies a building's own scale (twdll's building scale hook; docs/plans/building_scale.md).
    pub building_scale: bool,
}

/// Whether the property is in the grid and whether it can be edited.
pub fn access(prop: &Prop, ctx: &RuleContext) -> Access {
    match prop.rule {
        Rule::Normal => Access::Edit,
        Rule::ReadOnly => Access::ReadOnly,
        Rule::Hidden => Access::Hidden,
        Rule::FortWall => match ctx.category {
            Some(c) => {
                if c == "fort_wall" {
                    Access::Edit
                } else {
                    Access::Hidden
                }
            }
            None => {
                if ctx.present {
                    Access::Edit
                } else {
                    Access::Hidden
                }
            }
        },

        Rule::FortWallOrUnbreachable => match ctx.category {
            Some(c) => {
                if c == "fort_wall" || c == "unbreachable_fort_wall" {
                    Access::Edit
                } else {
                    Access::Hidden
                }
            }
            None => {
                if ctx.present {
                    Access::Edit
                } else {
                    Access::Hidden
                }
            }
        },

        Rule::CircleShape => match ctx.shape {
            Some("PS_CIRCLE" | "PS_SEMICIRCLE") => Access::ReadOnly,
            _ => Access::Hidden,
        },

        Rule::NoCaptureLocation => {
            if ctx.capture_location {
                Access::ReadOnly
            } else {
                Access::Edit
            }
        }
        Rule::WhenExportedAsProp => {
            if ctx.export_as_prop || ctx.building_scale {
                Access::Edit
            } else {
                Access::Hidden
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Edit,
    ReadOnly,
    Hidden,
}

// ---- values

/// `true` / `false`; anything else reads as false.
pub fn parse_bool(text: &str) -> bool {
    matches!(text.trim(), "true" | "1")
}

pub fn format_bool(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

/// A number the way the grid shows it; `None` for text that is not one.
pub fn parse_float(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok()
}

pub fn parse_int(text: &str) -> Option<i64> {
    let t = text.trim();
    t.parse::<i64>().ok().or_else(|| t.parse::<f64>().ok().map(|v| v.round() as i64))
}

/// `vector(x,y)`.
pub fn parse_vec2(text: &str) -> Option<[f32; 2]> {
    let inner = text.trim().strip_prefix("vector(")?.strip_suffix(')')?;
    let (a, b) = inner.split_once(',')?;
    Some([a.trim().parse().ok()?, b.trim().parse().ok()?])
}

pub fn format_vec2(v: [f32; 2]) -> String {
    format!("vector({},{})", format_ted_number(f64::from(v[0])), format_ted_number(f64::from(v[1])))
}

pub fn parse_vec3_text(text: &str) -> Option<[f32; 3]> {
    parse_vec3(text, "vector").map(|v| [v.x as f32, v.y as f32, v.z as f32])
}

pub fn format_vec3(v: [f32; 3]) -> String {
    format!("vector({},{},{})", format_ted_number(f64::from(v[0])), format_ted_number(f64::from(v[1])), format_ted_number(f64::from(v[2])))
}

/// `argb(r,g,b,a)`.
pub fn parse_colour(text: &str) -> Option<[f32; 4]> {
    let inner = text.trim().strip_prefix("argb(")?.strip_suffix(')')?;
    let mut it = inner.split(',').map(|x| x.trim().parse::<f32>());
    let c = [it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?];
    it.next().is_none().then_some(c)
}

/// A colour component: the shortest text of the float32 with at least one decimal (`1.0`, `0.74902`).
fn colour_number(v: f32) -> String {
    let s = format_ted_number(f64::from(v));
    if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("nan") { s } else { format!("{s}.0") }
}

pub fn format_colour(c: [f32; 4]) -> String {
    format!("argb({},{},{},{})", colour_number(c[0]), colour_number(c[1]), colour_number(c[2]), colour_number(c[3]))
}

pub fn format_float(v: f32) -> String {
    format_ted_number(f64::from(v))
}

/// The seasons that are set; every season when the attribute is missing.
pub fn parse_seasons(text: &str) -> [bool; 4] {
    let mut on = [false; 4];
    for t in text.split('|').map(str::trim) {
        if let Some(i) = en::SEASONS.iter().position(|(f, _)| *f == t) {
            on[i] = true;
        }
    }

    on
}

/// TEd's text: a leading space and the seasons in the order winter, spring, summer, autumn.
pub fn format_seasons(on: [bool; 4]) -> String {
    let names = en::SEASONS.iter().zip(on).filter(|(_, o)| *o).map(|((f, _), _)| *f).collect::<Vec<_>>();
    format!(" {}", names.join("|"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_of_a_wall_has_a_tooltip() {
        for p in WALL {
            assert!(wall_tip(p.attr).is_some_and(|t| !t.is_empty()), "{} has no tooltip", p.attr);
        }
    }

    #[test]
    fn every_row_of_a_sight_point_has_a_tooltip() {
        for p in SIGHT {
            assert!(sight_tip(p.attr).is_some_and(|t| !t.is_empty()), "{} has no tooltip", p.attr);
        }
    }

    #[test]
    fn colours_keep_one_decimal_like_ted() {
        assert_eq!(format_colour([1.0, 0.0, 0.0, 1.0]), "argb(1.0,0.0,0.0,1.0)");
        assert_eq!(format_colour([1.0, 0.74902, 0.545098, 1.0]), "argb(1.0,0.74902,0.545098,1.0)");
        assert_eq!(format_colour([0.65, 0.0, 0.0, 1.0]), "argb(0.65,0.0,0.0,1.0)");
        assert_eq!(parse_colour("argb(1.0,0.74902,0.545098,1.0)"), Some([1.0, 0.74902, 0.545098, 1.0]));
        assert_eq!(parse_colour("argb(1.0,0.0,0.0)"), None);
    }

    #[test]
    fn seasons_round_trip() {
        let all = " SEASON_BF_WINTER|SEASON_BF_SPRING|SEASON_BF_SUMMER|SEASON_BF_AUTUMN";
        assert_eq!(parse_seasons(all), [true; 4]);
        assert_eq!(format_seasons([true; 4]), all);
        assert_eq!(format_seasons([false, true, true, true]), " SEASON_BF_SPRING|SEASON_BF_SUMMER|SEASON_BF_AUTUMN");
        assert_eq!(format_seasons([false; 4]), " ");
    }

    #[test]
    fn vectors_round_trip() {
        assert_eq!(format_vec2([1.0, 2.5]), "vector(1,2.5)");
        assert_eq!(parse_vec2("vector(1,2.5)"), Some([1.0, 2.5]));
        assert_eq!(format_vec3([0.0, 17.0, -3.25]), "vector(0,17,-3.25)");
        assert_eq!(parse_vec3_text("vector(0,17,-3.25)"), Some([0.0, 17.0, -3.25]));
    }

    #[test]
    fn building_rules_follow_the_category() {
        let b = schema("BUILDING_INSTANCE").unwrap();
        let weak = b.iter().find(|x| x.attr == "weak_wall").unwrap();
        let dock = b.iter().find(|x| x.attr == "dockable").unwrap();
        let wall = RuleContext { category: Some("fort_wall"), ..Default::default() };
        let unb = RuleContext { category: Some("unbreachable_fort_wall"), ..Default::default() };
        let generic = RuleContext { category: Some("generic"), ..Default::default() };
        assert_eq!((access(weak, &wall), access(dock, &wall)), (Access::Edit, Access::Edit));
        assert_eq!((access(weak, &unb), access(dock, &unb)), (Access::Hidden, Access::Edit));
        assert_eq!((access(weak, &generic), access(dock, &generic)), (Access::Hidden, Access::Hidden));
    }

    #[test]
    fn a_capture_location_greys_out_export_as_prop() {
        let prop = schema("BUILDING_INSTANCE").unwrap().iter().find(|p| p.attr == crate::export_as_prop::EXPORT_AS_PROP_ATTR).unwrap();
        assert_eq!(prop.label(), "Export as prop");
        assert_eq!(access(prop, &RuleContext::default()), Access::Edit);
        assert_eq!(access(prop, &RuleContext { capture_location: true, ..Default::default() }), Access::ReadOnly);
    }

    #[test]
    fn a_buildings_scale_is_for_props() {
        let scale = schema("BUILDING_INSTANCE").unwrap().iter().find(|p| p.attr == "scale").unwrap();
        assert_eq!(access(scale, &RuleContext::default()), Access::Hidden, "never set, not a prop");
        assert_eq!(access(scale, &RuleContext { present: true, ..Default::default() }), Access::Hidden, "kept in the file, not shown");
        assert_eq!(access(scale, &RuleContext { export_as_prop: true, ..Default::default() }), Access::Edit);
        assert_eq!(access(scale, &RuleContext { building_scale: true, ..Default::default() }), Access::Edit, "the game scales buildings");
    }

    #[test]
    fn every_schema_starts_like_teds_grid() {
        for tag in ["BUILDING_INSTANCE", "VEGETATION_INSTANCE", "POINT_LIGHT_INSTANCE", "AI_HINT_POLYGON_INSTANCE", "LayerInstance"] {
            let s = schema(tag).unwrap();
            assert_eq!(s[0].attr, "flags", "{tag}");
        }

        assert!(schema("NoSuchInstance").is_none());
    }
}
