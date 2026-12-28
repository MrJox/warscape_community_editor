//! How the Tile tool shows the element types of tile.ted (docs/tile_entity_types.md): an icon per type, and the export a layer marks its
//! contents for (`export_type`, TEd's "Export" property of a layer) as an icon and TEd's label.

use wce_editor::icons;
use wce_tile::project_files::DISTRICT_REF_ATTR;
use wce_tile::ted_scene::TedScene;

/// The icon of an element type; a type not listed gets a question mark.
pub fn type_icon(ty: &str) -> &'static str {
    match ty {
        wce_tile::variations::FOLDER => icons::FOLDER,
        "BUILDING_INSTANCE" => icons::BUILDING_2,
        "VEGETATION_INSTANCE" => icons::TREE_PINE,
        "ProjectedDecalInstance" => icons::STICKER,
        "POINT_LIGHT_INSTANCE" => icons::LIGHTBULB,
        "VFXInstance" => icons::SPARKLES,
        "SIMPLE_MESH_INSTANCE" => icons::BOX,
        "AI_HINT_POLYGON_INSTANCE" => icons::BRAIN,
        "NOGO_REGION_POLYGON_INSTANCE" => icons::BAN,
        "GO_REGION_POLYGON_INSTANCE" => icons::CIRCLE_CHECK,
        "SIEGE_AI_POLYGON_INSTANCE" => icons::CASTLE,
        "VegetationExclusionPolygonInstance" => icons::SHRUB,
        "ZONE_POLYGON_INSTANCE" => icons::LAND_PLOT,
        "DeploymentZonePolygonInstanceGroup" | "DEPLOYMENT_ZONE_POLYGON_INSTANCE" => icons::SWORDS,
        "CaptureLocationInstance" => icons::FLAG,
        "CaptureLocationPolygonInstance" => icons::CIRCLE_DOT_DASHED,
        "CivilianDeploymentZone" => icons::USERS,
        "CivilianShelter" => icons::HOUSE,
        "LiteBuildingZone" => icons::SQUARE_DASHED,
        "SiegeAINodeInstance" => icons::GIT_COMMIT_HORIZONTAL,
        "SiegeAIEdgeInstance" => icons::ROUTE,
        "AISeparatorInstance" => icons::SPLIT,
        "SplineRiverInstance" | "WceLake" => icons::WAVES,
        "SEGMENTED_SPLINE_INSTANCE" => icons::SPLINE,
        "WceWallSpline" => icons::BRICK_WALL,
        "WceRoadSpline" => icons::ROUTE,
        "WceHeightPatch" => icons::MOUNTAIN,
        "WceBuildingSpline" => icons::BOXES,
        "WceRefHuman" => icons::USER,
        "WceRefUnit" => icons::USERS,
        "WceRefShip" => icons::SAILBOAT,
        "WceMeasureLine" => icons::RULER,
        "WceAngleFinder" => icons::ANGLE,
        "WceSightPoint" => icons::EYE,
        "LayerInstance" | "SCENE_GRAPH" => icons::LAYERS,
        "UserInstanceGroup" | "INSTANCE_GROUP" | "LAYER_INSTANCE_GROUP" => icons::BOXES,
        _ => icons::CIRCLE_HELP,
    }
}

/// A type's name for people (the Create panel).
pub fn type_name(ty: &str) -> &'static str {
    match ty {
        "BUILDING_INSTANCE" => "Building",
        "VEGETATION_INSTANCE" => "Tree",
        "ProjectedDecalInstance" => "Decal",
        "POINT_LIGHT_INSTANCE" => "Point light",
        "VFXInstance" => "Effect",
        "SIMPLE_MESH_INSTANCE" => "Model",
        "AI_HINT_POLYGON_INSTANCE" => "AI hint",
        "NOGO_REGION_POLYGON_INSTANCE" => "No-go region",
        "GO_REGION_POLYGON_INSTANCE" => "Go region",
        "SIEGE_AI_POLYGON_INSTANCE" => "Siege AI polygon",
        "VegetationExclusionPolygonInstance" => "Vegetation exclusion",
        "ZONE_POLYGON_INSTANCE" => "Zone",
        "DeploymentZonePolygonInstanceGroup" => "Deployment zone (64 m square)",
        "DEPLOYMENT_ZONE_POLYGON_INSTANCE" => "Deployment zone polygon (drawn)",
        "CaptureLocationInstance" => "Capture location",
        "CaptureLocationPolygonInstance" => "Capture location",
        "CivilianDeploymentZone" => "Civilian deployment zone",
        "CivilianShelter" => "Civilian shelter",
        "LiteBuildingZone" => "Lite building zone",
        "SiegeAINodeInstance" => "Siege AI node",
        "SiegeAIEdgeInstance" => "Siege AI edge",
        "AISeparatorInstance" => "AI separator",
        "SplineRiverInstance" => "River",
        "WceLake" => "Lake (a water plane over an outline)",
        "SEGMENTED_SPLINE_INSTANCE" => "Road",
        "WceWallSpline" => "Wall Spline",
        "WceRoadSpline" => "Road (procedural)",
        "WceHeightPatch" => "Height patch",
        "WceBuildingSpline" => "Building spline (fences, palisades)",
        "WceRefHuman" => "ref_human (a soldier, for scale)",
        "WceRefUnit" => "ref_unit (a whole unit, for scale)",
        "WceRefShip" => "ref_ship (a naval unit: its ship and men, for scale)",
        "WceMeasureLine" => "Tape measure (editor only)",
        "WceAngleFinder" => "Angle finder (editor only)",
        "WceSightPoint" => "Sight point (what it sees, editor only)",
        _ => "Other",
    }
}

