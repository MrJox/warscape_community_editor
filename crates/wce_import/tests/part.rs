//! Unit parts and weapons made from scenes built here. The kit's are compared with BOB's by the example `part_check`.

use std::io::Cursor;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::rigidmodel::RigidModel;
use wce_formats::cas2::{Cas2File, Cas2Material, Cas2Mesh, Cas2Node, Cas2Object, Cas2Shader, Cas2Skin, Cas2Skinned, Cas2Surface, Track};
use wce_import::bone_table::Bone;
use wce_import::part::{self, Made, PartSettings};
use wce_import::skeleton::Skeleton;
use wce_import::{Level, Problem};

const FOLDER: &str = "variantmeshes/_variantmodels/man/helmets/tex";

/// The skeleton's bones: each 1 m above the last.
fn skeleton(bones: &[&str]) -> Skeleton {
    let place = |i: usize| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, i as f64 + 1.0, 0.0, 1.0]];
    let bones: Vec<String> = bones.iter().map(|&b| b.to_owned()).collect();
    Skeleton {
        name: "man".to_owned(),
        places: (0..bones.len()).map(place).collect(),
        names: bones.clone(),
        parents: (-1..bones.len() as i32 - 1).collect(),
        pose: vec![([0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]); bones.len()],
        kinds: vec![Bone::Core; bones.len()],
        table_version: 0,
        bones,
        most: 2,
    }
}

/// A square of 2 m that looks at +z, its middle at `x`.
fn square(object: Cas2Object, x: f32) -> Cas2Mesh {
    let mut mesh = Cas2Mesh { object, uv_channels: vec![1], groups: vec![(2, 0)], ..Cas2Mesh::default() };
    for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
        mesh.positions.push([x + u * 2.0 - 1.0, v * 2.0, 0.25]);
        mesh.normals.push([0.0, 0.0, 1.0]);
        mesh.colours.push([1.0; 4]);
        mesh.uvs.push(vec![[u, v, 0.0]]);
    }

    mesh.faces = vec![[0, 1, 2], [0, 2, 3]];
    mesh
}

struct Scene(Cas2File);

impl Scene {
    /// Nodes: the root, then `hips` and, below them, `head`.
    fn new() -> Self {
        let node = |name: &str, parent, height: f32| Cas2Node {
            name: name.to_owned(),
            parent,
            position: (height > 0.0).then(|| Track { keys: vec![0.0], values: vec![[0.0, height, 0.0]], ..Track::default() }),
            ..Cas2Node::default()
        };
        let textures = [("t_albedo", "helm_diffuse"), ("t_normal", "helm_normal"), ("t_smoothness", "helm_gloss")];
        let shader =
            Cas2Shader { textures: textures.map(|(k, f)| (k.to_owned(), format!("C:\\art\\{f}.tga"))).to_vec(), ..Cas2Shader::default() };
        let material = Cas2Material {
            name: "helm".to_owned(),
            second_name: String::new(),
            attributes: Default::default(),
            surface: Cas2Surface::Shader(shader),
        };
        let nodes = vec![node("root", -1, 0.0), node("hips", 0, 1.0), node("Head", 1, 1.0)];
        Self(Cas2File { nodes, materials: vec![material], ..Cas2File::default() })
    }

    fn object(&mut self, name: &str, parent: i32) -> Cas2Object {
        self.0.nodes.push(Cas2Node { name: name.to_owned(), parent, ..Cas2Node::default() });
        Cas2Object { name: name.to_owned(), id: self.0.nodes.len() as u32 - 1, ..Cas2Object::default() }
    }

    fn rigid(&mut self, name: &str) {
        let mesh = square(self.object(name, 0), 3.0);
        self.0.meshes.push(mesh);
    }

    fn skinned(&mut self, name: &str, bones: &[(u32, f32)]) {
        let mesh = square(self.object(name, 0), 3.0);
        let skin = |p: &[f32; 3]| Cas2Skin { bones: bones.to_vec(), position: *p, normal: [0.0, 0.0, 1.0] };
        self.0.skinned.push(Cas2Skinned { skin: mesh.positions.iter().map(skin).collect(), mesh });
    }

    /// A helper: a place for others, without a material.
    fn point(&mut self, name: &str, parent: i32) {
        let mut mesh = square(self.object(name, parent), 0.0);
        mesh.groups = vec![(2, -1)];
        self.0.meshes.push(mesh);
    }

    fn make(&self, skeleton: Option<&Skeleton>) -> (Made, Vec<Problem>) {
        let mut problems = vec![];
        let made = part::make(&self.0, FOLDER, &PartSettings::default(), skeleton, &mut problems);
        (made, problems)
    }

    fn errors(&self, skeleton: Option<&Skeleton>) -> String {
        let problems = self.make(skeleton).1;
        problems.iter().filter(|p| p.level == Level::Error).map(ToString::to_string).collect::<Vec<_>>().join("\n")
    }
}

fn read(made: &Made) -> RigidModel {
    RigidModel::decode(&mut Cursor::new(made.file.as_deref().expect("a model")), &None).expect("it reads back")
}

