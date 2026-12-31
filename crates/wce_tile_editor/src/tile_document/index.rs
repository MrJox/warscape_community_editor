//! The element index, the building models of the tile, the marker lists, and what the document answers about an element.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rayon::prelude::*;
use wce_formats::bmd3k;
use wce_formats::c_num::strtod_prefix;
use wce_formats::tile_climate::ClimateList;
use wce_foundation::math::{Double3, Double3x3, Float3, Float4x4};
use wce_foundation::{log, wce_prof};
use wce_scene::render_scene::{LfMap, Overlay, overlay_colour};
use wce_tile::building_db::BuildingDb;
pub(crate) use wce_tile::building_pieces::{
    copied_piece, destruct_number, piece_copy, piece_tag, plain_piece, static_piece, unnamed_piece, working_anim,
};
use wce_tile::sight::Seen;
use wce_tile::ted_scene::{TedScene, parse_vec3};
use wce_tile::world_transform::{WorldTransform, euler_matrix, world_transform};
pub(crate) use wce_walls::building::folder_named_pieces;

use super::{
    BuildingModel, INSTANCE_BIT, Index, LAYER_BIT, Markers, POLYGON_BIT, PieceProps, PieceState, PieceStatus, Placement, Tile,
    TileTypeStyle,
};
use crate::climate_db::effective_climates;

pub fn style_of(t: &str) -> TileTypeStyle {
    let s = |r: f32, g: f32, b: f32, size: f32, cross: bool| TileTypeStyle { color: overlay_colour(r, g, b, 1.0), size, cross };
    match t {
        "BUILDING_INSTANCE" => s(0.85, 0.45, 0.2, 5.0, false),
        "VEGETATION_INSTANCE" => s(0.2, 0.7, 0.25, 1.5, true),
        "ProjectedDecalInstance" => s(0.55, 0.45, 0.35, 1.5, true),
        "VFXInstance" => s(0.75, 0.35, 0.9, 2.0, false),
        "POINT_LIGHT_INSTANCE" => s(1.0, 0.95, 0.4, 1.5, true),
        "SIMPLE_MESH_INSTANCE" => s(0.6, 0.6, 0.75, 4.0, false),
        "CaptureLocationInstance" => s(0.2, 0.6, 1.0, 3.0, false),
        "WceRefHuman" | "WceRefUnit" | "WceRefShip" => s(1.0, 0.8, 0.2, 1.5, true),
        "WceSightPoint" => s(0.3, 0.95, 0.55, 1.5, false),
        "SiegeAINodeInstance" | "SiegeAIEdgeInstance" => s(0.95, 0.2, 0.2, 2.0, false),
        _ if t.contains("POLYGON") || t.contains("Polygon") || t.contains("Zone") || t == "AISeparatorInstance" => {
            let [r, g, b] = polygon_colour(t);
            s(r, g, b, 1.5, true)
        }

        _ => s(0.8, 0.8, 0.8, 2.0, false),
    }
}

/// The types of polygon drawn filled.
pub const FILLED_TYPES: [&str; 11] = [
    "AI_HINT_POLYGON_INSTANCE",
    "CaptureLocationPolygonInstance",
    "CivilianDeploymentZone",
    "DEPLOYMENT_ZONE_POLYGON_INSTANCE",
    "EF_POLYGON_INSTANCE",
    "GO_REGION_POLYGON_INSTANCE",
    "LiteBuildingZone",
    "NOGO_REGION_POLYGON_INSTANCE",
    "SIEGE_AI_POLYGON_INSTANCE",
    "VegetationExclusionPolygonInstance",
    "ZONE_POLYGON_INSTANCE",
];

/// The AI hint types that are areas (a closed polygon); every other type is an open line. As CA's tiles save them (Attila's kit, 904
/// tiles: assault areas, forests, bridge crossings, defensive hills and the fort perimeter closed, all the other types open).
pub const AI_HINT_AREAS: [&str; 5] =
    ["AIH_AMBUSH_ASSAULT_AREA", "AIH_AMBUSH_FOREST", "AIH_BRIDGE_CROSSING", "AIH_DEFENSIVE_HILL", "AIH_FORT_PERIMETER"];

/// An AI hint's type when it has none: the kit's template's.
pub const AI_HINT_DEFAULT_TYPE: &str = "AIH_AMBUSH_FOREST";

/// Whether an AI hint of this type (none: the default type) is a closed shape.
pub fn ai_hint_closed(hint_type: Option<&str>) -> bool {
    AI_HINT_AREAS.contains(&hint_type.unwrap_or(AI_HINT_DEFAULT_TYPE))
}

/// The look of a siege AI node's Boundary and a street edge's Street boundaries: what their holder walks over, unlike the node's
/// Bounding Box and the edge's Street (the siege AI polygon's orange), so that a node and its Boundary tell apart.
pub const SIEGE_BOUNDARY: &str = "WceSiegeBoundary";

/// Whether a siege AI shape of this name is a Boundary (a node's, or a street edge's Street boundary).
pub fn is_siege_boundary(name: &str) -> bool {
    matches!(name, "Boundary" | "Street boundary")
}

/// The types of polygon and line with entries of their own in the overlay colour table; anything else shares the last.
const SLOT_TYPES: [&str; 18] = [
    "AI_HINT_POLYGON_INSTANCE",
    "CaptureLocationPolygonInstance",
    "CivilianDeploymentZone",
    "DEPLOYMENT_ZONE_POLYGON_INSTANCE",
    "EF_POLYGON_INSTANCE",
    "GO_REGION_POLYGON_INSTANCE",
    "LiteBuildingZone",
    "NOGO_REGION_POLYGON_INSTANCE",
    "SIEGE_AI_POLYGON_INSTANCE",
    "VegetationExclusionPolygonInstance",
    "ZONE_POLYGON_INSTANCE",
    "AISeparatorInstance",
    SIEGE_BOUNDARY,
    "SplineRiverInstance",
    "SEGMENTED_SPLINE_INSTANCE",
    "WceWallSpline",
    "WceMeasureLine",
    "WceAngleFinder",
];

/// The outline's opacity at which the line along an edge is opaque: the default look.
const OPAQUE_LINE: f32 = 0.85;

/// The entries of a type's fill, outline ribbon and the line along it in the overlay colour table: the vertices keep them, so that a
/// change of the look is a change of the table alone (a slider drag, every frame), not of every polygon's geometry.
pub(crate) fn polygon_slots(ty: &str) -> (usize, usize, usize) {
    let i = SLOT_TYPES.iter().position(|t| *t == ty).unwrap_or(SLOT_TYPES.len());
    (3 * i, 3 * i + 1, 3 * i + 2)
}

/// The deployment polygon types, in the order of their colours.
const DEPLOYMENT_TYPES: [&str; 4] =
    ["DZPT_ADDITIVE", "DZPT_SUBSTRACTIVE", "DZPT_GUERRILLA_EXCLUSION_ADDITIVE", "DZPT_GUERRILLA_EXCLUSION_SUBTRACTIVE"];

/// The deployment polygons' colours, as the minimap's (`minimap_panel::draw_zones`): per alliance (the defender's, 1, blue; the attacker's,
/// 0, red; Launch in game's further sides 2 to 7 yellow, green, purple, cyan, orange, pink; any other as 7's), per type (standard
/// additive, standard subtractive darker, guerrilla exclusion additive paler, guerrilla exclusion subtractive paler and darker).
const DEPLOYMENT_COLOURS: [[[f32; 3]; 4]; 8] = [
    [[0.27, 0.43, 1.0], [0.15, 0.25, 0.6], [0.6, 0.68, 1.0], [0.34, 0.4, 0.62]],
    [[1.0, 0.27, 0.24], [0.6, 0.15, 0.13], [1.0, 0.62, 0.55], [0.62, 0.38, 0.34]],
    [[0.94, 0.78, 0.16], [0.56, 0.46, 0.09], [0.97, 0.9, 0.55], [0.6, 0.55, 0.32]],
    [[0.3, 0.85, 0.35], [0.18, 0.51, 0.21], [0.72, 0.94, 0.74], [0.45, 0.58, 0.46]],
    [[0.7, 0.4, 1.0], [0.42, 0.24, 0.6], [0.88, 0.76, 1.0], [0.55, 0.47, 0.62]],
    [[0.2, 0.85, 0.9], [0.12, 0.51, 0.54], [0.68, 0.94, 0.96], [0.42, 0.58, 0.6]],
    [[1.0, 0.55, 0.15], [0.6, 0.33, 0.09], [1.0, 0.82, 0.66], [0.62, 0.51, 0.41]],
    [[1.0, 0.45, 0.75], [0.6, 0.27, 0.45], [1.0, 0.78, 0.9], [0.62, 0.48, 0.56]],
];

/// A deployment polygon's look: its zone's `alliance_id` (none: 0's) and its `deployment_polygon_type` (unknown: additive).
pub fn deployment_variant(alliance: &str, polygon_type: &str) -> usize {
    let a = match alliance.trim() {
        "1" => 0,
        "0" | "" => 1,
        other => other.parse::<usize>().map_or(2, |k| k.clamp(2, DEPLOYMENT_COLOURS.len() - 1)),
    };

    a * DEPLOYMENT_TYPES.len() + DEPLOYMENT_TYPES.iter().position(|t| *t == polygon_type).unwrap_or(0)
}

/// The colour of a deployment polygon's look.
pub fn deployment_colour(variant: usize) -> [f32; 3] {
    let v = variant.min(DEPLOYMENT_COLOURS.len() * DEPLOYMENT_TYPES.len() - 1);
    DEPLOYMENT_COLOURS[v / DEPLOYMENT_TYPES.len()][v % DEPLOYMENT_TYPES.len()]
}

// The types' entries, the deployment looks', the sight areas' and the AI hints' fit the table.
const _: () = assert!(
    3 * (SLOT_TYPES.len() + 1 + DEPLOYMENT_COLOURS.len() * DEPLOYMENT_TYPES.len() + SIGHT_LOOKS.len() + AI_HINT_VARIANTS)
        <= wce_scene::render_scene::OVERLAY_SLOTS
);

/// The AI hint types' colours (`hint_type`; what the game does with each: docs/re/battle_ai.md), so that the hints tell apart at a
/// glance: the deployment, siege and river types strongest, the terrain analyser's paler, the one it loads and never reads (no effect in
/// Attila) last. The types it drops on load share a grey, a siege graph type (never read from a plain hint) a dark red, any other the AI
/// hint's own yellow.
pub const AI_HINT_LOOKS: [(&str, [f32; 3]); 17] = [
    // Used.
    ("AIH_DEFAULT_DEPLOYMENT_LINE", [1.0, 0.85, 0.2]),
    ("AIH_FORT_APPROACH", [1.0, 0.62, 0.7]),
    ("AIH_FORT_PERIMETER", [0.8, 0.65, 1.0]),
    ("AIH_AMBUSH_FOREST", [0.1, 0.65, 0.45]),
    ("AIH_RIVER_EDGE", [0.45, 0.8, 1.0]),
    ("AIH_BEACH_LANDING", [0.95, 0.78, 0.5]),
    ("AIH_AMBUSH_DEFENDER_INITIAL_PATH", [0.45, 0.35, 1.0]),
    // Read by the terrain analyser.
    ("AIH_DEFENSIVE_HILL", [0.72, 0.6, 0.42]),
    ("AIH_BRIDGE_CROSSING", [0.55, 0.65, 0.82]),
    ("AIH_COVER_LINE", [0.6, 0.78, 0.6]),
    ("AIH_AMBUSH_MELEE_LINE", [0.8, 0.55, 0.55]),
    ("AIH_AMBUSH_MISSILE_LINE", [0.78, 0.75, 0.5]),
    ("AIH_AMBUSH_CAVALRY_LINE", [0.62, 0.58, 0.8]),
    ("AIH_AMBUSH_ASSAULT_AREA", [0.72, 0.5, 0.68]),
    ("AIH_AMBUSH_FIREBALL_LINE", [0.85, 0.6, 0.42]),
    ("AIH_SUITABLE_GROUND_BOMBARDMENT", [0.7, 0.45, 0.3]),
    // Loaded, never read.
    ("AIH_BEACH_LANDING_FORT_APPROACH", [0.85, 0.65, 0.72]),
];

/// The colour of the hint types the game drops on load.
const AI_HINT_DROPPED: [f32; 3] = [0.58, 0.58, 0.58];

/// The colour of a siege graph type on a plain hint.
const AI_HINT_SIEGE: [f32; 3] = [0.6, 0.22, 0.18];

/// The AI hint looks: one per type of [`AI_HINT_LOOKS`], then the dropped types', a siege graph type's and any other's.
const AI_HINT_VARIANTS: usize = AI_HINT_LOOKS.len() + 3;

