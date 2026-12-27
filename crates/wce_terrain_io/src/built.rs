//! A battle map in its built form, the only form a game without kit maps has (Rome 2: `terrain/battles/<map>` in its packs; docs/plans/
//! terrain_editor.md, Phase 9): the files a map's folder holds there, into the model and back.
//!
//! - `lf_height_map.dds` (L16, a 128-byte header): the land LF, editable ([`MapModel::lf`], `LfRole::Land`);
//! - `terrain.tile_list`: the placements, editable ([`MapModel::tile_list`]; written back byte for byte unedited, every version); a map
//!   with a version 6 tile map instead (the seven `main_*`) has its placements as a tile list too (`TileMap::placements`), the tile
//!   map made again from them after an edit (`TileMap::with_placements`, with the tile database: all seven byte for byte unedited,
//!   `tile_map_rebuild_check`; `tile_map.png` is not made again);
//! - `locations.blm` (version 7) with `deployment/`: the battle locations and their deployments as a scene ([`MapModel::project`],
//!   [`scene`]; the files carried too: written again only after an edit, the files no location names kept as they were);
//! - a campaign map's `prop_marker.markers`, `particle_emitter_marker.markers` and `environment_collection.xml` as a scene too
//!   ([`markers`]);
//! - every other file carried as it is (the tile list or tile map, `locations.blm`, the deployment files, the sea LF, the normals...).
//!
//! Written back: the files as they were, but for an edited LF its DDS (the header kept, the samples the model's) and its CHMF
//! (`lf_height_map.data`): the samples encoded as `heights::lf_height_data_rome2` does, the shipped file's version kept and each
//! region's tag maximum the shipped one or the region's new maximum, the higher (Rome 2's tags hold the tiles' relief, which the LF
//! alone does not give: with them kept, 110 of its 111 maps' CHMFs come out byte for byte from their DDS, `built_lf_check`). A shipped
//! CHMF of another region layout is kept as it was (`settlement_preset`). ASSUMPTION: a lowered region keeps its old tag maximum.
//!
//! Attila's lists (version 11) are painted by the cell: [`add_cells`] makes the cells' tile sets and climates from the placements,
//! [`keep_placements`] takes the repaired ones; an edited LF moves the ranges the list keeps of it.
//!
//! A campaign map's edited LF has other coarse files (a sample a cell, a quarter-size DDS): `attila::campaign_heights`.

mod markers;
pub mod scene;

use std::collections::BTreeMap;
use std::sync::Arc;

use wce_formats::chmf::ChmfFile;
use wce_terrain::cells::CellLayer;
use wce_terrain::paged::PagedU16;
use wce_terrain::{Item, LayerRole, LfRole, MapKind, MapModel};
use wce_tile_model::Blob;

use crate::{MapFiles, Result, file_error};

const LF: &str = "lf_height_map.dds";
const CHMF: &str = "lf_height_map.data";
const LIST: &str = "terrain.tile_list";

/// The placements of a version 6 tile map (no file: the tile map is theirs).
pub const TILE_MAP_VIEW: &str = "tile_map.tiles (placements)";

pub use markers::{CAMPAIGN_SCENE, turn_and_scale};

/// The scene's name (no file: the locations and deployments are its files).
pub const SCENE: &str = "locations.blm (scene)";

/// The samples of an L16 DDS (a 128-byte header, then the rows): its size and field.
fn l16(bytes: &[u8]) -> Option<PagedU16> {
    let (w, h, rows) = wce_formats::dds_decode::l16_rows(bytes)?;
    Some(PagedU16::from_le_rows(w, h, rows))
}

