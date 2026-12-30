//! A battle map's sources (`raw_data/terrain/battles/<map>`) made from the files the game's packs have of it, for a map whose own
//! sources nobody has (a mod's; docs/plans/terrain_battle_finish.md, Phase 3). The packs have what BOB made of them:
//!
//! - `tile_map.png`, `climate_map.png`: each cell the colours of the tile on it (`battle_map::placed_cells`; the packs' own `tile_map.png`
//!   where they have one), and the placements themselves in [`super::PLACEMENTS`], so an export keeps them;
//! - `lf_heights.tif`, `lf_sea_heights.tif`: samples that give the shipped ones back;
//! - `culture_map.png`, `snow_map*.png`, `nogo.dds`: what the masks of `locations.blm` tell of them (a colour that set nothing is lost);
//! - the `.terry`: the battle areas with their catchments and deployment zones ([`scene_in_order`]), their names and ids made up.
//!
//! Lost: which tiles were explicit, which areas were made by hand, and all else BOB doesn't write.

use std::collections::{BTreeMap, HashMap};

use wce_formats::image_containers::TiffFile;
use wce_formats::png_file::PngFile;
use wce_terrain::locations::hash_order;
use wce_tile::battle_map::locations::BattleLocations;
use wce_tile::battle_map::placed_cells::{PlacedCells, cells_of};
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_list::TileList;
use wce_tile::battle_map::tile_map::TileMap;

use super::{PLACEMENTS, bytes_blob, heights};
use crate::built::scene::scene_in_order;
use crate::{MapFiles, Result, file_error};

/// The sources, and what could not be made as it was.
pub struct Sources {
    pub files: MapFiles,
    pub notes: Vec<String>,
}

/// The mask bits of the cultures, in `tile_upgrades.xml`'s order (`wce_terrain::locations::masks`).
const CULTURES: [u16; 5] = [0x400, 0x800, 0x1000, 0x4000, 0x8000];
const SNOW: u16 = 0x200;
const SEASONS: [(&str, u16); 4] = [("sp", 0x100), ("su", 0x200), ("au", 0x400), ("wi", 0x800)];

fn png(w: u32, h: u32, channels: usize, pixels: Vec<u8>) -> Result<Vec<u8>> {
    let color_type = if channels == 4 { 6 } else { 2 };
    PngFile { width: w, height: h, bit_depth: 8, color_type, pixels, ..Default::default() }
        .encode()
        .map_err(|e| file_error("a map image", e.0))
}

/// A 16-bit grey TIFF as the kit's LF files are (TEd's header, one sample a pixel).
fn lf_tiff(w: u32, h: u32, samples: &[u16]) -> Vec<u8> {
    let mut o = TiffFile::ted_header(w, h);
    let mut put = |at: usize, v: u32| o[at..at + 4].copy_from_slice(&v.to_le_bytes());
    // The entries start at 10, 12 bytes each: bits per sample (one, in the entry), samples per pixel, the strip's size.
    put(10 + 3 * 12 + 4, 1);
    put(10 + 3 * 12 + 8, 16);
    put(10 + 8 * 12 + 8, 1);
    put(10 + 10 * 12 + 8, w * h * 2);
    o.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    o
}

/// The samples of a shipped LF as the sources': each the lowest that BOB's conversion makes the shipped one of. And how many have none.
fn lf_source(dds: &[u8]) -> Option<(u32, u32, Vec<u16>, usize)> {
    let (w, h, rows) = wce_formats::dds_decode::l16_rows(dds)?;
    let mut lost = 0;
    let samples = rows
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| {
            let v = u16::from_le_bytes(*b);
            [v, v.saturating_add(1)].into_iter().find(|&a| heights::convert(a) == v).unwrap_or_else(|| {
                lost += 1;
                v
            })
        })
        .collect();
    Some((w, h, samples, lost))
}

/// An uncompressed RGBA DDS laid out as the kit's `nogo.dds` (B, G, R, A), without mips.
fn nogo_dds(w: u32, h: u32, cells: impl Iterator<Item = [u8; 4]>) -> Vec<u8> {
    let mut v = [0u32; 31];
    v[0] = 124;
    v[1] = 0x100f;
    v[2] = h;
    v[3] = w;
    v[4] = w * 4;
    v[18] = 32;
    v[19] = 0x41;
    v[21] = 32;
    v[22] = 0xff_0000;
    v[23] = 0xff00;
    v[24] = 0xff;
    v[25] = 0xff00_0000;
    v[26] = 0x1000;
    let mut o = b"DDS ".to_vec();
    o.extend(v.iter().flat_map(|x| x.to_le_bytes()));
    o.extend(cells.flatten());
    o
}

