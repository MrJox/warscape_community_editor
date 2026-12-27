//! A battle map's tiles: the kit's battle maps (`raw_data/terrain/battles/<map>`) filled with tiles as BOB's Terrain processor does
//! (docs/re/battle_maps.md), for showing a tile in its map.

pub mod context;
pub mod fill;
pub mod link_candidates;
pub mod locations;
pub mod placed_cells;
pub mod tile_db;
pub mod tile_list;
pub mod tile_map;

use std::path::Path;

use fill::{MapImages, TileMapFill};
use tile_db::TileDatabase;
use tile_list::{TileList, TileListPlacement};
use tile_map::TileMap;
use wce_formats::compressed_map::CompressedMap;
use wce_formats::image_containers::TiffFile;
use wce_formats::png_file::PngFile;

/// RGB pixels of a PNG (8 bit RGB or RGBA), row by row.
fn png_rgb(bytes: &[u8]) -> Result<(u32, u32, Vec<[u8; 3]>), String> {
    let p = PngFile::parse(bytes).map_err(|e| e.0)?;
    let bpp = p.bytes_per_pixel();
    if p.bit_depth != 8 || !(bpp == 3 || bpp == 4) {
        return Err(format!("png: unsupported format (type {}, depth {})", p.color_type, p.bit_depth));
    }

    Ok((p.width, p.height, p.pixels.chunks_exact(bpp).map(|c| [c[0], c[1], c[2]]).collect()))
}

/// The heights of a 16-bit single-channel TIFF, as 0..1 (`* (1 / 65535)`).
fn tiff_heights(bytes: &[u8]) -> Result<(Vec<f32>, u32, u32), String> {
    let t = TiffFile::parse(bytes).map_err(|e| e.0)?;
    let samples =
        t.samples_u16().ok_or_else(|| format!("tiff: unsupported format ({} x {} bits)", t.samples_per_pixel, t.bits_per_sample))?;
    let scale = 1.0f32 / 65535.0;
    let v = samples.iter().map(|&s| f32::from(s) * scale).collect();
    Ok((v, t.width, t.height))
}

/// Reads a kit map's images and fills its tile map (`build_tile_map`, then the low-frequency heights).
fn fill<'a>(db: &'a TileDatabase, map: &Path) -> Result<TileMapFill<'a>, String> {
    let read = |name: &str| std::fs::read(map.join(name));
    let (w, h, tiles) = png_rgb(&read("tile_map.png").map_err(|e| format!("tile_map.png: {e}"))?)?;
    let climate = read("climate_map.png").ok().and_then(|b| png_rgb(&b).ok()).filter(|c| c.0 == w && c.1 == h);
    let explicit = read("explicit_tiles.txt").ok().map(|b| b.iter().map(|&c| char::from(c)).collect::<String>());
    let lf = read("lf_heights.tif").ok().and_then(|b| tiff_heights(&b).ok());
    let images = MapImages {
        width: w,
        height: h,
        tile_map: &tiles,
        climate_map: climate.as_ref().map(|c| c.2.as_slice()),
        explicit_tiles: explicit.as_deref(),
        lf: lf.as_ref().map(|(v, fw, fh)| (v.as_slice(), *fw, *fh)),
        lf_u16: None,
        campaign: false,
    };

    Ok(fill_images(db, &images))
}

/// Fills a map's images (`build_tile_map`, then the low-frequency heights).
fn fill_images<'a>(db: &'a TileDatabase, images: &MapImages) -> TileMapFill<'a> {
    let mut fill = TileMapFill::new(db, images);
    fill.build(images.explicit_tiles);
    if let Some((field, fw, fh)) = images.lf {
        fill.calculate_lf_min_maxs(field, fw, fh);
    } else if let Some((field, fw, fh)) = images.lf_u16 {
        fill.calculate_lf_min_maxs_u16(field, fw, fh);
    }

    fill
}