/// An AI hint's look, by its `hint_type`.
pub fn ai_hint_variant(hint_type: &str) -> usize {
    let t = hint_type.trim();
    match AI_HINT_LOOKS.iter().position(|(k, _)| *k == t) {
        Some(i) => i,
        None if super::ai_hint_checks::DROPPED.contains(&t) => AI_HINT_LOOKS.len(),
        None if super::ai_hint_checks::SIEGE_GRAPH.contains(&t) => AI_HINT_LOOKS.len() + 1,
        None => AI_HINT_LOOKS.len() + 2,
    }
}

/// The colour of an AI hint look.
pub fn ai_hint_colour(variant: usize) -> [f32; 3] {
    match variant.checked_sub(AI_HINT_LOOKS.len()) {
        None => AI_HINT_LOOKS[variant].1,
        Some(0) => AI_HINT_DROPPED,
        Some(1) => AI_HINT_SIEGE,
        Some(_) => polygon_colour("AI_HINT_POLYGON_INSTANCE"),
    }
}

/// The entries of an AI hint look in the overlay colour table: after the sight areas'.
pub(crate) fn ai_hint_slots(variant: usize) -> (usize, usize, usize) {
    let i =
        SLOT_TYPES.len() + 1 + DEPLOYMENT_COLOURS.len() * DEPLOYMENT_TYPES.len() + SIGHT_LOOKS.len() + variant.min(AI_HINT_VARIANTS - 1);
    (3 * i, 3 * i + 1, 3 * i + 2)
}

/// The sight areas' looks (`sight.rs`, the sight points' views and the defenders' shading), as the Areas chip lists them: their keys
/// among the look's factors, what each colour stands for and the [`Seen`] it is drawn for.
pub const SIGHT_LOOKS: [(&str, &str, Seen); 3] = [
    ("WceSight:whole", "Seen whole, or hit and seen", Seen::Whole),
    ("WceSight:partly", "Head only, or hit only by an arc", Seen::Partly),
    ("WceSight:hidden", "Hidden, or out of reach", Seen::Hidden),
];

/// How strong a sight area's edge ribbon and line are at the look's default outlines (`PolygonLook::default`): its Outlines scale them
/// from there (at 1 they stay under 1). Their fill is a polygon type's: All fills times its row.
const SIGHT_EDGE_ALPHAS: [f32; 2] = [0.55, 0.8];

/// The entries of a sight area's look ([`SIGHT_LOOKS`], by its [`Seen`]) in the overlay colour table: after the deployment looks'.
pub(crate) fn sight_slots(seen: Seen) -> (usize, usize, usize) {
    let k = SIGHT_LOOKS.iter().position(|l| l.2 == seen).unwrap_or(0);
    let i = SLOT_TYPES.len() + 1 + DEPLOYMENT_COLOURS.len() * DEPLOYMENT_TYPES.len() + k;
    (3 * i, 3 * i + 1, 3 * i + 2)
}

/// The entries of a deployment polygon look in the overlay colour table: after the types' (and the shared last one's).
pub(crate) fn deployment_slots(variant: usize) -> (usize, usize, usize) {
    let i = SLOT_TYPES.len() + 1 + variant;
    (3 * i, 3 * i + 1, 3 * i + 2)
}

/// The overlay colour table of a look.
pub(crate) fn polygon_slot_table(look: &super::PolygonLook) -> [[f32; 4]; wce_scene::render_scene::OVERLAY_SLOTS] {
    let mut table = [[0.0; 4]; wce_scene::render_scene::OVERLAY_SLOTS];
    let mut put = |[r, g, b]: [f32; 3], (fill, outline, line): (usize, usize, usize), ty: &str| {
        table[fill] = [r, g, b, look.fill_of(ty)];
        table[outline] = [r, g, b, look.outline];
        table[line] = [r, g, b, (look.outline / OPAQUE_LINE).min(1.0)];
    };

    for ty in SLOT_TYPES.iter().copied().chain([""]) {
        // A siege Boundary is filled as the siege AI polygons are (their row in the Areas chip).
        put(polygon_colour(ty), polygon_slots(ty), if ty == SIEGE_BOUNDARY { "SIEGE_AI_POLYGON_INSTANCE" } else { ty });
    }

    for v in 0..DEPLOYMENT_COLOURS.len() * DEPLOYMENT_TYPES.len() {
        put(deployment_colour(v), deployment_slots(v), "DEPLOYMENT_ZONE_POLYGON_INSTANCE");
    }

    for v in 0..AI_HINT_VARIANTS {
        put(ai_hint_colour(v), ai_hint_slots(v), "AI_HINT_POLYGON_INSTANCE");
    }

    // The sight areas: filled as a polygon type is (All fills times the row, opaque only at 1: anchored at the old default, they were
    // opaque from All fills 0.79 up), their edges scaled from how strong they are at the default outlines.
    let edges = look.outline / super::PolygonLook::default().outline;
    for (key, _, seen) in SIGHT_LOOKS {
        let [r, g, b] = super::sight::seen_colour(seen);
        let (fill, outline, line) = sight_slots(seen);
        table[fill] = [r, g, b, look.fill_of(key)];
        table[outline] = [r, g, b, (SIGHT_EDGE_ALPHAS[0] * edges).min(1.0)];
        table[line] = [r, g, b, (SIGHT_EDGE_ALPHAS[1] * edges).min(1.0)];
    }

    table
}

/// A polygon type's colour (its cover's fill and edges), and the lines' (splines, separators).
pub fn polygon_colour(t: &str) -> [f32; 3] {
    match t {
        "AI_HINT_POLYGON_INSTANCE" => [1.0, 0.85, 0.2],
        "NOGO_REGION_POLYGON_INSTANCE" => [0.95, 0.2, 0.2],
        "GO_REGION_POLYGON_INSTANCE" => [0.3, 0.9, 0.35],
        "SIEGE_AI_POLYGON_INSTANCE" => [1.0, 0.5, 0.1],
        SIEGE_BOUNDARY => [0.95, 0.3, 0.85],
        "VegetationExclusionPolygonInstance" => [0.65, 0.85, 0.15],
        "ZONE_POLYGON_INSTANCE" => [0.2, 0.8, 0.7],
        "DEPLOYMENT_ZONE_POLYGON_INSTANCE" | "DeploymentZonePolygonInstanceGroup" => [0.25, 0.45, 1.0],
        "CaptureLocationPolygonInstance" => [0.2, 0.85, 1.0],
        "CivilianDeploymentZone" => [1.0, 0.45, 0.75],
        "LiteBuildingZone" => [0.65, 0.45, 1.0],
        "AISeparatorInstance" => [0.95, 0.95, 0.95],
        "SplineRiverInstance" => [0.3, 0.6, 1.0],
        "SEGMENTED_SPLINE_INSTANCE" => [0.8, 0.62, 0.4],
        "WceWallSpline" => [0.75, 0.75, 0.75],
        "WceRoadSpline" => [0.8, 0.62, 0.4],
        "WceBuildingSpline" => [0.85, 0.55, 0.3],
        "WceMeasureLine" => [1.0, 0.95, 0.3],
        "WceAngleFinder" => [0.45, 0.85, 1.0],
        _ => [0.3, 0.9, 0.9],
    }
}

/// A number the way `std::from_chars` reads one: no leading whitespace or '+', otherwise what `strtod` reads.
fn from_chars(s: &str) -> Option<(f64, usize)> {
    match s.as_bytes().first() {
        None | Some(b'+' | b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C) => None,
        Some(_) => strtod_prefix(s),
    }
}

/// "vector(1,2,3)" / "euler(..)" (prefix) or "x,y,z" (empty prefix); spaces are allowed around the numbers. `None` when the text is anything
/// else. Numbers `from_chars` does not take ("+1", " 1") go through `parse_vec3`.
pub(crate) fn parse_triple(s: &str, prefix: &str) -> Option<Double3> {
    let mut s = s;
    if !prefix.is_empty() {
        if s.len() < prefix.len() + 2 || !s.starts_with(prefix) || s.as_bytes()[prefix.len()] != b'(' || !s.ends_with(')') {
            return None;
        }

        s = &s[prefix.len() + 1..s.len() - 1];
    }

    let mut out = [0.0; 3];
    let mut p = s;
    for (i, slot) in out.iter_mut().enumerate() {
        p = p.trim_start_matches(' ');
        let Some((v, used)) = from_chars(p) else { return parse_vec3(s, "") };
        *slot = v;
        p = &p[used..];
        if i < 2 {
            p = p.trim_start_matches(' ');
            p = p.strip_prefix(',')?;
        }
    }

    Some(out.into())
}

/// [`Tile::shown_overlay`] on an LF map (none: as it is).
pub(crate) fn lifted_overlay(mut o: Overlay, lf: Option<&LfMap>) -> Overlay {
    if let Some(lf) = lf {
        for v in o.lines.iter_mut().chain(&mut o.triangles) {
            v.p.y += lf.height_at(v.p.x, v.p.z);
        }
    }

    o
}

pub(crate) fn matrix_of(w: &WorldTransform, unit: f64, scale: Option<Double3>) -> Float4x4 {
    let mut m = Float4x4::IDENTITY;
    let s = scale.unwrap_or(Double3::new(1.0, 1.0, 1.0));
    for (row, rotation) in m.m.iter_mut().zip(&w.rotation.m) {
        for (c, v) in row.iter_mut().take(3).enumerate() {
            *v = (rotation[c] * s[c]) as f32;
        }
    }

    m.m[0][3] = (w.position.x / unit) as f32;
    m.m[1][3] = (w.position.y / unit) as f32;
    m.m[2][3] = (w.position.z / unit) as f32;
    m
}

fn text(raw: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(raw)
}

/// Whether the game loads a layer of this export type (`LayerExportType_...`) in a battle with these escalation upgrades (bit n - 1 for
/// `escalation<n>`): not a "Don't Export" layer, nor an escalation layer whose upgrade the battle lacks (tile_upgrades_ex.xml: the upgrade
/// `escalation<n>` turns on the optional layer `escalation<n>`, the layer's `bmd_data_escalation<n>`).
pub(crate) fn in_game(export_type: &str, escalations: u8) -> bool {
    match export_type.strip_prefix("LayerExportType_").unwrap_or(export_type) {
        "Off" => false,
        "Escalation1" => escalations & 1 != 0,
        "Escalation2" => escalations & 2 != 0,
        "Escalation3" => escalations & 4 != 0,
        _ => true,
    }
}

/// Whether what is below `elem` comes from object files of its own (a Three Kingdoms tile's settlement districts and other layers): the game
/// loads those, though their layers are not exported.
fn of_own_files(doc: &wce_formats::xml_doc::XmlDoc, elem: usize) -> bool {
    let tied = |c: usize| doc.find_attr(c, wce_tile::project_files::DISTRICT_REF_ATTR).is_some();
    doc.elements()[elem].children.iter().any(|&c| tied(c) || of_own_files(doc, c))
}

/// Between a building's key and its own tags in the index's keys (`set03_ridges01|settlement_district_wo`): a Three Kingdoms composite
/// building shows the parts of its settlement district, or of the tags its layer gives it.
const TAGS_KEY_SEP: char = '|';

/// The building key of a key of the index: without its tags.
pub(super) fn plain_key(key: &str) -> &str {
    key.split_once(TAGS_KEY_SEP).map_or(key, |(k, _)| k)
}

/// The own tags of a key of the index.
fn key_tags(key: &str) -> Vec<String> {
    key.split_once(TAGS_KEY_SEP).map_or(vec![], |(_, tags)| tags.split_whitespace().map(str::to_owned).collect())
}

/// The district of a district file reference (`bmd_data.settlement_district_region_2_settlement_district_wo.bin#...`):
/// `settlement_district_wo`, the last district named in the file's name.
fn district_of(reference: &str) -> Option<&str> {
    let file = reference.split('#').next()?.strip_suffix(".bin")?;
    let district = &file[file.rfind("settlement_district_")?..];
    (!district.starts_with("settlement_district_region")).then_some(district)
}

/// The parsed local transform and flags of one element.
#[derive(Clone, Default)]
struct Local<'a> {
    pos: Option<Double3>,
    eul: Option<Double3>,

    /// `eul` as a matrix (made in the parallel pass: the trigonometry was a good part of the serial one).
    rot: Option<Double3x3>,

    /// The model key of a building (with its own tags, [`TAGS_KEY_SEP`]), vegetation or simple mesh instance (not empty).
    key: Option<std::borrow::Cow<'a, str>>,

    /// 1: has a flags attribute, 2: OIF_VISIBLE, 4: OIF_ACTIVE.
    flagbits: u8,

    /// A layer the game view leaves out ([`TileDisplay::game_layers`](super::TileDisplay::game_layers)).
    not_in_game: bool,

    /// Not in the viewed variation of a combined project (`wce_tile::variations::View`): not shown, not picked.
    gone: bool,
    kind: u8,
    mode: u8,
    scale: Option<[f32; 3]>,
}

