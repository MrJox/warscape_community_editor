//! What the DB says about a unit: its definitions by faction, its size, animation table, mount and colours. Read through rpfm_lib's DB tables, so
//! a mod's tables and files count.
//!
//! `unit_variants` (`unit`, `faction`, `variant`, sizes) is the list of units and gives the definition, by faction when a row names one: the game
//! doesn't find it by name. `main_units.land_unit` -> `land_units` (`man_animation`, `mount`) -> `mounts` (`animation`, `variant`). A whole unit:
//! `main_units` (`num_men`, `unit_scaling`), `land_units` (`rank_depth`, `spacing`) -> `unit_spacings`.
//!
//! Three Kingdoms' `unit_variants` dress a composed entity, one kind of man, and `land_units_templates` says which of them make up a unit
//! ([`Man`], [`UnitMen`]).
//!
//! A naval unit is a `main_units` row with `is_naval`: its `land_unit` is the men aboard (their `unit_variants` rows are under the land unit's key,
//! not the main unit's), its `naval_unit` -> `naval_units.ship` -> `ship_dbs` (`model`: a `models_naval` key, the ship's logic) and
//! `unit_variants_ships` (`unit`: the naval unit, `variant`: the ship's definition; Rome II has no such table: its definitions are named after
//! `ship_dbs.model`). A ship's logic is `models_naval`, which rpfm doesn't read
//! (`wce_formats::models_naval`); its oars `models_oars`; its weapons `naval_weapons` -> `models_entity_weapons`.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use rpfm_lib::files::db::DB;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use rpfm_lib::schema::Schema;
use wce_formats::anim_tables::{AnimationTable, include_tables, parse_table_three_kingdoms, parse_tables};
use wce_formats::models_naval::{self, ShipLogic};
use wce_formats::variant_mesh::{Alternative, VariantMesh, VariantMeshFile};
use wce_vfs::files::Files as _;
use wce_vfs::{Vfs, normalize};

/// One `unit_variants` row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnitEntry {
    /// The row's key (`name`): what `unit_variants_colours` names.
    pub name: String,
    pub unit: String,

    /// Empty: any faction.
    pub faction: String,
    pub variant: String,

    /// Three Kingdoms': its look's own (`variants.scale`, `scale_variation`).
    pub height_scale: f32,
    pub height_variation: f32,

    /// `unit_card`: its picture, `ui/units/icons/<card>.png` (`placeholder`, or empty: none).
    pub card: String,

    /// Three Kingdoms: who wears it. In the other games the men are the land unit's.
    pub man: Option<Man>,
}

/// Three Kingdoms: a `composed_entities` row, the man a `unit_variants` row dresses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Man {
    /// `mens.animation`.
    pub animation: String,

    /// A table laid over it, whose slots win (`mens.additional_animation`: a hero's own clips). Empty: none.
    pub additional_animation: String,

    /// What he rides, in this row's look (`unit_variants.mount_variant`).
    pub mount: Option<Mount>,

    /// `personality_type`: `none` (a soldier), `standard_bearer`, `officer`, `hero`, `strategist`.
    pub kind: String,

    /// The soldiers of a unit that shoots.
    pub shoots: bool,

    /// What is with him and not shown: his animal's look (`unit_variants.animal_variant`) or his siege engine (`composed_entities.engine`).
    /// Empty: nothing.
    pub beside: String,
}

/// Three Kingdoms: a `land_units_templates` row, the men of one kind in a unit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnitMen {
    /// Their composed entity: the [`UnitEntry::unit`] of their rows.
    pub entity: String,

    /// At the unit size 100 % (`ultra`).
    pub count: u32,

    /// The unit size setting changes their number.
    pub scales: bool,

    /// [`Man::kind`].
    pub kind: String,
    pub place: Place,
}

impl UnitMen {
    /// How many there are at the game's `gfx_unit_size`: 25, 50, 75, 100 (ultra) and 150 % (extreme), then the sizes of the dynasty mode (the
    /// executable's table; its custom battle screen shows the same percentages). **ASSUMPTION**: rounded to the nearest, and a kind never
    /// scaled away (the one officer of a captain's unit).
    pub fn at_size(&self, size: u32) -> u32 {
        const UNIT_SCALES: [f32; 8] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 5.0];
        let scaled = (self.count as f32 * UNIT_SCALES[size.min(7) as usize]).round() as u32;
        if self.scales { scaled.max(self.count.min(1)) } else { self.count }
    }

    /// `count` of them in words: `16 standard bearers`.
    pub fn label(&self, count: u32) -> String {
        let kind = if self.kind == "none" { "soldier".to_owned() } else { self.kind.replace('_', " ") };
        let plural = match (count, kind.as_str()) {
            (1, _) => "",
            (_, "hero") => "es",
            _ => "s",
        };
        format!("{count} {kind}{plural}")
    }
}

/// Where a [`UnitMen`] stands in his unit (`personality_location`; `no_override`: the land unit's `personalities_location`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// A soldier, and what neither column places.
    #[default]
    Ranks,

    /// `random`: here and there in the ranks.
    Among,
    Front,
    Middle,
}

/// A row of a list of units: an entry, under the unit its men are in.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitRow {
    pub unit: String,

    /// Three Kingdoms: the place in [`LandUnit::men`] of the entry's men; none for a row that no unit has.
    pub men: Option<usize>,

    /// Its place in [`UnitCatalog::entries`].
    pub entry: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LandUnit {
    pub man_animation: String,

    /// Its `land_units` key.
    pub land: String,
    pub mount: String,

    /// Three Kingdoms: who makes it up, its soldiers first (a hero's own unit: him). They have the animations and the mounts' looks.
    pub men: Vec<UnitMen>,

    /// The men at the largest unit size.
    pub num_men: u32,

    /// The game's unit size setting changes its men.
    pub scales: bool,

    /// Its ranks.
    pub rank_depth: u32,

    /// Metres between files and between ranks, in close formation.
    pub spacing: [f32; 2],

    /// `land_units_officers` key: its command group.
    pub officers: String,

    /// What it shoots (`primary_missile_weapon` -> `missile_weapons.default_projectile` -> `projectiles`), none for a melee unit.
    pub missile: Option<Missile>,
}

/// A `projectiles` row: how far and how a unit's missiles fly (what the sight points' ballistics read; `fixed_elevation`,
/// `trajectory_sight` and `high_air_resistance` are not read).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Missile {
    /// Metres.
    pub effective_range: f32,
    pub minimum_range: f32,

    /// Degrees.
    pub max_elevation: f32,

    /// Metres a second.
    pub muzzle_velocity: f32,

    /// The table's (negative: none given, the world's is used). Not in every game's table.
    pub gravity: f32,
}

/// A `battle_personalities` row: one man of a unit's command group, or a character. Three Kingdoms' table is empty: there it is a composed
/// entity that isn't a soldier.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Personality {
    /// `battle_animations_table` key.
    pub animation: String,

    /// `officer`, `standard_bearer`, `musician`.
    pub kind: String,
    pub variant: String,
}

/// A `land_units_officers` row: the men who lead a unit, `battle_personalities` keys. Three Kingdoms': the unit's men who aren't soldiers
/// ([`UnitMen`]), each kind once, a hero or strategist as its officer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandGroup {
    pub officers: Vec<String>,
    pub standard_bearers: Vec<String>,
    pub musicians: Vec<String>,

    /// `personality_location`: they stand before the front rank (else behind the last).
    pub front: bool,
}

