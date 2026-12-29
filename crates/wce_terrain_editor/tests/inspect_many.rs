//! The Inspector and the gizmo on `.terry` entities: an attribute several share set on all of them, and a battle area with its deployment
//! zones; one step on the history each.

use std::sync::Arc;

use wce_editor_core::document::Document;
use wce_editor_core::inspector::{InspectTarget, Inspector};
use wce_scene::render_scene::SourceRef;
use wce_terrain::terry::TerryProject;
use wce_terrain::{Item, MapModel};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::document::MapSource;
use wce_tile_model::Blob;

const TEXT: &str = r#"<project version="3">
    <scene version="10">
        <entity id="10" name="A">
            <components>
                <ECRectangle width="2048" height="2048" active="true"/>
                <ECTransform rotation="0 0 0" scale="1 1 1" active="true" position="0 0 0"/>
                <ECBattleCatchmentArea catchment_type="land_normal" active="true"/>
            </components>
            <children/>
        </entity>
        <entity id="11" name="B">
            <components>
                <ECRectangle width="2048" height="2048" active="true"/>
                <ECTransform rotation="0 0 0" scale="1 1 1" active="true" position="2048 0 0"/>
                <ECBattleCatchmentArea catchment_type="land_ambush" active="true"/>
            </components>
            <children/>
        </entity>
    </scene>
</project>
"#;

/// Records the fields; sets one string field.
#[derive(Default)]
struct Rows {
    target: InspectTarget,
    fields: Vec<String>,
    set: Option<(String, String)>,
}

impl Inspector for Rows {
    fn target(&self) -> InspectTarget {
        self.target
    }

    fn set_target(&mut self, target: InspectTarget) {
        self.target = target;
    }

    fn section(&mut self, _: &str) {}

    fn text(&mut self, field: &str, label: &str, _: &str) {
        self.fields.push(format!("{field}={label}"));
    }

    fn edit_float(&mut self, field: &str, label: &str, _: &mut f32, _: f32, _: f32, _: f32) -> bool {
        self.fields.push(format!("{field}={label}"));
        false
    }

    fn edit_float3(&mut self, field: &str, label: &str, _: &mut [f32; 3], _: f32) -> bool {
        self.fields.push(format!("{field}={label}"));
        false
    }

    fn edit_float2(&mut self, field: &str, _: &str, v: &mut [f32; 2], _: f32) -> bool {
        let Some((_, x)) = self.set.as_ref().filter(|s| s.0 == field) else { return false };
        let n: Vec<f32> = x.split(' ').map(|n| n.parse().unwrap()).collect();
        *v = [n[0], n[1]];
        true
    }

    fn edit_int(&mut self, _: &str, _: &str, _: &mut i64, _: f32) -> bool {
        false
    }

    fn edit_color3(&mut self, _: &str, _: &str, _: &mut [f32; 3]) -> bool {
        false
    }

    fn edit_color4(&mut self, _: &str, _: &str, _: &mut [f32; 4]) -> bool {
        false
    }

    fn edit_bool(&mut self, field: &str, label: &str, _: &mut bool) -> bool {
        self.fields.push(format!("{field}={label}"));
        false
    }

    fn edit_string(&mut self, field: &str, label: &str, v: &mut String) -> bool {
        self.fields.push(format!("{field}={label}"));
        match &self.set {
            Some((f, x)) if f == field => {
                v.clone_from(x);
                true
            }
            _ => false,
        }
    }

    fn edit_choice(&mut self, field: &str, label: &str, index: &mut i32, list: &[String]) -> bool {
        self.fields.push(format!("{field}={label}"));
        match &self.set {
            Some((f, x)) if f == field => {
                *index = list.iter().position(|v| v == x).unwrap_or(0) as i32;
                true
            }
            _ => false,
        }
    }

    fn gesture_ended(&mut self) -> bool {
        true
    }
}

fn types(d: &MapDocument) -> Vec<String> {
    let p = d.project().expect("project");
    p.entities.iter().filter_map(|e| p.component(e, "ECBattleCatchmentArea").and_then(|c| p.doc.get(c, "catchment_type"))).collect()
}

#[test]
fn an_attribute_set_on_both_and_undone_at_once() {
    let project = TerryProject::parse(TEXT.as_bytes().to_vec()).expect("xml");
    let model = MapModel { project: Some(Item::new("t.terry", project, Blob::Bytes(Arc::from(TEXT.as_bytes())))), ..Default::default() };
    let mut d = MapDocument::new("t".to_owned(), MapSource::Kit("t".into()), Some(model), Arc::default(), None, Arc::default());
    let items = [SourceRef { doc: 0, item: 0x10 }, SourceRef { doc: 0, item: 0x11 }];

    let mut rows = Rows::default();
    assert!(d.inspect_many(&items, &mut rows));
    assert!(rows.fields.iter().any(|f| f == "many.ECBattleCatchmentArea.catchment_type=catchment_type (1 differ)"), "{:?}", rows.fields);
    assert!(rows.fields.iter().any(|f| f.starts_with("many.ECTransform.position=")), "positions are shown");

    let before = d.history().version();
    let mut rows =
        Rows { set: Some(("many.ECBattleCatchmentArea.catchment_type".to_owned(), "coastal_battle".to_owned())), ..Default::default() };
    d.inspect_many(&items, &mut rows);
    assert_eq!(types(&d), ["coastal_battle", "coastal_battle"]);
    assert_eq!(d.history().size(), 1, "one step");
    assert_ne!(d.history().version(), before);

    d.history_mut().undo();
    assert_eq!(types(&d), ["land_normal", "land_ambush"]);
}

