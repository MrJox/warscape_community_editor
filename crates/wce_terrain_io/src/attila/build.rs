//! A battle map's built files (BOB_Terrain's `Tilemap` and `Heights & Normals` outputs, docs/re/bob.md) made from the Terrain tool's
//! model: what the game reads under `terrain/battles/<map>/`:
//!
//! - `tile_map.index`, `tile_map.tiles` (the final tile map) and `terrain.tile_list` (the battle field): BOB's fill of the tile map,
//!   climate map, explicit tiles and LF (`wce_tile::battle_map::build_images`);
//! - `lf_height_map.dds`, `lf_height_map.data`, `lf_sea_height_map.dds` ([`super::heights`]);
//! - `locations.blm`, `.mask0`, `.mask1` and `deployment/deployment_NNNN.xml` from the `.terry`, the tile map and the map's snow, culture
//!   and nogo images (`wce_terrain::locations`, `wce_terrain::deployment`);
//! - `tile_map.png` as the map has it (the game's packs carry it).
//!
//! - `normals/normal_N.dds`, the LF normal chunks an LF edit reaches ([`super::normals`]; the others stay the game's).

use std::borrow::Cow;

use wce_terrain::locations::{Image, MaskInputs};
use wce_terrain::paged::PagedU16;
use wce_terrain::terry::TerryProject;
use wce_terrain::{LayerRole, LfRole, MapModel};
use wce_tile::battle_map::fill::MapImages;
use wce_tile::battle_map::locations::BattleLocations;
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_map::TileMap;

use super::heights;

/// What the build reads besides the map: the battle tile database, the game's `environment_map.xml`
/// (`raw_data/warscape_asset_variation_db/`) and `tile_upgrades.xml` (`raw_data/terrain/tiles/battle/`).
pub struct BuildInputs<'a> {
    pub db: &'a TileDatabase,
    pub environment_map: &'a [u8],
    pub tile_upgrades: &'a [u8],
    /// The battle map's land LF before any edit, what its normal chunks are moved from: the Assembly Kit's own, not the project's saved
    /// one. None (or another size): the file the map was opened from.
    pub original_lf: Option<&'a [u16]>,
}

/// The built files: (path under the map's folder, bytes), and BOB's messages.
pub struct Built {
    pub files: Vec<(String, Vec<u8>)>,
    pub messages: Vec<String>,
}

fn rgb(l: &wce_terrain::cells::CellLayer) -> Vec<[u8; 3]> {
    l.cells()
        .iter()
        .map(|&i| {
            let c = l.palette()[usize::from(i)];
            [c[0], c[1], c[2]]
        })
        .collect()
}

fn rgba(l: &wce_terrain::cells::CellLayer) -> (u32, u32, Vec<[u8; 4]>) {
    let px = l
        .cells()
        .iter()
        .map(|&i| {
            let c = l.palette()[usize::from(i)];
            if l.alpha { c } else { [c[0], c[1], c[2], 255] }
        })
        .collect();
    (l.width(), l.height(), px)
}

/// BOB's `Tilemap` of a map's images: `tile_map.index`, `tile_map.tiles` and `terrain.tile_list`, the final tile map (the masks read it)
/// and BOB's messages.
pub fn tile_map_files(db: &TileDatabase, images: &MapImages) -> (Vec<(String, Vec<u8>)>, TileMap, Vec<String>) {
    tile_files(wce_tile::battle_map::build_images(db, images))
}

fn tile_files(
    (tile_map, tile_list, messages): (TileMap, wce_tile::battle_map::tile_list::TileList, Vec<String>),
) -> (Vec<(String, Vec<u8>)>, TileMap, Vec<String>) {
    let (index, tiles_file) = tile_map.write();
    let files = vec![
        ("tile_map.index".to_owned(), index),
        ("tile_map.tiles".to_owned(), tiles_file),
        ("terrain.tile_list".to_owned(), tile_list.write()),
    ];
    (files, tile_map, messages)
}

/// A battle map's `lf_height_map.dds` and `lf_height_map.data` from its land LF (`cells`: the map's size in cells).
pub fn battle_lf_files(land: &PagedU16, cells: (u32, u32)) -> Vec<(String, Vec<u8>)> {
    vec![
        ("lf_height_map.dds".to_owned(), heights::lf_height_dds(land)),
        ("lf_height_map.data".to_owned(), heights::lf_height_data(land, cells)),
    ]
}

