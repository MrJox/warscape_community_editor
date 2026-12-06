//! Every unit's speeds (docs/plans/cinematic.md, "Units"): `main_units.land_unit` -> `land_units.man_entity` ->
//! `battle_entities.walk_speed / run_speed / charge_speed` (metres per second). The evaluation picks a moving unit's gait by them.

use std::collections::HashMap;

use rpfm_lib::schema::Schema;
use wce_audio::sound_db::table_rows;
use wce_vfs::files::Files;

use crate::eval::{SpeedTable, Speeds};

/// The speeds of every `main_units` key whose man entity is known (with the game's schema; empty without one): its mount's for a
/// unit that rides, and its man's under the key with [`crate::scene::DISMOUNTED`] added.
pub fn speed_table(files: &dyn Files) -> SpeedTable {
    let Some(schema) = files.game().and_then(wce_foundation::settings::rpfm_schema_path).and_then(|p| Schema::load(&p, None).ok()) else {
        return SpeedTable::new();
    };
    let num = |r: &HashMap<String, String>, c: &str| r.get(c).and_then(|v| v.trim().parse::<f32>().ok());
    let entities: HashMap<String, Speeds> = table_rows(&schema, files, "battle_entities_tables")
        .into_iter()
        .filter_map(|r| {
            let s = Speeds { walk: num(&r, "walk_speed")?, run: num(&r, "run_speed")?, charge: num(&r, "charge_speed")? };
            Some((r.get("key")?.clone(), s))
        })
        .collect();
    // A land unit's man entity, and its mount's when it rides: a mounted unit moves at its mount's speeds, dismounted at its man's.
    let mount_entity: HashMap<String, String> = table_rows(&schema, files, "mounts_tables")
        .into_iter()
        .filter_map(|r| Some((r.get("key")?.clone(), r.get("entity")?.clone())))
        .collect();
    let land: HashMap<String, (String, Option<String>)> = table_rows(&schema, files, "land_units_tables")
        .into_iter()
        .filter_map(|r| {
            let mount = r.get("mount").filter(|m| !m.is_empty()).and_then(|m| mount_entity.get(m)).cloned();
            Some((r.get("key")?.clone(), (r.get("man_entity")?.clone(), mount)))
        })
        .collect();
    let mut table = SpeedTable::new();
    for r in table_rows(&schema, files, "main_units_tables") {
        let (Some(unit), Some((man, mount))) = (r.get("unit"), r.get("land_unit").and_then(|l| land.get(l))) else { continue };
        let Some(&on_foot) = entities.get(man) else { continue };
        match mount.as_ref().and_then(|m| entities.get(m)) {
            Some(&riding) => {
                table.insert(unit.clone(), riding);
                table.insert(format!("{unit}{}", crate::scene::DISMOUNTED), on_foot);
            }
            None => table.insert(unit.clone(), on_foot),
        }
    }
    table
}
