//! Three Kingdoms' unit catalogue against the tables it is made of:
//!
//! - Every `unit_variants` row is listed with the look, scale and card it names, its definition, its man's animation table and, when he
//!   rides, the mount's table and definition.
//! - Every unit (`main_units`) has the men `land_units_templates` gives it, each with a row to wear, and each of them stands somewhere at
//!   every unit size.
//!
//! Exits 1 on a fault that isn't one of the game's own files ([`NO_DEFINITION`]). Nothing is drawn and no clip is read.
//!
//!   cargo run --release -p wce_render --example unit_catalogue_3k_check   (the game folder: the settings or WCE_GAME; WCE_GAME_KEY=three_kingdoms)

use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;

use rpfm_lib::files::{Decodeable, DecodeableExtraData, db::DB};
use rpfm_lib::schema::Schema;
use wce_foundation::settings::{Settings, rpfm_schema_path};
use wce_render::unit_catalog::{UnitCatalog, UnitMen, men_at_size, stands, variant_path};
use wce_vfs::files::Files as _;
use wce_vfs::{Config, GameProfile, Vfs};

/// A unit whose definition the packs don't have.
const NO_DEFINITION: &str = "3k_dlc04_hero_fire_empress_he";

type Row = HashMap<String, String>;

/// Every row of a table, by column name.
fn table(vfs: &Vfs, schema: &Schema, table: &str) -> Result<Vec<Row>, String> {
    let name = format!("{table}_tables");
    let mut out = vec![];
    for path in vfs.list(&format!("db/{name}/"), "") {
        let bytes = vfs.read(path).map_err(|e| e.to_string())?;
        let mut extra = DecodeableExtraData::default();
        extra.set_schema(Some(schema));
        extra.set_table_name(Some(&name));
        let db = DB::decode(&mut Cursor::new(bytes), &Some(extra)).map_err(|e| format!("{path}: {e}"))?;
        let fields = db.definition().fields_processed();
        for row in db.data().iter() {
            out.push(fields.iter().zip(row.iter()).map(|(f, c)| (f.name().to_owned(), c.data_to_string().to_string())).collect());
        }
    }

    Ok(out)
}

fn number(row: &Row, column: &str) -> f32 {
    row[column].parse().unwrap_or(0.0)
}