/// A battle area with a deployment zone of one region, which stands on the map by itself.
const AREA: &str = r#"<project version="3">
    <scene version="10">
        <entity id="10" name="BCA 00001">
            <components>
                <ECRectangle width="2048" height="2048" active="true"/>
                <ECTransform rotation="0 0 0" scale="1 1 1" active="true" position="512 0 0">
                    <children>
                        <child id="11"/>
                    </children>
                </ECTransform>
                <ECTileAlignment active="true"/>
                <ECBattleCatchmentArea catchment_type="land_bridge" active="true"/>
            </components>
            <children>
                <child id="11"/>
                <child id="12"/>
            </children>
        </entity>
        <entity id="11" name="Catchment Region">
            <components>
                <ECRectangle width="2304" height="2304" active="true"/>
                <ECTransform rotation="0 0 0" scale="1 1 1" active="true" position="0 0 0"/>
            </components>
            <children/>
        </entity>
        <entity id="12" name="DZ 0/0">
            <components>
                <ECDeploymentZone deployment_category="DZC_RIVER" deployment_type="DZT_1V1" active="true" facing_direction="0" deployment_zone_id="0" alliance_id="0" configuration="0"/>
            </components>
            <children>
                <child id="13"/>
            </children>
        </entity>
        <entity id="13" name="DZR 0">
            <components>
                <ECDeploymentZoneRegion active="true" region_type="DZRT_ADDITIVE"/>
                <ECPolyline active="true">
                    <polyline closed="true">
                        <point x="0" y="0"/>
                        <point x="100" y="0"/>
                        <point x="100" y="200"/>
                    </polyline>
                </ECPolyline>
                <ECTransform rotation="0 0 0" scale="1 1 1" active="true" position="300 0 -40"/>
            </components>
            <children/>
        </entity>
    </scene>
</project>
"#;

fn area_document() -> MapDocument {
    let project = TerryProject::parse(AREA.as_bytes().to_vec()).expect("xml");
    let model = MapModel { project: Some(Item::new("t.terry", project, Blob::Bytes(Arc::from(AREA.as_bytes())))), ..Default::default() };
    let placed = wce_tile::battle_map::context::PlacedMap { width: 64, height: 64, ..Default::default() };
    MapDocument::new("t".to_owned(), MapSource::Kit("t".into()), Some(model), Arc::new(placed), None, Arc::default())
}

/// Where an entity is on the map (x, z).
fn at(d: &MapDocument, id: u64) -> [f64; 2] {
    let w = d.project().expect("project").world_position(id);
    [w[0], w[2]]
}

fn text(d: &MapDocument) -> String {
    String::from_utf8(d.project().expect("project").save()).expect("text")
}

#[test]
fn a_battle_area_takes_its_zones_with_it() {
    let mut d = area_document();
    let item = |item| SourceRef { doc: 0, item };
    let mut by = wce_foundation::math::Float4x4::IDENTITY;
    // Two steps of 300 m of one gesture: the area stands on the cells' grid, and the zone went as far as it did.
    by.m[0][3] = 150.0;
    d.transform_items(&[item(0x10)], &by, 7);
    d.transform_items(&[item(0x10)], &by, 7);
    assert_eq!((at(&d, 0x10), at(&d, 0x11), at(&d, 0x13)), ([1024.0, 0.0], [1024.0, 0.0], [812.0, -40.0]));
    assert_eq!(d.history().size(), 1);
    d.history_mut().undo();
    assert_eq!(text(&d), AREA);

    // A zone is moved by its regions, off the grid.
    d.transform_items(&[item(0x12)], &by, 8);
    assert_eq!((at(&d, 0x10), at(&d, 0x13)), ([512.0, 0.0], [600.0, -40.0]));
    d.history_mut().undo();

    // The Inspector's cell.
    let mut rows = Rows { set: Some(("cell".to_owned(), "33 30".to_owned())), ..Default::default() };
    d.inspect(item(0x10), &mut rows);
    assert_eq!((at(&d, 0x10), at(&d, 0x13)), ([256.0, 512.0], [44.0, 472.0]));
    d.history_mut().undo();
    assert_eq!(text(&d), AREA);
}

#[test]
fn a_zone_given_to_the_other_side_is_named_so() {
    let mut d = area_document();
    let mut rows =
        Rows { set: Some(("ECDeploymentZone.alliance_id".to_owned(), "second side (magenta)".to_owned())), ..Default::default() };
    d.inspect(SourceRef { doc: 0, item: 0x12 }, &mut rows);
    assert!(text(&d).contains("alliance_id=\"1\"") && text(&d).contains("name=\"DZ 0/1\""));
    assert_eq!(d.history().size(), 1);
    d.history_mut().undo();
    assert_eq!(text(&d), AREA);
}

#[test]
fn an_area_made_by_hand_is_protected_and_not_made_twice() {
    let mut d = area_document();
    let (id, _) = d.new_area("land_normal", [-300.0, 20.0]).expect("made");
    assert_eq!(at(&d, id), [-256.0, 0.0]);
    assert!(d.is_protected_area(id));
    assert!(d.new_area("land_normal", [-250.0, 0.0]).is_err());
    assert!(d.new_area("land_ambush", [-250.0, 0.0]).is_ok());
    d.history_mut().undo();
    d.history_mut().undo();
    assert_eq!(text(&d), AREA);
}
