//! A campaign's startpos to tables and back: the tables read out of it, the startpos made of them, and the tables read out of that one,
//! which must be the same (and the files of the first ones, read back). Fails when a value of the first tables is not in the second.
//! What the view draws of both startposes must be the same too, and the made one's records must have the leaves the game's have: the game
//! reads them one by one, and crashes at a record with others. Then the start is edited (a war, an army made and one that changes
//! faction, a settlement given), and what a startpos of it has must be those edits.
//!
//!   cargo run --release -p wce_terrain_io --example startpos_check -- <game dir> <map, e.g. main_attila_map> [out.esf]
//!
//! `WCE_MODS=<a.pack,b.pack>` mounts mod packs over the game's; `[out.esf]` keeps the startpos made; `WCE_STARTPOS_LAYOUTS=<dir>` keeps
//! the game's record layouts (the temporary folder, by default).

use std::collections::{BTreeMap, HashSet};
use std::io::Cursor;
use std::mem::{Discriminant, discriminant};
use std::path::{Path, PathBuf};
use std::time::Instant;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::esf::{ESF, NodeType, RecordNode};
use rpfm_lib::files::table::DecodedData;
use rpfm_startpos::extract::compare::compare_tables;
use rpfm_startpos::extract::script_values;
use wce_terrain::campaign_characters::{ForceKind, GENERAL, NewCharacter};
use wce_terrain::campaign_factions::{Relation, Tie};
use wce_terrain::campaign_start::CampaignTables;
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
    same_script_values(&start.startpos, &bytes)?;
    known_shapes(&start.startpos, &bytes)?;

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

    edited(&source, &start, &startpos, &tables, &cache)?;

    if lost == 0 {
        println!("ok");
        Ok(())
    } else {
        Err(format!("{lost} tables differ"))
    }
}

/// The start with edits of each kind that the generator writes records for, built and read back.
///
/// # Errors
///
/// No startpos can be made of it, or an edit is not in it.
fn edited(
    source: &CampaignSource,
    start: &CampaignStart,
    startpos: &Startpos,
    tables: &CampaignTables,
    cache: &Path,
) -> Result<(), String> {
    let mut t = tables.clone();
    let characters = t.characters();
    let mut armies = characters.iter().filter(|c| c.force == Some(ForceKind::Army) && !c.units.is_empty());
    let first = armies.next().ok_or("no army in the start")?;
    let moved =
        characters.iter().find(|c| c.faction != first.faction && !c.leader && c.force == Some(ForceKind::Army) && !c.units.is_empty());
    let moved = moved.ok_or("no army of another faction, without its leader")?;
    let (one, other) = (first.faction.clone(), moved.faction.clone());

    t.set_relation(&one, &Relation { with: other.clone(), tie: Tie::War, ..Default::default() })?;
    let new = t.add_character(&NewCharacter { faction: one.clone(), kind: GENERAL.to_owned(), age: 30, ..Default::default() })?;
    t.add_units(&new, ForceKind::Army, &[first.units[0].key.clone()])?;
    t.give_to_faction(&moved.id, &one, "")?;
    let given = t.table_settlements().into_iter().find(|s| s.owner == other).ok_or("the other faction has no settlement")?.region;
    t.give_settlement(&given, &one)?;
    if t.has_lords() {
        edit_lords(&mut t)?;
    }

    let bytes = startpos.generate(source, &t).map_err(|e| format!("the start edited: {e}"))?;
    let again = Startpos::read(source, &CampaignStart { startpos: bytes, ..start.clone() }, cache)?;
    let read = from_extracted(source, &again.extract(source, &start.campaign)?)?;
    let count = |t: &CampaignTables, faction: &str| {
        let forces = t.characters().iter().filter(|c| c.faction == faction && c.force.is_some()).count();
        (forces, t.table_settlements().iter().filter(|s| s.owner == faction).count())
    };
    // The ids are the startpos's own when it is read: the factions are found by their keys.
    let key = |id: &str| t.factions().into_iter().find(|(i, _)| i == id).map(|(_, k)| k).unwrap_or_default();
    let theirs = |id: &str| read.factions().into_iter().find(|(_, k)| *k == key(id)).map(|(i, _)| i).unwrap_or_default();
    for faction in [&one, &other] {
        let (wanted, got) = (count(&t, faction), count(&read, &theirs(faction)));
        if wanted != got {
            return Err(format!("the start edited: {} has {got:?} forces and settlements, not {wanted:?}", key(faction)));
        }
    }
    if !read.relations(&theirs(&one)).iter().any(|r| r.with == theirs(&other) && r.tie == Tie::War) {
        return Err(format!("the start edited: {} is not at war with {}", key(&one), key(&other)));
    }
    if lords(&read) != lords(&t) {
        return Err(format!("the start edited: skills, governors, estates and experience\n{:?}\nnot\n{:?}", lords(&read), lords(&t)));
    }
    println!("the start edited: {} at war with {}, {given} given, as edited", key(&one), key(&other));
    Ok(())
}