fn main() -> Result<(), String> {
    let game = Settings::load_default().game_dir().ok_or("the game folder is not set (in the settings or WCE_GAME)")?;
    let vfs = Vfs::mount(&Config::new(game, GameProfile::from_env().clone())).map_err(|e| e.to_string())?;
    let schema = Schema::load(&rpfm_schema_path(vfs.profile()).ok_or("no rpfm schema")?, None).map_err(|e| e.to_string())?;
    let catalog = UnitCatalog::load(&vfs, &schema)?;
    let rows = |name: &str| table(&vfs, &schema, name);
    let by = |name: &str, key: &str| -> Result<HashMap<String, Row>, String> {
        Ok(rows(name)?.into_iter().map(|r| (r[key].clone(), r)).collect())
    };
    let (looks, entities) = (by("variants", "variant_name")?, by("composed_entities", "key")?);
    let mut faults: Vec<String> = vec![];

    // The rows: a man each.
    let dressed = rows("unit_variants")?;
    let (mut resolved, mut riders, mut scaled, mut carded) = (0, 0, 0, 0);
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &dressed {
        let name = format!("{} {}", r["name"], r["faction"]);
        let found = catalog.entries.iter().find(|e| e.name == r["name"] && e.faction == r["faction"] && e.unit == r["composed_entity"]);
        let Some(entry) = found else {
            faults.push(format!("{name}: not listed"));
            continue;
        };
        // A siege engine's row dresses one of its crew.
        let Some(man) = &entry.man else {
            faults.push(format!("{name}: no man"));
            continue;
        };
        if let Some(look) = looks.get(&r["man_variant"]) {
            let (base, variation) = (number(look, "scale"), number(look, "scale_variation"));
            if entry.variant != look["variant_filename"] || entry.height_scale != base || entry.height_variation != variation {
                faults.push(format!("{name}: wears {} at {}", entry.variant, entry.height_scale));
            }
        } else {
            faults.push(format!("{name}: no variants row '{}'", r["man_variant"]));
        }

        if entry.card != r["unit_card"] {
            faults.push(format!("{name}: card '{}'", entry.card));
        }

        if !vfs.exists(&variant_path(&entry.variant)) && r["name"] != NO_DEFINITION {
            faults.push(format!("{name}: no definition '{}'", entry.variant));
        }

        for table in [&man.animation, &man.additional_animation] {
            if !table.is_empty() && !catalog.tables.contains_key(table) {
                faults.push(format!("{name}: no animation table '{table}'"));
            }
        }

        if man.animation.is_empty() {
            faults.push(format!("{name}: his man has no animation table"));
        }

        let mount = entities.get(&r["composed_entity"]).map_or("", |e| e["mount"].as_str());
        match &man.mount {
            Some(m) => {
                riders += 1;
                if !catalog.tables.contains_key(&m.animation) {
                    faults.push(format!("{name}: no animation table '{}' for his mount", m.animation));
                }

                if !vfs.exists(&variant_path(&m.variant)) {
                    faults.push(format!("{name}: no definition '{}' for his mount", m.variant));
                }
            }
            None if !mount.is_empty() => faults.push(format!("{name}: his mount '{mount}' isn't there")),
            None => {}
        }

        resolved += 1;
        *kinds.entry(entities.get(&r["composed_entity"]).map_or("", |e| e["personality_type"].as_str())).or_default() += 1;
        scaled += usize::from((entry.height_scale - 1.0).abs() > 1e-5);
        carded += usize::from(!entry.card.is_empty());
    }

    println!("{} unit_variants rows, {resolved} with a man: {kinds:?}", dressed.len());
    println!("{riders} ride, {scaled} have a scale of their own, {carded} name a card");

    // The units: who makes them up.
    let templates = rows("land_units_templates")?;
    let (mut units, mut men, mut engines) = (0, 0, 0);
    for main in rows("main_units")? {
        units += 1;
        let unit = &main["unit"];
        let Some(land) = catalog.land_units.get(unit) else {
            faults.push(format!("{unit}: no land unit"));
            continue;
        };
        let theirs: Vec<&Row> = templates.iter().filter(|t| t["land_unit"] == main["land_unit"]).collect();
        let (with_men, others): (Vec<&Row>, Vec<&Row>) =
            theirs.into_iter().partition(|t| !entities[&t["composed_entity"]]["man"].is_empty());
        engines += others.len();
        let mut expected: Vec<(&str, u32)> =
            with_men.iter().map(|t| (t["composed_entity"].as_str(), number(t, "num_composed_entities") as u32)).collect();
        let mut found: Vec<(&str, u32)> = land.men.iter().map(|m| (m.entity.as_str(), m.count)).collect();
        expected.sort_unstable();
        found.sort_unstable();
        if found != expected || found.is_empty() {
            faults.push(format!("{unit}: made up of {found:?}, not {expected:?}"));
        }

        for m in &land.men {
            men += 1;
            if !catalog.entry(&m.entity, "").is_some_and(|e| e.unit == m.entity) {
                faults.push(format!("{unit}: nothing to wear for {}", m.entity));
            }
        }

        if catalog.soldier(unit, "").is_none_or(|e| e.unit != land.men[0].entity) {
            faults.push(format!("{unit}: its soldiers aren't {}", land.men[0].entity));
        }

        for size in 0..=4 {
            let placed = stands(land, size);
            // A unit of no men (the civilians) is shown by one.
            let count = |k: usize| placed.iter().filter(|(who, _)| *who == k).count() as u32;
            let there = |(k, m): (usize, &UnitMen)| count(k) == m.at_size(size) && (count(k) > 0 || m.count == 0);
            let right = land.men.iter().enumerate().all(there) || land.num_men == 0;
            if !right || placed.len() as u32 != men_at_size(land, size) {
                faults.push(format!("{unit}: at size {size} {} men stand, not {}", placed.len(), men_at_size(land, size)));
            }
        }
    }

    let shown = |flag: &&String| vfs.exists(&variant_path(flag));
    println!("{} of {} factions' flags are in the packs", catalog.battle_flags.values().filter(shown).count(), catalog.battle_flags.len());
    println!("{units} units made up of {men} kinds of men; {engines} siege engines, not shown");
    let mut listed: Vec<usize> = catalog.rows.iter().map(|r| r.entry).collect();
    listed.sort_unstable();
    listed.dedup();
    if listed.len() != catalog.entries.len() || catalog.entries.len() != dressed.len() {
        faults.push(format!("{} of {} rows are listed", listed.len(), dressed.len()));
    }

    if units == 0 || dressed.is_empty() {
        faults.push("no units: not Three Kingdoms?".to_owned());
    }

    faults.iter().for_each(|f| println!("FAIL {f}"));
    if faults.is_empty() { Ok(()) } else { Err(format!("{} faults", faults.len())) }
}