/// A built map's folder into the model.
///
/// # Errors
///
/// A file could not be read.
pub fn read(name: &str, files: &MapFiles) -> Result<MapModel> {
    let mut m = MapModel {
        name: name.to_owned(),
        kind: MapKind::Battle,
        built: true,
        disk_source: files.disk_source.clone(),
        ..Default::default()
    };
    for (path, blob) in &files.folder {
        if path.eq_ignore_ascii_case(LF)
            && let Some(f) = l16(&blob.bytes()?)
        {
            m.lf.push((LfRole::Land, Item::new(path.clone(), f, blob.clone())));
        } else if path.eq_ignore_ascii_case(LIST)
            && let Ok(t) = wce_tile::battle_map::tile_list::TileList::parse(&blob.bytes()?)
        {
            m.tile_list = Some(Item::new_native_tile_list(path.clone(), t, blob.clone()));
        } else {
            m.carried.insert(path.clone(), blob.clone());
        }
    }

    // A version 6 tile map's placements (the seven `main_*` maps).
    if m.tile_list.is_none()
        && let Some(map) = tile_map(&m).filter(|t| t.version < 8)
    {
        m.tile_list = Some(Item::new(TILE_MAP_VIEW, map.placements(), Blob::Bytes(Arc::from(&[][..]))));
    }

    // The battle locations as a scene (the seven `main_*` maps).
    if let Some((p, source)) = scene::load(&m)? {
        m.project = Some(Item::new(SCENE, p, Blob::Bytes(Arc::from(&[][..]))));
        m.built_scene = Some(source);
    }

    crate::campaign_props::load(&mut m)?;
    if m.project.is_none()
        && let Some((p, files)) = markers::load(&m)?
    {
        m.project = Some(Item::new(markers::CAMPAIGN_SCENE, p, Blob::Bytes(Arc::from(&[][..]))));
        m.campaign_markers = Some(files);
        // The scene's now.
        m.native_props = None;
    }
    Ok(m)
}

/// The cell images made from a version 11 list, no files (the list is theirs).
const TILE_SETS_VIEW: &str = "terrain.tile_list (tile sets)";
const CLIMATES_VIEW: &str = "terrain.tile_list (climates)";

/// Whether a map's tiles are painted as a kit map's though it ships built: Attila's lists, which name each placement's layer (Rome 2's
/// placements are edited one by one).
pub fn painted(m: &MapModel) -> bool {
    m.built && m.tile_list.as_ref().is_some_and(|t| t.get().version == 11 && t.get().climates.is_empty())
}

/// The tile sets and climates of a [`painted`] map's cells as layers of its model, from its list (`battle_map::placed_cells`; `db`: the
/// packs' database, `with_own_colours`). The placements no cell could be made of.
///
/// # Errors
///
/// The list's size makes no image.
pub fn add_cells(m: &mut MapModel, db: &wce_tile::battle_map::tile_db::TileDatabase) -> std::result::Result<usize, String> {
    let Some(list) = m.tile_list.as_ref().filter(|_| painted(m)) else { return Ok(0) };
    let cells = wce_tile::battle_map::placed_cells::cells_of(db, list.get());
    for (role, view, rgb) in [(LayerRole::TileMap, TILE_SETS_VIEW, &cells.tiles), (LayerRole::Climate, CLIMATES_VIEW, &cells.climates)] {
        let layer = CellLayer::from_pixels(cells.width, cells.height, 3, rgb.as_flattened())?;
        m.layers.push((role, Item::new(view, layer, Blob::Bytes(Arc::from(&[][..])))));
    }

    Ok(cells.unknown)
}

/// `list`, the placements shown, as the map's: written when they are not its file's (compared with the file as it is now: an undo after a
/// save has to be written too).
///
/// # Errors
///
/// The map's own list can't be read.
pub fn keep_placements(m: &mut MapModel, list: &wce_tile::battle_map::tile_list::TileList) -> Result<()> {
    if !painted(m) {
        return Ok(());
    }

    if let Some(t) = m.tile_list.as_mut()
        && t.origin.bytes()?[..] != list.write()[..]
    {
        t.edit().clone_from(list);
    }

    Ok(())
}

