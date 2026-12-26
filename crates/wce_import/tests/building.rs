//! A small building made from a scene built here. The kit's buildings are compared with BOB's by the example `building_check`.

use wce_formats::building_lines::{read_docking_lines, read_ef_lines};
use wce_formats::building_logic::Logic;
use wce_formats::cas2::{Cas2File, Cas2Line, Cas2Lines, Cas2Material, Cas2Mesh, Cas2Node, Cas2Object, Cas2Shader, Cas2Surface};
use wce_import::building::{self, BuildingSettings, Made};
use wce_import::{Level, Problem};

/// A box 4 m wide and deep and 3 m high, its faces outward.
fn cube(material: i32) -> Cas2Mesh {
    let mut mesh = Cas2Mesh { uv_channels: vec![1], groups: vec![(12, material)], ..Cas2Mesh::default() };
    for axis in 0..3 {
        for side in [-1.0, 1.0] {
            let first = mesh.positions.len() as u32;
            for (u, v) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let mut p = [0.0; 3];
                (p[axis], p[(axis + 1) % 3], p[(axis + 2) % 3]) = (side, u * side, v);
                let mut normal = [0.0; 3];
                normal[axis] = side;
                mesh.positions.push([p[0] * 2.0, (p[1] + 1.0) * 1.5, p[2] * 2.0]);
                mesh.normals.push(normal);
                mesh.colours.push([1.0; 4]);
                mesh.uvs.push(vec![[u * 0.5 + 0.5, v * 0.5 + 0.5, 0.0]]);
            }

            mesh.faces.extend([[first, first + 1, first + 2], [first, first + 2, first + 3]]);
        }
    }

    mesh
}

fn scene() -> Cas2File {
    let mut out = Cas2File { nodes: vec![Cas2Node { name: "root".to_owned(), parent: -1, ..Cas2Node::default() }], ..Cas2File::default() };
    let mut object = |name: &str, properties: &str| {
        out.nodes.push(Cas2Node { name: name.to_owned(), ..Cas2Node::default() });
        let id = out.nodes.len() as u32 - 1;
        Cas2Object { name: name.to_owned(), properties: properties.to_owned(), id, ..Cas2Object::default() }
    };
    let walls = Cas2Mesh { object: object("piece01_destruct01_lod01", ""), ..cube(0) };
    let hit = Cas2Mesh { object: object("piece01_destruct01_collision3d", ""), ..cube(-1) };
    // Three points a segment, the first on the line; the last closes it.
    let corners = [[-2.0, 0.0, -2.0], [2.0, 0.0, -2.0], [2.0, 0.0, 2.0], [-2.0, 0.0, 2.0], [-2.0, 0.0, -2.0]];
    let line = Cas2Line { points: corners.iter().flat_map(|&c| [c; 3]).collect(), ..Cas2Line::default() };
    let around = Cas2Lines { object: object("piece01_destruct01_hard01", ""), lines: vec![line], flags: 0 };
    let line = |kind: &str| {
        let at = |key: &str, x: f32, y: f32| format!("{kind}_{key} = x:\"{x}\" y:\"{y}\" z:\"0\"\r\n");
        [at("Info", -1.0, 2.0), at("Info_End", 1.0, 2.0), at("Direction", 0.0, 0.5)].concat()
    };
    let firing = format!("{}EFLine_Action = High wall\r\nEFLine_Name = another\r\n", line("EFLine"));
    let firing = Cas2Lines { object: object("EFline_piece01_destruct01_line01", &firing), ..Cas2Lines::default() };
    let docking = Cas2Lines { object: object("DockingLine_piece01_destruct01_line01", &line("DockingLine")), ..Cas2Lines::default() };
    let textures = [("t_albedo", "wall_diffuse"), ("t_normal", "wall_normal"), ("t_smoothness", "wall_gloss")];
    let shader =
        Cas2Shader { textures: textures.map(|(k, f)| (k.to_owned(), format!("C:\\art\\{f}.tga"))).to_vec(), ..Cas2Shader::default() };
    out.materials.push(Cas2Material {
        name: "wall".to_owned(),
        second_name: String::new(),
        attributes: Default::default(),
        surface: Cas2Surface::Shader(shader),
    });
    out.meshes = vec![walls, hit];
    out.lines = vec![around, firing, docking];
    out
}

fn make(folder: &str, scene: &Cas2File, in_game: bool) -> (Made, Vec<Problem>) {
    let mut problems = vec![];
    let made = building::make("wce_hut", Some(folder), scene, &BuildingSettings::default(), in_game, &mut problems);
    (made, problems)
}