/// A layer's export types (without the `LayerExportType_` prefix), as TEd's layer properties name them.
pub const EXPORT_TYPES: [(&str, &str); 6] = [
    ("Normal", "Export"),
    ("Off", "Don't Export"),
    ("Separate", "Export Separately"),
    ("Escalation1", "Escalation 1"),
    ("Escalation2", "Escalation 2"),
    ("Escalation3", "Escalation 3"),
];

/// The icon of an export type.
pub fn export_icon(kind: &str) -> &'static str {
    match kind {
        "Off" => icons::PACKAGE_X,
        "Separate" => icons::PACKAGE_PLUS,
        "Escalation1" => icons::SIGNAL_LOW,
        "Escalation2" => icons::SIGNAL_MEDIUM,
        "Escalation3" => icons::SIGNAL_HIGH,
        _ => icons::PACKAGE_CHECK,
    }
}

/// TEd's label of an export type.
pub fn export_label(kind: &str) -> &'static str {
    EXPORT_TYPES.iter().find(|(k, _)| *k == kind).map_or("Export", |(_, l)| l)
}

/// A layer's own export type (`Normal` when it has none).
pub fn own_export(sc: &TedScene, layer: usize) -> String {
    let t = sc.get(layer, "export_type").unwrap_or_default();
    t.strip_prefix("LayerExportType_").map_or_else(|| "Normal".to_owned(), str::to_owned)
}

/// Where an element is exported, as the export decides it (`wce_tile_io::attila::compile`): the nearest layer at or above it whose export type
/// is not Normal (a normal layer exports with the layer around it), else Normal; and that layer.
pub fn effective_export(sc: &TedScene, elem: usize) -> (String, Option<usize>) {
    let mut e = Some(elem);
    while let Some(x) = e {
        if sc.type_of(x) == "LayerInstance" {
            let own = own_export(sc, x);
            if own != "Normal" {
                return (own, Some(x));
            }
        }

        e = sc.doc().elements()[x].parent;
    }

    ("Normal".to_owned(), None)
}

/// Three Kingdoms: the object file an element goes back into when that isn't the tile's `bmd_data.bin` (a settlement's districts, a resource
/// tile's buildings). The export writes what was moved or removed there, though the layers of these files are not exported
/// (`wce_tile_io::three_kingdoms::objects`). None for what fills a building slot, which the game places.
pub fn own_file(sc: &TedScene, elem: usize) -> Option<String> {
    let doc = sc.doc();
    let mut e = Some(elem);
    while let Some(x) = e {
        if let Some(reference) = doc.get(x, DISTRICT_REF_ATTR) {
            let (file, object) = reference.split_once('#')?;
            return (!object.starts_with('S')).then(|| file.to_owned());
        }

        e = doc.elements()[x].parent;
    }

    None
}

/// Whether a layer shows objects of such a file ([`own_file`]).
pub fn shows_own_file(sc: &TedScene, layer: usize) -> bool {
    let (doc, els) = (sc.doc(), sc.doc().elements());
    let mut items = els[layer].children.iter().filter(|&&c| els[c].name == "children").flat_map(|&c| &els[c].children);
    items.any(|&c| doc.find_attr(c, DISTRICT_REF_ATTR).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_back_into_a_file_of_its_own_is_known() {
        let layer = |name: &str, items: &str| {
            format!(r#"<LayerInstance name="{name}" export_type="LayerExportType_Off"><children>{items}</children></LayerInstance>"#)
        };
        let building = |key: &str, reference: &str| format!(r#"<BUILDING_INSTANCE key="{key}"{reference}/>"#);
        let own = |r: &str| format!(r#" wce_district_ref="bmd_data.override.town.bin#{r}""#);
        let house = format!("<UserInstanceGroup{}><children>{}</children></UserInstanceGroup>", own("I0"), building("in_house", ""));
        let town = layer("town", &[house, building("in_slot", &own("S0:1")), building("new", "")].concat());
        let users = layer("users", &building("tiles", r#" wce_bmd_ref="B0""#));
        let sc = TedScene::parse_any(format!("<SCENE><children>{town}{users}</children></SCENE>").into_bytes()).unwrap();
        let find = |attr: &str, value: &str| {
            (0..sc.doc().elements().len()).find(|&e| sc.doc().get(e, attr).as_deref() == Some(value)).expect("in the scene")
        };
        assert_eq!(own_file(&sc, find("key", "in_house")).as_deref(), Some("bmd_data.override.town.bin"));
        for key in ["in_slot", "new", "tiles"] {
            assert_eq!(own_file(&sc, find("key", key)), None, "{key}");
        }

        assert_eq!(["town", "users"].map(|layer| shows_own_file(&sc, find("name", layer))), [true, false]);
    }
}