/// A [`painted`] map's list with the LF ranges of the LF as edited.
fn moved_ranges(m: &MapModel, db: &wce_tile::battle_map::tile_db::TileDatabase) -> Result<Option<Vec<u8>>> {
    use wce_tile::battle_map::placed_cells::{LfEdit, move_lf_ranges};
    let (Some(t), Some(lf)) = (m.tile_list.as_ref().filter(|_| painted(m)), m.lf(LfRole::Land).filter(|l| l.edited())) else {
        return Ok(None);
    };
    let Some(old) = l16(&lf.origin.bytes()?) else { return Ok(None) };
    let shipped = wce_tile::battle_map::tile_list::TileList::parse(&t.origin.bytes()?).map_err(|err| file_error(&t.path, err))?;
    let mut list = if t.edited() { t.get().clone() } else { shipped.clone() };
    let (old, new) = (old.to_vec(), lf.get().to_vec());
    if old.len() == new.len() {
        let edit = LfEdit { width: lf.get().width(), height: lf.get().height(), old: &old, new: &new };
        move_lf_ranges(db, &shipped, &mut list, &edit);
    }

    Ok(Some(list.write()))
}

/// The map's tile map, read.
fn tile_map(m: &MapModel) -> Option<wce_tile::battle_map::tile_map::TileMap> {
    let read = |n: &str| m.carried.iter().find(|(p, _)| p.eq_ignore_ascii_case(n)).and_then(|(_, b)| b.bytes().ok());
    wce_tile::battle_map::tile_map::TileMap::parse(&read("tile_map.index")?, &read("tile_map.tiles")?).ok()
}

/// The map's size in cells: its tile list's battle size, else its tile map's.
fn cells(m: &MapModel) -> Option<(u32, u32)> {
    if let Some(t) = &m.tile_list {
        return Some((t.get().battle_size[0], t.get().battle_size[1]));
    }

    let read = |n: &str| m.carried.iter().find(|(p, _)| p.eq_ignore_ascii_case(n)).and_then(|(_, b)| b.bytes().ok());
    let i = read("tile_map.index").filter(|i| i.len() >= 12)?;
    Some((u32::from_le_bytes(i[4..8].try_into().ok()?), u32::from_le_bytes(i[8..12].try_into().ok()?)))
}

/// The CHMF of an edited LF (see the module's notes); none to keep the shipped one.
pub fn chmf(field: &PagedU16, cells: (u32, u32), shipped: Option<&[u8]>) -> Option<Vec<u8>> {
    let samples = field.to_vec();
    let made = crate::attila::heights::lf_height_data_rome2(&samples, field.width(), field.height(), cells);
    let Some(shipped) = shipped else { return Some(made) };
    let (mut m, s) = (ChmfFile::parse(&made).ok()?, ChmfFile::parse(shipped).ok()?);
    if m.regions.len() != s.regions.len() || m.regions.iter().zip(&s.regions).any(|(a, b)| a.rect != b.rect) {
        return None;
    }

    for (r, q) in m.regions.iter_mut().zip(&s.regions) {
        r.tag[1] = r.tag[1].max(q.tag[1]);
    }

    m.max = m.max.max(s.max);
    m.version = s.version;
    Some(m.write())
}

/// The model's files: the carried ones as they were, an edited LF's DDS and CHMF made again, edited placements and locations written.
/// `db`: the tile database a version 6 tile map's edited placements need (none: the tile map is left as it was).
///
/// # Errors
///
/// An original file can't be read, or edited v9 placements fail the metadata-integrity guard.
pub fn write(m: &MapModel, db: Option<&wce_tile::battle_map::tile_db::TileDatabase>) -> Result<MapFiles> {
    write_for(m, db, false)
}

/// Project Save must not claim persistence of scene metadata absent from the native project files.
/// Publication and filesystem ownership remain the caller's responsibility.
pub fn write_project(m: &MapModel, db: Option<&wce_tile::battle_map::tile_db::TileDatabase>) -> Result<MapFiles> {
    write_for(m, db, true)
}