/// What parsing one element's own attributes needs (`Parse::local`): read in parallel, so no `Tile` (not `Sync`).
struct Parse<'a> {
    doc: &'a wce_formats::xml_doc::XmlDoc,
    view: Option<&'a wce_tile::variations::View>,
    game_layers: Option<u8>,
    building_scale: bool,

    /// By type id: a layer, a type that is never an instance.
    layer: Vec<bool>,
    plain: Vec<bool>,

    /// The type ids that name their model by key: buildings, vegetation, simple meshes.
    keyed: [Option<usize>; 3],

    /// A road piece's guide's type id.
    guide: Option<u16>,
}

impl<'a> Parse<'a> {
    fn new(t: &'a Tile, names: &[String]) -> Self {
        Self {
            doc: t.project.scene.doc(),
            view: t.project.view.as_ref(),
            game_layers: t.display.game_layers,
            building_scale: t.building_scale,
            layer: names
                .iter()
                .map(|s| matches!(s.as_str(), "LayerInstance" | "UserInstanceGroup" | "INSTANCE_GROUP" | "SCENE_GRAPH"))
                .collect(),
            plain: names.iter().map(|s| matches!(s.as_str(), "point" | "points" | "children" | "camera")).collect(),
            keyed: ["BUILDING_INSTANCE", "VEGETATION_INSTANCE", "SIMPLE_MESH_INSTANCE"].map(|k| names.iter().position(|s| s == k)),
            guide: names.iter().position(|s| s == wce_tile::new_instances::ROAD_GUIDE).map(|t| t as u16),
        }
    }

    /// Element `i`'s (of type id `t`) local transform, flags and kind, from its own attributes.
    fn local(&self, t: usize, i: usize) -> Local<'a> {
        let (doc, view) = (self.doc, self.view);
        let els = doc.elements();
        let mut l = Local::default();
        let mut kind = if self.layer[t] { LAYER_BIT } else { 0 };

        // Of a combined project: what no shown variation has, and what is gone through (a variation folder, a group of other
        // variations: no transform, no flags of its own).
        if let Some(v) = view
            && (v.is_gone(i) || v.is_through(i))
        {
            l.gone = v.is_gone(i);
            l.kind = kind;
            return l;
        }

        // Points, wrappers: nothing to parse (a point's position is a plain triple, not a vector).
        if self.plain[t] && kind == 0 {
            return l;
        }

        // The viewed variation's own values where it has them (a group's pivot, an instance's height on its terrain).
        let raw = |name: &str| match view {
            Some(v) => v.raw(doc, i, name),
            None => doc.find_attr(i, name).map(|k| doc.attr_raw(i, k)),
        };
        if let Some(fv) = raw("flags") {
            let fv = text(fv);
            l.flagbits = 1 | if fv.contains("OIF_VISIBLE") { 2 } else { 0 } | if fv.contains("OIF_ACTIVE") { 4 } else { 0 };
        }

        if let Some(mask) = self.game_layers.filter(|_| kind == LAYER_BIT) {
            l.not_in_game = raw("export_type").is_some_and(|r| !in_game(&text(r), mask)) && !of_own_files(doc, i);
        }

        l.pos = raw("position").and_then(|r| parse_triple(&text(r), "vector"));
        l.eul = raw("orientation").and_then(|r| parse_triple(&text(r), "euler"));
        l.rot = l.eul.map(euler_matrix);
        if kind == 0 && l.pos.is_some() {
            kind |= INSTANCE_BIT;
            if let Some(m) = raw("surface_mode") {
                l.mode = match m {
                    b"MSM_LANDSCAPE" => 1,
                    b"MSM_FREEFORM" => 2,
                    _ => 0,
                };
            }

            // Without twdll's building scale hook the game draws a building at scale 1 unless it exports as a prop: so does the viewport.
            let value = |name: &str| raw(name).map(|r| text(r).into_owned());
            let unscaled = !self.building_scale
                && els[i].name == "BUILDING_INSTANCE"
                && !wce_tile::export_as_prop::exports_as_prop(
                    value(wce_tile::export_as_prop::EXPORT_AS_PROP_ATTR).as_deref(),
                    value("capture_location").as_deref(),
                );
            if let Some(r) = raw("scale").filter(|_| !unscaled) {
                let r = text(r);
                if let Some(s3) = parse_triple(&r, "vector") {
                    l.scale = Some([s3[0] as f32, s3[1] as f32, s3[2] as f32]);
                } else if let Some((d, _)) = strtod_prefix(&r) {
                    l.scale = Some([d as f32; 3]);
                }
            }

            // A polygon: an instance with a <points> child holding <point>s.
            if let Some(&c) = els[i].children.iter().find(|&&c| els[c].name == "points")
                && els[c].children.iter().any(|&p| els[p].name == "point")
            {
                kind |= POLYGON_BIT;
            }

            if self.keyed.contains(&Some(t))
                && let Some(k) = doc.find_attr(i, "key")
            {
                l.key = Some(text(doc.attr_raw(i, k))).filter(|k| !k.is_empty());
                if let Some(key) = l.key.as_mut().filter(|_| self.keyed[0] == Some(t)) {
                    let own = |name: &str| doc.find_attr(i, name).map(|a| text(doc.attr_raw(i, a)));
                    let district = || Some(district_of(&own(wce_tile::project_files::DISTRICT_REF_ATTR)?)?.to_owned());
                    if let Some(tags) = own(wce_tile::project_files::OWN_TAGS_ATTR).map(|t| t.into_owned()).or_else(district) {
                        *key = format!("{key}{TAGS_KEY_SEP}{tags}").into();
                    }
                }
            }
        }

        l.kind = kind;
        l
    }
}

impl Tile {
    /// Scene units per metre.
    pub fn unit(&self) -> f64 {
        self.project.unit_scale
    }

    pub fn tscene(&self) -> &TedScene {
        &self.project.scene
    }

    pub fn title(&self) -> String {
        let d = &self.project.dir;
        let name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        format!("{}  ({})", name(d), d.parent().map(name).unwrap_or_default())
    }

    pub fn extent_x(&self) -> f64 {
        self.project.extent_x()
    }

    pub fn extent_z(&self) -> f64 {
        self.project.extent_z()
    }

    /// World units: the terrain height under (x, z).
    pub fn terrain_height(&self, x: f32, z: f32) -> f32 {
        (self.project.height_at(f64::from(x), f64::from(z)) / self.unit()) as f32
    }

    /// The terrain's normal at a point (world metres), from the heights half a metre to each side.
    pub fn terrain_normal(&self, x: f32, z: f32) -> Double3 {
        let h = |x: f32, z: f32| f64::from(self.terrain_height(x, z));
        Double3::new(h(x - 0.5, z) - h(x + 0.5, z), 1.0, h(x, z - 0.5) - h(x, z + 0.5))
    }

    /// The height a landscape item stands at (world metres) at a point: the ground's, and its own offset from it.
    pub fn landscape_y(&self, elem: usize, x: f32, z: f32) -> f32 {
        self.terrain_height(x, z) + self.ground_offset(elem)
    }

    /// How far over (under: negative) the ground a landscape item stands, metres (`project_files::GROUND_OFFSET_ATTR`).
    #[must_use]
    pub fn ground_offset(&self, elem: usize) -> f32 {
        if elem >= self.elements().len() {
            return 0.0;
        }

        wce_tile::project_files::ground_offset(self.tscene().get(elem, wce_tile::project_files::GROUND_OFFSET_ATTR).as_deref())
    }

    fn elements(&self) -> &[wce_formats::xml_doc::XmlElement] {
        self.tscene().doc().elements()
    }

    pub fn is_polygon(&self, elem: usize) -> bool {
        if self.idx.valid && elem < self.idx.kind.len() {
            return self.idx.kind[elem] & POLYGON_BIT != 0;
        }

        elem < self.elements().len() && !self.tscene().polygon_points(elem).is_empty()
    }

    /// The element's own attributes, not the index (which is stale right after a structural edit).
    pub(crate) fn is_instance_slow(&self, elem: usize) -> bool {
        let Some(el) = self.elements().get(elem) else { return false };
        if matches!(el.name.as_str(), "point" | "points" | "children" | "camera") || self.tscene().is_layer(elem) {
            return false;
        }

        self.tscene().position(elem).is_some()
    }

    /// An instance with a position (not a layer, not a polygon point).
    pub fn is_instance(&self, elem: usize) -> bool {
        if self.idx.valid && elem < self.idx.kind.len() {
            return self.idx.kind[elem] & INSTANCE_BIT != 0;
        }

        self.is_instance_slow(elem)
    }

    /// The nearest layer at or above `elem` (the scene graph for loose ones).
    pub fn layer_of(&self, elem: usize) -> Option<usize> {
        let mut p = Some(elem);
        while let Some(q) = p {
            if self.tscene().is_layer(q) {
                return Some(q);
            }

            p = self.elements()[q].parent;
        }

        self.tscene().scene_graph()
    }

    fn metres(&self, w: &WorldTransform) -> Float3 {
        Float3::new((w.position.x / self.unit()) as f32, (w.position.y / self.unit()) as f32, (w.position.z / self.unit()) as f32)
    }

    /// The world height its file gives an element (metres), before a landscape item is put on the terrain (`snap_landscape_world`).
    pub fn file_world_y(&self, elem: usize) -> f32 {
        (world_transform(self.tscene(), elem).position.y / self.unit()) as f32
    }

    pub fn world_position(&self, elem: usize) -> Float3 {
        if self.idx.valid && elem < self.idx.slot.len() {
            return self.metres(&self.idx.world[self.idx.slot[elem] as usize]);
        }

        // The index is being rebuilt (a structural edit): the same snap, from the element's own attributes.
        let mut w = world_transform(self.tscene(), elem);
        let leaf = self.elements().get(elem).is_some_and(|el| el.children.is_empty());
        if leaf
            && self.placement_of_attr(elem) == Placement::Landscape
            && self.is_instance_slow(elem)
            && !self.is_polygon(elem)
            && self.project.height.is_some()
        {
            w.position.y = self.project.height_at(w.position.x / self.unit(), w.position.z / self.unit())
                + f64::from(self.ground_offset(elem)) * self.unit();
        }

        self.metres(&w)
    }

    /// Whether a building exports as a prop (`wce_tile::export_as_prop`).
    pub(crate) fn exports_as_prop(&self, elem: usize) -> bool {
        let doc = self.tscene().doc();
        self.tscene().type_of(elem) == "BUILDING_INSTANCE"
            && wce_tile::export_as_prop::exports_as_prop(
                doc.get(elem, wce_tile::export_as_prop::EXPORT_AS_PROP_ATTR).as_deref(),
                doc.get(elem, "capture_location").as_deref(),
            )
    }

    /// The scale an element is drawn at: its own, but 1 for a building that is not exported as a prop when the game ignores a building's
    /// scale (`building_scale` off), as the game draws it.
    pub(crate) fn shown_scale(&self, elem: usize) -> [f32; 3] {
        if !self.building_scale && self.tscene().type_of(elem) == "BUILDING_INSTANCE" && !self.exports_as_prop(elem) {
            return [1.0; 3];
        }

        self.tscene().scale(elem).map_or([1.0; 3], |s| [s.x as f32, s.y as f32, s.z as f32])
    }

    /// The matrix an instance's model is drawn with: the instance's scale divided by the unit scale on every axis. The world here is scene
    /// space with x and z divided by the unit scale; drawn at full size, models were twice as large as TEd shows them (docs/formats/tile_ted.md).
    pub fn world_matrix(&self, elem: usize) -> Float4x4 {
        let model = |s: Double3| s * (1.0 / self.unit());
        if self.idx.valid && elem < self.idx.slot.len() {
            let s = self.idx.scale[elem];
            return matrix_of(&self.idx.world[self.idx.slot[elem] as usize], self.unit(), Some(model(s.map(f64::from).into())));
        }

        let s = self.shown_scale(elem);
        matrix_of(
            &world_transform(self.tscene(), elem),
            self.unit(),
            Some(model(Double3::new(f64::from(s[0]), f64::from(s[1]), f64::from(s[2])))),
        )
    }

    /// The LF under a point (`x`, `z` as drawn) relative to its median under the tile: what a map context lifts the tile's ground by, and
    /// with `MapFacts::context_lifts_objects` its objects, as the game stands them on the LF plus the tile's heights. 0 without a context.
    pub fn context_lift(&self, x: f32, z: f32) -> f32 {
        self.lifting_lf().map_or(0.0, |lf| lf.height_at(x, z))
    }

    /// Where a point of the tile is drawn: lifted by [`Tile::context_lift`] there.
    pub fn shown_point(&self, p: Float3) -> Float3 {
        Float3::new(p.x, p.y + self.context_lift(p.x, p.z), p.z)
    }

    /// An overlay made at the tile's own heights as it is drawn: each of its corners lifted by [`Tile::context_lift`] there.
    pub(crate) fn shown_overlay(&self, o: Overlay) -> Overlay {
        lifted_overlay(o, self.lifting_lf())
    }