impl CommandGroup {
    /// Every man of it, the officers first.
    pub fn men(&self) -> impl Iterator<Item = &String> {
        self.officers.iter().chain(&self.standard_bearers).chain(&self.musicians)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mount {
    pub animation: String,

    /// Three Kingdoms' `mounts` have none: it is the rider's row's ([`Man::mount`]).
    pub variant: String,

    /// Three Kingdoms: its look's own (`variants.scale`, `scale_variation`); 1 and 0 in the other games.
    pub scale: f32,
    pub scale_variation: f32,
}

/// A naval unit: a ship and the men aboard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavalUnit {
    /// The men's land unit: their `unit_variants` rows and [`UnitCatalog::land_units`] entry.
    pub land_unit: String,

    /// `naval_units`' key.
    pub naval_unit: String,

    /// `ship_dbs`' key.
    pub ship: String,

    /// `ship_dbs.model`: the `models_naval` row (the ship's decks, oars, weapon lines).
    pub model: String,

    /// `naval_units.category` (`light_ship`...).
    pub category: String,

    /// `naval_units.class` (`shp_mel`, `shp_mis`, `shp_art`, `shp_trn`, ...).
    pub class: String,
    pub primary_weapon: String,
    pub secondary_weapon: String,
}

/// A `models_oars` row: an oar kind's model (its port side's; the starboard one is beside it, `oar_right_`) and its clips.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OarModel {
    pub model: String,

    /// The row, port and starboard (`left_row`, `right_row`): one bone turning the oar about its middle, the oarlock.
    pub rows: [String; 2],
}

/// One `unit_variants_ships` row: a naval unit's ship, by faction when it names one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShipEntry {
    pub unit: String,

    /// Empty: any faction.
    pub faction: String,
    pub variant: String,
}

/// The tables.
#[derive(Clone, Debug, Default)]
pub struct UnitCatalog {
    pub entries: Vec<UnitEntry>,

    /// The entries as a list shows them: in their order; Three Kingdoms' under their units, a unit's men together.
    pub rows: Vec<UnitRow>,

    /// By main unit.
    pub land_units: HashMap<String, LandUnit>,
    pub mounts: HashMap<String, Mount>,

    /// By faction, what its men and ships wear: the colour group the game makes them ([`colour_group`]) from `faction_uniform_colours`
    /// (`empire.retail.dll` fn 0x10422cb0 for a battle's men), linear, as the shaders multiply them (**ASSUMPTION**: the tables' 0..255
    /// are sRGB). [`NO_COLOURS`] for a faction without a row; `factions`' own colours in a game without that table.
    pub colours: HashMap<String, [[f32; 3]; 4]>,

    /// By faction: `faction_uniform_colours`' primary, secondary and tertiary colours, linear as [`Self::colours`] (a ship's faction flag).
    pub uniform_colours: HashMap<String, [[f32; 3]; 3]>,

    /// By faction: its flags' folder (`factions.flags_path` without its `data/`: `ui/flags/<it>`, lower case).
    pub flags_paths: HashMap<String, String>,

    /// Three Kingdoms, by faction: the definition of the flag its standard bearers carry (`factions.battle_flag_path`, a `variants` row).
    pub battle_flags: HashMap<String, String>,

    /// `unit_variants_colours`: a unit's own colours, by (`unit_variants` row's name, faction, soldier type: `soldier`, `officer`,
    /// `standard_bearer`, `musician`), as [`Self::colours`]. They take the faction's place for that unit's men, not for their mounts
    /// ([`crate::unit_animation::UnitModel::mount_colours`]; vanilla Attila has 2 rows, TDD 57).
    pub unit_colours: HashMap<(String, String, String), [[f32; 3]; 4]>,
    pub tables: HashMap<String, AnimationTable>,

    /// By main unit.
    pub naval_units: HashMap<String, NavalUnit>,
    pub ships: Vec<ShipEntry>,

    /// `models_naval`, by key.
    pub ship_logic: HashMap<String, Arc<ShipLogic>>,

    /// `models_oars`, by kind.
    pub oars: HashMap<String, OarModel>,

    /// `naval_weapons`: a weapon's model (`models_entity_weapons`: the first piece, intact, LOD 1, in its logic file's folder).
    pub naval_weapons: HashMap<String, String>,

    /// `battle_personalities`, by key.
    pub personalities: HashMap<String, Personality>,

    /// `land_units_officers`, by key.
    pub command: HashMap<String, CommandGroup>,

    /// The generals' battle variants (`agent_uniforms.battle_filename`), each once, sorted.
    pub uniforms: Vec<String>,

    /// By model, the animation table of a mount that wears it ([`Self::mount_table`]).
    mounted: OnceLock<HashMap<String, String>>,
}

impl UnitCatalog {
    /// The animation table of the mounts that wear a model: some name no skeleton in their file (a mod's wargs), only the table does. The
    /// mounts' definitions are read the first time.
    pub fn mount_table(&self, read: &dyn Fn(&str) -> Option<Vec<u8>>, model: &str) -> Option<&String> {
        let mounted = self.mounted.get_or_init(|| {
            let mut mounts: Vec<_> = self.mounts.iter().filter(|(_, m)| self.tables.contains_key(&m.animation)).collect();
            mounts.sort_by_key(|(key, _)| *key);
            let mut out = HashMap::new();
            for (_, m) in mounts {
                let (mut seen, mut pending) = (HashSet::new(), vec![normalize(&variant_path(&m.variant))]);
                while let Some(path) = pending.pop() {
                    if seen.insert(path.clone())
                        && let Some(file) = read(&path).and_then(|b| VariantMeshFile::parse(b).ok())
                    {
                        worn_models(&file.root, &mut |model| _ = out.entry(model).or_insert_with(|| m.animation.clone()), &mut pending);
                    }
                }
            }

            out
        });
        mounted.get(&normalize(model))
    }
}

/// The models a definition names, and the files it references.
fn worn_models(mesh: &VariantMesh, model: &mut impl FnMut(String), files: &mut Vec<String>) {
    if let Some(m) = mesh.model.as_deref().filter(|m| !m.trim().is_empty()) {
        model(normalize(m));
    }

    for a in mesh.slots.iter().flat_map(|s| &s.alternatives) {
        match a {
            Alternative::Mesh(m) => worn_models(m, model, files),
            Alternative::Reference { definition, .. } => files.push(normalize(definition)),
        }
    }
}

/// The rows of a table, every file of it, the columns as text, in `columns`' order. A key that comes twice keeps the first: the packs are read
/// in priority order only per file, which is what a mod overriding a table's rows expects of the file order.
fn rows(vfs: &Vfs, schema: &Schema, table: &str, columns: &[&str]) -> Result<Vec<Vec<String>>, String> {
    rows_with(vfs, schema, table, columns, &[])
}