fn write_for(m: &MapModel, db: Option<&wce_tile::battle_map::tile_db::TileDatabase>, project: bool) -> Result<MapFiles> {
    let scene = scene::plan(m, project)?;
    let mut folder: BTreeMap<String, Blob> = m.carried.clone();
    crate::campaign_props::write(m, &mut folder)?;
    folder.extend(scene);
    markers::write(m, &mut folder)?;

    if let Some(t) = &m.tile_list {
        if t.path == TILE_MAP_VIEW {
            if t.edited()
                && let (Some(db), Some(map)) = (db, tile_map(m))
            {
                let (index, tiles) = map.with_placements(t.get(), db).write();
                for (name, bytes) in [("tile_map.index", index), ("tile_map.tiles", tiles)] {
                    let key = folder.keys().find(|k| k.eq_ignore_ascii_case(name)).cloned().unwrap_or_else(|| name.to_owned());
                    folder.insert(key, Blob::Bytes(Arc::from(bytes)));
                }
            }
        } else {
            let mut unchanged = None;
            if t.edited() && (t.original_version().is_none_or(|v| v == 9) || t.get().version == 9) {
                let bytes = t.origin.bytes()?;
                let original = wce_tile::battle_map::tile_list::TileList::parse(&bytes).map_err(|err| file_error(&t.path, err))?;
                if t.original_version().is_some_and(|v| v != original.version) {
                    return Err(file_error(&t.path, "original tile-list version differs from its loaded provenance"));
                }
                t.get().validate_placement_edit(&original).map_err(|err| file_error(&t.path, err))?;
                if t.get().same_bits(&original) {
                    unchanged = Some(Blob::Bytes(bytes));
                }
            }

            if let Some(db) = db
                && let Some(bytes) = moved_ranges(m, db)?
            {
                unchanged = Some(Blob::Bytes(Arc::from(bytes)));
            }

            let blob = unchanged.unwrap_or_else(|| if t.edited() { Blob::Bytes(Arc::from(t.get().write())) } else { t.origin.clone() });
            folder.insert(t.path.clone(), blob);
        }
    }
    for (_, item) in &m.lf {
        if !item.edited() {
            folder.insert(item.path.clone(), item.origin.clone());
            continue;
        }

        let f = item.get();
        let origin = item.origin.bytes()?;
        let mut dds = origin.get(..128).ok_or_else(|| file_error(&item.path, "not a DDS"))?.to_vec();
        dds.extend(f.to_le_rows());
        dds.extend_from_slice(origin.get(128 + f.width() as usize * f.height() as usize * 2..).unwrap_or_default());
        folder.insert(item.path.clone(), Blob::Bytes(Arc::from(dds)));

        if m.kind == MapKind::Campaign {
            campaign_coarse(m, f, &origin, &mut folder)?;
            continue;
        }

        // The LF normal chunks the edit reaches, from the shipped ones (docs/formats/map_files.md: Rome 2 has no `normal.dds`).
        if let Some(cells) = cells(m) {
            let n = f.width() as usize * f.height() as usize;
            let original: Vec<u16> = origin
                .get(128..128 + n * 2)
                .map(|b| b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect())
                .unwrap_or_default();
            let chunk_name = |i: i64| format!("normals/normal_{i}.dds");
            let count = m
                .carried
                .keys()
                .filter(|k| k.to_ascii_lowercase().starts_with("normals/normal_") && k.to_ascii_lowercase().ends_with(".dds"))
                .count();
            let shipped = |i: i64| {
                m.carried.iter().find(|(k, _)| k.eq_ignore_ascii_case(&chunk_name(i))).and_then(|(_, b)| b.bytes().ok()).map(|b| b.to_vec())
            };
            for (name, bytes) in crate::attila::normals::edited_shipped_chunks(f, &original, cells, count, &shipped) {
                let key = folder.keys().find(|k| k.eq_ignore_ascii_case(&name)).cloned().unwrap_or(name);
                folder.insert(key, Blob::Bytes(Arc::from(bytes)));
            }
        }

        let key = folder.keys().find(|p| p.eq_ignore_ascii_case(CHMF)).cloned().unwrap_or_else(|| CHMF.to_owned());
        let shipped = folder.get(&key).and_then(|b| b.bytes().ok());
        if let Some(cells) = cells(m)
            && let Some(data) = chmf(f, cells, shipped.as_deref())
        {
            folder.insert(key, Blob::Bytes(Arc::from(data)));
        }
    }

    Ok(MapFiles { folder, ..Default::default() })
}

