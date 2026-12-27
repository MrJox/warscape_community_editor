use super::*;
use crate::{MapFiles, built};
use wce_tile::battle_map::tile_list::TileList;

fn record(at: [f32; 3], angle: f32, odd: u8) -> Vec<u8> {
    let (s, c) = angle.sin_cos();
    let mut m = [0f32; 16];
    // Twice as large, turned about y.
    (m[0], m[2], m[5], m[8], m[10], m[15]) = (2.0 * c, -2.0 * s, 2.0, 2.0 * s, 2.0 * c, 1.0);
    m[12..15].copy_from_slice(&at);
    let mut f: Vec<(&str, Value)> = vec![("transform", Value::Matrix(m)), ("seasons", Value::U32(5))];
    f.extend(["unknown_64", "is_decal", "unknown_66", "unknown_67", "unknown_68", "unknown_69", "unknown_74"].map(|n| (n, Value::U8(0))));
    f.extend(VISIBLE.map(|n| (n, Value::U8(1))));
    f.iter_mut().find(|x| x.0 == "unknown_67").unwrap().1 = Value::U8(odd);
    record_from_fields("PROP_MARKER", 9, &f).unwrap()
}

fn files() -> MapFiles {
    let key = |k: &str| vec![KeyPart::Wide(k.encode_utf16().collect())];
    let props = MarkersFile {
        repository: "BASE_MARKER_REPOSITORY".into(),
        repository_id: 645_563,
        repository_u32: 1,
        repository_u16: 1,
        class_id: 645_566,
        class_name: "PROP_MARKER".into(),
        version: 9,
        records: vec![record([1.1, 2.2, 3.3], 0.7, 1), record([4.0, 5.0, 6.0], -2.0, 0), record([7.0, 8.0, 9.0], 0.0, 0)],
        groups: Some(vec![
            MarkerGroup { key: key("a/gate.rigid_model_v2"), indices: vec![1] },
            MarkerGroup { key: key(""), indices: vec![] },
            MarkerGroup { key: key("a/beacon.rigid_model_v2"), indices: vec![0, 2] },
        ]),
    };
    let volumes = "<ENVIRONMENT_COLLECTION serialise_version='1' global_lighting='day'>\r\n\t<ENVIRONMENT_SPHERES>\r\n\t\t<SPHERE serialise_version='1' lighting='dusk' x='1.500000' y='0.000000' z='2.000000' inner_radius='10.000000' outer_radius='20.000000'/>\r\n\t</ENVIRONMENT_SPHERES>\r\n</ENVIRONMENT_COLLECTION>\r\n";
    MapFiles::from_bytes([
        (PROPS.to_owned(), props.write()),
        (VOLUMES.to_owned(), volumes.as_bytes().to_vec()),
        ("terrain.tile_list".to_owned(), TileList { version: 11, is_campaign: true, ..Default::default() }.write()),
    ])
}

fn props_of(files: &MapFiles) -> (MarkersFile, Vec<String>) {
    keyed(&files.folder[PROPS].bytes().unwrap(), "PROP_MARKER").unwrap()
}

#[test]
fn a_matrix_is_read_back_from_its_turn_and_scale() {
    for (r, s) in [
        ([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
        ([12.0, -75.0, 160.0], [0.3, 2.0, 1.5]),
        ([-30.0, 40.0, -170.0], [1.0, 1.0, -2.0]),
        ([25.0, 90.0, 0.0], [1.0; 3]),
    ] {
        let xml = format!(
            "<project version=\"3\"><scene version=\"10\"><entity id=\"1\"><components><ECTransform rotation=\"{}\" scale=\"{}\" position=\"0 0 0\"/></components></entity></scene></project>",
            vector(r),
            vector(s)
        );
        let of = |xml: String| {
            let p = TerryProject::parse(xml.into_bytes()).unwrap();
            campaign::matrix(&p, &p.entities[0])
        };
        let m = of(xml.clone());
        let (r2, s2) = turn_and_scale(&m);
        let again = of(xml.replace(&vector(r), &vector(r2)).replace(&vector(s), &vector(s2)));
        assert!(m.iter().zip(&again).all(|(a, b)| (a - b).abs() < 1e-4), "{r:?} {s:?} -> {r2:?} {s2:?}");
    }
}

#[test]
fn a_scene_not_edited_keeps_the_files() {
    let f = files();
    let mut m = built::read("campaign", &f).unwrap();
    let p = m.project.as_mut().unwrap();
    assert_eq!(p.get().entities.len(), 5);
    // Marked edited, nothing changed; then moved and moved back.
    p.edit();
    assert!(built::changed(&f, &built::write(&m, None).unwrap()).is_empty());
    let p = m.project.as_mut().unwrap().edit();
    let was = p.set_attr(1, "ECTransform", "position", "9 9 9").unwrap();
    p.set_attr(1, "ECTransform", "position", &was);
    assert!(built::changed(&f, &built::write(&m, None).unwrap()).is_empty());
}

#[test]
fn an_edit_changes_its_record_alone() {
    let f = files();
    let mut m = built::read("campaign", &f).unwrap();
    let p = m.project.as_mut().unwrap().edit();
    p.set_attr(1, "ECTransform", "position", "10 2.20000005 3.29999995");
    p.set_attr(2, "ECSeasonMask", "winter", "true");
    let written = built::write(&m, None).unwrap();
    assert_eq!(built::changed(&f, &written).len(), 1);
    let (old, new) = (props_of(&f), props_of(&written));
    let mut moved = old.0.clone();
    moved.records[0][48..52].copy_from_slice(&10f32.to_le_bytes());
    moved.records[1][70] = 13;
    assert_eq!(new.0, moved);

    // Written over the files, as a save does: the edits are not made twice.
    m.carried.insert(PROPS.to_owned(), written.folder[PROPS].clone());
    assert_eq!(built::write(&m, None).unwrap().folder, written.folder);
}

#[test]
fn props_are_made_and_deleted() {
    let f = files();
    let mut m = built::read("campaign", &f).unwrap();
    let p = m.project.as_mut().unwrap().edit();
    p.remove_entities(&[2, 5]).unwrap();
    p.insert_entities("<entity id=\"9\" name=\"new\">\n{i}<components>\n{i}{i}<ECMesh model_path=\"b/fauna/wolf.rigid_model_v2\"/>\n{i}{i}<ECTransform rotation=\"0 0 0\" scale=\"1 1 1\" position=\"1 2 3\"/>\n{i}{i}<ECPropMesh visible_outside_snow_zone=\"true\"/>\n{i}</components>\n{i}<children/>\n</entity>").unwrap();
    let written = built::write(&m, None).unwrap();
    let (old, new) = (props_of(&f), props_of(&written));
    assert_eq!(new.1, ["a/beacon.rigid_model_v2", "a/beacon.rigid_model_v2", "b/fauna/wolf.rigid_model_v2"]);
    assert_eq!(new.0.records[..2], [old.0.records[0].clone(), old.0.records[2].clone()]);
    let made = new.0.fields(2).unwrap();
    assert_eq!((byte(&made, "unknown_74"), seasons(&made), matrix(&made)[12]), (1, 15, 1.0));
    let volumes = String::from_utf8(written.folder[VOLUMES].bytes().unwrap().to_vec()).unwrap();
    assert!(volumes.contains("global_lighting='day'") && !volumes.contains("dusk"));
    let again = built::read("campaign", &written).unwrap();
    assert_eq!(again.project.unwrap().get().entities.len(), 4);
}