    /// The LF [`Tile::context_lift`] reads (a worker takes it: the tile is not shared between threads).
    pub(crate) fn lifting_lf(&self) -> Option<&LfMap> {
        self.context_lf.as_deref().filter(|_| self.context_lifts)
    }

    /// [`Tile::lifting_lf`] to keep while the tile is changed.
    pub(crate) fn shared_lifting_lf(&self) -> Option<std::sync::Arc<LfMap>> {
        self.context_lf.clone().filter(|_| self.context_lifts)
    }

    /// A drawn matrix lifted by [`Tile::context_lift`] at its origin.
    pub(crate) fn on_context_lf(&self, mut m: Float4x4) -> Float4x4 {
        m.m[1][3] += self.context_lift(m.m[0][3], m.m[2][3]);
        m
    }

    /// The matrix of something of `elem`'s where it is drawn: lifted as its element is, by [`Tile::context_lift`] at the element's origin.
    pub(crate) fn lifted_with(&self, elem: usize, mut m: Float4x4) -> Float4x4 {
        if self.lifting_lf().is_some() {
            let w = self.world_matrix(elem);
            m.m[1][3] += self.context_lift(w.m[0][3], w.m[2][3]);
        }

        m
    }

    /// [`Tile::world_matrix`] where the element is drawn: on the map context's LF. The scene keeps its positions, and what is worked out
    /// from them (the checks, the walls' joints, the sight views) reads those.
    pub(crate) fn shown_matrix(&self, elem: usize) -> Float4x4 {
        self.on_context_lf(self.world_matrix(elem))
    }

    /// The model a VEGETATION_INSTANCE is drawn with: its key's, converted for the shown list's climate (the instance's own model when the
    /// converted key has none).
    pub(crate) fn vegetation_instance_model(&self, elem: usize) -> Option<String> {
        let key = self.tscene().get(elem, "key")?;
        let converted = self.converted_vegetation_key(&key);
        vegetation_model(self.files.as_deref(), &converted)
            .or_else(|| self.model_of(elem).filter(|m| m.ok).and_then(|m| m.pieces.first().cloned()))
    }

    /// The kits' `battlefield_buildings` tables: the tile's own kit's (a kit's tile), then the projects' kit layout's and the Assembly Kits'
    /// (`TileDocument::set_building_tables`), read on first use.
    pub fn building_db(&self) -> &BuildingDb {
        self.building_db.get_or_init(|| {
            let mut db = BuildingDb::load_for_tile(&self.project.dir, &self.building_tables);
            if let Some(packs) = &self.pack_categories {
                db.add_missing(packs);
            }

            if let Some(models) = &self.pack_models {
                db.add_missing_models(models);
            }

            db
        })
    }

    /// The category of a building key in the kits' `battlefield_buildings` (`fort_wall`, `gate`, `generic` ...); `None` without a kit.
    pub fn building_category(&self, key: &str) -> Option<String> {
        self.building_db().category(key).map(str::to_owned)
    }

    /// TEd hands the properties of a building on to its pieces (`BUILDING_INSTANCE::set_property` loops over them): the pieces take the new value.
    pub(crate) fn sync_pieces(&mut self, elem: usize, attr: &str, text: &str) {
        use wce_tile::properties::{parse_bool, parse_colour, parse_float, parse_int};
        if !matches!(attr, "opacity" | "dirt_level" | "burn_amount" | "glow_amount" | "burn" | "bounds_colour" | "destruction_level") {
            return;
        }

        let Some(n) = self.model_of(elem).filter(|m| m.ok).map(|m| m.pieces.len().min(0xffff)) else { return };
        for k in 0..n {
            let mut p = self.piece_props_or_building(elem, k);
            match attr {
                "opacity" => p.opacity = parse_float(text).unwrap_or(p.opacity),
                "dirt_level" => p.dirt_level = parse_float(text).unwrap_or(p.dirt_level),
                "burn_amount" => p.burn_amount = parse_float(text).unwrap_or(p.burn_amount),
                "glow_amount" => p.glow_amount = parse_float(text).unwrap_or(p.glow_amount),
                "burn" => p.burn = parse_bool(text),
                "bounds_colour" => p.bounds_colour = parse_colour(text).unwrap_or(p.bounds_colour),
                _ => p.destruction_level = parse_int(text).unwrap_or(-1),
            }

            if self.piece_props.get(&(elem, k)) != Some(&p) {
                self.piece_props.insert((elem, k), p);
                self.piece_pending.push((elem, k));
            }
        }
    }

    /// A piece's properties: what was edited of it, else its defaults with the building's look (TEd's pieces take the building's opacity,
    /// dirt, burn and glow when it loads).
    pub fn piece_props_or_building(&self, elem: usize, piece: usize) -> super::PieceProps {
        use wce_tile::properties::{parse_bool, parse_colour, parse_float};
        if let Some(p) = self.piece_props.get(&(elem, piece)) {
            return p.clone();
        }

        let doc = self.tscene().doc();
        let f = |k: &str, d: f32| doc.get(elem, k).and_then(|v| parse_float(&v)).unwrap_or(d);
        let d = super::PieceProps::default();
        super::PieceProps {
            opacity: f("opacity", d.opacity),
            dirt_level: f("dirt_level", d.dirt_level),
            burn_amount: f("burn_amount", d.burn_amount),
            glow_amount: f("glow_amount", d.glow_amount),
            burn: doc.get(elem, "burn").is_some_and(|v| parse_bool(&v)),
            bounds_colour: doc.get(elem, "bounds_colour").and_then(|v| parse_colour(&v)).unwrap_or(d.bounds_colour),
            ..d
        }
    }

    /// What was edited of a piece of a building (`None`: it has its defaults).
    pub fn piece_props(&self, elem: usize, piece: usize) -> Option<&PieceProps> {
        self.piece_props.get(&(elem, piece))
    }

    /// How many destruction levels the building has (at least 1).
    pub fn destruction_levels(&self, key: &str) -> u32 {
        self.building_model(key).map_or(1, |m| m.levels.max(1))
    }

    /// Of a building key; one used only with tags of its own (in settlement districts): its first ones'.
    pub fn building_model(&self, key: &str) -> Option<&BuildingModel> {
        self.models.get(key).or_else(|| {
            let next = self.models.range(format!("{key}{TAGS_KEY_SEP}")..).next();
            next.filter(|(k, _)| plain_key(k) == key).map(|(_, m)| m)
        })
    }

    /// Of a BUILDING_INSTANCE element.
    pub fn model_of(&self, elem: usize) -> Option<&BuildingModel> {
        if self.idx.valid && elem < self.idx.key.len() {
            return self.idx.key[elem].and_then(|k| self.models.get(&self.idx.keys[k as usize]));
        }

        self.building_model(&self.tscene().get(elem, "key").unwrap_or_default())
    }

    /// What a click ray tests against.
    pub fn marker_radius(&self, elem: usize) -> f32 {
        if let Some(m) = self.model_of(elem).filter(|m| m.ok) {
            // Model space; drawn at its scale divided by the unit scale (world_matrix).
            let s = if self.idx.valid && elem < self.idx.scale.len() { self.idx.scale[elem] } else { self.shown_scale(elem) };
            let e = m.bmax - m.bmin;
            let size = (e.x * s[0].abs()).max(e.y * s[1].abs()).max(e.z * s[2].abs()) / self.unit() as f32;
            return (0.5 * size).clamp(2.0, 80.0);
        }

        if self.idx.valid && elem < self.idx.type_.len() {
            return self.idx.style[self.idx.type_[elem] as usize].size * 0.75;
        }

        style_of(self.tscene().type_of(elem)).size * 0.75
    }

    pub fn type_counts(&self) -> &BTreeMap<String, i32> {
        &self.type_counts
    }

    pub fn instances(&self) -> &[usize] {
        &self.instances
    }

    pub fn model_fallbacks(&self) -> &[String] {
        &self.fallbacks
    }

    pub fn structure_version(&self) -> u64 {
        self.structure_version
    }

    pub fn stroke_open(&self) -> bool {
        self.stroke_open
    }

    /// The climates of the tile's kind of database: the packs' tile database (a mod's before the game's) over the kit's `_settings.xml`,
    /// read on first use (empty outside a kit and the packs).
    pub fn climates(&self) -> &ClimateList {
        self.climates.get_or_init(|| {
            let Some(entry) = &self.project.entry else { return ClimateList::default() };
            let kit = entry.file().parent().and_then(|p| p.parent()).map(|p| p.join("_settings.xml")).map_or_else(
                ClimateList::default,
                |settings| {
                    ClimateList::load(&settings).unwrap_or_else(|e| {
                        log::warn(format!("climates: {e}"));
                        ClimateList::default()
                    })
                },
            );

            let kind = Some(entry.kind()).filter(|k| !k.is_empty()).unwrap_or_else(|| "battle".to_owned());
            effective_climates(kit, &kind, self.files.as_deref())
        })
    }

    // ---- placement

    /// The element's own surface_mode.
    pub fn placement(&self, elem: usize) -> Placement {
        if self.idx.valid && elem < self.idx.mode.len() {
            return match self.idx.mode[elem] {
                1 => Placement::Landscape,
                2 => Placement::Freeform,
                _ => Placement::None,
            };
        }

        self.placement_of_attr(elem)
    }

    /// `placement` from the text, for elements the index does not know yet (a copy made in this edit).
    pub(crate) fn placement_of_attr(&self, elem: usize) -> Placement {
        if elem >= self.elements().len() {
            return Placement::None;
        }

        match self.tscene().get(elem, "surface_mode").as_deref() {
            Some("MSM_LANDSCAPE") => Placement::Landscape,
            Some("MSM_FREEFORM") => Placement::Freeform,
            _ => Placement::None,
        }
    }

    /// A Landscape: Above leaf instance stands on the terrain whatever y its file has, as TEd draws it (2026-11-15, dunedain_port_a/medium:
    /// a farm's fences saved 1.6 units under the ground, which was raised after they were placed, stand on it in TEd, its grid showing the
    /// file's y; the trees and decals are BOB's from the tile's seeds anyway, their file y a leftover). The element index holds the snapped
    /// height; the file keeps its y until the item is edited (`file_world_y`, the off-terrain report and Snap to terrain read it). The game's
    /// building list has the file's y (dunedain_city_a: 29,680 of 29,680 buildings): a stale one shows in the report.
    pub(crate) fn snap_landscape_world(&self, elem: usize, w: &mut WorldTransform) {
        snap(self, &self.idx.mode, &self.idx.kind, elem, w);
    }

    // ---- layer flags

    /// This element's own flags attribute (true when it has none).
    pub fn own_flag(&self, elem: usize, flag: &str) -> bool {
        // A variation folder has no flags of its own: it is visible (selectable) while something in it is.
        if self.is_variation_folder(elem) {
            let inside = self.folder_contents(elem);
            return inside.is_empty() || inside.iter().any(|&c| self.own_flag(c, flag));
        }

        self.tscene().get(elem, "flags").is_none_or(|f| f.contains(flag))
    }

    /// Whether an element is a combined project's variation folder (`WceVariationFolder`).
    pub fn is_variation_folder(&self, elem: usize) -> bool {
        self.elements().get(elem).is_some_and(|e| e.name == wce_tile::variations::FOLDER)
    }

    /// What a variation folder holds, the contents of the folders in it in their place (its own values per variation left out): what
    /// its eye and its lock act on.
    pub fn folder_contents(&self, elem: usize) -> Vec<usize> {
        let els = self.elements();
        let mut out = vec![];
        for &c in &els[elem].children {
            if els[c].name == wce_tile::variations::FOLDER {
                out.extend(self.folder_contents(c));
            } else if els[c].name != wce_tile::variations::VALUES && els[c].name != wce_tile::variations::START {
                out.push(c);
            }
        }

        out
    }

    /// Draggable (TEd's OIF_DRAGGABLE on the item itself): the gizmo and the grab move it. Off, it can be selected without the risk of
    /// moving it by mouse (the Inspector's numbers still do). Not inherited: TEd saves its layers without the flag (` OIF_VISIBLE|OIF_ACTIVE`)
    /// and their items move all the same.
    pub fn draggable(&self, elem: usize) -> bool {
        elem >= self.elements().len() || self.own_flag(elem, "OIF_DRAGGABLE")
    }

    /// Visible itself and in every ancestor. A road piece's guide shows in the Prefab tool's stage only (the index has it too).
    pub fn shown(&self, elem: usize) -> bool {
        let indexed = self.idx.valid && elem < self.idx.state.len();
        if !indexed && self.elements().get(elem).is_some_and(|e| e.name == wce_tile::new_instances::ROAD_GUIDE) && !self.staged(elem) {
            return false;
        }

        self.state_bit(elem, 1, "OIF_VISIBLE")
    }

    /// In the Prefab tool's stage: its prefab's group, or below it.
    fn staged(&self, elem: usize) -> bool {
        let els = self.elements();
        std::iter::successors(Some(elem), |&e| els[e].parent).any(|e| {
            els[e].name == "UserInstanceGroup" && self.tscene().get(e, wce_tile::prefab_stage::STAGE_ATTR).is_some_and(|v| v == "true")
        })
    }