/// The coarse files of an edited campaign LF, `lf_height_map_lq.dds` and `lf_height_map.data`, from the folder's own.
fn campaign_coarse(m: &MapModel, f: &PagedU16, origin: &[u8], folder: &mut BTreeMap<String, Blob>) -> Result<()> {
    use crate::attila::campaign_heights::{LfChange, coarse, data};
    let (Some(old), Some(cells)) = (l16(origin), cells(m)) else { return Ok(()) };
    let (old, new) = (old.to_vec(), f.to_vec());
    let c = LfChange { w: f.width(), h: f.height(), old: &old, new: &new };
    for name in ["lf_height_map_lq.dds", CHMF] {
        let Some(key) = folder.keys().find(|p| p.eq_ignore_ascii_case(name)).cloned() else { continue };
        let shipped = folder[&key].bytes()?;
        let made = if name == CHMF { data(&shipped, &c, cells.0).map_err(|e| file_error(&key, e))? } else { coarse(&shipped, &c) };
        if let Some(b) = made {
            folder.insert(key, Blob::Bytes(Arc::from(b)));
        }
    }

    Ok(())
}

#[cfg(test)]
#[path = "built_integrity_test.rs"]
mod integrity_tests;

/// The files of `written` that differ from `read` (or are new): what an export of an edited built map needs.
pub fn changed(read: &MapFiles, written: &MapFiles) -> Vec<(String, Vec<u8>)> {
    written
        .folder
        .iter()
        .filter_map(|(p, b)| {
            let new = b.bytes().ok()?;
            let old = read.folder.get(p).and_then(|o| o.bytes().ok());
            (old.as_deref() != Some(&new[..])).then(|| (p.clone(), new.to_vec()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dds(w: u32, h: u32, samples: &[u16]) -> Vec<u8> {
        let mut v = b"DDS ".to_vec();
        let mut head = [0u32; 31];
        (head[0], head[2], head[3]) = (0x7c, h, w);
        v.extend(head.iter().flat_map(|x| x.to_le_bytes()));
        v.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        v
    }

    #[test]
    fn unedited_writes_back_and_an_edit_changes_the_dds() {
        let samples: Vec<u16> = (0..64u16).map(|i| 400 + i).collect();
        let files = MapFiles {
            folder: BTreeMap::from([
                (LF.to_owned(), Blob::Bytes(Arc::from(dds(8, 8, &samples)))),
                ("terrain.tile_list".to_owned(), Blob::Bytes(Arc::from(vec![1u8, 2, 3]))),
            ]),
            ..Default::default()
        };

        let mut m = read("x", &files).unwrap();
        assert!(m.built && m.lf.len() == 1 && m.carried.len() == 1);
        assert!(changed(&files, &write(&m, None).unwrap()).is_empty());

        m.lf[0].1.edit().set(3, 3, 9000);
        let out = write(&m, None).unwrap();
        let diff = changed(&files, &out);
        assert_eq!(diff.len(), 1, "the DDS only (no size for a CHMF: the tile list does not read)");
        let back = l16(&out.folder[LF].bytes().unwrap()).unwrap();
        assert_eq!(back.at(3, 3), 9000);
        assert_eq!(back.at(2, 3), samples[3 * 8 + 2]);
    }
}