/// A map's `lf_sea_height_map.dds` from its sea LF.
pub fn sea_lf_file(sea: &PagedU16) -> (String, Vec<u8>) {
    ("lf_sea_height_map.dds".to_owned(), heights::lf_sea_height_dds(sea))
}

/// A battle map's `locations.blm`, `.mask0` and `.mask1`: the battle locations of the project's BCAs (none without a project), the
/// climate table from `environment_map.xml`, and the masks from the final tile map and `masks`' images.
///
/// # Errors
///
/// A BLM name/count cannot be encoded.
pub fn locations_files(
    db: &TileDatabase,
    tile_map: &TileMap,
    project: Option<&TerryProject>,
    environment_map: &[u8],
    masks: &MaskInputs,
) -> crate::Result<Vec<(String, Vec<u8>)>> {
    let (w, h) = (tile_map.width, tile_map.height);
    let climates = wce_terrain::locations::climate_environments(db, environment_map);
    let blm = match project {
        Some(p) => wce_terrain::locations::build(p, w, h, &climates),
        None => BattleLocations { version: 8, width: w, height: h, types: vec![], tail: wce_terrain::locations::tail(w, h, &climates) },
    };
    let locations = blm.write().map_err(|e| crate::file_error("locations.blm", e))?;
    let (m0, m1) = wce_terrain::locations::masks(db, tile_map, masks);
    Ok(vec![
        ("locations.blm".to_owned(), locations),
        ("locations.blm.mask0".to_owned(), wce_terrain::locations::mask_bytes(&m0)),
        ("locations.blm.mask1".to_owned(), wce_terrain::locations::mask_bytes(&m1)),
    ])
}