    /// Active itself and in every ancestor.
    pub fn selectable(&self, elem: usize) -> bool {
        self.state_bit(elem, 2, "OIF_ACTIVE")
    }

    fn state_bit(&self, elem: usize, bit: u8, flag: &str) -> bool {
        if self.idx.valid && elem < self.idx.state.len() {
            return self.idx.state[elem] & bit != 0;
        }

        let mut p = Some(elem);
        while let Some(q) = p {
            if !self.own_flag(q, flag) {
                return false;
            }

            if bit == 1
                && let Some(mask) = self.display.game_layers
                && let Some(t) = self.tscene().get(q, "export_type")
                && !in_game(&t, mask)
                && !of_own_files(self.tscene().doc(), q)
            {
                return false;
            }

            p = self.elements()[q].parent;
        }

        true
    }

    // ---- the element index

    pub(crate) fn build_index(&mut self) {
        wce_prof!("tile.index");

        // A combined project's view of the variations shown, of the elements as they are now.
        if let Some(shown) = self.project.view.as_ref().map(|v| v.shown.clone()) {
            self.project.view = Some(wce_tile::variations::View::of_shown(self.project.scene.doc(), &shown));

            // A scene layer's variations decide those of the terrain layers that export with it.
            self.layers_shown |= self.project.refresh_view();
        }

        let doc = self.project.scene.doc();
        let els = doc.elements();
        let n = els.len();
        let mut ix = Index { slot: vec![0; n], key: vec![None; n], ..Default::default() };

        // Element type names -> small ids. Elements of a type tend to come in runs (a layer's trees, a polygon's points): one like the
        // element before takes its id without hashing the name again.
        let mut ids = HashMap::<&str, u16>::new();
        let mut last: Option<(&str, u16)> = None;
        ix.type_ = els
            .iter()
            .map(|el| {
                let name = el.name.as_str();
                if let Some((n, id)) = last
                    && n == name
                {
                    return id;
                }

                let id = *ids.entry(name).or_insert_with(|| {
                    ix.type_names.push(el.name.clone());
                    (ix.type_names.len() - 1) as u16
                });
                last = Some((name, id));
                id
            })
            .collect();

        ix.style = ix.type_names.iter().map(|t| style_of(t)).collect();

        // Parse the local transforms in parallel (each element reads only its own attributes).
        let parse = Parse::new(self, &ix.type_names);
        let types = &ix.type_;
        let local = (0..n).into_par_iter().map(|i| parse.local(types[i] as usize, i)).collect::<Vec<_>>();

        ix.kind = local.iter().map(|l| l.kind).collect();
        ix.mode = local.iter().map(|l| l.mode).collect();
        ix.scale = local.iter().map(|l| l.scale.unwrap_or([1.0; 3])).collect();
        ix.state = vec![3; n];

        // In the Prefab tool's stage (its prefab's group and what is in it): a road piece's guides show there only (`road_pieces`).
        let mut staged = vec![false; n];
        let group_type = ix.type_names.iter().position(|t| t == "UserInstanceGroup").map(|t| t as u16);

        // Compose the parent chains: elements are in document order, so a parent always comes before its children.
        ix.world = vec![WorldTransform::default()];
        let mut key_ids = HashMap::<&str, u32>::new();
        for i in 0..n {
            let p = els[i].parent;
            staged[i] = p.is_some_and(|p| staged[p])
                || (Some(ix.type_[i]) == group_type && doc.get(i, wce_tile::prefab_stage::STAGE_ATTR).is_some_and(|v| v == "true"));
            let l = &local[i];
            self.compose(&mut ix, l, i, staged[i], parse.guide);

            // Interned without a copy of the keys already seen (two allocations per tree and building were 6.5 ms on a large tile).
            if let Some(key) = l.key.as_deref() {
                let next = key_ids.len() as u32;
                let id = *key_ids.entry(key).or_insert_with(|| {
                    ix.keys.push(key.to_owned());
                    next
                });

                ix.key[i] = Some(id);
            }
        }

        ix.valid = true;
        self.idx = ix;
        self.grid_dirty.set(true);
    }

    /// One element's state (from its parent's and its own flags) and world transform (its parent's composed with its own), into the
    /// index: its parent's are there already, its kind and mode too.
    fn compose(&self, ix: &mut Index, l: &Local, i: usize, staged: bool, guide: Option<u16>) {
        let p = self.elements()[i].parent;

        // Visibility and selectability are inherited from the ancestors.
        let ps = p.map_or(3, |p| ix.state[p]);
        let fb = l.flagbits;
        ix.state[i] = if fb != 0 { ps & (u8::from(fb & 2 != 0) | if fb & 4 != 0 { 2 } else { 0 }) } else { ps };
        if l.not_in_game {
            ix.state[i] &= !1;
        }

        if l.gone {
            ix.state[i] = 0;
        }

        if Some(ix.type_[i]) == guide && !staged {
            ix.state[i] &= !1;
        }

        let mut slot = p.map_or(0, |p| ix.slot[p]);
        if l.pos.is_some() || l.eul.is_some() {
            let mut w = ix.world[slot as usize];
            if let Some(pos) = l.pos {
                w.position += w.rotation * pos;
            }

            if let Some(r) = l.rot {
                w.rotation = w.rotation * r;
            }

            // ix.mode / ix.kind of this element are set; the children (none for a leaf) compose from the file's transform.
            snap(self, &ix.mode, &ix.kind, i, &mut w);

            // An element that had a slot of its own keeps it (`patch_index` composes an element again).
            if ix.slot[i] != 0 && p.is_none_or(|p| ix.slot[i] != ix.slot[p]) && (ix.slot[i] as usize) < ix.world.len() {
                slot = ix.slot[i];
                ix.world[slot as usize] = w;
            } else {
                slot = ix.world.len() as u32;
                ix.world.push(w);
            }
        }

        ix.slot[i] = slot;
    }

    /// The index follows elements that came or went (a structural edit, done or undone; the document has them already) without
    /// being built again: 6 of the 7.5 ms it took on a large tile. False when it cannot say the result is a full build's (a combined
    /// project's view, an edit inside an instance: a polygon's points), and the index is left to be built again.
    pub(crate) fn patch_index(&mut self, shift: &mut super::shift::ElementShift) -> bool {
        wce_prof!("tile.index_patch");
        if !self.idx.valid || self.project.view.is_some() || !shift.touched.is_empty() || shift.spans.is_empty() {
            return false;
        }

        let n = self.elements().len();
        let old = self.idx.type_.len();
        let moved = shift.spans.iter().map(|s| s.1).sum::<usize>();
        if (shift.came && old + moved != n) || (!shift.came && old != n + moved) {
            return false;
        }

        let mut ix = std::mem::take(&mut self.idx);
        let types = ix.type_names.len();
        let went = if shift.came { vec![] } else { shift.map(old).went(&ix.type_) };
        let ok = if shift.came { self.patch_came(&mut ix, shift) } else { self.patch_went(&mut ix, shift) };
        if ok {
            shift.patched = Some((types, went));
        }

        ix.valid = ok;
        let fresh = ok && ix.keys.iter().any(|k| !self.models.contains_key(k));
        self.idx = ix;
        if ok && self.check_index {
            self.check_patched_index();
        }
        if fresh {
            self.resolve_buildings();
        }

        self.grid_dirty.set(true);
        ok
    }

    /// The patched index says what a full build says of every element (`TileDocument::set_index_checks`).
    fn check_patched_index(&mut self) {
        let patched = std::mem::take(&mut self.idx);
        self.build_index();
        let full = std::mem::replace(&mut self.idx, patched);
        let p = &self.idx;
        assert_eq!(p.type_.len(), full.type_.len(), "patched index: element count");
        for e in 0..full.type_.len() {
            let what = |ix: &Index| {
                (
                    ix.type_names[ix.type_[e] as usize].clone(),
                    ix.kind[e],
                    ix.mode[e],
                    ix.scale[e],
                    ix.state[e],
                    ix.key[e].map(|k| ix.keys[k as usize].clone()),
                    ix.slot[e] == 0,
                    format!("{:?}", ix.world[ix.slot[e] as usize]),
                )
            };
            assert_eq!(what(p), what(&full), "patched index: element {e}");
        }
    }

    /// [`Self::patch_index`] of elements renumbered by steps (a move to a layer, a group made or taken apart): what stayed takes its new
    /// number, what came or moved is parsed and composed again (its parent and its place in the world changed).
    pub(crate) fn patch_index_renumbered(&mut self, r: &mut super::shift::Renumbering) -> bool {
        wce_prof!("tile.index_patch");
        if !self.idx.valid || self.project.view.is_some() || !r.touched.is_empty() {
            return false;
        }

        let els = self.project.scene.doc().elements();
        let (n, old) = (els.len(), self.idx.type_.len());
        let Some(re) = r.apply(old).filter(|re| re.new_len() == n) else { return false };

        // Below an instance (a polygon's points, a building's children) its own entry would change too.
        let remade = |e: usize| re.remade.binary_search(&e).is_ok();
        let mut old_of_new = vec![None; n];
        for (e, to) in re.to.iter().enumerate() {
            if let Some(to) = *to {
                old_of_new[to] = Some(e);
            }
        }

        // Read before the arrays take the new numbers, so that the index is left as it was.
        if re
            .remade
            .iter()
            .any(|&i| els[i].parent.is_some_and(|p| !remade(p) && self.inside_instance_before(&self.idx, Some(p), &old_of_new)))
        {
            return false;
        }

        let mut ix = std::mem::take(&mut self.idx);
        let types = ix.type_names.len();
        let went = (0..old).filter(|&e| re.to[e].is_none()).map(|e| ix.type_[e]).collect::<Vec<_>>();
        let map = super::shift::ElementMap::from_parts(re.to.clone(), re.came.clone());
        spread(&mut ix.type_, &map, n, 0);
        spread(&mut ix.kind, &map, n, 0);
        spread(&mut ix.slot, &map, n, 0);
        spread(&mut ix.scale, &map, n, [1.0; 3]);
        spread(&mut ix.key, &map, n, None);
        spread(&mut ix.mode, &map, n, 0);
        spread(&mut ix.state, &map, n, 3);
        for &i in &re.remade {
            let name = els[i].name.as_str();
            ix.type_[i] = match ix.type_names.iter().position(|t| t == name) {
                Some(t) => t as u16,
                None => {
                    ix.type_names.push(name.to_owned());
                    ix.style.push(style_of(name));
                    (ix.type_names.len() - 1) as u16
                }
            };
        }

        let parse = Parse::new(self, &ix.type_names);
        let mut key_ids = ix.keys.iter().enumerate().map(|(k, s)| (s.clone(), k as u32)).collect::<HashMap<_, _>>();
        for &i in &re.remade {
            let l = parse.local(ix.type_[i] as usize, i);
            (ix.kind[i], ix.mode[i], ix.scale[i]) = (l.kind, l.mode, l.scale.unwrap_or([1.0; 3]));
            ix.slot[i] = 0;
            self.compose(&mut ix, &l, i, self.staged(i), parse.guide);
            ix.key[i] = l.key.as_deref().map(|key| match key_ids.get(key) {
                Some(&id) => id,
                None => {
                    let id = ix.keys.len() as u32;
                    ix.keys.push(key.to_owned());
                    key_ids.insert(key.to_owned(), id);
                    id
                }
            });
        }

        ix.valid = true;
        let fresh = ix.keys.iter().any(|k| !self.models.contains_key(k));
        self.idx = ix;
        r.patched = Some((types, went));
        if self.check_index {
            self.check_patched_index();
        }
        if fresh {
            self.resolve_buildings();
        }

        self.grid_dirty.set(true);
        true
    }

    /// [`Self::inside_instance`] of an element of the list after a change (`elem`, not one that came or moved), read in the index from
    /// before it (`old_of_new`: the old number of each element after).
    fn inside_instance_before(&self, ix: &Index, elem: Option<usize>, old_of_new: &[Option<usize>]) -> bool {
        let els = self.project.scene.doc().elements();
        std::iter::successors(elem, |&e| els[e].parent)
            .any(|e| old_of_new.get(e).copied().flatten().is_none_or(|o| ix.kind[o] & INSTANCE_BIT != 0 && ix.kind[o] & LAYER_BIT == 0))
    }