/// Fills a kit battle map (`map`: the map's folder) and returns its tile map as `TILE_MAP::save` writes it (the campaign map's
/// `tile_map.tiles`), and BOB's messages.
///
/// # Errors
///
/// Fails when the map's tile map can't be read.
pub fn fill_kit_tile_map(db: &TileDatabase, map: &Path) -> Result<(TileMap, Vec<String>), String> {
    let fill = fill(db, map)?;
    Ok((fill.tile_map(), fill.messages))
}

/// Fills a kit battle map (`map`: the map's folder) with the tiles of `db` and returns the battle field as BOB writes it.
///
/// # Errors
///
/// Fails when the map's tile map can't be read.
pub fn fill_kit_map(db: &TileDatabase, map: &Path) -> Result<(TileList, Vec<String>), String> {
    let fill = fill(db, map)?;
    Ok((tile_list(db, &fill, false), fill.messages))
}

/// A kit battle map's tile instances as BOB's fill leaves them (the battle field, in its order), and the map's size in cells.
///
/// # Errors
///
/// The map's tile map can't be read.
pub fn kit_battle_field(db: &TileDatabase, map: &Path) -> Result<(u32, u32, Vec<fill::Placement>), String> {
    let fill = fill(db, map)?;
    Ok((fill.w, fill.h, fill.battle_field()))
}

/// BOB's `Tilemap` of a map's images: the final tile map, the battle field (`terrain.tile_list`) and BOB's messages.
pub fn build_images(db: &TileDatabase, images: &MapImages) -> (TileMap, TileList, Vec<String>) {
    let fill = fill_images(db, images);
    let list = tile_list(db, &fill, images.campaign);
    (fill.tile_map(), list, fill.messages)
}

/// A map's images (a kit map as the Terrain tool holds it) filled with the tiles of `db`: BOB's battle field (`terrain.tile_list`) and
/// messages. Images without an LF take `lf`'s, read under its lock for the LF step alone (the fill before it takes a minute on the
/// campaign map, while the LF may be painted).
pub fn fill_list(db: &TileDatabase, images: &MapImages, lf: Option<&context::LfField>) -> (TileList, Vec<String>) {
    let fill = match (lf, images.lf.is_none() && images.lf_u16.is_none()) {
        (Some(f), true) => {
            let mut fill = TileMapFill::new(db, images);
            fill.build(images.explicit_tiles);
            let v = f.values.read();
            fill.calculate_lf_min_maxs_u16(&v, f.w, f.h);
            drop(v);
            fill
        }

        _ => fill_images(db, images),
    };
    (tile_list(db, &fill, images.campaign), fill.messages)
}

/// [`fill_list`] of a map that has placements already: `list` repaired where the images no longer allow it (`fill::local`; `changed`:
/// the cells known to have changed since it was made).
pub fn repair_list(
    db: &TileDatabase,
    images: &MapImages,
    lf: Option<&context::LfField>,
    list: &TileList,
    changed: &[usize],
) -> (TileList, Vec<String>) {
    let mut fill = fill::local::repair(db, images, list, changed, false);
    if let Some(f) = lf {
        fill.calculate_lf_min_maxs_u16(&f.values.read(), f.w, f.h);
    }

    (tile_list(db, &fill, images.campaign), fill.messages)
}

/// The shipped list of a map without kit images, repaired at the cells painted (`images`: its own, `placed_cells::cells_of`, painted):
/// every placement elsewhere keeps its bytes.
pub fn repair_shipped(
    db: &TileDatabase,
    images: &MapImages,
    lf: Option<&context::LfField>,
    shipped: &TileList,
    changed: &[usize],
) -> (TileList, Vec<String>) {
    let fill = fill::local::repair(db, images, shipped, changed, true);
    let (mut list, new) = placed_cells::splice(db, shipped, &tile_list(db, &fill, images.campaign));
    if let Some(f) = lf {
        placed_cells::set_lf_ranges(db, &mut list, &new, f);
    }

    (list, fill.messages)
}

