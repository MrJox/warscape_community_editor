//! A Three Kingdoms tile's object files (`bmd_data.bin`, `bmd_nogo_data.bin`, `catchment__bmd.bin`: BMD version 35) carried by its
//! decompiled project and written back by the compile, and with them the files no stage reads (`debug_protection_map.png`). Attila's stage A
//! outputs (building lists, markers) are not 3K's and are left out of such a project's export.

use std::collections::BTreeMap;

use wce_tile_model::{Blob, OpaqueFile, Tile};

use crate::attila::carry::{self, Fnv};
use crate::attila::{stage_b, stage_c};

pub use wce_tile::project_files::TK_OBJECTS_DIR as CARRIED_DIR;

const OBJECTS: &str = "objects";

/// Where in the carried folder the files are that no stage reads.
const OTHERS: &str = "others/";

/// Whether a file of an exported 3K tile is one of its object files (not the vegetation's procedural BMDs, stage C's).
pub fn is_object_file(name: &str) -> bool {
    let n = name.to_lowercase();
    !n.contains('/') && n.ends_with(".bin") && n.contains("bmd") && !n.contains("procedural")
}

/// Whether a file of an exported 3K tile is none of the objects', the terrain's or the vegetation's.
fn is_other(name: &str) -> bool {
    !is_object_file(name) && stage_b::group_of(name).is_none() && stage_c::kind_of(name).is_none()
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

/// Carries the object files and [`OTHERS`] of an exported tile (`files`: all of its files, by name) with the fingerprint of the scene
/// decompiled from them, by which the compile knows the tile for Three Kingdoms' when it has none. Returns how many of each.
pub fn carry(out: &mut Tile, files: &BTreeMap<String, Blob>) -> (usize, usize) {
    let mut count = (0, 0);
    for (name, data) in files {
        let place = if is_object_file(name) {
            count.0 += 1;
            ""
        } else if is_other(name) {
            count.1 += 1;
            OTHERS
        } else {
            continue;
        };
        out.files.push(OpaqueFile { path: format!("{CARRIED_DIR}/{place}{name}"), data: data.clone() });
    }

    let prints = carry::text(&BTreeMap::from([(OBJECTS, fingerprint(out))]));
    put(out, carry::FINGERPRINTS, prints.into_bytes());
    count
}

/// Whether the project is a decompiled 3K tile ([`carry`]).
pub fn carries(raw: &Tile) -> bool {
    raw.files.iter().any(|f| f.path.starts_with(&format!("{CARRIED_DIR}/")))
}

/// The carried files ([`carry`]) as they were in the game's packs, and whether the scene was edited since they were decompiled.
///
/// # Errors
///
/// A carried file can't be read.
pub fn files(raw: &Tile) -> Result<(Vec<(String, Vec<u8>)>, bool), String> {
    let (carried, stored) = carry::carried(raw, CARRIED_DIR);
    let mut out = vec![];
    for (path, blob) in carried {
        if let Some(name) = path.strip_prefix(OTHERS).or(Some(path).filter(|p| is_object_file(p))) {
            out.push((name.to_owned(), blob.bytes().map_err(|e| format!("{CARRIED_DIR}/{path}: {e}"))?.to_vec()));
        }
    }

    Ok((out, stored.get(OBJECTS) != Some(&fingerprint(raw))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wce_tile_model::Node;

    #[test]
    fn the_files_go_out_as_they_came_and_an_edited_scene_is_known() {
        let exported = |names: &[&str]| names.iter().map(|n| ((*n).to_owned(), Blob::Bytes(n.as_bytes().to_vec().into()))).collect();
        let stages = ["arid_procedural_bmd_data.bin", "normal.dds"];
        let mut project = Node::new("project");
        project.children.push(Node::new("scene"));
        let mut raw = Tile { scene: Some(project), ..Default::default() };
        assert!(!carries(&raw));
        let ours = ["BMD_nogo_data.bin", "bmd_data.bin", "debug_map.png"];
        assert_eq!(carry(&mut raw, &exported(&[&ours[..], &stages[..]].concat())), (2, 1));
        assert!(carries(&raw));
        let want = ours.map(|n| (n.to_owned(), n.as_bytes().to_vec())).to_vec();
        assert_eq!(files(&raw), Ok((want.clone(), false)));

        raw.scene.as_mut().unwrap().children[0].children.push(Node::new("BUILDING_INSTANCE"));
        assert_eq!(files(&raw), Ok((want, true)));
        let mut none = Tile::default();
        assert!(carry(&mut none, &exported(&stages)) == (0, 0) && carries(&none), "none of its own");
        assert_eq!(files(&none), Ok((vec![], false)));
    }
}
