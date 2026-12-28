//! A Three Kingdoms tile's object files (`bmd_data.bin`, `bmd_nogo_data.bin`, `catchment__bmd.bin`: BMD version 35) carried by its
//! decompiled project and written back by the compile. Attila's stage A outputs (building lists, markers) are not 3K's and are left out of
//! such a project's export.

use std::collections::BTreeMap;

use wce_tile_model::{Blob, OpaqueFile, Tile};

use crate::attila::carry::{self, Fnv};

pub use wce_tile::project_files::TK_OBJECTS_DIR as CARRIED_DIR;

const OBJECTS: &str = "objects";

/// Whether a file of an exported 3K tile is one of its object files (not the vegetation's procedural BMDs, stage C's).
pub fn is_object_file(name: &str) -> bool {
    let n = name.to_lowercase();
    !n.contains('/') && n.ends_with(".bin") && n.contains("bmd") && !n.contains("procedural")
}

/// The fingerprint of the scene's objects: its scene graph as TEd's XML (the camera left out: the editor moves it freely).
fn fingerprint(raw: &Tile) -> u64 {
    let mut h = Fnv::new();
    if let Some(scene) = raw.scene.as_ref().and_then(|p| p.child("scene")) {
        h.bytes(&crate::xml::write(scene, &crate::xml::DocStyle::ted(), &crate::attila::schema::TedSchema));
    }

    h.0
}

/// A file put into the project's carried folder.
pub(crate) fn put(out: &mut Tile, name: &str, data: Vec<u8>) {
    out.files.push(OpaqueFile { path: format!("{CARRIED_DIR}/{name}"), data: Blob::Bytes(data.into()) });
}

/// Carries the object files of an exported tile (`files`: all of its files, by name) with the fingerprint of the scene decompiled from
/// them, by which the compile knows the tile for Three Kingdoms' when it has none. False: it has none.
pub fn carry<'a>(out: &mut Tile, files: impl IntoIterator<Item = (&'a String, &'a Blob)>) -> bool {
    let before = out.files.len();
    let objects = files.into_iter().filter(|(n, _)| is_object_file(n));
    out.files.extend(objects.map(|(name, data)| OpaqueFile { path: format!("{CARRIED_DIR}/{name}"), data: data.clone() }));
    let any = out.files.len() > before;
    let prints = carry::text(&BTreeMap::from([(OBJECTS, fingerprint(out))]));
    put(out, carry::FINGERPRINTS, prints.into_bytes());
    any
}

/// Whether the project is a decompiled 3K tile ([`carry`]).
pub fn carries(raw: &Tile) -> bool {
    raw.files.iter().any(|f| f.path.starts_with(&format!("{CARRIED_DIR}/")))
}

/// The carried object files as they were in the game's packs, and whether the scene was edited since they were decompiled.
///
/// # Errors
///
/// A carried file can't be read.
pub fn files(raw: &Tile) -> Result<(Vec<(String, Vec<u8>)>, bool), String> {
    let (carried, stored) = carry::carried(raw, CARRIED_DIR);
    let mut out = vec![];
    for (name, blob) in carried.into_iter().filter(|(n, _)| is_object_file(n)) {
        out.push((name.to_owned(), blob.bytes().map_err(|e| format!("{CARRIED_DIR}/{name}: {e}"))?.to_vec()));
    }

    Ok((out, stored.get(OBJECTS) != Some(&fingerprint(raw))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wce_tile_model::Node;

    #[test]
    fn the_object_files_go_out_as_they_came_and_an_edited_scene_is_known() {
        let exported = ["bmd_data.bin", "BMD_nogo_data.bin", "arid_procedural_bmd_data.bin", "normal.dds"]
            .map(|n| (n.to_owned(), Blob::Bytes(n.as_bytes().to_vec().into())));
        let mut project = Node::new("project");
        project.children.push(Node::new("scene"));
        let mut raw = Tile { scene: Some(project), ..Default::default() };
        assert!(!carries(&raw));
        assert!(carry(&mut raw, exported.iter().map(|(n, b)| (n, b))) && carries(&raw));
        let want = ["bmd_data.bin", "BMD_nogo_data.bin"].map(|n| (n.to_owned(), n.as_bytes().to_vec())).to_vec();
        assert_eq!(files(&raw), Ok((want.clone(), false)));

        raw.scene.as_mut().unwrap().children[0].children.push(Node::new("BUILDING_INSTANCE"));
        assert_eq!(files(&raw), Ok((want, true)));
        let mut none = Tile::default();
        assert!(!carry(&mut none, exported[2..].iter().map(|(n, b)| (n, b))) && carries(&none), "no object file");
        assert_eq!(files(&none), Ok((vec![], false)));
    }
}
