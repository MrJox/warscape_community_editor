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

    let mut out = tile_list(db, &fill, images.campaign);
    let numbers = in_order_of(&mut out.names, &list.names);
    for p in &mut out.placements {
        p.name = numbers[p.name];
    }

    (out, fill.messages)
}

/// Puts the names `made` in the order (and the spelling) `before` has them in, those it has not after; where each went.
fn in_order_of(made: &mut Vec<String>, before: &[String]) -> Vec<usize> {
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, n) in before.iter().enumerate() {
        at.entry(n.to_ascii_lowercase()).or_insert(i);
    }

    let was: Vec<Option<usize>> = made.iter().map(|n| at.get(&n.to_ascii_lowercase()).copied()).collect();
    let mut order: Vec<usize> = (0..made.len()).collect();
    order.sort_by_key(|&k| (was[k].is_none(), was[k]));
    let mut numbers = vec![0; made.len()];
    for (new, &old) in order.iter().enumerate() {
        numbers[old] = new;
    }

    *made = order.into_iter().map(|k| was[k].map_or_else(|| made[k].clone(), |b| before[b].clone())).collect();
    numbers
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

/// A repair at an edit alone ([`repair_at`]).
pub struct RepairedAt {
    pub list: TileList,
    pub change: placed_cells::ListChange,

    /// The cells (x0, y0, x1, y1; end exclusive) it looked at, and those of them that no tile fits.
    pub seen: [u32; 4],
    pub bare: Vec<usize>,
}

/// [`repair_shipped`] of `list` at an edit without going over the rest of the map: `changed`, the cells with another colour, and `beside`,
/// those with another climate or explicit tile. The images must allow the list everywhere else (it is a fill's or a repair's), and its
/// placements there stay as they are, a kit map's too. None when it takes the whole map: an edit over much of it, another
/// game's list.
pub fn repair_at(
    db: &TileDatabase,
    images: &MapImages,
    lf: Option<&context::LfField>,
    list: &TileList,
    changed: &[usize],
    beside: &[usize],
    shipped: bool,
) -> Option<RepairedAt> {
    let (w, h) = (images.width, images.height);
    if list.version != 11 || list.rows_from_south || !list.climates.is_empty() || images.tile_map.len() != (w * h) as usize {
        return None;
    }

    let cells = || changed.iter().chain(beside).map(|&c| (c as u32 % w, c as u32 / w));
    let at = cells().fold(None, |a: Option<[u32; 4]>, (x, y)| {
        Some(a.map_or([x, y, x + 1, y + 1], |a| [a[0].min(x), a[1].min(y), a[2].max(x + 1), a[3].max(y + 1)]))
    });
    let Some(at) = at else {
        return Some(RepairedAt { list: list.clone(), change: Default::default(), seen: [0; 4], bare: vec![] });
    };

    let reach = db.tiles.iter().map(|t| t.width.max(t.height)).max().unwrap_or(1).max(1) as u32;
    // The holes grow by the tiles at the edit; a second try has room for more.
    for margin in [4 * reach + 8, 9 * reach + 16] {
        let grow = |r: [u32; 4], by: u32| [r[0].saturating_sub(by), r[1].saturating_sub(by), (r[2] + by).min(w), (r[3] + by).min(h)];
        let mut win = grow(at, margin);
        // (The random draws of a map 64 cells wide are others: `test_final_tile_position`.)
        if win[2] - win[0] == 64 && w != 64 {
            if win[2] < w { win[2] += 1 } else { win[0] -= 1 }
        }
        let (ww, wh) = (win[2] - win[0], win[3] - win[1]);
        if u64::from(ww) * u64::from(wh) * 2 > u64::from(w) * u64::from(h) || (w == 64) != (ww == 64) {
            return None;
        }

        let place = fill::local::Place::new(db, images, win[0], win[1]);
        let crop = |px: &[[u8; 3]]| -> Vec<[u8; 3]> {
            (win[1]..win[3]).flat_map(|y| &px[(y * w + win[0]) as usize..(y * w + win[2]) as usize]).copied().collect()
        };
        let (tiles, climates) = (crop(images.tile_map), images.climate_map.map(crop));
        let explicit = images.explicit_tiles.map(|t| explicit_in(t, win));
        let cut = MapImages {
            width: ww,
            height: wh,
            tile_map: &tiles,
            climate_map: climates.as_deref(),
            explicit_tiles: explicit.as_deref(),
            lf: None,
            lf_u16: None,
            campaign: false,
        };

        // Its placements, by their origins (those that reach in from outside are missing: the window's edge, which nothing fills).
        let (ox, oy) = (win[0] as i32, win[1] as i32);
        let inside = |r: [u32; 4], x: i32, y: i32| x >= r[0] as i32 && y >= r[1] as i32 && x < r[2] as i32 && y < r[3] as i32;
        let placements = &list.placements;
        let there: Vec<usize> =
            (0..placements.len()).filter(|&i| inside(win, i32::from(placements[i].x), i32::from(placements[i].y))).collect();
        let part = TileList {
            version: 11,
            battle_size: [ww, wh],
            names: list.names.clone(),
            placements: there
                .iter()
                .map(|&i| {
                    let p = &placements[i];
                    tile_list::TileListPlacement { x: (i32::from(p.x) - ox) as i16, y: (i32::from(p.y) - oy) as i16, ..p.clone() }
                })
                .collect(),
            ..Default::default()
        };
        let cut_cell = |&c: &usize| ((c as u32 / w - win[1]) * ww + c as u32 % w - win[0]) as usize;
        let changed: Vec<usize> = changed.iter().map(cut_cell).collect();
        let fill::local::Repaired { fill: made, holes, river } = fill::local::repair_in(db, &cut, &part, &changed, shipped, Some(&place));

        // Enough of the map around what was filled again: the tiles that reach it, and theirs.
        let room = |c: usize| {
            let (x, y) = (c as u32 % ww + win[0], c as u32 / ww + win[1]);
            let r = grow([x, y, x + 1, y + 1], 2 * reach + 2);
            r[0] >= win[0] && r[1] >= win[1] && r[2] <= win[2] && r[3] <= win[3]
        };
        if !holes.iter().all(|&c| room(c)) {
            continue;
        }

        // What changed is inside the window's edge (where the tiles from outside are missing).
        let edge = reach + 1;
        let seen = [
            if win[0] == 0 { 0 } else { win[0] + edge },
            if win[1] == 0 { 0 } else { win[1] + edge },
            if win[2] == w { w } else { win[2] - edge },
            if win[3] == h { h } else { win[3] - edge },
        ];
        let mut repaired = tile_list(db, &made, false);
        for p in &mut repaired.placements {
            (p.x, p.y) = ((i32::from(p.x) + ox) as i16, (i32::from(p.y) + oy) as i16);
        }
        repaired.placements.retain(|p| inside(seen, i32::from(p.x), i32::from(p.y)));
        let there: Vec<usize> =
            there.into_iter().filter(|&i| inside(seen, i32::from(placements[i].x), i32::from(placements[i].y))).collect();
        let (mut out, mut change) = placed_cells::splice_part(db, list, &there, &repaired);
        if river {
            // The ways of the window's tiles into the repair, so one that comes back as it was stays where it is; then the others'.
            let turned = fill::local::flow(db, &out);
            let turn = |p: &tile_list::TileListPlacement, flipped: bool| tile_list::TileListPlacement {
                flags: p.flags & !4 | if flipped { 4 } else { 0 },
                ..p.clone()
            };
            let (near, far): (Vec<_>, Vec<_>) =
                turned.into_iter().partition(|&(i, _)| inside(seen, i32::from(out.placements[i].x), i32::from(out.placements[i].y)));
            let key = |l: &TileList, p: &tile_list::TileListPlacement| (l.names[p.name].to_ascii_lowercase(), p.x, p.y, p.flags & !4);
            let near: std::collections::HashMap<_, bool> =
                near.into_iter().map(|(i, flipped)| (key(&out, &out.placements[i]), flipped)).collect();
            if !near.is_empty() {
                for i in 0..repaired.placements.len() {
                    if let Some(&flipped) = near.get(&key(&repaired, &repaired.placements[i])) {
                        repaired.placements[i] = turn(&repaired.placements[i], flipped);
                    }
                }
                (out, change) = placed_cells::splice_part(db, list, &there, &repaired);
            }
            if !far.is_empty() {
                // (Asked again: the list may have been made again above.)
                let far = fill::local::flow(db, &out);
                let placements = far.iter().map(|&(i, flipped)| turn(&out.placements[i], flipped)).collect();
                let which: Vec<usize> = far.iter().map(|f| f.0).collect();
                let turned = TileList { names: out.names.clone(), placements, ..Default::default() };
                out = placed_cells::splice_part(db, &out, &which, &turned).0;
                change = placed_cells::change_between(list, &out)?;
            }
        }
        if let Some(f) = lf {
            placed_cells::set_lf_ranges(db, &mut out, &change.added, f);
        }

        let bare = made.all_bare().into_iter().map(|c| place.cell(c, ww));
        let bare = bare.filter(|&c| inside(seen, (c as u32 % w) as i32, (c as u32 / w) as i32)).collect();
        return Some(RepairedAt { list: out, change, seen, bare });
    }

    None
}