    fn patch_came(&self, ix: &mut Index, shift: &super::shift::ElementShift) -> bool {
        let els = self.elements();
        let map = shift.map(ix.type_.len());
        let n = els.len();

        // Where each span went: below an instance, the instance itself is indexed otherwise (a polygon, snapped or not). Read before the
        // arrays take the new numbers, so that the index is left as it was.
        let mut old_of_new = vec![None; n];
        for e in 0..ix.type_.len() {
            if let Some(to) = map.map(e) {
                old_of_new[to] = Some(e);
            }
        }

        if shift.spans.iter().any(|&(at, _)| self.inside_instance_before(ix, els[at].parent, &old_of_new)) {
            return false;
        }

        // The elements that were there take their new numbers (their slots stay: the world transforms are not renumbered).
        spread(&mut ix.type_, &map, n, 0);
        spread(&mut ix.kind, &map, n, 0);
        spread(&mut ix.slot, &map, n, 0);
        spread(&mut ix.scale, &map, n, [1.0; 3]);
        spread(&mut ix.key, &map, n, None);
        spread(&mut ix.mode, &map, n, 0);
        spread(&mut ix.state, &map, n, 3);

        for &(at, len) in &shift.spans {
            for i in at..at + len {
                let name = els[i].name.as_str();
                ix.type_[i] = match ix.type_names.iter().position(|t| t == name) {
                    Some(t) => t as u16,
                    None => {
                        ix.type_names.push(name.to_owned());
                        ix.style.push(style_of(name));
                        (ix.type_names.len() - 1) as u16
                    }
                };
            }
        }

        let parse = Parse::new(self, &ix.type_names);
        let mut key_ids = ix.keys.iter().enumerate().map(|(k, s)| (s.clone(), k as u32)).collect::<HashMap<_, _>>();
        for &(at, len) in &shift.spans {
            for i in at..at + len {
                let l = parse.local(ix.type_[i] as usize, i);
                (ix.kind[i], ix.mode[i], ix.scale[i]) = (l.kind, l.mode, l.scale.unwrap_or([1.0; 3]));
                ix.slot[i] = 0;
                self.compose(ix, &l, i, self.staged(i), parse.guide);
                ix.key[i] = l.key.as_deref().map(|key| match key_ids.get(key) {
                    Some(&id) => id,
                    None => {
                        let id = ix.keys.len() as u32;
                        ix.keys.push(key.to_owned());
                        key_ids.insert(key.to_owned(), id);
                        id
                    }
                });
            }
        }

        true
    }

    fn patch_went(&self, ix: &mut Index, shift: &super::shift::ElementShift) -> bool {
        let old = ix.type_.len();
        let map = shift.map(old);
        let kept = (0..old).map(|e| map.map(e).is_some()).collect::<Vec<_>>();
        fn keep<T>(v: &mut Vec<T>, kept: &[bool]) {
            let mut k = kept.iter();
            v.retain(|_| *k.next().unwrap_or(&true));
        }

        keep(&mut ix.type_, &kept);
        keep(&mut ix.kind, &kept);
        keep(&mut ix.slot, &kept);
        keep(&mut ix.scale, &kept);
        keep(&mut ix.key, &kept);
        keep(&mut ix.mode, &kept);
        keep(&mut ix.state, &kept);

        // What a span was below is one of the elements up from the one before it (whose number did not change: spans are joined).
        // One of them an instance that is not a layer is indexed otherwise if its kind changed (a polygon whose last point went), and
        // snapped to the ground if it has no children left: composed again (none below it reads its slot).
        let els = self.elements();
        let parse = Parse::new(self, &ix.type_names);
        for &(at, _) in &shift.spans {
            let Some(before) = at.checked_sub(1).and_then(|e| map.map(e)) else { continue };
            for e in std::iter::successors(Some(before), |&e| els[e].parent) {
                if ix.kind[e] & INSTANCE_BIT == 0 || ix.kind[e] & LAYER_BIT != 0 {
                    continue;
                }

                let l = parse.local(ix.type_[e] as usize, e);
                if l.kind != ix.kind[e] {
                    return false;
                }

                if els[e].children.is_empty() {
                    self.compose(ix, &l, e, self.staged(e), parse.guide);
                }
            }
        }

        true
    }

    /// A combined project's variations (docs/plans/tile_variations.md); empty for a project of one.
    pub fn variations(&self) -> &[String] {
        &self.project.variations
    }

    /// The variation of the whole tile, of a combined project: the first shown (its height range, what the editor makes over the
    /// terrain: the roads, the kit walls).
    pub fn viewed_variation(&self) -> Option<&str> {
        self.project.view.as_ref().map(|v| v.variation.as_str())
    }

    /// Whether an element belongs to the tile's variation (the first shown) of a combined project; always of a project of one. What the
    /// editor makes over the terrain (the roads, the kit walls' ground) is made for that variation's elements only: their layers are its.
    pub(crate) fn of_tile_variation(&self, elem: usize) -> bool {
        match self.viewed_variation().filter(|_| self.project.is_combined()) {
            Some(v) => wce_tile::variations::belongs(self.tscene().doc(), elem, v),
            None => true,
        }
    }

    /// The variations shown of a combined project, in its order.
    pub fn shown_variations(&self) -> &[String] {
        self.project.shown_variations()
    }

    /// The variations shown changed: what is drawn of the tile from above (the minimap's ground, heights, radar and siege overlays)
    /// is drawn again.
    fn view_changed(&mut self) {
        self.view_version += 1;
        self.terrain_version = self.terrain_version.wrapping_add(1);
        self.siege_version = self.siege_version.wrapping_add(1);
    }

    /// Counts the changes of the variations shown (`view_changed`).
    pub fn view_version(&self) -> u64 {
        self.view_version
    }

    /// A layer's, group's or variation folder's children as the viewed variation has them (`TedScene::children` of a project of one):
    /// without what other variations have, with the contents of a group of other variations in its place. A variation folder of the
    /// viewed variation is a row of its own (what it holds is below it), so that it can be seen, retagged and taken away.
    pub fn tree_children(&self, elem: usize) -> Vec<usize> {
        let sc = self.tscene();
        let els = sc.doc().elements();
        let folder = |e: usize| els[e].name == wce_tile::variations::FOLDER;
        let first = if folder(elem) { els[elem].children.clone() } else { sc.children(elem) };
        let Some(view) = self.project.view.as_ref() else { return first };
        let mut out = vec![];
        let mut stack = first.into_iter().rev().collect::<Vec<_>>();
        while let Some(k) = stack.pop() {
            if view.is_gone(k) {
                continue;
            }

            if view.is_through(k) && !folder(k) {
                stack.extend(sc.children(k).into_iter().rev());
                continue;
            }

            out.push(k);
        }

        out
    }

    /// The element above `elem` as the viewed variation has it (past groups of other variations; a variation folder is a row).
    pub fn tree_parent(&self, elem: usize) -> Option<usize> {
        let doc = self.tscene().doc();
        let els = doc.elements();
        match self.project.view.as_ref() {
            Some(view) => std::iter::successors(els[elem].parent, |&p| els[p].parent)
                .find(|&p| !view.is_through(p) || els[p].name == wce_tile::variations::FOLDER),
            None => els[elem].parent,
        }
    }

    /// Shows one variation of a combined project alone ([`Self::show_variations`]).
    ///
    /// # Errors
    ///
    /// As `show_variations`.
    pub fn view_variation(&mut self, scene: &mut wce_scene::render_scene::RenderScene, name: &str) -> Result<(), String> {
        self.show_variations(scene, &[name.to_owned()])
    }

    /// Shows variations of a combined project (the Scene panel's header; docs/plans/tile_variations.md, Revision 1): what belongs to one
    /// of them shows, each element as the first of them it belongs to has it, the terrain with their layers. A view, not an edit: nothing
    /// to undo; the scene's entities are made again.
    ///
    /// # Errors
    ///
    /// Not a combined project, none of them is its, or what `TileProject::show_variations` refuses.
    pub fn show_variations(&mut self, scene: &mut wce_scene::render_scene::RenderScene, list: &[String]) -> Result<(), String> {
        if !self.project.is_combined() {
            return Err("the tile has one variation: it is not a combined project".to_owned());
        }

        if self.shown_variations().iter().eq(self.project.variations.iter().filter(|v| list.contains(v))) {
            return Ok(());
        }

        wce_prof!("tile.show_variations");
        {
            wce_prof!("tile.show_variations.project");
            self.project.show_variations(list)?;
        }

        self.view_changed();
        self.material_base = None;
        self.skin = None;
        self.roads_stale = true;
        self.rivers_stale = true;
        self.prefab_ground_stale = true;
        self.links_dirty = true;
        {
            wce_prof!("tile.show_variations.vegetation");
            self.reload_tree_list();
            self.reload_grass();
        }

        self.structure_version += 1;
        self.rebuild_items(true);
        if self.scene_key == super::scene_key(scene) && self.terrain_entity != 0 {
            wce_prof!("tile.show_variations.publish");
            let layer = self.layer;
            self.publish_items(scene, layer, false);
        }

        Ok(())
    }

    /// Game files changed (normalized paths: a building imported again): what was read of these buildings is read again, and the tile is
    /// published again when it has one of them.
    pub fn files_changed(&mut self, scene: &mut wce_scene::render_scene::RenderScene, paths: &[String]) {
        let key_of = |p: &String| p.strip_prefix("rigidmodels/buildings/").and_then(|p| Some(p.rsplit_once('/')?.0.to_owned()));
        let keys: BTreeSet<String> = paths.iter().filter_map(key_of).collect();
        if keys.is_empty() {
            return;
        }

        let changed = |key: &str| keys.contains(&key.to_lowercase());
        let used = self.idx.keys.iter().any(|k| changed(k));
        self.models.retain(|k, _| !changed(k));
        self.fallbacks.retain(|k| !changed(k));
        self.forget_columns(&changed);
        self.forget_collapses(paths);
        self.forget_tech(&changed);
        paths.iter().for_each(|p| _ = self.tops.remove(p));
        if !used {
            return;
        }

        self.structure_version += 1;
        self.rebuild_items(true);
        if self.scene_key == super::scene_key(scene) && self.terrain_entity != 0 {
            let layer = self.layer;
            self.publish_items(scene, layer, true);
        }
    }

    /// Views a variation of a combined project for an export only: its scene and terrain in the project (`TileProject::view_variation`),
    /// its procedural roads' pieces to be made for it; the element index and the entities stay the viewed one's. [`Self::end_export_view`]
    /// goes back.
    ///
    /// # Errors
    ///
    /// What `TileProject::view_variation` refuses.
    pub(crate) fn export_view(&mut self, name: &str) -> Result<(), String> {
        self.project.view_variation(name)?;
        self.road_items_stale = true;
        Ok(())
    }

    /// Back to the variations shown after [`Self::export_view`]: their terrain composed and shown again, the roads' pieces, the grass and
    /// the trees made again (what the export's roads changed was another variation's).
    ///
    /// # Errors
    ///
    /// What `TileProject::show_variations` refuses.
    pub(crate) fn end_export_view(&mut self, shown: &[String]) -> Result<(), String> {
        self.project.show_variations(shown)?;
        self.view_changed();
        self.material_base = None;
        self.skin = None;
        self.layers_shown = true;
        self.road_items_stale = true;
        self.reload_tree_list();
        self.reload_grass();
        Ok(())
    }

    /// An attribute of one element changed that the index keeps (its scale) or that changes how it is shown.
    pub(crate) fn index_attr_edited(&mut self, elem: usize) {
        self.columns_element_changed(elem);
        self.tech_element_changed(elem);
        if self.idx.valid && elem < self.idx.scale.len() {
            self.idx.scale[elem] = self.shown_scale(elem);
            self.grid_dirty.set(true);
        }
    }

    /// The position / orientation of one element changed.
    pub(crate) fn index_edited(&mut self, elem: usize) {
        self.columns_element_changed(elem);
        self.tech_element_changed(elem);
        if !self.idx.valid || elem >= self.idx.slot.len() {
            return;
        }

        let parent = self.elements()[elem].parent;
        let own = self.idx.slot[elem];
        if own != 0 && parent.is_some_and(|p| own != self.idx.slot[p]) && self.idx.kind[elem] & LAYER_BIT == 0 {
            // An instance owns its slot: only it changes.
            let mut w = world_transform(self.tscene(), elem);
            self.snap_landscape_world(elem, &mut w);
            self.idx.world[own as usize] = w;
        } else {
            // A layer (or an element without a transform of its own): everything below it moved.
            self.build_index();
        }

        self.grid_dirty.set(true);
    }

    /// The instances below a layer or group, and it (there is always one item to publish): what moves with it.
    pub(crate) fn items_below(&self, elem: usize) -> Vec<u64> {
        let (mut items, mut pending) = (vec![super::item_of(elem)], vec![elem]);
        while let Some(e) = pending.pop() {
            pending.extend_from_slice(&self.elements()[e].children);
            if e != elem && self.is_instance(e) {
                items.push(super::item_of(e));
            }
        }

        items
    }

