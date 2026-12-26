//! What a `.cs2` is, by its contents and the folder it is in, and what is wrong with it whatever it is.
//!
//! The contents decide where they can: a building has pieces with destruction states, a unit's part has bones, a clip and a skeleton have
//! no mesh. A mesh without any of these is a prop, a campaign model or a plain building: only its folder tells, or somebody has to.

use std::path::Path;

use wce_formats::cas2::{Cas2File, Cas2Mesh};

use crate::names;
use crate::problem::Problem;
use crate::rules::Rules;
use crate::settings::Kind;

/// The kind the contents show, without the folder's help.
pub fn kind_of_contents(scene: &Cas2File) -> Option<Kind> {
    let named = |part: &str| scene.nodes.iter().any(|n| n.name.to_ascii_lowercase().contains(part));
    if !scene.skinned.is_empty() {
        Some(Kind::UnitPart)
    } else if !scene.meshes.is_empty() {
        (named("piece") && named("destruct")).then_some(Kind::Building)
    } else {
        let keys = |n: usize| n > 1;
        let moves = |n: &wce_formats::cas2::Cas2Node| {
            n.position.as_ref().is_some_and(|t| keys(t.keys.len())) || n.rotation.as_ref().is_some_and(|t| keys(t.keys.len()))
        };
        scene.nodes.iter().any(moves).then_some(Kind::Clip)
    }
}

/// The kind of a scene in a file. None: nothing tells.
pub fn kind(scene: &Cas2File, path: &Path) -> Option<Kind> {
    let folders = format!("/{}/", names::parts(path.parent().unwrap_or(path)).join("/").to_ascii_lowercase());
    let within = |f: &str| folders.contains(f);
    let contents = kind_of_contents(scene);
    let mesh = !scene.meshes.is_empty() || !scene.skinned.is_empty();
    if !mesh {
        // A skeleton may move, and a clip may be a single pose.
        let stem = names::split(&path.file_name().unwrap_or_default().to_string_lossy()).0.to_owned();
        let table = path.with_file_name(format!("{stem}.bone_table")).is_file();
        return if within("/animations/skeletons/") || table {
            Some(Kind::Skeleton)
        } else if within("/animations/") {
            Some(Kind::Clip)
        } else {
            contents
        };
    }

    // These look like buildings or parts by their contents.
    for (folder, kind) in [
        ("/terrain/tiles/", Kind::TileMesh),
        ("/battleterrain/vegetation/", Kind::Vegetation),
        ("/battle/naval/", Kind::Ship),
        ("/art/campaign/", Kind::CampaignModel),
    ] {
        if within(folder) {
            return Some(kind);
        }
    }

    if Rules::covering(path).section("SiegeVehicle").is_some() {
        return Some(Kind::SiegeVehicle);
    }

    contents.or_else(|| {
        if within("/variantmeshes/") {
            Some(Kind::Prop)
        } else {
            (within("/architecture/") || within("/buildings/")).then_some(Kind::Building)
        }
    })
}

/// What is wrong with a scene whatever its kind. (Too many vertices is for the models made from it: the file has three for each triangle,
/// over 65,535 in good files of CA's own.)
pub fn check(scene: &Cas2File) -> Vec<Problem> {
    let mut out = vec![];
    if !scene.other.is_empty() {
        out.push(Problem::error(format!(
            "{} object(s) of a type the importer doesn't know (lights, helpers or instances of a mesh). In 3ds Max, collapse instances to \
             meshes and delete the others, then export again.",
            scene.other.len()
        )));
    }

    let all = scene.meshes.iter().chain(scene.skinned.iter().map(|s| &s.mesh));
    for mesh in all {
        let name = &mesh.object.name;
        let numbers = |v: &[[f32; 3]]| v.iter().flatten().all(|x| x.is_finite());
        if !numbers(&mesh.positions) || !numbers(&mesh.normals) {
            out.push(Problem::error(format!("`{name}` has vertices without a place (not a number). Export it again.")));
        }

        if drawn(mesh) && mesh.uvs.first().is_none_or(Vec::is_empty) {
            out.push(Problem::error(format!("`{name}` has a material but no texture coordinates (UVs). Unwrap it, then export again.")));
        }

        if let Some((_, bad)) = mesh.groups.iter().find(|g| usize::try_from(g.1).is_ok_and(|m| m >= scene.materials.len())) {
            out.push(Problem::error(format!("`{name}` uses material {bad}, which the file doesn't have. Export it again.")));
        }
    }

    out
}

/// If the game draws the mesh: collision, platforms and the like have no material.
fn drawn(mesh: &Cas2Mesh) -> bool {
    !mesh.faces.is_empty() && mesh.groups.iter().any(|g| g.1 >= 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wce_formats::cas2::{Cas2Node, Cas2Skinned, Track};

    fn node(name: &str, keys: usize) -> Cas2Node {
        let position = Track { keys: vec![0.0; keys], values: vec![[0.0; 3]; keys], ..Track::default() };
        Cas2Node { name: name.to_owned(), position: Some(position), ..Cas2Node::default() }
    }

    #[test]
    fn contents_decide_where_they_can() {
        let mut s = Cas2File { nodes: vec![node("root", 1)], ..Cas2File::default() };
        assert_eq!(kind_of_contents(&s), None, "a pose: a skeleton or a clip");
        assert_eq!(kind(&s, Path::new("x/Animations/a.cs2")), Some(Kind::Clip));
        assert_eq!(kind(&s, Path::new("x/animations/skeletons/a.cs2")), Some(Kind::Skeleton));
        s.nodes.push(node("arm", 5));
        assert_eq!(kind_of_contents(&s), Some(Kind::Clip));
        s.meshes.push(Cas2Mesh::default());
        assert_eq!(kind(&s, Path::new("work/a.cs2")), None);
        assert_eq!(kind(&s, Path::new("raw_data/VariantMeshes/x/a.cs2")), Some(Kind::Prop));
        s.nodes.push(node("Piece01_Destruct01", 1));
        assert_eq!(kind(&s, Path::new("work/a.cs2")), Some(Kind::Building));
        assert_eq!(kind(&s, Path::new("terrain/tiles/battle/x/custom_mesh.cs2")), Some(Kind::TileMesh));
        s.skinned.push(Cas2Skinned::default());
        assert_eq!(kind(&s, Path::new("work/a.cs2")), Some(Kind::UnitPart));
    }

    #[test]
    fn meshes_that_cant_be_drawn_are_errors() {
        let mut mesh = Cas2Mesh { positions: vec![[0.0; 3]; 3], faces: vec![[0, 1, 2]], groups: vec![(1, 0)], ..Cas2Mesh::default() };
        let texts = |m: &Cas2Mesh| check(&Cas2File { meshes: vec![m.clone()], ..Cas2File::default() });
        assert_eq!(texts(&mesh).len(), 2, "no UVs, no material");
        mesh.groups = vec![(1, -1)];
        assert!(texts(&mesh).is_empty(), "a collision mesh needs neither");
        mesh.positions[1] = [0.0, f32::NAN, 0.0];
        assert_eq!(texts(&mesh).len(), 1);
    }
}