/// The built files of a battle map's model.
///
/// # Errors
///
/// The model has no tile map, a carried file can't be read, or a BLM name/count cannot be encoded.
pub fn build(m: &MapModel, inputs: &BuildInputs) -> crate::Result<Built> {
    let tiles = m.layer(&LayerRole::TileMap).map(|l| l.get()).ok_or_else(|| crate::file_error("tile_map.png", "no tile map"))?;
    let (w, h) = (tiles.width(), tiles.height());
    let tile_rgb = rgb(tiles);
    let climate = m.layer(&LayerRole::Climate).map(|l| l.get()).filter(|l| l.width() == w && l.height() == h).map(rgb);
    let explicit: Option<String> = m.explicit.as_ref().map(|x| x.get().write().iter().map(|&c| char::from(c)).collect());
    let land = m.lf(LfRole::Land).map(|f| f.get());
    let lf: Option<(Vec<u16>, u32, u32)> = land.map(|f| (f.to_vec(), f.width(), f.height()));
    let images = MapImages {
        width: w,
        height: h,
        tile_map: &tile_rgb,
        climate_map: climate.as_deref(),
        explicit_tiles: explicit.as_deref(),
        lf: None,
        lf_u16: lf.as_ref().map(|(v, fw, fh)| (v.as_slice(), *fw, *fh)),
        campaign: m.kind == wce_terrain::MapKind::Campaign,
    };

    // The map's own placements where it keeps some (edited here a place at a time), repaired where its images say otherwise.
    let kept = super::kept_placements(m);
    let (mut files, tile_map, mut messages) = match &kept {
        Some(list) => tile_files(wce_tile::battle_map::repair_images(inputs.db, &images, list)),
        None => tile_map_files(inputs.db, &images),
    };
    if let Some(f) = land {
        if m.kind == wce_terrain::MapKind::Campaign {
            // The campaign's LF halved (and halved again for the low-quality one).
            files.push(("lf_height_map.dds".to_owned(), heights::campaign_lf_dds(f, 1)));
            files.push(("lf_height_map_lq.dds".to_owned(), heights::campaign_lf_dds(f, 2)));
            files.push(("lf_height_map.data".to_owned(), heights::campaign_lf_data(f, (w, h))));
        } else {
            files.extend(battle_lf_files(f, (w, h)));
        }
    }

    // The LF normal chunks an LF edit reaches (none for an LF as the map's file has it: the game's stay). A campaign map has one
    // `lf_normal.dds` instead (`campaign_heights`, made against the packs' files).
    let own = |i: &wce_terrain::map::Item<_>| i.edited() || inputs.original_lf.is_some();
    if let Some(item) = m.lf(LfRole::Land).filter(|i| own(i) && m.kind != wce_terrain::MapKind::Campaign) {
        let samples = item.get().width() as usize * item.get().height() as usize;
        let original = match inputs.original_lf.filter(|o| o.len() == samples) {
            Some(o) => Cow::Borrowed(o),
            None => Cow::Owned(item.origin.bytes().ok().and_then(|b| super::normals::tiff_samples(&b)).unwrap_or_default()),
        };
        let base = m
            .carried
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("normal.dds"))
            .and_then(|(_, b)| b.bytes().ok())
            .and_then(|b| super::normals::NormalImage::from_dds(&b));
        files.extend(super::normals::chunks(item.get(), &original, base.as_ref(), (w, h)));
    }

    if let Some(f) = m.lf(LfRole::Sea) {
        files.push(sea_lf_file(f.get()));
    }

    // A campaign map (BOB's Tilemap skips its masks and climates when the path names the campaigns): an empty locations.blm and masks,
    // no deployment files; the props, VFX and environment volumes of its .terry instead.
    if m.kind == wce_terrain::MapKind::Campaign {
        let mut blm = b"BLMF".to_vec();
        for v in [8u32, 0, w, h, 0, 0] {
            blm.extend_from_slice(&v.to_le_bytes());
        }

        files.push(("locations.blm".to_owned(), blm));
        files.push(("locations.blm.mask0".to_owned(), vec![]));
        files.push(("locations.blm.mask1".to_owned(), vec![]));
        if let Some(p) = m.project.as_ref().map(|p| p.get()) {
            let err = |e: String| crate::file_error("markers", e);
            files.push(("prop_marker.markers".to_owned(), super::campaign::prop_markers(p).map_err(err)?));
            files.push((
                "particle_emitter_marker.markers".to_owned(),
                super::campaign::particle_markers(p).map_err(|e| crate::file_error("markers", e))?,
            ));
            files.push(("environment_collection.xml".to_owned(), super::campaign::environment_collection(p)));
        }

        // Not BOB's: the game's snow masks, from the map folder's art (`snow_mask/*.tga`).
        for (path, blob) in &m.carried {
            if let Some(name) = super::campaign::snow_mask_name(path)
                && let Ok(bytes) = blob.bytes()
            {
                match super::campaign::snow_mask_dds(&bytes) {
                    Ok(dds) => files.push((name, dds)),
                    Err(e) => messages.push(format!("{path}: {e}")),
                }
            }
        }
    } else if let Some(p) = m.project.as_ref().map(|p| p.get()) {
        let layer = |r: LayerRole| m.layer(&r).map(|l| rgba(l.get()));
        let snow = layer(LayerRole::Snow(String::new()));
        let seasons: Vec<_> = ["sp", "su", "au", "wi"].iter().map(|s| layer(LayerRole::Snow((*s).to_owned()))).collect();
        let culture = layer(LayerRole::Culture);
        let nogo = m
            .carried
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("nogo.dds"))
            .and_then(|(_, b)| b.bytes().ok())
            .and_then(|b| wce_formats::dds_decode::rgba32(&b));
        fn img(i: &Option<(u32, u32, Vec<[u8; 4]>)>) -> Option<Image<'_>> {
            i.as_ref().map(|(w, h, px)| Image { width: *w, height: *h, pixels: px })
        }

        let mask_inputs = MaskInputs {
            snow: img(&snow),
            culture: img(&culture),
            culture_colours: wce_terrain::locations::culture_colours(inputs.tile_upgrades),
            nogo: img(&nogo),
            seasons: [img(&seasons[0]), img(&seasons[1]), img(&seasons[2]), img(&seasons[3])],
        };
        files.extend(locations_files(inputs.db, &tile_map, Some(p), inputs.environment_map, &mask_inputs)?);
        for (name, bytes) in wce_terrain::deployment::build(p) {
            files.push((format!("deployment/{name}"), bytes));
        }
    }

    // tile_map.png as the map's folder has it (edited: written as the folder's writer writes it).
    let folder = super::write(m)?;
    if let Some((_, b)) = folder.folder.iter().find(|(k, _)| k.eq_ignore_ascii_case("tile_map.png")) {
        files.push(("tile_map.png".to_owned(), b.bytes().map_err(|err| crate::file_error("tile_map.png", err))?.to_vec()));
    }

    Ok(Built { files, messages })
}