/// Edits what only Thrones of Britannia's characters have: a governor is replaced by one with five skills (more than any of the game's
/// start), who gets an estate, and another estate goes back to its leader.
fn edit_lords(t: &mut CampaignTables) -> Result<(), String> {
    let (governor, province) = t.governors().into_iter().next().ok_or("no governor in the start")?;
    let faction = t.character(&governor)?.faction;
    let new = t.add_character(&NewCharacter { faction: faction.clone(), kind: GENERAL.to_owned(), age: 30, ..Default::default() })?;
    t.set_governor(&new, &province)?;
    let mut skills: Vec<String> = t.characters().iter().flat_map(|c| t.skills(&c.id)).map(|(skill, _)| skill).collect();
    skills.sort();
    skills.dedup();
    for (skill, level) in skills.iter().take(5).zip(1..) {
        t.give_skill(&new, skill, level, &[])?;
    }
    t.set_experience(&new, 45)?;
    let held = t.held_estates();
    let theirs = |id: &str| t.character(id).is_ok_and(|c| c.faction == faction);
    let (estate, _) = held.iter().find(|(_, id)| theirs(id)).ok_or("the governor's faction has no estate given")?.clone();
    let (back, _) = held.iter().find(|(e, _)| *e != estate).ok_or("one estate only")?.clone();
    t.give_estate(&estate, Some(&new))?;
    t.give_estate(&back, None)
}

/// Who has skills, experience, provinces and estates, a line each, without the characters' ids: they are the startpos's own when read.
fn lords(t: &CampaignTables) -> Vec<String> {
    let (governors, held) = (t.governors(), t.held_estates());
    let line = |id: &str| {
        let governs: Vec<&String> = governors.iter().filter(|g| g.0 == id).map(|g| &g.1).collect();
        let mut estates: Vec<String> = held.iter().filter(|h| h.1 == id).map(|h| format!("{:?}", h.0)).collect();
        estates.sort();
        let mut skills = t.skills(id);
        skills.sort();
        format!("{} {skills:?} {governs:?} {estates:?}", t.experience(id))
    };
    let mut all: Vec<String> = t.characters().iter().filter(|c| c.alive).map(|c| line(&c.id)).collect();
    all.sort();
    all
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

/// Records made without some of the game's children, and loaded so: the model without the AI's history, the setup without the options of
/// the campaign the game's start was saved from.
const LESS: [&str; 2] = ["CAMPAIGN_MODEL", "CAMPAIGN_SETUP"];

/// The kinds of a record's children, with the names of the records.
type Shape = Vec<(Discriminant<NodeType>, Option<String>)>;

/// The shapes a startpos has, by the names of a record and of the one it is in.
fn shapes(record: &RecordNode, parent: &str, out: &mut BTreeMap<(String, String), HashSet<Shape>>) {
    let known = out.entry((parent.to_owned(), record.name().clone())).or_default();
    for group in record.children() {
        known.insert(
            group.iter().map(|n| (discriminant(n), if let NodeType::Record(r) = n { Some(r.name().clone()) } else { None })).collect(),
        );
    }
    for node in record.children().iter().flatten() {
        if let NodeType::Record(child) = node {
            shapes(child, record.name(), out);
        }
    }
}

/// The records of the startpos made have the leaves of some record of the game's.
///
/// # Errors
///
/// The ones that don't.
fn known_shapes(game: &[u8], made: &[u8]) -> Result<(), String> {
    let of = |bytes: &[u8]| {
        let esf = ESF::decode(&mut Cursor::new(bytes), &None).map_err(|e| e.to_string())?;
        let mut out = BTreeMap::new();
        if let NodeType::Record(root) = esf.root_node() {
            shapes(root, "", &mut out);
        }
        Ok::<_, String>(out)
    };
    let (game, made) = (of(game)?, of(made)?);
    let mut unknown = vec![];
    for ((parent, name), shapes) in &made {
        let known = game.get(&(parent.clone(), name.clone()));
        let new = shapes.iter().filter(|s| known.is_none_or(|k| !k.contains(*s))).count();
        if new > 0 && !LESS.contains(&name.as_str()) {
            unknown.push(format!("{parent}/{name} ({new} of {})", shapes.len()));
        }
    }
    println!("the records' shapes: {} kinds of record, {} with leaves the game's don't have", made.len(), unknown.len());
    if unknown.is_empty() { Ok(()) } else { Err(format!("records the game may not read: {}", unknown.join(", "))) }
}

/// The scripts find the values they saved. (The generator itself checks that the game can go through what it makes.)
///
/// # Errors
///
/// The startpos made lacks some, or has others.
fn same_script_values(game: &[u8], made: &[u8]) -> Result<(), String> {
    let decode = |bytes: &[u8]| ESF::decode(&mut Cursor::new(bytes), &None).map_err(|e| e.to_string());
    let (game, made) = (decode(game)?, decode(made)?);
    let values = |esf| script_values(esf).map_err(|e| e.to_string());
    let (saved, kept) = (values(&game)?, values(&made)?);
    println!("the scripts' values: {} of {}", kept.len(), saved.len());
    if saved == kept { Ok(()) } else { Err("the scripts' values differ".to_owned()) }
}
