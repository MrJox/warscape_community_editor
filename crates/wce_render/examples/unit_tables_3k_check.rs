//! Three Kingdoms' animation tables and what the units make of them:
//!
//! - Every table's fragments, put together by `include_tables` and `AnimationSet`, against the game's compiled table
//!   (`animations/database/battle/bin/<name>.bin`): the same slots, by their weapons and clips (the compiled ones have numbers for names).
//! - Every unit with a land unit plays a standing clip, mounted (his mount too) and dismounted, and shows a weapon in it when its
//!   definition has one (the heroes' have none: theirs come from their equipment).
//!
//! Exits 1 on a fault that isn't one of the game's own files ([`OLDER`], [`NO_DEFINITION`], [`SLINGERS`]).
//!
//!   cargo run --release -p wce_render --example unit_tables_3k_check      (the game folder: the settings or WCE_GAME; WCE_GAME_KEY=three_kingdoms)

use std::collections::BTreeMap;

use rpfm_lib::schema::Schema;
use wce_foundation::settings::{Settings, rpfm_schema_path};
use wce_render::unit_animation::{AnimationSet, UnitModel};
use wce_render::unit_catalog::UnitCatalog;
use wce_vfs::files::Files;
use wce_vfs::{Config, GameProfile, Vfs, normalize};

/// A table whose compiled file is older than its text, and the slots they differ in.
const OLDER: [(&str, usize); 1] = [("infantry_1h095bow_axe", 3)];

/// A unit whose definition the packs don't have.
const NO_DEFINITION: &str = "3k_dlc04_hero_fire_empress_he";

/// The men on the elephants: their only weapon is a sling (`weapon_4`), which their line hides, as the slingers' on foot; a prop of the
/// clip's metadata takes its place.
const SLINGERS: [&str; 2] = ["3k_dlc06_unit_fire_southern_elephants", "3k_dlc06_unit_fire_war_elephants"];

/// A slot: its weapons and clips.
type Slot = (u32, Vec<String>);

/// Reads the compiled tables.
struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn string(&mut self) -> Option<String> {
        let length = usize::from(u16::from_le_bytes(self.take()?));
        let (head, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(String::from_utf8_lossy(head).into_owned())
    }
}

/// A compiled table's rider's table on foot and its slots with a clip; `None` when it isn't one, to the last byte.
fn compiled(bytes: &[u8]) -> Option<(String, Vec<Slot>)> {
    let mut b = Bytes(bytes);
    if b.u32()? != 2 {
        return None;
    }

    let [_name, _mount, on_foot, _skeleton] = [b.string()?, b.string()?, b.string()?, b.string()?];
    let _flags: [u8; 2] = b.take()?;
    let mut slots = vec![];
    for _ in 0..b.u32()? {
        let _number_blend_weight: [u8; 12] = b.take()?;
        let weapons = b.u32()?;
        let _zero: [u8; 1] = b.take()?;
        let mut clips = vec![];
        for _ in 0..b.u32()? {
            clips.push(normalize(&b.string()?));
            let _metadata = [b.string()?, b.string()?];
        }

        if !clips.is_empty() {
            slots.push((weapons, clips));
        }
    }

    b.0.is_empty().then_some((on_foot, slots))
}

/// How many slots one list has more than the other, over both.
fn difference(a: &[Slot], b: &[Slot]) -> usize {
    let mut count: BTreeMap<&Slot, i64> = BTreeMap::new();
    a.iter().for_each(|s| *count.entry(s).or_default() += 1);
    b.iter().for_each(|s| *count.entry(s).or_default() -= 1);
    count.values().map(|n| n.unsigned_abs() as usize).sum()
}

fn main() -> Result<(), String> {
    let game = Settings::load_default().game_dir().ok_or("the game folder is not set (in the settings or WCE_GAME)")?;
    let vfs = Vfs::mount(&Config::new(game, GameProfile::from_env().clone())).map_err(|e| e.to_string())?;
    let schema = Schema::load(&rpfm_schema_path(vfs.profile()).ok_or("no rpfm schema")?, None).map_err(|e| e.to_string())?;
    let catalog = UnitCatalog::load(&vfs, &schema)?;
    let read = |p: &str| vfs.read(p).ok();
    let mut faults = vec![];

    let (mut slots, mut names) = (0, catalog.tables.keys().collect::<Vec<_>>());
    names.sort_unstable();
    for name in &names {
        let table = &catalog.tables[*name];
        let bytes = read(&normalize(&format!("animations/database/battle/bin/{name}.bin")));
        let Some((on_foot, theirs)) = bytes.as_deref().and_then(compiled) else {
            faults.push(format!("{name}: no compiled table"));
            continue;
        };

        // The compiler leaves out the clips that aren't there.
        let there = |clip: &String| vfs.exists(clip);
        let ours: Vec<Slot> = AnimationSet::load(&read, table)
            .slots
            .values()
            .map(|lines| {
                let clips = lines.iter().map(|l| normalize(&l.filename)).filter(there).collect();
                (u32::from(lines[0].equipment_display()), clips)
            })
            .filter(|(_, clips): &Slot| !clips.is_empty())
            .collect();
        slots += theirs.len();
        let (found, known) = (difference(&ours, &theirs), OLDER.iter().find(|(t, _)| t == name).map_or(0, |(_, n)| *n));
        if found != known || table.on_foot_table.as_deref().unwrap_or_default() != on_foot {
            faults.push(format!("{name}: {found} slots differ from the compiled table's {}", theirs.len()));
        }
    }

    println!("{} tables, {slots} slots with clips in the compiled ones", names.len());

    let mut played: BTreeMap<String, usize> = BTreeMap::new();
    let (mut units, mut riders, mut unarmed) = (0, 0, 0);
    for unit in catalog.units().into_iter().filter(|u| catalog.land_units.contains_key(*u)) {
        units += 1;
        let mut model = match UnitModel::load(&read, &catalog, unit, "", 1) {
            Ok(model) => model,
            Err(_) if unit == NO_DEFINITION => continue,
            Err(e) => {
                faults.push(format!("{unit}: {e}"));
                continue;
            }
        };
        let stands = |model: &UnitModel| {
            let slot = &model.man.segments[0].slot;
            (slot != "MISSING_ANIM").then(|| slot.clone())
        };
        let Some(slot) = stands(&model) else {
            faults.push(format!("{unit}: no standing clip"));
            continue;
        };
        *played.entry(slot).or_default() += 1;

        let parts = &model.man.parts().parts;
        let shown = &model.instances(0.0, false)[0].sources;
        if parts.iter().all(|p| p.weapons == 0) {
            unarmed += 1;
        } else if !SLINGERS.contains(&unit) && !shown.iter().flatten().any(|&p| parts[p].weapons != 0) {
            faults.push(format!("{unit}: none of his weapons shows"));
        }

        if let Some(mount) = &model.mount {
            riders += 1;
            if mount.segments.is_empty() {
                faults.push(format!("{unit}: his mount stands still"));
            }

            model.dismount(&read);
            if stands(&model).is_none_or(|slot| slot.starts_with("RIDER_")) {
                faults.push(format!("{unit}: no standing clip dismounted"));
            }
        }
    }

    println!("{units} units: {played:?}; {riders} of them ride and dismount; {unarmed} have no weapon in their definition");
    if units == 0 || names.is_empty() {
        faults.push("no tables or units: not Three Kingdoms?".to_owned());
    }

    faults.iter().for_each(|f| println!("FAIL {f}"));
    if faults.is_empty() { Ok(()) } else { Err(format!("{} faults", faults.len())) }
}