/// [`rows`] with `optional` columns after `columns`, empty in the tables whose version lacks them.
fn rows_with(vfs: &Vfs, schema: &Schema, table: &str, columns: &[&str], optional: &[&str]) -> Result<Vec<Vec<String>>, String> {
    let name = format!("{table}_tables");
    let mut out = vec![];
    for path in vfs.list(&format!("db/{name}/"), "") {
        let bytes = vfs.read(path).map_err(|e| e.to_string())?;
        let mut extra = DecodeableExtraData::default();
        extra.set_schema(Some(schema));
        extra.set_table_name(Some(&name));
        let db = DB::decode(&mut Cursor::new(bytes), &Some(extra)).map_err(|e| format!("{path}: {e}"))?;
        let at = columns
            .iter()
            .map(|c| db.column_position_by_name(c).ok_or(format!("{path}: no column '{c}'")))
            .collect::<Result<Vec<_>, _>>()?;
        let maybe: Vec<Option<usize>> = optional.iter().map(|c| db.column_position_by_name(c)).collect();
        out.extend(db.data().iter().map(|row| {
            let cell = |k: usize| row[k].data_to_string().to_string();
            at.iter().map(|&k| cell(k)).chain(maybe.iter().map(|k| k.map(cell).unwrap_or_default())).collect::<Vec<_>>()
        }));
    }

    Ok(out)
}

/// Rows by their first column. A key that comes twice keeps its first row (see [`rows`]).
fn first_by_key<T>(rows: Vec<Vec<String>>, value: impl Fn(&[String]) -> T) -> HashMap<String, T> {
    let mut out = HashMap::new();
    for r in rows {
        out.entry(r[0].clone()).or_insert_with(|| value(&r));
    }
    out
}