/// [`build_images`] of a map that has placements already (`fill::local`).
pub fn repair_images(db: &TileDatabase, images: &MapImages, list: &TileList) -> (TileMap, TileList, Vec<String>) {
    let mut fill = fill::local::repair(db, images, list, &[], false);
    if let Some((field, fw, fh)) = images.lf {
        fill.calculate_lf_min_maxs(field, fw, fh);
    } else if let Some((field, fw, fh)) = images.lf_u16 {
        fill.calculate_lf_min_maxs_u16(field, fw, fh);
    }

    let list = tile_list(db, &fill, images.campaign);
    (fill.tile_map(), list, fill.messages)
}

/// The battle field of a fill as BOB writes it (`terrain.tile_list`); a campaign map's (`TILE_MAP::build_battle_field`, 0x102e3640) has
/// its LF at 0, 0 and its origin offset 0, -height.
fn tile_list(db: &TileDatabase, fill: &TileMapFill, campaign: bool) -> TileList {
    let (w, h) = (fill.w, fill.h);
    let placements = fill.battle_field();
    let mut list = TileList {
        version: 11,
        lf_position: [(f64::from(w / 2) / f64::from(w)) as f32, (f64::from(h / 2) / f64::from(h)) as f32],
        lf_scale: [1.0, 1.0],
        unknown: [500.0, 1.333],
        battle_size: [w, h],
        battle_centre: [w / 2, h / 2],
        origin_offset: [-((w / 2) as f32), -((h / 2) as f32)],
        bounds: [i32::MAX, i32::MAX, i32::MIN, i32::MIN],
        is_campaign: campaign,
        ..Default::default()
    };

    if campaign {
        (list.lf_position, list.origin_offset) = ([0.0, 0.0], [0.0, -(h as f32)]);
    }

    for p in &placements {
        let name = db.tile_location_of(p.tile, p.variation);
        let index = match list.names.iter().position(|n| *n == name) {
            Some(i) => i,
            None => {
                list.names.push(name);
                list.names.len() - 1
            }
        };

        let tile = &db.tiles[p.tile];
        let size = tile.width.max(tile.height);
        let (x, y) = (i32::from(p.x), i32::from(p.y));
        list.bounds =
            [list.bounds[0].min(x - size), list.bounds[1].min(y - size), list.bounds[2].max(x + size), list.bounds[3].max(y + size)];
        list.placements.push(TileListPlacement { name: index, x: p.x, y: p.y, flags: p.flags, climate: p.climate, lf: p.lf, old: [0; 3] });
    }

    list
}