    /// A layer or group moved: its slot and all those below it.
    pub(crate) fn index_subtree_moved(&mut self, elem: usize) {
        if !self.idx.valid {
            return;
        }

        let mut pending = vec![elem];
        while let Some(e) = pending.pop() {
            pending.extend_from_slice(&self.elements()[e].children);
            let (own, parent) = (self.idx.slot[e], self.elements()[e].parent);
            if own != 0 && parent.is_some_and(|p| own != self.idx.slot[p]) {
                let mut w = world_transform(self.tscene(), e);
                if self.idx.kind[e] & LAYER_BIT == 0 {
                    self.snap_landscape_world(e, &mut w);
                }

                self.idx.world[own as usize] = w;
            }
        }

        self.grid_dirty.set(true);
    }

    // ---- buildings

    pub(crate) fn log_fallbacks(&self) {
        if self.fallbacks.is_empty() {
            return;
        }

        let mut list = self.fallbacks.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
        if self.fallbacks.len() > 8 {
            list += ", ...";
        }

        log::warn(format!(
            "tile {}: {} of {} building keys have no drawable model and show as boxes: {list}",
            self.title(),
            self.fallbacks.len(),
            self.idx.keys.len()
        ));
    }

    /// The pieces of every building key: the intact state of every piece in rigidmodels/buildings/<key>/. A key nobody has looked at yet is
    /// assumed drawable until its pieces have loaded (`poll_models`). The C++ code also extracted the pieces and their textures in the
    /// background the first time a tile was opened; the packs are read in-process now, so there is nothing to extract.
    pub(crate) fn resolve_buildings(&mut self) {
        wce_prof!("tile.resolve_buildings");
        if self.idx.keys.is_empty() {
            return;
        }

        // Keys no one has looked at yet.
        let first_look = !self.idx.keys.iter().any(|k| self.models.contains_key(k));
        let fresh =
            self.idx.keys.iter().filter(|k| !self.models.contains_key(*k)).map(|k| plain_key(k).to_owned()).collect::<BTreeSet<_>>();
        // A key whose `battlefield_buildings.model` is another folder (Three Kingdoms' `3k_towerfreestanding_level3`):
        // that folder's pieces.
        let model_of: BTreeMap<String, String> =
            fresh.iter().filter_map(|k| self.building_db().model(k).map(|m| (k.clone(), m.to_lowercase()))).collect();
        let model_folders: BTreeSet<String> = model_of.values().cloned().collect();
        let mut folders = BTreeMap::<String, Vec<String>>::new();
        let mut levels = BTreeMap::<String, u32>::new();
        let mut piece_levels = BTreeMap::<String, u32>::new();
        let mut anims = BTreeMap::<String, Vec<String>>::new();
        // Per folder, the pieces its logic file names: a piece file it does not name is never the building's.
        let mut named = BTreeMap::<String, Option<BTreeSet<String>>>::new();
        if let Some(files) = self.files.as_ref().filter(|_| !fresh.is_empty()) {
            let prefix = "rigidmodels/buildings/";
            for p in files.list(prefix, ".rigid_model_v2") {
                let slash = p.rfind('/').unwrap_or(0);
                let Some(folder) = p.get(prefix.len()..slash) else { continue };
                if !fresh.contains(folder) && !model_folders.contains(folder) {
                    continue;
                }

                let file = &p[slash + 1..];
                if piece_copy(&p, |q| files.exists(q)) {
                    continue;
                }

                let named = named.entry(folder.to_owned()).or_insert_with(|| folder_named_pieces(&p[..slash], |l| files.read(l).ok()));
                if unnamed_piece(&p, named.as_ref()) {
                    continue;
                }

                if working_anim(file) {
                    let level = destruct_number(file);
                    let intact = p.replacen(&format!("destruct{level:02}"), "destruct01", 1);
                    let n = piece_levels.entry(intact).or_default();
                    *n = (*n).max(level);
                    let n = levels.entry(folder.to_owned()).or_default();
                    *n = (*n).max(level);
                    if level == 1 {
                        anims.entry(folder.to_owned()).or_default().push(p.clone());
                    }
                }

                if !static_piece(file) {
                    continue;
                }

                let level = destruct_number(file);
                if level > 0 {
                    let n = levels.entry(folder.to_owned()).or_default();
                    *n = (*n).max(level);
                    let intact = p.replacen(&format!("destruct{level:02}"), "destruct01", 1);
                    let n = piece_levels.entry(intact).or_default();
                    *n = (*n).max(level);
                }

                if file.contains("destruct") && !file.contains("destruct01") {
                    continue;
                }

                folders.entry(folder.to_owned()).or_default().push(p.clone());
            }
        }

        // A piece with no standing file of its own (the siege engines' wheels and bodies) shows its working animation's mesh; its levels are
        // those of its animation and of the plain files of the same piece (the ram's broken body is a plain `destruct02`).
        for (folder, files) in anims {
            let pieces = folders.entry(folder).or_default();
            let mut have = pieces
                .iter()
                .filter_map(|p| piece_tag(&p[p.rfind('/').map_or(0, |s| s + 1)..]).map(str::to_owned))
                .collect::<BTreeSet<_>>();
            for p in files {
                let Some(tag) = piece_tag(&p[p.rfind('/').map_or(0, |s| s + 1)..]).map(str::to_owned) else { continue };
                if !have.insert(tag) {
                    continue;
                }

                let plain = piece_levels.get(&plain_piece(&p)).copied().unwrap_or(0);
                let n = piece_levels.entry(p.clone()).or_default();
                *n = (*n).max(plain).max(1);
                pieces.push(p);
            }
        }

        let mut wanted = 0;
        for key in self.idx.keys.clone() {
            if self.models.contains_key(&key) {
                continue;
            }

            // A vegetation key is <species>.<variant>: one model in the trees' folder. A SIMPLE_MESH_INSTANCE's key is the model's path
            // (`RigidModels/Buildings/water_plane/water_plane.rigid_model_v2`, some with backslashes).
            // The folder of the building's files: its `model`'s, as the game reads it, also where one of its own name is left in the packs
            // (Three Kingdoms' `3k_citywall_walltowerlevel3`).
            let plain = plain_key(&key);
            let model = model_of.get(plain).map(String::as_str);
            let folder = model.filter(|m| folders.contains_key(*m) || !folders.contains_key(plain)).unwrap_or(plain);
            let pieces = folders.get(folder).cloned().unwrap_or_else(|| {
                let lower = key.to_lowercase();
                if lower.ends_with(".rigid_model_v2") || lower.ends_with(".wsmodel") {
                    // Three Kingdoms' keys mix separators (`RigidModels\buildings\/3k_citywall_trapdoor/...`) and name the wsmodel, whose
                    // rigid model stands beside it.
                    let mut path = lower.replace('\\', "/");
                    while path.contains("//") {
                        path = path.replace("//", "/");
                    }

                    if let Some(stem) = path.strip_suffix(".wsmodel") {
                        path = format!("{stem}.rigid_model_v2");
                    }

                    self.files.as_deref().is_some_and(|f| f.exists(&path)).then_some(path).into_iter().collect()
                } else {
                    vegetation_model(self.files.as_deref(), &key).into_iter().collect()
                }
            });
            // Three Kingdoms: a building folder of composite pieces (wsmodels, piece BMDs) when no plain piece file was found.
            let (pieces, locals, empty) = if pieces.is_empty() && !key.contains('.') {
                self.composite_pieces(folder, &key_tags(&key))
            } else {
                (pieces, vec![], false)
            };

            // A composite that places nothing in this variant draws nothing: not a box.
            let ok = !pieces.is_empty() || empty;
            wanted += pieces.len();
            if !ok {
                self.fallbacks.push(key.clone());
            }

            let levels = levels.get(folder).copied().unwrap_or(0);
            let piece_levels = pieces.iter().map(|p| piece_levels.get(p).copied().unwrap_or(levels)).collect();
            let resolved = !ok || empty;
            self.models.insert(key, BuildingModel { pieces, ok, resolved, levels, piece_levels, locals, ..Default::default() });
        }

        self.unresolved =
            (0..self.idx.keys.len()).filter(|&k| self.models.get(&self.idx.keys[k]).is_some_and(|m| m.ok && !m.resolved)).collect();
        if self.unresolved.is_empty() && (wanted != 0 || first_look) {
            self.log_fallbacks();
        }
    }

    /// A Three Kingdoms composite building's models and where each sits in the building (`wce_formats::bmd3k::building_parts`), of a
    /// building with tags of its `own` (its settlement district) those parts; none for a key that is not one. And whether it is one that
    /// places nothing in the variant: its piece BMDs read, no part, nothing missing (parts of another building level only).
    fn composite_pieces(&self, key: &str, own: &[String]) -> (Vec<String>, Vec<Float4x4>, bool) {
        let Some(files) = self.files.as_deref() else { return (vec![], vec![], false) };
        let read = |p: &str| files.read(p).ok();
        let list = |prefix: &str| files.list(prefix, "");
        // The settlement's own variant (as extracted), else the default: a composite holds a set of pieces per building level.
        let variant = wce_tile::project_files::three_kingdoms_variant(&self.project.own_dir())
            .unwrap_or_else(|| bmd3k::DEFAULT_VARIANT.map(str::to_owned).to_vec());
        let src = bmd3k::Source { read: &read, list: &list, variant: &variant, own };
        let mut parts = bmd3k::Parts::default();
        bmd3k::building_parts(&src, key, &bmd3k::IDENTITY, 0, &mut parts);
        // Each part as the piece BMD places it: the scene's axes are 3K's.
        let empty = parts.parts.is_empty() && parts.missing.is_empty();
        let (pieces, locals) =
            parts.parts.into_iter().filter(|p| files.exists(&p.model)).map(|p| (p.model, Float4x4 { m: p.world })).unzip();
        (pieces, locals, empty)
    }

    /// Per frame: looks at the building pieces that were still loading; true when a building turned out to have no drawable model (it is a box
    /// now: the markers were rebuilt).
    pub fn poll_models(&mut self, peek: &dyn Fn(&str) -> PieceState) -> bool {
        if self.unresolved.is_empty() {
            return false;
        }

        let (mut changed, mut any) = (false, false);
        let mut still = vec![];
        for k in std::mem::take(&mut self.unresolved) {
            let key = self.idx.keys[k].clone();
            let m = self.models.get_mut(&key).expect("an unresolved key has a model");
            let (mut loading, mut ready) = (0, 0);
            let (mut lo, mut hi) = (Float3::new(1e30, 1e30, 1e30), Float3::new(-1e30, -1e30, -1e30));
            for piece in &m.pieces {
                let s = peek(piece);
                match s.status {
                    PieceStatus::Loading => loading += 1,
                    PieceStatus::Ready => {
                        ready += 1;
                        lo = Float3::new(lo.x.min(s.bmin.x), lo.y.min(s.bmin.y), lo.z.min(s.bmin.z));
                        hi = Float3::new(hi.x.max(s.bmax.x), hi.y.max(s.bmax.y), hi.z.max(s.bmax.z));
                    }

                    PieceStatus::Failed => {}
                }
            }

            if loading != 0 {
                still.push(k);
                continue;
            }

            m.ok = ready > 0;
            m.resolved = true;
            if m.ok {
                m.bmin = lo;
                m.bmax = hi;
            } else {
                self.fallbacks.push(key);
                changed = true;
            }

            any = true;
        }

        self.unresolved = still;
        if any {
            self.grid_dirty.set(true);
            self.columns_changed();
            self.tech.dirty = true;

            // The walls' ends attach to the fort buildings' ends, which the models' bounds give.
            self.polygons_dirty |= self.has_walls();
        }

        if self.unresolved.is_empty() && any {
            self.log_fallbacks();
        }

        // The buildings without a model become markers.
        if changed {
            self.rebuild_items(false);
        }

        changed
    }

    /// The instances, type counts and markers (from the scene and the index).
    pub(crate) fn rebuild_items(&mut self, reindex: bool) {
        self.columns_changed();
        self.tech.dirty = true;
        self.rebuild_tables(reindex);
        self.markers_dirty = true;
        self.polygons_dirty = true;
    }