#[test]
fn a_skinned_part_moves_with_the_skeletons_bones() {
    let mut s = Scene::new();
    s.skinned("helm_lod1", &[(1, 0.25), (2, 0.75)]);
    s.skinned("helm_lod2", &[(2, 1.0)]);
    s.point("AP_crest", 2);
    let mut man = skeleton(&["head", "bn_weapon_01", "hips"]);
    (man.places[0][3][1], man.places[2][3][1]) = (2.0, 1.0);
    let (made, problems) = s.make(Some(&man));
    assert!(problems.iter().all(|p| p.level < Level::Warning), "{problems:?}");
    let model = read(&made);
    assert_eq!(model.skeleton_id(), "man");
    assert_eq!(model.lods().iter().map(|l| *l.visibility_distance()).collect::<Vec<_>>(), [100.0, 200.0]);
    let block = &model.lods()[0].mesh_blocks()[0];
    assert_eq!(block.material().name(), "helm", "without the level's number");
    let v = &block.mesh().vertices()[0];
    let bones: Vec<u8> = v.bone_indices().iter().copied().take(2).collect();
    assert_eq!(bones, [0, 2], "the skeleton's numbers, the strongest first");
    assert!((v.weights()[0] - 0.75).abs() < 0.01, "{:?}", v.weights());
    assert!(block.mesh().vertices().iter().all(|v| v.position().x < 0.0 && v.position().z < 0.0), "turned as the skeletons are");
    let points: Vec<(String, i32)> = block.material().attachment_points().iter().map(|p| (p.name().clone(), *p.bone_id() as i32)).collect();
    assert_eq!(points, [("crest".to_owned(), 0), ("weapon_01".to_owned(), 1)]);
    let named = |t: &str| made.textures.iter().any(|x| x.game == format!("{FOLDER}/{t}"));
    assert!(named("helm_diffuse.dds") && named("helm_normal.dds"), "{:?}", made.textures);
}

#[test]
fn a_weapon_keeps_its_place_and_its_names() {
    let mut s = Scene::new();
    s.rigid("sword_lod1");
    s.point("AP_tip", 0);
    let (made, problems) = s.make(None);
    assert!(problems.iter().all(|p| p.level < Level::Warning), "{problems:?}");
    let model = read(&made);
    assert_eq!(model.skeleton_id(), "");
    let block = &model.lods()[0].mesh_blocks()[0];
    assert_eq!(block.material().name(), "sword_lod1");
    assert_eq!(block.material().v_pivot().x, 3.0, "not turned, about the middle of its box");
    assert_eq!(block.material().attachment_points().len(), 1);
}

#[test]
fn what_would_look_wrong_in_the_game_is_refused() {
    let man = skeleton(&["hips", "head"]);
    let one = |name: &str, bones: &[(u32, f32)]| {
        let mut s = Scene::new();
        s.skinned(name, bones);
        s
    };
    assert_eq!(one("helm_lod1", &[(2, 1.0)]).errors(Some(&man)), "");
    let horse = skeleton(&["hips", "tail"]);
    assert!(one("helm_lod1", &[(2, 1.0)]).errors(Some(&horse)).contains("`Head`"), "a bone the skeleton lacks");
    assert!(one("helm_lod1", &[]).errors(Some(&man)).contains("move with no bone"), "a vertex without a weight");
    assert!(one("helm_lod1", &[(2, 1.0)]).errors(None).contains("a unit part, not a prop"));

    let mut mixed = one("helm_lod1", &[(2, 1.0)]);
    mixed.skinned("strap", &[(2, 1.0)]);
    assert!(mixed.errors(Some(&man)).contains("`strap`"), "a mesh of no level among others");
    let mut rigid = Scene::new();
    rigid.rigid("sword_lod1");
    assert!(rigid.errors(Some(&man)).contains("a weapon or a prop"));
    let mut forgot = one("helm_lod1", &[(2, 1.0)]);
    forgot.rigid("crest_lod1");
    assert!(forgot.errors(Some(&man)).contains("`crest_lod1`"), "a mesh nobody skinned");
    assert!(Scene::new().errors(None).contains("nothing to draw"));
}

#[test]
fn a_bent_pose_and_a_single_level_are_said() {
    let mut s = Scene::new();
    s.skinned("helm", &[(2, 1.0)]);
    let mut man = skeleton(&["hips", "head"]);
    man.places[1][3][1] = 2.5;
    let (made, problems) = s.make(Some(&man));
    let said = problems.iter().filter(|p| p.level == Level::Warning).map(ToString::to_string).collect::<Vec<_>>().join("\n");
    assert!(said.contains("50 cm") && said.contains("one level of detail"), "{said}");
    assert_eq!(*read(&made).lods()[0].visibility_distance(), 500.0, "drawn as far as four levels would be");
}

#[test]
fn a_kits_folder_tells_the_games() {
    let to = |inner: &str| part::kit_target(inner);
    assert_eq!(to("VariantMeshes/VariantModels/man/helmets").as_deref(), Some("variantmeshes/_variantmodels/man/helmets"));
    assert_eq!(to("VariantMeshes/_VariantModels/man/shield").as_deref(), Some("variantmeshes/_variantmodels/man/shield"));
    assert_eq!(to("art/units"), None);
}