/// The lines of `explicit_tiles.txt` whose tiles start in a window, in its cells.
fn explicit_in(text: &str, win: [u32; 4]) -> String {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, ',').map(str::trim);
            let (x, y, rest) = (parts.next()?.parse::<u32>().ok()?, parts.next()?.parse::<u32>().ok()?, parts.next()?);
            (x >= win[0] && y >= win[1] && x < win[2] && y < win[3]).then(|| format!("{},{},{rest}\n", x - win[0], y - win[1]))
        })
        .collect()
}

/// The cells of a map with a colour that no placement of `list` stands on.
pub fn bare_cells(db: &TileDatabase, images: &MapImages, list: &TileList) -> Vec<usize> {
    placed_cells::uncovered(db, list, |c| images.tile_map.get(c).is_some_and(|&p| p != [0; 3] && db.id_of_colour(p) != 0))
}

/// [`build_images`] of a map that has placements already (`fill::local`). The tile map's names stay in the list's order.
pub fn repair_images(db: &TileDatabase, images: &MapImages, list: &TileList) -> (TileMap, TileList, Vec<String>) {
    let mut fill = fill::local::repair(db, images, list, &[], false);
    if let Some((field, fw, fh)) = images.lf {
        fill.calculate_lf_min_maxs(field, fw, fh);
    } else if let Some((field, fw, fh)) = images.lf_u16 {
        fill.calculate_lf_min_maxs_u16(field, fw, fh);
    }

    let made = tile_list(db, &fill, images.campaign);
    let mut map = fill.tile_map();
    let numbers = in_order_of(&mut map.names, &list.names);
    for c in map.layers.iter_mut().flatten().filter(|c| c.index > 0) {
        c.index = numbers[c.index as usize - 1] as i32 + 1;
    }

    (map, made, fill.messages)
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
