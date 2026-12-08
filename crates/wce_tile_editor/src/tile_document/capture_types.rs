//! The capture point types a capture location's `database_type` names: the game's `capture_point_types_tables` (key and icon name),
//! read once per game with rpfm's schema; Attila's own list when the table or the schema does not read. The icon of a type is the game's
//! picture `ui/battle ui/capture_point_icons/<icon_name>.png` (the battle UI's), read from the packs when the Inspector shows it.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock};

use rpfm_lib::files::db::DB;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use rpfm_lib::schema::Schema;
use wce_vfs::files::Files;

/// Attila's capture point types (its `capture_point_types_tables`, 2026-12-07): key, icon name.
const ATTILA: &[(&str, &str)] = &[
    ("a_default_capture_point", "placeholder"),
    ("capture_point_gate_and_towers", "gate_tower"),
    ("capture_point_gate_only", "gate"),
    ("capture_point_plaza", "capture_point"),
    ("capture_point_tower_only", "tower"),
    ("capture_point_towers", "towers"),
    ("victory_point_acropolis", "placeholder"),
    ("victory_point_agora", "placeholder"),
    ("victory_point_aqueduct", "placeholder"),
    ("victory_point_archery", "placeholder"),
    ("victory_point_arena", "placeholder"),
    ("victory_point_barracks", "placeholder"),
    ("victory_point_baths", "placeholder"),
    ("victory_point_bridge", "placeholder"),
    ("victory_point_chieftain", "placeholder"),
    ("victory_point_circus", "placeholder"),
    ("victory_point_coliseum", "placeholder"),
    ("victory_point_docks", "placeholder"),
    ("victory_point_forum", "placeholder"),
    ("victory_point_great_oak", "placeholder"),
    ("victory_point_lighthouse", "placeholder"),
    ("victory_point_market", "placeholder"),
    ("victory_point_obelisk", "placeholder"),
    ("victory_point_palace", "placeholder"),
    ("victory_point_park", "placeholder"),
    ("victory_point_plaza", "placeholder"),
    ("victory_point_shrine", "placeholder"),
    ("victory_point_stables", "placeholder"),
    ("victory_point_statue_augustus", "placeholder"),
    ("victory_point_statue_helios", "placeholder"),
    ("victory_point_statue_hera", "placeholder"),
    ("victory_point_statue_poseidon", "placeholder"),
    ("victory_point_stone_circle", "placeholder"),
    ("victory_point_temple", "placeholder"),
    ("victory_point_theatre", "placeholder"),
    ("victory_point_ziggurat", "placeholder"),
];

const TABLE: &str = "capture_point_types_tables";

/// A type: its key and its icon's name.
pub type CaptureType = (String, String);

/// The types read, by game key; the last read's icons by type key (what a row's entries show).
fn registry() -> &'static Mutex<(HashMap<String, Arc<Vec<CaptureType>>>, HashMap<String, String>)> {
    static R: OnceLock<Mutex<(HashMap<String, Arc<Vec<CaptureType>>>, HashMap<String, String>)>> = OnceLock::new();
    R.get_or_init(Mutex::default)
}

/// The capture point types of the game the files are of (read once), sorted by key; Attila's without files or a table that reads.
pub fn types(files: Option<&dyn Files>) -> Arc<Vec<CaptureType>> {
    let game = files.and_then(Files::game).map(|g| g.key.to_owned()).unwrap_or_default();
    let mut r = registry().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(t) = r.0.get(&game) {
        return t.clone();
    }

    let mut list = files.map(read).unwrap_or_default();
    if list.is_empty() {
        list = ATTILA.iter().map(|(k, i)| ((*k).to_owned(), (*i).to_owned())).collect();
    }

    list.sort();
    list.dedup_by(|a, b| a.0 == b.0);
    let list = Arc::new(list);
    r.1.extend(list.iter().cloned());
    r.0.insert(game, list.clone());
    list
}

/// The icon name of a type (of a game whose types were read), else Attila's.
pub fn icon_of(key: &str) -> Option<String> {
    let r = registry().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    r.1.get(key).cloned().or_else(|| ATTILA.iter().find(|(k, _)| *k == key).map(|(_, i)| (*i).to_owned()))
}

/// Where the game keeps an icon's picture.
pub fn icon_path(icon: &str) -> String {
    format!("ui/battle ui/capture_point_icons/{icon}.png")
}

/// The table's rows (key, icon name) from every file of it in the packs; none without the game's schema.
fn read(files: &dyn Files) -> Vec<CaptureType> {
    let Some(schema) = files.game().and_then(wce_foundation::settings::rpfm_schema_path).and_then(|p| Schema::load(&p, None).ok()) else {
        return vec![];
    };

    let mut out = vec![];
    for path in files.list(&format!("db/{TABLE}/"), "") {
        let Ok(bytes) = files.read(&path) else { continue };
        let mut extra = DecodeableExtraData::default();
        extra.set_schema(Some(&schema));
        extra.set_table_name(Some(TABLE));
        let Ok(db) = DB::decode(&mut Cursor::new(&bytes), &Some(extra)) else { continue };
        let (Some(k), Some(i)) = (db.column_position_by_name("key"), db.column_position_by_name("icon_name")) else { continue };
        out.extend(db.data().iter().map(|row| (row[k].data_to_string().into_owned(), row[i].data_to_string().into_owned())));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_files_the_types_are_attilas_with_their_icons() {
        let t = types(None);
        assert!(t.iter().any(|(k, i)| k == "capture_point_tower_only" && i == "tower"));
        assert_eq!(icon_of("capture_point_gate_only").as_deref(), Some("gate"));
        assert_eq!(icon_path("gate"), "ui/battle ui/capture_point_icons/gate.png");
    }
}
