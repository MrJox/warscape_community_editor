//! A campaign's startpos to tables and back: the tables read out of it, the startpos made of them, and the tables read out of that one,
//! which must be the same (and the files of the first ones, read back). Fails when a value of the first tables is not in the second.
//! What the view draws of both startposes must be the same too.
//!
//!   cargo run --release -p wce_terrain_io --example startpos_check -- <game dir> <map, e.g. main_attila_map> [out.esf]
//!
//! `WCE_MODS=<a.pack,b.pack>` mounts mod packs over the game's; `[out.esf]` keeps the startpos made; `WCE_STARTPOS_LAYOUTS=<dir>` keeps
//! the game's record layouts (the temporary folder, by default).

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::esf::{ESF, NodeType, RecordNode, RecordNodeFlags};
use rpfm_lib::files::table::DecodedData;
use rpfm_startpos::extract::compare::compare_tables;
use rpfm_startpos::extract::script_values;
use wce_terrain_io::attila::start::{CampaignSource, CampaignStart};
use wce_terrain_io::attila::tables::{Startpos, from_extracted, read_folder};
use wce_vfs::{Config, GameProfile, Vfs};

fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let game_dir = Path::new(&a[0]);
    let game = GameProfile::from_env().clone();
    let mut cfg = Config::new(game_dir, game.clone());
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = Vfs::mount(&cfg).map_err(|e| e.to_string())?;
    if !vfs.missing_mods().is_empty() {
        return Err(format!("mod packs not found: {:?}", vfs.missing_mods()));
    }
    let source = CampaignSource::open(std::sync::Arc::new(vfs), &game, Some(game_dir.into()))?;

    let cache = std::env::var_os("WCE_STARTPOS_LAYOUTS").map_or_else(|| std::env::temp_dir().join("wce_startpos_layouts"), PathBuf::from);

    let t = Instant::now();
    let start = source.start(&a[1])?;
    let startpos = Startpos::read(&source, &start, &cache)?;
    println!("{}: {} KB, read in {:.1} s", start.campaign, start.startpos.len() / 1024, t.elapsed().as_secs_f32());

    let t = Instant::now();
    let extracted = startpos.extract(&source, &start.campaign)?;
    for (name, rows) in extracted.tables() {
        println!("  {name:<44} {:>6} rows", rows.rows().len());
    }
    println!(
        "  {} objectives, {} missions may have lost settlements",
        extracted.victory_objectives().len(),
        extracted.lost_settlements().count()
    );
    println!("extracted in {:.1} s", t.elapsed().as_secs_f32());

    let t = Instant::now();
    let tables = from_extracted(&source, &extracted)?;
    let folder = std::env::temp_dir().join(format!("wce_startpos_check_{}", std::process::id()));
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    for (name, bytes) in tables.files() {
        std::fs::write(folder.join(name), bytes).map_err(|e| e.to_string())?;
    }
    let read = read_folder(&source.schema, &folder, &start.campaign);
    let _ = std::fs::remove_dir_all(&folder);
    if read?.as_ref() != Some(&tables) {
        return Err("the tables' files don't read back as they were".to_owned());
    }
    let bytes = startpos.generate(&source, &tables)?;
    println!("generated: {} KB in {:.1} s", bytes.len() / 1024, t.elapsed().as_secs_f32());
    if let Some(out) = a.get(2) {
        std::fs::write(out, &bytes).map_err(|e| e.to_string())?;
    }

    lost_in_view(&source, &a[1], &start.startpos, &bytes)?;
    readable(&start.startpos, &bytes)?;

    let again = Startpos::read(&source, &CampaignStart { startpos: bytes, ..start.clone() }, &cache)?;
    let second = again.extract(&source, &start.campaign)?;
    // The regions' provinces, to compare what the build sums by province.
    let mut first = extracted.to_tables(&source.schema).map_err(|e| e.to_string())?;
    let junctions = source.rows("region_to_province_junctions_tables");
    let cells = junctions.iter().map(|r| ["region", "province"].map(|c| DecodedData::StringU8(r[c].clone())).to_vec()).collect::<Vec<_>>();
    first.add_rows("region_to_province_junctions", &["region", "province"], &cells).map_err(|e| e.to_string())?;
    let mut lost = 0;
    for c in compare_tables(&first, &second, &source.schema).map_err(|e| e.to_string())? {
        if c.match_ratio() < 1.0 || !c.extra_rows().is_empty() {
            lost += 1;
            print!("{c}");
        }
    }
    if second.victory_objectives() != extracted.victory_objectives() {
        lost += 1;
        println!("the victory objectives differ");
    }

    if lost == 0 {
        println!("ok");
        Ok(())
    } else {
        Err(format!("{lost} tables differ"))
    }
}