fn srgb_to_linear(byte: f32) -> f32 {
    let v = byte / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// `RRGGBB`, with or without its `#`, as linear colour; black when it isn't one.
pub(crate) fn hex_colour(text: &str) -> [f32; 3] {
    let text = text.trim().trim_start_matches('#');
    std::array::from_fn(|i| {
        text.get(i * 2..i * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).map_or(0.0, |b| srgb_to_linear(f32::from(b)))
    })
}

/// What a faction without colours draws in: magenta, the game's (fn 0x10422cb0 starts from it).
pub const NO_COLOURS: [[f32; 3]; 4] = [[1.0, 0.0, 1.0]; 4];

/// A colour group from a table row's primary, secondary and tertiary: the fourth is the primary again (fn 0x10422cb0).
pub fn colour_group([primary, secondary, tertiary]: [[f32; 3]; 3]) -> [[f32; 3]; 4] {
    [primary, secondary, tertiary, primary]
}

impl UnitCatalog {
    /// Reads the tables and every `animation_tables` file.
    ///
    /// # Errors
    ///
    /// Returns what could not be read: a table, or a column the schema doesn't have.
    pub fn load(vfs: &Vfs, schema: &Schema) -> Result<Self, String> {
        let mut c = Self::default();
        let tk = vfs.profile().key == "three_kingdoms";
        if !tk {
            for r in rows_with(
                vfs,
                schema,
                "unit_variants",
                &["unit", "faction", "variant", "height_scale", "height_variation"],
                &["name", "unit_card"],
            )? {
                let number = |s: &String| s.trim().parse().unwrap_or(0.0);
                c.entries.push(UnitEntry {
                    height_scale: number(&r[3]),
                    height_variation: number(&r[4]),
                    name: r[5].clone(),
                    card: r[6].clone(),
                    unit: r[0].clone(),
                    faction: r[1].clone(),
                    variant: r[2].clone(),
                    man: None,
                });
            }
        }

        let number = |s: &String| s.trim().parse::<f32>().unwrap_or(0.0);
        let spacings: HashMap<String, [f32; 2]> =
            rows(vfs, schema, "unit_spacings", &["key", "close_formation_spacing_horizontal", "close_formation_spacing_vertical"])?
                .into_iter()
                .map(|r| (r[0].clone(), [number(&r[1]), number(&r[2])]))
                .collect();
        // What the missile units shoot; a game whose tables lack a column has none.
        let projectiles: HashMap<String, Missile> = rows_with(
            vfs,
            schema,
            "projectiles",
            &["key", "effective_range", "minimum_range", "max_elevation", "muzzle_velocity"],
            &["gravity"],
        )
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            let missile = Missile {
                effective_range: number(&r[1]),
                minimum_range: number(&r[2]),
                max_elevation: number(&r[3]),
                muzzle_velocity: number(&r[4]),
                gravity: if r[5].trim().is_empty() { -1.0 } else { number(&r[5]) },
            };
            (r[0].clone(), missile)
        })
        .collect();
        let weapons: HashMap<String, String> = rows(vfs, schema, "missile_weapons", &["key", "default_projectile"])
            .unwrap_or_default()
            .into_iter()
            .map(|r| (r[0].clone(), r[1].clone()))
            .collect();
        // The first row of a key counts, as everywhere here: a project's own. Three Kingdoms' land units have no `man_animation` or `mount` (their
        // men have: below).
        let columns = ["key", "rank_depth", "spacing", "man_animation", "mount", "officers", "primary_missile_weapon"];
        let (needed, optional) = columns.split_at(if tk { 3 } else { 5 });
        let mut land: HashMap<String, LandUnit> = HashMap::new();
        for r in rows_with(vfs, schema, "land_units", needed, optional)? {
            land.entry(r[0].clone()).or_insert_with(|| LandUnit {
                land: r[0].clone(),
                man_animation: r[3].clone(),
                mount: r[4].clone(),
                rank_depth: number(&r[1]) as u32,
                spacing: spacings.get(&r[2]).copied().unwrap_or_default(),
                officers: r[5].clone(),
                missile: weapons.get(&r[6]).and_then(|p| projectiles.get(p)).cloned(),
                ..LandUnit::default()
            });
        }

        if tk {
            c.read_men(vfs, schema, &mut land)?;
        }

        // `naval_units` (key, ship, category, primary and secondary weapon) and `ship_dbs` (key, model).
        let naval: HashMap<String, Vec<String>> = rows_with(
            vfs,
            schema,
            "naval_units",
            &["key", "ship", "category", "primary_naval_weapon", "secondary_naval_weapon"],
            &["class"],
        )?
        .into_iter()
        .map(|r| (r[0].clone(), r))
        .collect();
        let ship_models: HashMap<String, String> =
            rows(vfs, schema, "ship_dbs", &["key", "model"])?.into_iter().map(|r| (r[0].clone(), r[1].clone())).collect();

        // Attila's table has no `unit_scaling`: there, everything scales.
        let truth = |s: &str| matches!(s.trim(), "true" | "1");
        // Three Kingdoms' has no `num_men` either: its men are counted.
        let columns = ["unit", "land_unit", "num_men", "unit_scaling", "is_naval", "naval_unit"];
        let (needed, optional) = columns.split_at(if tk { 2 } else { 3 });
        for r in rows_with(vfs, schema, "main_units", needed, optional)? {
            if let Some(l) = land.get(&r[1]) {
                let num_men = if tk { l.num_men } else { number(&r[2]) as u32 };
                let row = LandUnit { num_men, scales: !matches!(r[3].trim(), "false" | "0"), ..l.clone() };
                c.land_units.entry(r[0].clone()).or_insert(row.clone());

                // The men aboard are found by their land unit.
                if truth(&r[4]) {
                    c.land_units.entry(r[1].clone()).or_insert(row);
                }
            }

            if truth(&r[4])
                && let Some(n) = naval.get(&r[5])
            {
                c.naval_units.entry(r[0].clone()).or_insert_with(|| NavalUnit {
                    land_unit: r[1].clone(),
                    naval_unit: r[5].clone(),
                    ship: n[1].clone(),
                    model: ship_models.get(&n[1]).cloned().unwrap_or_default(),
                    category: n[2].clone(),
                    class: n[5].clone(),
                    primary_weapon: n[3].clone(),
                    secondary_weapon: n[4].clone(),
                });
            }
        }

        for r in rows(vfs, schema, "unit_variants_ships", &["unit", "faction", "variant"])? {
            c.ships.push(ShipEntry { unit: r[0].clone(), faction: r[1].clone(), variant: r[2].clone() });
        }

        // Rome II has no `unit_variants_ships`: a ship's definition is named after its `ship_dbs.model` (`pel_three.variantmeshdefinition`,
        // every one of its 49 models has one). Each naval unit takes its ship's, for every faction.
        if c.ships.is_empty() {
            let mut seen = std::collections::HashSet::new();
            for n in naval.values() {
                let Some(model) = ship_models.get(&n[1]).filter(|m| !m.is_empty()) else { continue };
                if seen.insert(n[0].clone()) && vfs.exists(&variant_path(&model.to_lowercase())) {
                    c.ships.push(ShipEntry { unit: n[0].clone(), faction: String::new(), variant: model.to_lowercase() });
                }
            }

            c.ships.sort_by(|a, b| a.unit.cmp(&b.unit));
        }

        for path in vfs.list("db/models_naval_tables/", "") {
            let table = models_naval::decode(&vfs.read(path).map_err(|e| e.to_string())?).map_err(|e| format!("{path}: {e}"))?;
            for row in table.rows {
                c.ship_logic.entry(row.key.clone()).or_insert_with(|| Arc::new(row));
            }
        }

        for r in rows(vfs, schema, "models_oars", &["key", "rigid_model", "left_row", "right_row"])? {
            c.oars.entry(r[0].clone()).or_insert_with(|| OarModel { model: normalize(&r[1]), rows: [normalize(&r[2]), normalize(&r[3])] });
        }

        // `logic_file` is `<folder>/<model>.meta_data`; the model's pieces beside it, `<model>_piece01_destruct01_lod01.rigid_model_v2`.
        let weapon_models: HashMap<String, String> = rows(vfs, schema, "models_entity_weapons", &["key", "logic_file", "model_file"])?
            .into_iter()
            .map(|r| {
                let logic = normalize(&r[1]);
                let folder = logic.rsplit_once('/').map_or("", |(f, _)| f);
                (r[0].clone(), format!("{folder}/{}_piece01_destruct01_lod01.rigid_model_v2", r[2].to_lowercase()))
            })
            .collect();
        for r in rows(vfs, schema, "naval_weapons", &["key", "models_entity_weaponry"])? {
            if let Some(model) = weapon_models.get(&r[1]) {
                c.naval_weapons.entry(r[0].clone()).or_insert_with(|| model.clone());
            }
        }

        // Three Kingdoms' mounts have no `variant` ([`Mount::variant`]).
        let columns = ["key", "animation", "variant"];
        let (needed, optional) = columns.split_at(if tk { 2 } else { 3 });
        for r in rows_with(vfs, schema, "mounts", needed, optional)? {
            c.mounts.entry(r[0].clone()).or_insert(Mount {
                animation: r[1].clone(),
                variant: r[2].clone(),
                scale: 1.0,
                scale_variation: 0.0,
            });
        }

        for r in rows_with(vfs, schema, "factions", &["key"], &["flags_path"])? {
            let path = r[1].replace('\\', "/").to_lowercase();
            // Rome 2's name the data folder: `data/ui/flags/rome`.
            c.flags_paths.entry(r[0].clone()).or_insert_with(|| path.trim_matches('/').trim_start_matches("data/").to_owned());
        }

        let columns = ["primary_colour_hex", "secondary_colour_hex", "tertiary_colour_hex"];
        for r in rows_with(vfs, schema, "faction_uniform_colours", &["faction_name"], &columns)? {
            c.uniform_colours.entry(r[0].clone()).or_insert([hex_colour(&r[1]), hex_colour(&r[2]), hex_colour(&r[3])]);
        }

        // rpfm_lib merges each colour's three columns into one, `RRGGBB`.
        for r in rows(vfs, schema, "factions", &["key", "primary_colour_hex", "secondary_colour_hex", "uniform_colour_hex"])? {
            let colours = match c.uniform_colours.get(&r[0]) {
                Some(row) => colour_group(*row),
                None if c.uniform_colours.is_empty() => colour_group([hex_colour(&r[1]), hex_colour(&r[2]), hex_colour(&r[3])]),
                None => NO_COLOURS,
            };
            c.colours.entry(r[0].clone()).or_insert(colours);
        }

        // Optional: a version of the table without the merged hex columns (rpfm's) is left out.
        let columns = ["unit_variant", "faction", "soldier_type", "primary_colour_hex", "secondary_colour_hex", "tertiary_colour_hex"];
        if let Ok(own) = rows(vfs, schema, "unit_variants_colours", &columns) {
            for r in own {
                let colours = colour_group([hex_colour(&r[3]), hex_colour(&r[4]), hex_colour(&r[5])]);
                c.unit_colours.entry((r[0].clone(), r[1].clone(), r[2].clone())).or_insert(colours);
            }
        }

        // The command groups and the characters: optional, a game or mod without them shows the soldiers alone.
        if let Ok(rows) = rows(vfs, schema, "battle_personalities", &["key", "man_animations_table", "type", "variant"]) {
            for r in rows {
                c.personalities.entry(r[0].clone()).or_insert(Personality {
                    animation: r[1].clone(),
                    kind: r[2].clone(),
                    variant: r[3].clone(),
                });
            }
        }

        let columns = ["key", "officer_1", "officer_2", "standard_bearer_1", "standard_bearer_2", "musician_1", "musician_2"];
        if let Ok(rows) = rows_with(vfs, schema, "land_units_officers", &columns, &["personality_location"]) {
            for r in rows {
                let some = |a: &String, b: &String| [a, b].into_iter().filter(|k| !k.is_empty()).cloned().collect::<Vec<_>>();
                c.command.entry(r[0].clone()).or_insert(CommandGroup {
                    officers: some(&r[1], &r[2]),
                    standard_bearers: some(&r[3], &r[4]),
                    musicians: some(&r[5], &r[6]),
                    front: r[7].trim() != "back",
                });
            }
        }

        if let Ok(rows) = rows(vfs, schema, "agent_uniforms", &["battle_filename"]) {
            c.uniforms = rows.into_iter().map(|r| r[0].trim().to_owned()).filter(|v| !v.is_empty() && v != ".").collect();
            c.uniforms.sort_unstable();
            c.uniforms.dedup();
        }

        // Three Kingdoms' tables: JSON, a table a file.
        for path in vfs.list("animations/database/battle/tables/", ".txt") {
            let text = String::from_utf8_lossy(&vfs.read(path).map_err(|e| e.to_string())?).into_owned();
            let table = parse_table_three_kingdoms(&text).ok_or_else(|| format!("{path}: not an animation table"))?;
            c.tables.entry(table.name.clone()).or_insert(table);
        }

        include_tables(&mut c.tables);

        c.rows = c.list();
        for path in vfs.list("animations/animation_tables/", ".txt") {
            let text = String::from_utf8_lossy(&vfs.read(path).map_err(|e| e.to_string())?).into_owned();
            for table in parse_tables(&text).ok_or_else(|| format!("{path}: not an animation table"))? {
                c.tables.entry(table.name.clone()).or_insert(table);
            }
        }

        Ok(c)
    }

    /// Three Kingdoms' men: the entries, each with its man, then `land`'s units made up of them, their command groups with it.
    fn read_men(&mut self, vfs: &Vfs, schema: &Schema, land: &mut HashMap<String, LandUnit>) -> Result<(), String> {
        let number = |s: &String| s.trim().parse::<f32>().unwrap_or(0.0);
        // A `variants` row's file is another name (`3k_dlc04_unit_fire_imperial_lancer_cavalry` ->
        // `mh_unit_fire_imperial_lancer_cavalry.variantmeshdefinition`): an entry's variant is the file's.
        let columns = ["variant_name", "variant_filename", "scale", "scale_variation"];
        let looks = first_by_key(rows(vfs, schema, "variants", &columns)?, |r| (r[1].clone(), number(&r[2]), number(&r[3])));
        let look = |name: &String| {
            let (file, scale, variation) = looks.get(name).cloned().unwrap_or((String::new(), 1.0, 0.0));
            (if file.is_empty() { name.clone() } else { file }, scale, variation)
        };

        let mens =
            first_by_key(rows(vfs, schema, "mens", &["key", "animation", "additional_animation"])?, |r| (r[1].clone(), r[2].clone()));
        let mounts = first_by_key(rows(vfs, schema, "mounts", &["key", "animation"])?, |r| r[1].clone());
        let entities = first_by_key(rows(vfs, schema, "composed_entities", &["key", "man", "mount", "personality_type", "engine"])?, |r| {
            r[1..].to_vec()
        });

        let locations = first_by_key(rows(vfs, schema, "land_units", &["key", "personalities_location"])?, |r| r[1].clone());
        let columns = ["land_unit", "composed_entity", "num_composed_entities", "personality_location", "scale_num_composed_entities"];
        let mut engines: Vec<(String, String)> = vec![];
        for r in rows(vfs, schema, "land_units_templates", &columns)? {
            let (Some(unit), Some([man, _, kind, _])) = (land.get_mut(&r[0]), entities.get(&r[1]).map(Vec::as_slice)) else { continue };
            if man.is_empty() {
                engines.push((r[0].clone(), r[1].clone()));
            } else if !unit.men.iter().any(|m| m.entity == r[1]) {
                let location = if r[3] == "no_override" { locations.get(&r[0]).map_or("", String::as_str) } else { r[3].as_str() };
                let place = match location {
                    _ if kind == "none" => Place::Ranks,
                    "random" => Place::Among,
                    "front" => Place::Front,
                    "middle" => Place::Middle,
                    _ => Place::Ranks,
                };
                let scales = matches!(r[4].trim(), "true" | "1");
                unit.men.push(UnitMen { entity: r[1].clone(), count: number(&r[2]) as u32, scales, kind: kind.clone(), place });
            }
        }

        let leads = |kind: &str| matches!(kind, "hero" | "strategist");
        let mut shooters = std::collections::HashSet::new();
        for (key, unit) in land.iter_mut() {
            unit.men.sort_by_key(|m| m.kind != "none");
            unit.num_men = unit.men.iter().map(|m| m.count).sum();
            let Some((soldiers, others)) = unit.men.split_first() else { continue };
            unit.mount = entities[&soldiers.entity][1].clone();
            // A general's unit shoots with his weapon, not his bodyguards'.
            if unit.missile.is_some() && !others.iter().any(|m| leads(&m.kind)) {
                shooters.insert(soldiers.entity.clone());
            }

            let (bearers, officers): (Vec<&UnitMen>, Vec<&UnitMen>) = others.iter().partition(|m| m.kind == "standard_bearer");
            let names = |men: &[&UnitMen]| men.iter().map(|m| m.entity.clone()).collect();
            unit.officers.clone_from(key);
            self.command.insert(
                key.clone(),
                CommandGroup {
                    officers: names(&officers),
                    standard_bearers: names(&bearers),
                    musicians: vec![],
                    front: officers.iter().all(|m| m.place != Place::Middle),
                },
            );
        }

        let columns = ["name", "faction", "composed_entity", "man_variant", "mount_variant", "animal_variant", "unit_card"];
        let dressed = rows(vfs, schema, "unit_variants", &columns)?;
        for r in rows(vfs, schema, "factions", &["key", "battle_flag_path"])? {
            if looks.contains_key(&r[1]) {
                self.battle_flags.entry(r[0].clone()).or_insert_with(|| look(&r[1]).0);
            }
        }

        // One hero's row (`3k_cp01_hero_water_pang_tong`) names no look for his mount: it is another rider's of the same.
        let mut others: HashMap<&String, &String> = HashMap::new();
        for r in dressed.iter().filter(|r| !r[4].is_empty()) {
            if let Some(e) = entities.get(&r[2]) {
                others.entry(&e[1]).or_insert(&r[4]);
            }
        }

        for r in &dressed {
            // A siege engine has no man: its row names its crew's look, and one of them wears it.
            let crew = engines.iter().find(|(_, engine)| *engine == r[2]).and_then(|(unit, _)| land.get(unit)?.men.first());
            let entity = entities.get(crew.map_or(&r[2], |m| &m.entity)).cloned().unwrap_or_default();
            let man = <[String; 4]>::try_from(entity).ok().map(|[man, mount, kind, _]| {
                let (animation, additional_animation) = mens.get(&man).cloned().unwrap_or_default();
                let ridden = || {
                    let (variant, scale, scale_variation) = look(if r[4].is_empty() { *others.get(&mount)? } else { &r[4] });
                    Some(Mount { animation: mounts.get(&mount)?.clone(), variant, scale, scale_variation })
                };
                let engine = entities.get(&r[2]).map(|e| &e[3]);
                let beside = [Some(&r[5]), engine].into_iter().flatten().find(|b| !b.is_empty()).cloned().unwrap_or_default();
                Man { animation, additional_animation, mount: ridden(), kind, shoots: shooters.contains(&r[2]), beside }
            });

            let (variant, height_scale, height_variation) = look(&r[3]);
            if let Some(m) = man.as_ref().filter(|m| m.kind != "none") {
                let personality = Personality { animation: m.animation.clone(), kind: m.kind.clone(), variant: variant.clone() };
                self.personalities.entry(r[2].clone()).or_insert(personality);
            }

            let [name, unit, faction] = [&r[0], &r[2], &r[1]].map(String::clone);
            let card = r[6].clone();
            self.entries.push(UnitEntry { name, unit, faction, variant, height_scale, height_variation, card, man });
        }

        Ok(())
    }

    /// [`Self::rows`].
    fn list(&self) -> Vec<UnitRow> {
        let mut rows = vec![];
        let mut listed = vec![false; self.entries.len()];
        let mut units: Vec<&String> = self.land_units.keys().collect();
        units.sort_unstable();
        for unit in units {
            for (men, m) in self.land_units[unit].men.iter().enumerate() {
                for (entry, _) in self.entries.iter().enumerate().filter(|(_, e)| e.unit == m.entity) {
                    listed[entry] = true;
                    rows.push(UnitRow { unit: unit.clone(), men: Some(men), entry });
                }
            }
        }

        let left = (0..self.entries.len()).filter(|&k| !listed[k]);
        rows.extend(left.map(|entry| UnitRow { unit: self.entries[entry].unit.clone(), men: None, entry }));
        rows
    }

    /// A unit's row: the faction's when it has one, else the row of any faction, else the first. A Three Kingdoms unit without a row of its
    /// name has its soldiers'.
    pub fn entry(&self, unit: &str, faction: &str) -> Option<&UnitEntry> {
        let find = |unit: &str| {
            let of_unit = || self.entries.iter().filter(|e| e.unit == unit);
            of_unit().find(|e| e.faction == faction).or_else(|| of_unit().find(|e| e.faction.is_empty())).or_else(|| of_unit().next())
        };
        find(unit).or_else(|| find(&self.land_units.get(unit)?.men.first()?.entity))
    }

    /// The row a unit's soldiers wear. It is [`Self::entry`] but for the few units of Three Kingdoms whose officer has the unit's name.
    pub fn soldier(&self, unit: &str, faction: &str) -> Option<&UnitEntry> {
        let men = self.land_units.get(unit).and_then(|l| l.men.first());
        self.entry(men.map_or(unit, |m| &m.entity), faction)
    }

    /// What the men of a row ride; none on foot.
    pub fn mount_of<'a>(&'a self, entry: &'a UnitEntry) -> Option<&'a Mount> {
        match &entry.man {
            Some(man) => man.mount.as_ref(),
            None => self.mounts.get(&self.land_units.get(&entry.unit)?.mount),
        }
    }

    /// The tables have a man for the row.
    pub fn has_man(&self, entry: &UnitEntry) -> bool {
        entry.man.is_some() || self.land_units.contains_key(&entry.unit)
    }

    /// The table a man animates from: `table` with the fragments of `additional` ([`Man::additional_animation`]) after its own; of a man
    /// `on_foot`, the ones both name for it. **ASSUMPTION**: a slot that `additional` disables is gone, as it is between the fragments of
    /// a table; the game's own choice between the two isn't traced. None: no such table.
    pub fn man_table(&self, table: &str, additional: &str, on_foot: bool) -> Option<AnimationTable> {
        let find = |name: &str| {
            let own = self.tables.get(name)?;
            own.on_foot_table.as_ref().filter(|_| on_foot).and_then(|t| self.tables.get(t)).or(Some(own))
        };
        let mut whole = find(table)?.clone();
        if let Some(over) = find(additional) {
            whole.fragments.extend_from_slice(&over.fragments);
        }

        Some(whole)
    }

    /// The colours a unit's soldier wears for `faction`: the unit's own (`unit_variants_colours`), else the faction's.
    pub fn colours_of(&self, entry: &UnitEntry, faction: &str) -> Option<[[f32; 3]; 4]> {
        self.colours_as(entry, faction, "soldier")
    }

    /// [`Self::colours_of`] for a kind of man (`soldier`, `officer`, `standard_bearer`, `musician`): the unit's own for him and
    /// the faction, else for him and any faction (a row without one), else the faction's (the game's order, fn 0x10422cb0).
    pub fn colours_as(&self, entry: &UnitEntry, faction: &str, kind: &str) -> Option<[[f32; 3]; 4]> {
        // Three Kingdoms' rows name no kind: a kind of man has a unit variant of his own.
        let kind = if entry.man.is_some() { "" } else { kind };
        let own = |f: &str| self.unit_colours.get(&(entry.name.clone(), f.to_owned(), kind.to_owned())).copied();
        own(faction).or_else(|| own("")).or_else(|| self.colours.get(faction).copied())
    }

    /// A naval unit's ship (`naval_unit` is `naval_units`' key): the faction's row when it has one, else the row of any faction, else the first.
    pub fn ship_entry(&self, naval_unit: &str, faction: &str) -> Option<&ShipEntry> {
        let of_unit = || self.ships.iter().filter(|e| e.unit == naval_unit);
        of_unit().find(|e| e.faction == faction).or_else(|| of_unit().find(|e| e.faction.is_empty())).or_else(|| of_unit().next())
    }

    /// The naval units with a ship to show, sorted.
    pub fn naval(&self) -> Vec<&str> {
        let mut units: Vec<&str> =
            self.naval_units.iter().filter(|(_, n)| self.ship_entry(&n.naval_unit, "").is_some()).map(|(k, _)| k.as_str()).collect();
        units.sort_unstable();
        units
    }

    /// A unit's command group (`main_units` key); none when it has none.
    pub fn command_of(&self, unit: &str) -> Option<&CommandGroup> {
        self.command.get(&self.land_units.get(unit)?.officers).filter(|g| g.men().next().is_some())
    }

    /// The units, each once, sorted: the ones with rows of their own, and Three Kingdoms' whose men have them.
    pub fn units(&self) -> Vec<&str> {
        let mut units: Vec<&str> = self.entries.iter().map(|e| e.unit.as_str()).collect();
        units.extend(self.land_units.iter().filter(|(_, l)| !l.men.is_empty()).map(|(k, _)| k.as_str()));
        units.sort_unstable();
        units.dedup();
        units
    }

    /// The units that shoot (a missile weapon with a projectile), sorted.
    pub fn missile_units(&self) -> Vec<&str> {
        let mut units: Vec<&str> = self.land_units.iter().filter(|(_, l)| l.missile.is_some()).map(|(k, _)| k.as_str()).collect();
        units.sort_unstable();
        units
    }
}