/// An order to meet a file's battle types in that BOB's hash map gives the file's order for, the types with deployment files as their
/// numbers come. None: no order does.
fn type_order(blm: &BattleLocations) -> Option<Vec<usize>> {
    let names: Vec<&str> = blm.types.iter().map(|t| t.0.as_str()).collect();
    let mut deployed: Vec<(u32, usize)> = vec![];
    for (t, (_, locations)) in blm.types.iter().enumerate() {
        if let Some(first) = locations.iter().filter(|l| l.id != -1).map(|l| l.id as u32).min() {
            deployed.push((first, t));
        }
    }

    deployed.sort_unstable();
    let deployed: Vec<usize> = deployed.into_iter().map(|d| d.1).collect();
    fn search(names: &[&str], deployed: &[usize], made: &mut Vec<usize>) -> bool {
        if made.len() == names.len() {
            return hash_order(&made.iter().map(|&k| names[k]).collect::<Vec<_>>()) == names;
        }

        let next = deployed.iter().find(|t| !made.contains(t));
        for t in 0..names.len() {
            if made.contains(&t) || (deployed.contains(&t) && Some(&t) != next) {
                continue;
            }

            made.push(t);
            if search(names, deployed, made) {
                return true;
            }

            made.pop();
        }

        false
    }

    // Nine types at most in Attila; more would take too long to try.
    let mut made = vec![];
    (names.len() <= 9 && search(&names, &deployed, &mut made)).then_some(made)
}

/// `tile_map.png`: the packs' own as it is, or where it names another tile set than the tile on a cell, that tile's; none: the tiles'.
fn tile_map_png(db: &TileDatabase, own: Option<Vec<u8>>, cells: &PlacedCells, notes: &mut Vec<String>) -> Result<Vec<u8>> {
    let (w, h) = (cells.width, cells.height);
    let read = own.as_deref().and_then(|b| PngFile::parse(b).ok()).filter(|p| (p.width, p.height) == (w, h) && p.bit_depth == 8);
    let (Some(own), Some(read)) = (own.as_ref(), read) else { return png(w, h, 3, cells.tiles.as_flattened().to_vec()) };
    let mut agree: HashMap<([u8; 3], [u8; 3]), bool> = HashMap::new();
    let mut others = 0;
    let mut pixels = Vec::with_capacity(cells.tiles.len() * 3);
    for (p, &placed) in read.pixels.chunks_exact(read.bytes_per_pixel()).zip(&cells.tiles) {
        let painted = [p[0], p[1], p[2]];
        let same = painted == placed
            || *agree.entry((painted, placed)).or_insert_with(|| {
                let (a, b) = (db.id_of_colour(painted), db.id_of_colour(placed));
                db.tiles_match(a, b) || db.tile_sets_match(a, b)
            });
        others += usize::from(!same);
        pixels.extend(if same { painted } else { placed });
    }

    if others == 0 {
        return Ok(own.clone());
    }

    notes.push(format!("tile_map.png: {others} cells painted for another tile set than the tile on them"));
    png(w, h, 3, pixels)
}