/// The kit's battle maps (folders of `<raw_data>/terrain/battles` with a `tile_map.png`), sorted.
pub fn kit_maps(raw_root: &Path) -> Vec<String> {
    let dir = raw_root.join("terrain").join("battles");
    let mut out: Vec<String> = std::fs::read_dir(&dir)
        .map(|d| {
            d.filter_map(Result::ok)
                .filter(|e| e.path().join("tile_map.png").is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// A kit map's snow in a season (`snow_map_<season>.png`: white cells have snow, black none, blue is sea): its size and a byte per cell
/// (1: snow), row by row; none without the file or without a snowy cell (only the campaign map's winter has them).
pub fn load_snow_map(map: &Path, season: &str) -> Option<(u32, u32, Vec<u8>)> {
    let bytes = std::fs::read(map.join(format!("snow_map_{season}.png"))).ok()?;
    let (w, h, px) = png_rgb(&bytes).ok()?;
    let cells: Vec<u8> = px.iter().map(|p| u8::from(p[0] > 200 && p[1] > 200 && p[2] > 200)).collect();
    cells.contains(&1).then_some((w, h, cells))
}

/// A kit map filled as BOB does, with its `lf_heights.tif`.
///
/// # Errors
///
/// The map's tile map can't be read.
pub fn load_kit_map(db: &TileDatabase, map: &Path) -> Result<context::PlacedMap, String> {
    let (list, _) = fill_kit_map(db, map)?;
    let lf = std::fs::read(map.join("lf_heights.tif"))
        .ok()
        .and_then(|b| TiffFile::parse(&b).ok())
        .and_then(|t| Some(context::LfField::new(t.width, t.height, t.samples_u16()?)));
    let name = map.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(context::PlacedMap::from_tile_list(&name, &list, db, lf))
}

/// A 16-bit single-channel DDS (BOB's `lf_height_map.dds`: a 128-byte header, then the rows).
pub fn l16_dds_heights(b: &[u8]) -> Option<context::LfField> {
    let (w, h, rows) = wce_formats::dds_decode::l16_rows(b)?;
    Some(context::LfField::new(w, h, rows.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect()))
}

/// A built map's low-frequency heights (`lf_height_map`, or the sea's `lf_sea_height_map`) out of its files, which `read` gives by their
/// names: the `.dds`, or the `.compressed_map` where there is one. Some of Three Kingdoms' maps have both, with the same samples stretched
/// over all 16 bits; the heights they stand for are in the second one's header alone (docs/re/battle_maps.md, "Three Kingdoms' small battle
/// maps").
pub fn built_lf_heights(name: &str, read: impl Fn(&str) -> Option<Vec<u8>>) -> Option<context::LfField> {
    let ranged = read(&format!("{name}.compressed_map")).and_then(|b| compressed_map_heights(&b));
    ranged.or_else(|| l16_dds_heights(&read(&format!("{name}.dds"))?))
}

/// An LF `.compressed_map`, its range a fraction of 1, as samples of 65535 = 1.
fn compressed_map_heights(b: &[u8]) -> Option<context::LfField> {
    let map = CompressedMap::parse(b).ok()?;
    let [_, lowest, _, _, highest, _] = map.header;
    let values = map.pixels().ok()?.into_iter().map(|p| (lowest * 65535.0 + (highest - lowest) * f32::from(p)).round() as u16).collect();
    Some(context::LfField::new(map.width, map.height, values))
}

/// A shipped map (the campaign's `terrain/battles/main_attila_map`): its `tile_map.index` / `.tiles` and its heights
/// ([`built_lf_heights`]).
///
/// # Errors
///
/// The tile map doesn't read.
pub fn load_game_map(
    name: &str,
    db: &TileDatabase,
    index: &[u8],
    tiles: &[u8],
    lf: Option<context::LfField>,
) -> Result<context::PlacedMap, String> {
    let map = TileMap::parse(index, tiles)?;
    Ok(context::PlacedMap::from_tile_map(name, &map, db, lf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretched_heights_get_the_range_of_the_compressed_map() {
        let samples = (0..32).map(|i| if i < 16 { 0 } else { u16::MAX }).collect::<Vec<_>>();
        let compressed = CompressedMap::from_pixels(16, 2, (16, 16), [0.0, 0.125, 0.0, 0.0, 0.75, 0.0], &samples).write();
        let mut dds = b"DDS ".to_vec();
        dds.resize(128, 0);
        dds[12..20].copy_from_slice(&[2, 0, 0, 0, 16, 0, 0, 0]);
        dds.extend(samples.iter().flat_map(|v| v.to_le_bytes()));

        let heights = |compressed: Option<&[u8]>| {
            let lf = built_lf_heights("lf_height_map", |file| match file {
                "lf_height_map.dds" => Some(dds.clone()),
                "lf_height_map.compressed_map" => compressed.map(<[u8]>::to_vec),
                _ => None,
            });
            let lf = lf.unwrap();
            let values = lf.values.read();
            (lf.w, lf.h, values[0], values[31])
        };
        assert_eq!(heights(Some(&compressed)), (16, 2, 8192, 49151));

        // The other games' maps, and those that have the DDS alone (or a file that does not read).
        assert_eq!(heights(None), (16, 2, 0, u16::MAX));
        assert_eq!(heights(Some(b"FASTBIN0")), (16, 2, 0, u16::MAX));
        assert!(built_lf_heights("lf_sea_height_map", |_| None).is_none());
    }
}