/// The men of a unit of `num_men` at the game's `gfx_unit_size` (0 small .. 3 ultra): the table's men times 0.35, 0.5, 0.75 or 1.0, rounded
/// to the nearest (Linux `EMPIRECOMMON::unit_scales`, `EMPIRE::calculate_num_men_in_unit`). Three Kingdoms': [`UnitMen::at_size`] of each kind.
pub fn men_at_size(unit: &LandUnit, size: u32) -> u32 {
    if !unit.men.is_empty() {
        return unit.men.iter().map(|m| m.at_size(size)).sum::<u32>().max(1);
    }

    const UNIT_SCALES: [f32; 4] = [0.35, 0.5, 0.75, 1.0];
    let men = unit.num_men.max(1);
    if !unit.scales {
        return men;
    }

    ((men as f32 * UNIT_SCALES[size.min(3) as usize] + 0.5).floor() as u32).max(1)
}

/// Where the men of a unit stand: `(x, z)` in metres, about its middle, the front rank towards +z, where it faces. `ranks` ranks of equal files, the
/// last short and centred. The close formation of the tables; **ASSUMPTION**: the game's deployment isn't traced.
/// The ranks of `men` stood in a line `width` wide (metres; files `file_spacing` apart): as many men a rank as the width holds, the
/// rest in ranks behind (a battle's `goto_location_angle_width`).
pub fn ranks_for_width(men: u32, width: f32, file_spacing: f32) -> u32 {
    let spacing = if file_spacing > 0.01 { file_spacing } else { 1.1 };
    let files = ((width.max(0.0) / spacing).floor() as u32 + 1).clamp(1, men.max(1));
    men.max(1).div_ceil(files)
}