/// The sources of the map `name` from its packs' files. `db`: the packs' battle tile database with a colour for each set and climate
/// (`with_own_colours`); `cultures`: `wce_terrain::locations::culture_colours`.
///
/// # Errors
///
/// The packs have no placements of the map, or a file does not read.
pub fn sources(name: &str, packs: &MapFiles, db: &TileDatabase, cultures: &[[u8; 4]]) -> Result<Sources> {
    let read = |file: &str| -> Result<Option<Vec<u8>>> {
        let found = packs.folder.iter().find(|(k, _)| k.eq_ignore_ascii_case(file));
        Ok(found.map(|(_, b)| b.bytes()).transpose()?.map(|b| b.to_vec()))
    };
    let mut out: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut notes = vec![];

    let list = match (read("tile_map.index")?, read("tile_map.tiles")?, read("terrain.tile_list")?) {
        (Some(index), Some(tiles), _) => TileMap::parse(&index, &tiles)
            .map_err(|e| file_error("tile_map.tiles", e))?
            .list_to_repair()
            .ok_or_else(|| file_error("tile_map.tiles", "not a version 8 or 9 tile map"))?,
        (.., Some(list)) => TileList::parse(&list).map_err(|e| file_error("terrain.tile_list", e))?,
        _ => return Err(file_error(name, "the packs have no tile map of it")),
    };
    let cells = cells_of(db, &list);
    let (w, h) = (cells.width, cells.height);
    if cells.unknown > 0 {
        notes.push(format!("{} placements of tiles the packs' database does not have", cells.unknown));
    }

    out.insert("tile_map.png".to_owned(), tile_map_png(db, read("tile_map.png")?, &cells, &mut notes)?);
    out.insert("climate_map.png".to_owned(), png(w, h, 3, cells.climates.as_flattened().to_vec())?);
    out.insert(PLACEMENTS.to_owned(), list.write());

    for (from, to) in [("lf_height_map.dds", "lf_heights.tif"), ("lf_sea_height_map.dds", "lf_sea_heights.tif")] {
        let Some(bytes) = read(from)? else { continue };
        let (fw, fh, samples, lost) = lf_source(&bytes).ok_or_else(|| file_error(from, "not a 16-bit height map"))?;
        if lost > 0 {
            notes.push(format!("{from}: {lost} heights BOB would not write"));
        }

        out.insert(to.to_owned(), lf_tiff(fw, fh, &samples));
    }

    let mask = |file: &str| -> Result<Option<Vec<u16>>> {
        let n = w as usize * h as usize;
        Ok(read(file)?.map(|b| b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()).filter(|m| m.len() == n))
    };
    let (m0, m1) = (mask("locations.blm.mask0")?, mask("locations.blm.mask1")?);
    let white = |on: bool| if on { [255u8; 4] } else { [0, 0, 0, 255] };
    let seasonal = m1.as_ref().is_some_and(|m| m.iter().any(|v| v & 0xf00 != 0));
    if let Some(m1) = m1.filter(|_| seasonal) {
        for (season, bit) in SEASONS {
            out.insert(format!("snow_map_{season}.png"), png(w, h, 4, m1.iter().flat_map(|v| white(v & bit != 0)).collect())?);
        }
    }

    if let Some(m0) = m0 {
        // The mask has it for the snow map and for any season's: white too where a season alone set it, which changes nothing.
        if m0.iter().any(|v| v & SNOW != 0) {
            out.insert("snow_map.png".to_owned(), png(w, h, 4, m0.iter().flat_map(|v| white(v & SNOW != 0)).collect())?);
        }

        let culture =
            |v: u16| CULTURES.iter().position(|bit| v & bit != 0).and_then(|k| cultures.get(k)).copied().unwrap_or([0, 0, 0, 255]);
        out.insert("culture_map.png".to_owned(), png(w, h, 4, m0.iter().flat_map(|&v| culture(v)).collect())?);
        let several = m0.iter().filter(|&&v| CULTURES.iter().filter(|bit| v & **bit != 0).count() > 1).count();
        if several > 0 {
            notes.push(format!("{several} cells of more than one culture"));
        }

        if m0.iter().any(|v| v & 6 != 0) {
            // B, G, R, A of (0, 139, 185) and (0, 174, 0).
            let cell = |v: &u16| match v & 6 {
                0 => [255, 255, 255, 255],
                v if v & 4 != 0 => [185, 139, 0, 255],
                _ => [0, 174, 0, 255],
            };
            out.insert("nogo.dds".to_owned(), nogo_dds(w, h, m0.iter().map(cell)));
        }
    }

    if let Some(bytes) = read("locations.blm")? {
        let blm = BattleLocations::parse(&bytes).map_err(|e| file_error("locations.blm", e))?;
        let mut deployments = BTreeMap::new();
        for (path, blob) in &packs.folder {
            let number =
                path.strip_prefix("deployment/deployment_").and_then(|p| p.strip_suffix(".xml")).and_then(|n| n.parse::<u32>().ok());
            if let Some(n) = number {
                deployments.insert(n, wce_tile::vegetation::ca_xml::parse(&blob.bytes()?));
            }
        }

        let order = type_order(&blm).unwrap_or_else(|| {
            notes.push("locations.blm: its battle types are in no order BOB gives".to_owned());
            (0..blm.types.len()).collect()
        });
        let scene = scene_in_order(&blm, &deployments, &order).map_err(|e| file_error("locations.blm", e))?;
        out.insert(format!("{name}.terry"), scene.save());
    }

    let folder = out.into_iter().map(|(k, v)| (k, bytes_blob(v))).collect();
    Ok(Sources { files: MapFiles { folder, ..Default::default() }, notes })
}