/// What the view draws of a start, a line a thing: the characters on the map with their forces, the slots with their buildings and the
/// regions' owners.
fn drawn(source: &CampaignSource, map: &str, startpos: &[u8]) -> Result<Vec<String>, String> {
    let chars = wce_terrain_io::attila::characters::read(startpos)?;
    let tables = wce_terrain_io::attila::cities::DisplayTables::read(source);
    let cities = wce_terrain_io::attila::cities::read(&source.map_file(map, "map_data.esf")?, startpos, &tables)?;
    let mut out: Vec<String> = chars
        .on_map()
        .map(|c| {
            let mut units = chars.force_of(c).map(|f| f.units.clone()).unwrap_or_default();
            units.sort();
            let navy = chars.force_of(c).is_some_and(|f| f.navy);
            format!(
                "character {} {} {:?} at {:?}, art {}, leader {}, navy {navy}: {units:?}",
                c.faction, c.kind, c.subculture, c.cell, c.art_set, c.leader
            )
        })
        .collect();
    out.extend(
        cities.slots.iter().map(|s| format!("slot {} {} {} at {:?}: {:?} {:?}", s.region, s.index, s.kind, s.cell, s.building, s.model)),
    );
    out.extend(cities.owners.iter().map(|(region, owner)| format!("owner {region}: {owner}")));
    out.sort();
    Ok(out)
}

/// The view of the startpos made must be the game's.
///
/// # Errors
///
/// It isn't: what differs.
fn lost_in_view(source: &CampaignSource, map: &str, game: &[u8], made: &[u8]) -> Result<(), String> {
    let (game, made) = (drawn(source, map, game)?, drawn(source, map, made)?);
    let missing: Vec<&String> = game.iter().filter(|l| made.binary_search(l).is_err()).collect();
    let extra: Vec<&String> = made.iter().filter(|l| game.binary_search(l).is_err()).collect();
    println!("the view: {} things, {} missing, {} extra", game.len(), missing.len(), extra.len());
    missing.iter().take(8).for_each(|l| println!("  missing {l}"));
    extra.iter().take(8).for_each(|l| println!("  extra {l}"));
    if missing.is_empty() && extra.is_empty() { Ok(()) } else { Err("the view of the startpos made differs".to_owned()) }
}

/// What the game needs to go through a startpos, which our own readers don't miss: an array has no item without children (the game stops
/// loading at one), and the scripts find the values they saved.
///
/// # Errors
///
/// The startpos made lacks it.
fn readable(game: &[u8], made: &[u8]) -> Result<(), String> {
    fn empty_item(record: &RecordNode, path: &str) -> Option<String> {
        let path = format!("{path}/{}", record.name());
        if record.record_flags().contains(RecordNodeFlags::HAS_NESTED_BLOCKS) && record.children().iter().any(Vec::is_empty) {
            return Some(path);
        }
        record.children().iter().flatten().find_map(|n| match n {
            NodeType::Record(r) => empty_item(r, &path),
            _ => None,
        })
    }

    let decode = |bytes: &[u8]| ESF::decode(&mut Cursor::new(bytes), &None).map_err(|e| e.to_string());
    let (game, made) = (decode(game)?, decode(made)?);
    if let NodeType::Record(root) = made.root_node()
        && let Some(path) = empty_item(root, "")
    {
        return Err(format!("{path}: an item without children"));
    }

    let values = |esf| script_values(esf).map_err(|e| e.to_string());
    let (saved, kept) = (values(&game)?, values(&made)?);
    println!("the scripts' values: {} of {}", kept.len(), saved.len());
    if saved == kept { Ok(()) } else { Err("the scripts' values differ".to_owned()) }
}