pub fn formation(men: u32, ranks: u32, spacing: [f32; 2]) -> Vec<[f32; 2]> {
    let ranks = ranks.clamp(1, men.max(1));
    let files = men.div_ceil(ranks);
    let mut out = Vec::with_capacity(men as usize);
    for k in 0..men {
        let (rank, file) = (k / files, k % files);
        let in_rank = (men - rank * files).min(files);
        let x = (file as f32 - (in_rank - 1) as f32 * 0.5) * spacing[0];
        let z = ((ranks - 1) as f32 * 0.5 - rank as f32) * spacing[1];
        out.push([x, z]);
    }

    out
}

/// [`men_at_size`] without the ones who stand before the front rank.
pub fn men_in_ranks(unit: &LandUnit, size: u32) -> u32 {
    men_at_size(unit, size) - unit.men.iter().skip(1).filter(|m| m.place == Place::Front).map(|m| m.at_size(size)).sum::<u32>()
}

/// Every man of a unit: which of [`LandUnit::men`] he is (0 in the other games, whose units are soldiers alone) and where he stands
/// ([`formation`]). **ASSUMPTION**s: the ones before the front rank stand a rank's distance from it, side by side; the ones here and there in
/// the ranks are spread evenly, each at a chance place of his share, the same in every unit of one size.
pub fn stands(unit: &LandUnit, size: u32) -> Vec<(usize, [f32; 2])> {
    let ranked = men_in_ranks(unit, size);
    let places = formation(ranked, unit.rank_depth, unit.spacing);
    let ranks = unit.rank_depth.clamp(1, ranked.max(1));
    let files = ranked.div_ceil(ranks).max(1);
    let mut who = vec![0; places.len()];
    let mut ahead = vec![];
    // The first free place from `k` on.
    let mut take = |k: u32, men: usize| {
        let k = k as usize;
        let free = (k..who.len()).chain(0..k.min(who.len())).find(|&k| who[k] == 0);
        if let Some(k) = free {
            who[k] = men;
        }
    };
    let others = || unit.men.iter().enumerate().skip(1).map(|(k, m)| (k, m, m.at_size(size)));
    // The middle place first: the others make room for him.
    for (k, _, count) in others().filter(|(_, m, _)| m.place == Place::Middle) {
        (0..count).for_each(|_| take(ranks / 2 * files + files / 2, k));
    }

    for (k, m, count) in others().filter(|(_, m, _)| m.place != Place::Middle) {
        if m.place == Place::Front {
            ahead.extend((0..count).map(|_| k));
            continue;
        }

        let share = (ranked / count.max(1)).max(1);
        for i in 0..count {
            take(i * share + (i + 1).wrapping_mul(0x9E37_79B9).rotate_left(11) % share, k);
        }
    }

    let front = (ranks as f32 * 0.5 + 0.5) * unit.spacing[1];
    let middle = (ahead.len() as f32 - 1.0) * 0.5;
    let ahead = ahead.into_iter().enumerate().map(|(i, k)| (k, [(i as f32 - middle) * unit.spacing[0], front]));
    who.into_iter().zip(places).chain(ahead).collect()
}