fn names(made: &Made) -> Vec<&str> {
    made.files.iter().map(|f| f.0.as_str()).collect()
}

#[test]
fn a_building_gets_its_model_its_logic_and_its_rows() {
    let (made, problems) = make("imported", &scene(), false);
    assert!(problems.is_empty(), "{problems:?}");
    let own = [
        "rigidmodels/buildings/wce_hut/wce_hut_piece01_destruct01.rigid_model_v2",
        "rigidmodels/buildings/wce_hut/wce_hut_tech.cs2.parsed",
        "db/battlefield_buildings_tables/wce_building_wce_hut",
        "db/models_building_tables/wce_building_wce_hut",
    ];
    assert_eq!(names(&made), own);
    assert!(
        made.textures
            .iter()
            .any(|t| t.game == "rigidmodels/buildings/textures/wall_diffuse.dds" && t.paths == ["C:\\art\\wall_diffuse.tga"]),
        "{:?}",
        made.textures
    );

    let logic = Logic::parse(&made.files[1].1).expect("the logic file reads back");
    let level = &logic.pieces[0].levels[0];
    assert_eq!((level.collision.vertices.len(), level.collision.faces.len()), (8, 12), "the corners are joined");
    assert_eq!(level.ef_lines[0].name, "another", "the logic file has the property's name");
    assert_eq!(level.ef_lines[0].direction, [0.0, 0.0, 0.5], "and its direction as it is");

    // The lines are after the logic file's path and a number.
    let row = &made.files[3].1;
    let path = b"_tech.cs2.parsed";
    let at = row.windows(path.len()).position(|w| w == path).expect("the logic file's path") + path.len() + 4;
    let lines = read_ef_lines(&row[at..]).expect("firing lines");
    assert_eq!((lines[0].name.as_str(), lines[0].direction), ("EFline_piece01_destruct01_line01", [0.0, 0.0, 1.0]));
    let docking = read_docking_lines(&row[at + wce_formats::building_lines::write_ef_lines(&lines).len()..]).expect("docking lines");
    assert_eq!((docking[0].start, docking[0].direction), ([-1.0, 2.0], [0.0, 1.0]));
}

#[test]
fn where_a_building_is_kept_and_what_the_game_has_count() {
    let (made, problems) = make("global/walls", &scene(), true);
    assert!(made.textures.iter().all(|t| t.game.starts_with("rigidmodels/buildings/textures/global/")), "{:?}", made.textures);
    assert!(!names(&made).iter().any(|n| n.starts_with("db/battlefield_buildings_tables/")), "the game's own row is kept");
    assert!(problems.iter().any(|p| p.level == Level::Note), "and that is said: {problems:?}");
}

#[test]
fn what_the_game_could_not_use_is_said() {
    let text = |scene: &Cas2File, level: Level| {
        let problems = make("imported", scene, false).1;
        problems.iter().filter(|p| p.level == level).map(ToString::to_string).collect::<Vec<_>>().join("\n")
    };
    let mut s = scene();
    s.meshes[0].object.name = "house".to_owned();
    s.nodes[1].name = "house".to_owned();
    assert!(text(&s, Level::Warning).contains("house"), "a name that says nothing");

    let mut s = scene();
    if let Cas2Surface::Shader(shader) = &mut s.materials[0].surface {
        shader.textures.clear();
    }

    assert!(text(&s, Level::Error).contains("no diffuse texture"));

    let mut s = scene();
    s.meshes[1].faces.iter_mut().for_each(|f| f.reverse());
    assert!(text(&s, Level::Warning).contains("inside out"));

    let mut s = scene();
    s.lines[0].object.name = "piece01_destruct01_outline01".to_owned();
    s.nodes[3].name = s.lines[0].object.name.clone();
    assert!(text(&s, Level::Warning).contains("piece01_destruct01_outline01"), "an outline that is not `hard`");

    let mut s = scene();
    s.lines[0].lines[0] = Cas2Line { points: vec![[0.0; 3], [0.5, 0.0, 0.0], [0.5, 0.0, 0.0], [1.0, 0.0, 0.0]], ..Cas2Line::default() };
    assert!(text(&s, Level::Warning).contains("too few"));

    s.meshes.clear();
    s.lines.clear();
    assert!(text(&s, Level::Error).contains("nothing in it is a building's"));
}