    /// `rebuild_items` without asking for what is built from the tables to be built again.
    pub(crate) fn rebuild_tables(&mut self, reindex: bool) {
        wce_prof!("tile.rebuild_items");
        if reindex || !self.idx.valid {
            self.build_index();

            // New key ids; a building with a key no one has seen yet is looked up.
            if !self.models.is_empty() || !self.idx.keys.is_empty() {
                self.resolve_buildings();
            }
        }

        let ix = &self.idx;
        let (n, types) = (ix.type_.len(), ix.type_names.len());
        self.instances.clear();
        self.type_counts.clear();
        let (mut counts, mut marker_counts) = (vec![0u32; types], vec![0u32; types]);
        let mut is_marker = vec![false; n];
        self.type_ordinal = vec![0; n];
        for i in 0..n {
            if ix.kind[i] & INSTANCE_BIT == 0 {
                continue;
            }

            self.type_ordinal[i] = counts[ix.type_[i] as usize];
            counts[ix.type_[i] as usize] += 1;
            self.instances.push(i);

            // Hidden by its layer: no marker, no model entity.
            if ix.state[i] & 1 == 0 {
                continue;
            }

            // Drawn as a model.
            if ix.key[i].is_some_and(|k| self.models.get(&ix.keys[k as usize]).is_some_and(|m| m.ok)) {
                continue;
            }

            is_marker[i] = true;
            marker_counts[ix.type_[i] as usize] += 1;
        }

        for (t, &c) in counts.iter().enumerate() {
            if c != 0 {
                self.type_counts.insert(ix.type_names[t].clone(), c as i32);
            }
        }

        // Markers grouped by type (counting sort, stable: the element order inside a group).
        let unit = self.project.unit_scale;
        let mk = &mut self.markers;
        mk.group_begin = std::iter::once(0)
            .chain(marker_counts.iter().scan(0, |sum, &c| {
                *sum += c;
                Some(*sum)
            }))
            .collect();

        let total = mk.group_begin[types] as usize;
        *mk = Markers {
            elem: vec![0; total],
            x: vec![0.0; total],
            y: vec![0.0; total],
            z: vec![0.0; total],
            group_begin: std::mem::take(&mut mk.group_begin),
            slot: vec![None; n],
        };
        let mut cursor = mk.group_begin[..types].to_vec();
        for i in (0..n).filter(|&i| is_marker[i]) {
            let at = cursor[ix.type_[i] as usize];
            cursor[ix.type_[i] as usize] += 1;
            let w = &ix.world[ix.slot[i] as usize];
            let a = at as usize;
            mk.elem[a] = i;
            mk.x[a] = (w.position.x / unit) as f32;
            mk.y[a] = (w.position.y / unit) as f32;
            mk.z[a] = (w.position.z / unit) as f32;
            mk.slot[i] = Some(at);
        }

        self.dirty_type = vec![0; types];
        self.grid_dirty.set(true);
    }

    pub(crate) fn lod_distance(&self, kind: &str) -> f32 {
        match kind {
            "VEGETATION_INSTANCE" => self.display.veg_distance,
            "ProjectedDecalInstance" => self.display.decal_distance,
            _ => self.display.other_distance,
        }
    }
}

/// A per-element array in the numbers after `map` (a list of `n`); what came is `fill`.
fn spread<T: Clone>(v: &mut Vec<T>, map: &super::shift::ElementMap, n: usize, fill: T) {
    let mut out = vec![fill; n];
    for (e, x) in std::mem::take(v).into_iter().enumerate() {
        if let Some(to) = map.map(e) {
            out[to] = x;
        }
    }

    *v = out;
}

/// `Tile::snap_landscape_world` on index arrays that may be under construction.
/// The model of a vegetation key (`beech.beech_e`), as BOB picks it for the tree lists: battleterrain/vegetation/shrubs/<species>/<variant>
/// if that exists, else .../trees/<species>/<variant>; None if neither does.
pub(crate) fn vegetation_model(files: Option<&dyn wce_vfs::files::Files>, key: &str) -> Option<String> {
    let (species, variant) = key.split_once('.')?;
    let files = files?;
    ["shrubs", "trees"]
        .iter()
        .map(|dir| format!("battleterrain/vegetation/{dir}/{species}/{variant}.rigid_model_v2").to_lowercase())
        .find(|path| files.exists(path))
}

fn snap(t: &Tile, mode: &[u8], kind: &[u8], elem: usize, w: &mut WorldTransform) {
    if t.project.height.is_none() || elem >= mode.len() || mode[elem] != 1 {
        return;
    }

    let k = kind[elem];
    let el = &t.tscene().doc().elements()[elem];
    if k & INSTANCE_BIT == 0 || k & (POLYGON_BIT | LAYER_BIT) != 0 || !el.children.is_empty() {
        return;
    }

    w.position.y = t.project.height_at(w.position.x / t.unit(), w.position.z / t.unit()) + f64::from(t.ground_offset(elem)) * t.unit();
}

#[cfg(test)]
mod tests {
    use super::static_piece;

    #[test]
    fn a_building_key_with_its_own_tags() {
        use super::{district_of, key_tags, plain_key};
        let region = "bmd_data.settlement_district_region_2_settlement_district_wo.bin#B12";
        assert_eq!(district_of(region), Some("settlement_district_wo"));
        assert_eq!(district_of("bmd_data.settlement_district_ea.bin#P3"), Some("settlement_district_ea"));
        assert_eq!(district_of("bmd_data.settlement_district_region_1.bin#P3"), None);
        assert_eq!(district_of("bmd_data.bin#P3"), None);
        assert_eq!(district_of("bmd_data.override.buildings.bin#B0"), None);
        assert_eq!(plain_key("set03_ridges01|settlement_district_wo"), "set03_ridges01");
        assert_eq!(plain_key("set03_ridges01"), "set03_ridges01");
        assert_eq!(key_tags("s_building5|building_level_5 settlement_district_ea"), ["building_level_5", "settlement_district_ea"]);
        assert!(key_tags("s_building5").is_empty());
    }

    #[test]
    fn a_sight_area_s_fill_is_a_polygon_type_s_up_to_opaque() {
        use super::{SIGHT_LOOKS, polygon_slot_table, polygon_slots, sight_slots};
        let alpha = |fill: f32, row: f32| {
            let mut look = super::super::PolygonLook { fill, ..Default::default() };
            look.set_type_factor(SIGHT_LOOKS[2].0, row);
            look.set_type_factor("NOGO_REGION_POLYGON_INSTANCE", row);
            let t = polygon_slot_table(&look);
            (t[sight_slots(SIGHT_LOOKS[2].2).0][3], t[polygon_slots("NOGO_REGION_POLYGON_INSTANCE").0][3])
        };
        for (fill, row) in [(0.3, 1.0), (0.7, 1.0), (1.0, 1.0), (1.0, 0.5), (0.03, 1.0)] {
            let (sight, polygon) = alpha(fill, row);
            assert!((sight - polygon).abs() < 1e-6, "{fill} x {row}: {sight} against {polygon}");
        }

        assert!(alpha(1.0, 1.0).0 - alpha(0.7, 1.0).0 > 0.25, "still stronger from 0.7 to 1");
    }

    #[test]
    fn each_ai_hint_type_has_its_own_colour_and_entries_in_the_table() {
        use super::{AI_HINT_LOOKS, ai_hint_colour, ai_hint_slots, ai_hint_variant, polygon_slot_table, sight_slots};
        let table = polygon_slot_table(&super::super::PolygonLook::default());
        let mut seen: Vec<[f32; 3]> = vec![];
        for (ty, colour) in AI_HINT_LOOKS {
            let v = ai_hint_variant(ty);
            assert_eq!(ai_hint_colour(v), colour, "{ty}");
            assert!(!seen.contains(&colour), "{ty}'s colour is another type's");
            seen.push(colour);
            let (fill, outline, line) = ai_hint_slots(v);
            let [r, g, b] = colour;
            assert_eq!([table[fill][0], table[outline][1], table[line][2]], [r, g, b], "{ty}");
        }

        // The dropped types share one look, a siege graph type has another, anything else a third; all after the sight areas'.
        let (dropped, siege, other) = (ai_hint_variant("AIH_COVER"), ai_hint_variant("AIH_SIEGE_WALL_EDGE"), ai_hint_variant("x"));
        assert_eq!(dropped, ai_hint_variant("AIH_DEAD_GROUND"));
        assert!(dropped != siege && siege != other && !seen.contains(&ai_hint_colour(dropped)));
        assert!(ai_hint_slots(0).0 > sight_slots(wce_tile::sight::Seen::Hidden).2);
        assert!(ai_hint_slots(other).2 < wce_scene::render_scene::OVERLAY_SLOTS);
    }

    #[test]
    fn a_siege_boundary_is_drawn_unlike_its_node_and_filled_as_the_siege_shapes() {
        use super::{SIEGE_BOUNDARY, is_siege_boundary, polygon_colour, polygon_slot_table, polygon_slots};
        assert!(is_siege_boundary("Boundary") && is_siege_boundary("Street boundary"));
        assert!(!is_siege_boundary("Bounding Box") && !is_siege_boundary("Street"));
        let siege = polygon_colour("SIEGE_AI_POLYGON_INSTANCE");
        assert_ne!(polygon_colour(SIEGE_BOUNDARY), siege);
        assert_ne!(polygon_slots(SIEGE_BOUNDARY), polygon_slots(""), "an entry of its own");
        let mut look = super::super::PolygonLook::default();
        look.set_type_factor("SIEGE_AI_POLYGON_INSTANCE", 0.5);
        let t = polygon_slot_table(&look);
        assert_eq!(t[polygon_slots(SIEGE_BOUNDARY).0][3], t[polygon_slots("SIEGE_AI_POLYGON_INSTANCE").0][3]);
    }

    #[test]
    fn the_game_loads_the_escalation_layers_of_its_upgrades_only() {
        use super::in_game;
        assert!(in_game("LayerExportType_Normal", 0) && in_game("LayerExportType_Separate", 0));
        assert!(!in_game("LayerExportType_Off", 7), "a Don't Export layer never");
        assert!(!in_game("LayerExportType_Escalation2", 0) && !in_game("LayerExportType_Escalation2", 5));
        assert!(
            in_game("LayerExportType_Escalation2", 2)
                && in_game("LayerExportType_Escalation3", 4)
                && in_game("LayerExportType_Escalation1", 1)
        );
    }

    #[test]
    fn animation_meshes_and_open_states_are_not_pieces() {
        let f = |s: &str| format!("roman_fort_gateway_e_{s}.rigid_model_v2");
        assert!(static_piece(&f("piece01_destruct01")));
        assert!(static_piece(&f("piece01_destruct02")));
        assert!(!static_piece(&f("piece01_destruct01_anim")), "the collapse between two levels");
        assert!(static_piece(&f("piece02_destruct01_gate_closed")));
        assert!(!static_piece(&f("piece02_destruct01_gate_open")));
        assert!(!static_piece(&f("piece02_destruct01_gate_closing_anim")));
        assert!(!static_piece(&f("piece01_destruct01_left_wheel_looped_anim")));
        assert!(super::working_anim(&f("piece02_destruct01_left_wheel_looped_anim")), "a wheel stands as its animation");
        assert!(super::working_anim(&f("piece01_destruct01_weighted_anim")));
        assert!(!super::working_anim(&f("piece01_destruct01_anim")), "a collapse");
        assert!(!super::working_anim(&f("piece01_destruct01_destruction_weighted_anim")), "a collapse");
        assert!(!super::working_anim(&f("piece02_destruct01_gate_closing_anim")));
        assert_eq!(super::plain_piece("a/x_piece01_destruct02_weighted_anim.rigid_model_v2"), "a/x_piece01_destruct02.rigid_model_v2");
    }

    #[test]
    fn numbered_copies_are_not_pieces() {
        let f = |s: &str| format!("rigidmodels/buildings/gondor_fort_straight_2/gondor_fort_straight_2_{s}.rigid_model_v2");
        assert_eq!(super::copied_piece(&f("piece01_destruct01_0")), Some(f("piece01_destruct01")));
        assert_eq!(super::copied_piece(&f("piece01_destruct01_anim_0")), Some(f("piece01_destruct01_anim")));
        assert_eq!(super::copied_piece(&f("piece02_destruct02_gate_closed_12")), Some(f("piece02_destruct02_gate_closed")));
        assert_eq!(super::copied_piece(&f("piece01_destruct01")), None, "the digits of the key or the level are not a copy's");
        assert_eq!(super::copied_piece(&f("piece02_destruct01_gate_closed")), None);
        assert_eq!(super::copied_piece("rigidmodels/buildings/rock_01/rock_01.rigid_model_v2"), None, "no destruct: not a piece file");
        let listed = [f("piece01_destruct01")];
        assert!(super::piece_copy(&f("piece01_destruct01_0"), |q| listed.iter().any(|x| x == q)));
        assert!(!super::piece_copy(&f("piece01_destruct02_0"), |q| listed.iter().any(|x| x == q)), "without the original it is drawn");
    }

    #[test]
    fn pieces_the_logic_file_does_not_name_are_not_drawn() {
        let f = |s: &str| format!("rigidmodels/buildings/hd_deepingwall_centre_def/hd_deepingwall_centre_def_{s}.rigid_model_v2");
        let named = ["piece01".to_owned()].into_iter().collect::<std::collections::BTreeSet<_>>();
        assert!(!super::unnamed_piece(&f("piece01_destruct01"), Some(&named)));
        assert!(!super::unnamed_piece(&f("piece01_destruct02"), Some(&named)));
        assert!(super::unnamed_piece(&f("piece02_destruct01"), Some(&named)), "the rubble the logic file never names");
        assert!(super::unnamed_piece(&f("piece02_destruct02"), Some(&named)));
        assert!(!super::unnamed_piece(&f("piece02_destruct01"), None), "without a logic file every piece stands");
        assert!(!super::unnamed_piece("rigidmodels/buildings/k/k_tech.cs2.parsed", Some(&named)), "not a piece file");
    }
}