/// The file of a variant.
pub fn variant_path(variant: &str) -> String {
    format!("variantmeshes/variantmeshdefinitions/{variant}.variantmeshdefinition")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        AnimationTable, LandUnit, Man, Mount, Place, Schema, UnitCatalog, UnitEntry, UnitMen, Vfs, colour_group, first_by_key, formation,
        hex_colour, men_at_size, srgb_to_linear, stands,
    };
    use wce_vfs::{Config, GameProfile};

    fn entry(unit: &str, faction: &str, variant: &str) -> UnitEntry {
        UnitEntry { unit: unit.to_owned(), faction: faction.to_owned(), variant: variant.to_owned(), ..UnitEntry::default() }
    }

    #[test]
    fn a_faction_has_its_own_row_or_the_general_one() {
        let c =
            UnitCatalog { entries: vec![entry("a", "x", "ax"), entry("a", "", "any"), entry("b", "y", "by")], ..UnitCatalog::default() };
        assert_eq!(c.entry("a", "x").map(|e| e.variant.as_str()), Some("ax"));
        assert_eq!(c.entry("a", "z").map(|e| e.variant.as_str()), Some("any"));
        assert_eq!(c.entry("b", "z").map(|e| e.variant.as_str()), Some("by"));
        assert!(c.entry("c", "").is_none());
        assert_eq!(c.units(), ["a", "b"]);
    }

    fn men(entity: &str, count: u32, kind: &str, place: Place) -> UnitMen {
        UnitMen { entity: entity.to_owned(), count, scales: count > 1, kind: kind.to_owned(), place }
    }

    #[test]
    fn a_three_kingdoms_unit_is_its_men() {
        let ridden = |look: &str| Mount { animation: "horse".to_owned(), variant: look.to_owned(), scale: 1.05, scale_variation: 0.0 };
        let row = |unit: &str, look: &str| UnitEntry {
            name: unit.to_owned(),
            man: Some(Man { mount: Some(ridden(look)), ..Man::default() }),
            ..entry(unit, "", look)
        };
        let guards = vec![men("guards", 36, "none", Place::Ranks), men("captain", 1, "officer", Place::Front)];
        let land = |men: Vec<UnitMen>| LandUnit { men, mount: "horse".to_owned(), ..LandUnit::default() };
        let mut c = UnitCatalog {
            entries: vec![row("captain", "white"), row("guards", "black"), row("nobody", "")],
            land_units: HashMap::from([("general".to_owned(), land(guards.clone())), ("captain".to_owned(), land(guards))]),
            ..UnitCatalog::default()
        };
        let mount = |e: Option<&UnitEntry>| e.and_then(|e| c.mount_of(e)).map(|m| m.variant.clone());
        // Two on one mount, each in his own look; a unit without a row of its name wears its soldiers', and one whose officer has its name too.
        assert_eq!([mount(c.entry("captain", "")), mount(c.entry("general", "x"))], ["white", "black"].map(|v| Some(v.to_owned())));
        assert_eq!(c.soldier("captain", "").map(|e| e.unit.as_str()), Some("guards"));
        assert_eq!(c.soldier("nobody", "").map(|e| e.unit.as_str()), Some("nobody"));
        assert_eq!(c.units(), ["captain", "general", "guards", "nobody"]);
        let rows: Vec<_> = c.list().into_iter().map(|r| (r.unit, r.men, r.entry)).collect();
        let row = |unit: &str, men: Option<usize>, entry: usize| (unit.to_owned(), men, entry);
        let of = |unit: &str| [row(unit, Some(0), 1), row(unit, Some(1), 0)];
        assert_eq!(rows, [of("captain").to_vec(), of("general").to_vec(), vec![row("nobody", None, 2)]].concat());

        // His own colours have no kind of man, whatever he is.
        c.unit_colours.insert(("captain".to_owned(), "x".to_owned(), String::new()), [[0.5; 3]; 4]);
        assert_eq!(c.colours_as(&c.entries[0], "x", "officer"), Some([[0.5; 3]; 4]));
    }

    #[test]
    fn every_man_of_a_three_kingdoms_unit_stands_somewhere() {
        let kinds = vec![
            men("soldiers", 36, "none", Place::Ranks),
            men("bearers", 4, "standard_bearer", Place::Among),
            men("strategist", 1, "strategist", Place::Middle),
            men("hero", 1, "hero", Place::Front),
        ];
        assert_eq!([0, 1, 2, 3, 4].map(|s| kinds[0].at_size(s)), [9, 18, 27, 36, 54]);
        assert_eq!([0, 1].map(|count| UnitMen { count, scales: true, ..UnitMen::default() }.at_size(0)), [0, 1], "an officer stays");
        assert_eq!([kinds[1].label(4), kinds[3].label(1), kinds[0].label(2)], ["4 standard bearers", "1 hero", "2 soldiers"]);
        let unit = LandUnit { men: kinds, rank_depth: 5, spacing: [2.0, 3.0], ..LandUnit::default() };
        for size in 0..5 {
            let placed = stands(&unit, size);
            let count = |k: usize| placed.iter().filter(|(who, _)| *who == k).count() as u32;
            assert_eq!([0, 1, 2, 3].map(count), [0, 1, 2, 3].map(|k| unit.men[k].at_size(size)), "size {size}");
            assert_eq!(placed.len() as u32, men_at_size(&unit, size));
        }

        // Five ranks of nine: he in the middle, the hero a rank before the first.
        let placed = stands(&unit, 3);
        let at = |k: usize| placed.iter().find(|(who, _)| *who == k).map(|(_, p)| *p);
        assert_eq!([at(2), at(3)], [Some([0.0, 0.0]), Some([0.0, 9.0])]);
        // A hero alone, and a unit of the other games: soldiers.
        let alone = LandUnit { men: vec![men("hero", 1, "hero", Place::Front)], ..LandUnit::default() };
        assert_eq!(stands(&alone, 0), [(0, [0.0, 0.0])]);
        let of_attila = LandUnit { num_men: 5, rank_depth: 2, spacing: [1.0, 2.0], ..LandUnit::default() };
        assert_eq!(stands(&of_attila, 3).into_iter().map(|(_, p)| p).collect::<Vec<_>>(), formation(5, 2, [1.0, 2.0]));
    }

    #[test]
    fn a_man_without_a_mount_takes_his_table_on_foot() {
        let table = |name: &str, on_foot: Option<&str>| {
            let on_foot_table = on_foot.map(str::to_owned);
            (name.to_owned(), AnimationTable { fragments: vec![format!("{name}_clips")], on_foot_table, ..AnimationTable::default() })
        };
        let tables = [table("rider", Some("man")), table("man", None), table("hero", Some("hero_man")), table("hero_man", None)];
        let c = UnitCatalog { tables: HashMap::from(tables), ..UnitCatalog::default() };
        let of = |table: &str, additional: &str, on_foot: bool| c.man_table(table, additional, on_foot).map(|t| t.fragments.join(" "));
        assert_eq!(of("rider", "", false).as_deref(), Some("rider_clips"));
        assert_eq!(of("rider", "", true).as_deref(), Some("man_clips"));
        assert_eq!(of("rider", "hero", false).as_deref(), Some("rider_clips hero_clips"));
        assert_eq!(of("rider", "hero", true).as_deref(), Some("man_clips hero_man_clips"));
        assert_eq!((of("man", "gone", true).as_deref(), of("gone", "man", true)), (Some("man_clips"), None));
    }

    #[test]
    fn a_three_kingdoms_file_that_cannot_be_read_is_an_error() {
        let folder = std::env::temp_dir().join(format!("wce_unit_catalog_{}", std::process::id()));
        let load = |game: &GameProfile, file: &str| {
            let path = folder.join("mod").join(file);
            for (path, text) in [(&path, "damaged"), (&folder.join("data/manifest.txt"), "")] {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }

            let mut config = Config::new(&folder, game.clone());
            config.overlay_folders = vec![folder.join("mod")];
            let loaded = UnitCatalog::load(&Vfs::mount(&config).unwrap(), &Schema::default()).map(|_| ());
            std::fs::remove_dir_all(&folder).unwrap();
            loaded
        };
        // Attila has no such table: read its way, the file doesn't matter
        let (table, animations) = ("db/variants_tables/looks", "animations/database/battle/tables/men.txt");
        assert_eq!(load(&GameProfile::ATTILA, table), Ok(()));
        for file in [table, animations] {
            let error = load(&GameProfile::THREE_KINGDOMS, file).unwrap_err();
            assert!(error.starts_with(file), "{error}");
        }
    }

    #[test]
    fn a_mods_row_goes_before_the_games() {
        // the files come sorted by name, a mod's before the game's `data__`
        let rows = [["look", "mods"], ["look", "games"], ["other", "games"]].map(|r| r.map(str::to_owned).to_vec());
        let files = first_by_key(rows.to_vec(), |r| r[1].clone());
        assert_eq!([&files["look"], &files["other"]], ["mods", "games"]);
    }

    #[test]
    fn the_size_setting_scales_what_may_scale() {
        let mut unit = LandUnit { num_men: 160, scales: true, ..LandUnit::default() };
        assert_eq!([0, 1, 2, 3, 9].map(|s| men_at_size(&unit, s)), [56, 80, 120, 160, 160]);
        unit.num_men = 2;
        assert_eq!(men_at_size(&unit, 0), 1);
        unit.scales = false;
        assert_eq!(men_at_size(&unit, 0), 2);
    }

    #[test]
    fn a_formation_is_centred_with_the_last_rank_short() {
        let f = formation(5, 2, [1.0, 2.0]);
        assert_eq!(f, [[-1.0, 1.0], [0.0, 1.0], [1.0, 1.0], [-0.5, -1.0], [0.5, -1.0]]);
        assert_eq!(formation(1, 4, [1.0, 1.0]), [[0.0, 0.0]]);
        assert_eq!(formation(160, 4, [1.0, 1.0]).len(), 160);
    }

    #[test]
    fn a_width_sets_the_ranks() {
        // 1000 men in 30 m, a man every 1.1 m: 28 a rank, 36 ranks; 1100 m: one rank.
        assert_eq!(super::ranks_for_width(1000, 30.0, 1.1), 36);
        assert_eq!(super::ranks_for_width(1000, 1100.0, 1.1), 1);
        assert_eq!(super::ranks_for_width(10, 0.0, 1.1), 10);
        // No spacing in the data: 1.1 m.
        assert_eq!(super::ranks_for_width(100, 10.0, 0.0), 10);
        let f = formation(1000, super::ranks_for_width(1000, 30.0, 1.1), [1.1, 1.4]);
        let span = f.iter().map(|p| p[0]).fold(f32::MIN, f32::max) - f.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
        assert!(span <= 30.0 + 1e-3, "{span}");
    }

    #[test]
    fn a_unit_wears_its_own_colours_before_its_factions() {
        let shade = |v: f32| colour_group([[v; 3], [v + 0.1; 3], [v + 0.2; 3]]);
        assert_eq!(shade(0.5)[3], shade(0.5)[0], "the fourth is the primary");
        let key = |faction: &str| ("a".to_owned(), faction.to_owned(), "soldier".to_owned());
        let c = UnitCatalog {
            colours: [("x", 0.1), ("y", 0.2)].map(|(f, v)| (f.to_owned(), shade(v))).into(),
            unit_colours: [(key("x"), shade(0.3)), (key(""), shade(0.4))].into(),
            ..UnitCatalog::default()
        };
        let unit = |name: &str| UnitEntry { name: name.to_owned(), faction: "z".to_owned(), ..UnitEntry::default() };
        assert_eq!(c.colours_of(&unit("a"), "x"), Some(shade(0.3)));
        assert_eq!(c.colours_of(&unit("a"), "y"), Some(shade(0.4)), "its row for any faction");
        assert_eq!(c.colours_as(&unit("a"), "y", "officer"), Some(shade(0.2)));
        assert_eq!(c.colours_of(&unit("b"), "y"), Some(shade(0.2)));
        assert_eq!(c.colours_of(&unit("b"), "gone"), None);
    }

    #[test]
    fn colours_are_linear() {
        assert!((srgb_to_linear(255.0) - 1.0).abs() < 1e-6);
        assert!((srgb_to_linear(143.0) - 0.2747).abs() < 1e-3);
        assert_eq!(hex_colour("#FF0000"), [1.0, 0.0, 0.0]);
        assert_eq!(hex_colour("00ff00"), [0.0, 1.0, 0.0]);
    }
}
