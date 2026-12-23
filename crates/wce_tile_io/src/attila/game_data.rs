//! What the decompiler and the compiler read from a game's packs besides the tile: the tile databases (the entries), the buildings'
//! destruction levels (`<key>_tech.cs2.parsed`, or the models' `_destructNN` names), and the `battlefield_buildings` tables (category,
//! `destruct_thresholds` and `height_map_mesh` per key, through rpfm's schema). docs/formats/tile_decompile.md, "Buildings".

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use rpfm_lib::files::db::DB;
use rpfm_lib::files::tile_database::TileDatabase;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use rpfm_lib::schema::Schema;
use wce_foundation::game::GameProfile;
use wce_vfs::files::Files;
use wce_vfs::{Config, Vfs};

use crate::conventions::TileConventions;
use crate::rome2::tile_database::{Rome2TileDatabase, SETTINGS_FILE};
use crate::three_kingdoms::tile_database::{SETTINGS_FILE as TK_SETTINGS_FILE, ThreeKingdomsTileDatabase};

use super::decompile::{Context, destruction_levels};

type Lookup<T> = Box<dyn Fn(&str) -> Option<T> + Send + Sync>;
type SlotLookup = Box<dyn Fn(&str, &[String]) -> Option<String> + Send + Sync>;

/// The game's tile data, read once from its packs.
pub struct GameData {
    /// The tile databases: the mods' first, as they override the game's.
    pub databases: Vec<TileDatabase>,

    /// Each database's kind (`battle`, `campaign`: its path, `terrain/tiles/<kind>/tile_database.bin`).
    pub kinds: Vec<String>,

    /// The databases of a game that has them as XML in the packs (Rome 2), with their files, by kind: a saved tile goes into its set's
    /// file.
    pub xml_databases: BTreeMap<String, Rome2TileDatabase>,

    /// Three Kingdoms' databases (binary, in the kit's layout) by kind, as read: a saved tile writes its own file back.
    pub tk_databases: BTreeMap<String, ThreeKingdomsTileDatabase>,

    /// The game's conventions (what its files mean at a version).
    pub conventions: TileConventions,
    levels: Lookup<u32>,
    categories: Lookup<String>,
    thresholds: Lookup<Vec<f32>>,
    height_meshes: Lookup<bool>,
    /// Three Kingdoms: the prefab of a slot group in a variant ([`SlotPrefabs`]).
    slot_prefabs: SlotLookup,

    /// What could not be read (no schema: the buildings' categories and thresholds are unknown).
    pub warnings: Vec<String>,
}

/// rpfm's schema of a game: `WCE_RPFM_SCHEMA`, else the DB schemas folder's, else rpfm's own (`wce_foundation::settings::rpfm_schema_path`).
pub fn default_schema_path(game: &GameProfile) -> Option<PathBuf> {
    wce_foundation::settings::rpfm_schema_path(game)
}

/// A row of the packs' `battlefield_buildings` tables.
struct BuildingRow {
    /// Lower case.
    key: String,
    category: String,
    /// `model`: the folder of its pieces (not the key in Three Kingdoms' `3k_towerfreestanding_level3`); empty without the column.
    model: String,
    thresholds: Vec<f32>,

    /// Whether BOB stamps the building's height-map mesh into the tile's height map; `None` in a table without the column.
    height_mesh: Option<bool>,
}

/// The rows of the packs' `battlefield_buildings` tables, a mod's rows (TDD's tables are in its main pack) before the game's.
fn building_table_rows(vfs: &Vfs, schema: &Schema, warnings: &mut Vec<String>) -> Vec<BuildingRow> {
    wce_foundation::wce_prof!("game_data.tables");
    let is_mod = |path: &str| vfs.owner(path).is_some_and(|p| vfs.packs()[p].is_mod);
    let mut rows = vec![];
    for n in vfs.list("db/battlefield_buildings_tables/", "") {
        let Ok(bytes) = vfs.read(n) else { continue };
        let mut extra = DecodeableExtraData::default();
        extra.set_schema(Some(schema));
        extra.set_table_name(Some("battlefield_buildings_tables"));
        let Ok(db) = DB::decode(&mut Cursor::new(&bytes), &Some(extra)) else {
            warnings.push(format!("{n}: does not decode with the schema"));
            continue;
        };

        let col = |c: &str| db.column_position_by_name(c);
        let (Some(k), Some(cat), Some(th)) = (col("key"), col("category"), col("destruct_thresholds")) else { continue };
        let hmm = col("height_map_mesh");
        let mc = col("model");
        for row in db.data().iter() {
            let thresholds = row[th].data_to_string().split(',').filter_map(|v| v.trim().parse::<f32>().ok()).collect::<Vec<_>>();
            let height_mesh = hmm.map(|c| matches!(row[c].data_to_string().trim(), "true" | "1"));
            let key = row[k].data_to_string().to_lowercase();
            let model = mc.map(|c| row[c].data_to_string().to_lowercase()).unwrap_or_default();
            rows.push((is_mod(n), BuildingRow { key, category: row[cat].data_to_string().into_owned(), model, thresholds, height_mesh }));
        }
    }

    rows.sort_by_key(|r| !r.0);
    rows.into_iter().map(|(_, r)| r).collect()
}

/// The rows of a Three Kingdoms DB table, lower case, for the named columns (in that order); a mod's rows before the game's. Empty
/// without the table or a column.
fn tk_table_rows(vfs: &Vfs, schema: &Schema, table: &str, columns: &[&str]) -> Vec<Vec<String>> {
    let is_mod = |path: &str| vfs.owner(path).is_some_and(|p| vfs.packs()[p].is_mod);
    let mut rows = vec![];
    for n in vfs.list(&format!("db/{table}/"), "") {
        let Ok(bytes) = vfs.read(n) else { continue };
        let mut extra = DecodeableExtraData::default();
        extra.set_schema(Some(schema));
        extra.set_table_name(Some(table));
        let Ok(db) = DB::decode(&mut Cursor::new(&bytes), &Some(extra)) else { continue };
        let Some(cols) = columns.iter().map(|c| db.column_position_by_name(c)).collect::<Option<Vec<_>>>() else { continue };
        for row in db.data().iter() {
            rows.push((!is_mod(n), cols.iter().map(|&c| row[c].data_to_string().to_lowercase()).collect::<Vec<_>>()));
        }
    }

    rows.sort_by_key(|(game, _)| *game);
    rows.into_iter().map(|(_, r)| r).collect()
}

/// The custom battle building sets of Three Kingdoms' settlements (`custom_battle_settlement_building_groups`): what a slot shows when
/// the variant names one (the value [`SLOTS_EMPTY`], else a set's key; [`SLOTS_DEFAULT`] when it names none).
pub const SLOT_SETS: [&str; 3] = ["balanced_01", "balanced_02", "balanced_03"];

/// The variant value for empty slots: each slot group's `default_prefab` (a campaign settlement without a building there).
pub const SLOTS_EMPTY: &str = "empty_slots";

/// The set a variant that names none fills the slots with.
pub const SLOTS_DEFAULT: &str = "balanced_01";

/// Three Kingdoms' slot prefabs, from three tables (first row of a key wins, a mod's over the game's):
/// - `custom_battle_settlement_building_groups_to_buildings`: (set, slot group) -> building level (`balanced_01` + `earth_default` ->
///   `3k_district_government_rural_administration_1`);
/// - `building_levels_campaign_building_slot_groups`: (building level, slot group) -> prefab;
/// - `building_slot_groups`: slot group -> `default_prefab` (an empty slot: scaffolds, as a campaign siege of a settlement without the
///   building shows them; a RenderDoc capture, Chang'an's inner compounds).
#[derive(Default)]
struct SlotPrefabs {
    sets: BTreeMap<(String, String), String>,
    prefabs: BTreeMap<(String, String), String>,
    defaults: BTreeMap<String, String>,
}

impl SlotPrefabs {
    fn read(vfs: &Vfs, schema: &Schema) -> Self {
        let mut out = Self::default();
        let tables = [
            ("custom_battle_settlement_building_groups_to_buildings_tables", ["building_group", "building_slot_group", "building_level"]),
            ("building_levels_campaign_building_slot_groups_tables", ["building_level", "group_key", "prefab_name"]),
        ];
        for (k, (table, cols)) in tables.iter().enumerate() {
            let map = if k == 0 { &mut out.sets } else { &mut out.prefabs };
            for r in tk_table_rows(vfs, schema, table, cols) {
                if !r[2].is_empty() {
                    map.entry((r[0].clone(), r[1].clone())).or_insert_with(|| r[2].clone());
                }
            }
        }

        for r in tk_table_rows(vfs, schema, "building_slot_groups_tables", &["key", "default_prefab"]) {
            if !r[1].is_empty() {
                out.defaults.entry(r[0].clone()).or_insert_with(|| r[1].clone());
            }
        }

        out
    }

    /// The prefab of a slot group in a variant: its `default_prefab` for [`SLOTS_EMPTY`], else the set's building's (the variant's set,
    /// [`SLOTS_DEFAULT`] when it names none); a group the set does not fill (`water_port`) shows its `default_prefab`.
    fn of(&self, group: &str, variant: &[String]) -> Option<String> {
        let group = group.to_lowercase();
        let default = || self.defaults.get(&group).cloned();
        if variant.iter().any(|v| v == SLOTS_EMPTY) {
            return default();
        }

        let set = variant.iter().find(|v| SLOT_SETS.contains(&v.as_str())).map_or(SLOTS_DEFAULT, String::as_str);
        match self.sets.get(&(set.to_owned(), group.clone())) {
            Some(level) => self.prefabs.get(&(level.clone(), group.clone())).cloned().or_else(default),
            None => default(),
        }
    }
}

/// The buildings of the mounted packs, a mod's over the game's (by lower case key): their categories (what the Assembly Kits' tables do not
/// have, which a mod's buildings are not in), and the model folders of those whose `model` is not their key.
pub fn building_categories_in_packs(vfs: &Vfs, schema: &Schema) -> [std::collections::HashMap<String, String>; 2] {
    let (mut categories, mut models) = (std::collections::HashMap::new(), std::collections::HashMap::new());
    for r in building_table_rows(vfs, schema, &mut vec![]) {
        if categories.contains_key(&r.key) {
            continue;
        }

        if !r.model.is_empty() && r.model != r.key {
            models.insert(r.key.clone(), r.model);
        }

        categories.insert(r.key, r.category);
    }

    [categories, models]
}

/// The categories of the buildings (`battlefield_buildings_tables`, given as the tables' bytes, a mod's before the game's), by lower case
/// key: the first table that has a key wins. Tables that do not decode with the schema are left out.
///
/// # Errors
///
/// The schema does not load.
pub fn building_categories(tables: &[Vec<u8>], schema: &Path) -> Result<BTreeMap<String, String>, String> {
    let schema = Schema::load(schema, None).map_err(|e| format!("{}: {e}", schema.display()))?;
    let mut out = BTreeMap::new();
    for bytes in tables {
        let mut extra = DecodeableExtraData::default();
        extra.set_schema(Some(&schema));
        extra.set_table_name(Some("battlefield_buildings_tables"));
        let Ok(db) = DB::decode(&mut Cursor::new(bytes), &Some(extra)) else { continue };
        let (Some(k), Some(cat)) = (db.column_position_by_name("key"), db.column_position_by_name("category")) else { continue };
        for row in db.data().iter() {
            out.entry(row[k].data_to_string().to_lowercase()).or_insert_with(|| row[cat].data_to_string().into_owned());
        }
    }

    Ok(out)
}

impl GameData {
    /// Reads a game's folder: its own packs and every mod pack of its data folder (the mods first), as the checks see the game.
    ///
    /// # Errors
    ///
    /// The packs can't be mounted.
    pub fn load(game: &GameProfile, game_dir: &Path, schema: Option<&Path>) -> Result<Self, String> {
        let mut config = Config::new(game_dir, game.clone());
        config.use_mods = false;
        config.mod_packs = Some(game.data_mod_packs(game_dir));
        let vfs = Vfs::mount(&config).map_err(|e| e.to_string())?;
        Self::from_vfs(&vfs, schema)
    }

    /// Reads the mounted packs of a game (a path from the pack that wins; the tile databases from every pack that has one, a mod's
    /// first); `schema` is rpfm's schema of the game for the db tables (without it the buildings' categories and thresholds are not
    /// known). A game whose tile databases are XML in the packs (Rome 2: `_tile_database/_settings.xml` and the tile set files) has
    /// them read as rpfm's database, kept in [`Self::xml_databases`] too.
    ///
    /// # Errors
    ///
    /// None for now: what can't be read is a warning.
    pub fn from_vfs(vfs: &Vfs, schema: Option<&Path>) -> Result<Self, String> {
        let mut warnings = vec![];
        let schema = match schema {
            Some(p) => {
                let loaded = {
                    wce_foundation::wce_prof!("game_data.schema");
                    Schema::load(p, None)
                };
                match loaded {
                    Ok(s) => Some(s),
                    Err(e) => {
                        warnings.push(format!("{}: {e}", p.display()));
                        None
                    }
                }
            }

            None => None,
        };
        if schema.is_none() {
            warnings.push(
                "no rpfm schema (Help > Update Manager downloads it): the buildings' categories and destruction thresholds are not known"
                    .to_owned(),
            );
        }

        // The destruction levels: the building's collision file lists each piece's destructs, the building's count is the most over its
        // pieces; without one, the same from the models' names (`<piece>_destructNN.rigid_model_v2`).
        let mut pieces: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
        let mut cs2 = vec![];
        for n in vfs.list("rigidmodels/buildings/", "") {
            let Some(rest) = n.strip_prefix("rigidmodels/buildings/") else { continue };
            let Some((key, file)) = rest.split_once('/') else { continue };
            if file.ends_with(".cs2.parsed") {
                cs2.push((key, n));
            } else if let Some(at) = file.find("_destruct")
                && file.ends_with(".rigid_model_v2")
            {
                let digits = file[at + 9..].chars().take_while(char::is_ascii_digit).collect::<String>();
                if let Ok(level) = digits.parse::<u32>() {
                    let e = pieces.entry(key.to_owned()).or_default().entry(file[..at].to_owned()).or_default();
                    *e = (*e).max(level);
                }
            }
        }

        // The collision files read on the thread pool (the packs lock their own reads) and parsed there; the last of a key wins, as in the
        // listing's order.
        let from_cs2: BTreeMap<String, u32> = {
            use rayon::prelude::*;
            wce_foundation::wce_prof!("game_data.cs2");
            let levels = cs2
                .par_iter()
                .map(|(key, n)| match vfs.read(n) {
                    Ok(bytes) => Ok(destruction_levels(&bytes).map(|l| (key.to_string(), l))),
                    Err(e) => Err(format!("{n}: {e}")),
                })
                .collect::<Vec<_>>();
            // One that does not read is a building whose destruction levels fall back (the decompiled damage values change): said.
            let failed = levels.iter().filter_map(|r| r.as_ref().err()).collect::<Vec<_>>();
            if !failed.is_empty() {
                let some = failed.iter().take(3).map(|s| s.as_str()).collect::<Vec<_>>().join("; ");
                warnings.push(format!("{} collision files did not read, their destruction levels fall back: {some}", failed.len()));
            }

            levels.into_iter().filter_map(Result::ok).flatten().collect()
        };

        let rows = schema.as_ref().map_or_else(Vec::new, |schema| building_table_rows(vfs, schema, &mut warnings));
        let slot_schema = schema.as_ref().filter(|_| vfs.profile().key == GameProfile::THREE_KINGDOMS.key);
        let slot_prefabs = slot_schema.map_or_else(SlotPrefabs::default, |schema| SlotPrefabs::read(vfs, schema));

        let mut dbs: Vec<(bool, String, TileDatabase)> = vec![];
        let mut xml_databases = BTreeMap::new();
        let mut tk_databases = BTreeMap::new();
        wce_foundation::wce_prof!("game_data.tile_databases");
        for kind in ["battle", "campaign"] {
            let bin = format!("terrain/tiles/{kind}/tile_database.bin");
            // Three Kingdoms: the database in the kit's layout, binary; its `tile_database.bin` is a Warhammer leftover.
            if vfs.owner(&format!("{}{TK_SETTINGS_FILE}", ThreeKingdomsTileDatabase::folder(kind))).is_some() {
                match ThreeKingdomsTileDatabase::from_files(&|p| Files::read(vfs, p), &|d, e| Files::list(vfs, d, e), kind) {
                    Ok(db) => {
                        dbs.push((false, kind.to_owned(), db.database.clone()));
                        tk_databases.insert(kind.to_owned(), db);
                    }
                    Err(e) => warnings.push(e),
                }
            } else if vfs.owner(&bin).is_some() {
                for &pack in vfs.owners(&bin) {
                    let Ok(bytes) = vfs.read_from(pack, &bin) else { continue };
                    match TileDatabase::decode(&mut Cursor::new(&bytes), &None) {
                        Ok(db) => dbs.push((vfs.packs()[pack].is_mod, kind.to_owned(), db)),
                        Err(e) => warnings.push(format!("{bin} of {}: {e}", vfs.packs()[pack].name)),
                    }
                }
            } else if vfs.owner(&format!("{}{}", Rome2TileDatabase::folder(kind), SETTINGS_FILE)).is_some() {
                match Rome2TileDatabase::from_files(vfs, kind) {
                    Ok(db) => {
                        dbs.push((false, kind.to_owned(), db.database.clone()));
                        xml_databases.insert(kind.to_owned(), db);
                    }
                    Err(e) => warnings.push(e),
                }
            }
        }

        dbs.sort_by_key(|(is_mod, _, _)| !is_mod);
        let mut levels = pieces.into_iter().map(|(k, p)| (k, p.values().copied().max().unwrap_or(1))).collect::<BTreeMap<_, _>>();
        levels.extend(from_cs2);
        let (mut categories, mut thresholds): (BTreeMap<String, String>, BTreeMap<String, Vec<f32>>) = (BTreeMap::new(), BTreeMap::new());
        let mut height_meshes = BTreeMap::new();
        for r in rows {
            if let Some(h) = r.height_mesh {
                height_meshes.entry(r.key.clone()).or_insert(h);
            }

            categories.entry(r.key.clone()).or_insert(r.category);
            thresholds.entry(r.key).or_insert(r.thresholds);
        }

        Ok(Self {
            kinds: dbs.iter().map(|(_, k, _)| k.clone()).collect(),
            databases: dbs.into_iter().map(|(_, _, d)| d).collect(),
            xml_databases,
            tk_databases,
            conventions: TileConventions::of(vfs.profile()),
            levels: Box::new(move |k| levels.get(&k.to_lowercase()).copied()),
            categories: Box::new(move |k| categories.get(&k.to_lowercase()).cloned()),
            thresholds: Box::new(move |k| thresholds.get(&k.to_lowercase()).filter(|t| !t.is_empty()).cloned()),
            height_meshes: Box::new(move |k| height_meshes.get(&k.to_lowercase()).copied()),
            slot_prefabs: Box::new(move |group, variant| slot_prefabs.of(group, variant)),
            warnings,
        })
    }

    /// The decompiler's context over this data; `tree_list` picks the list that becomes the decompiled trees (`Context::tree_list`).
    pub fn context<'a>(&'a self, tree_list: Option<&'a str>) -> Context<'a> {
        Context {
            databases: &self.databases,
            building_levels: Some(&*self.levels),
            building_category: Some(&*self.categories),
            building_thresholds: Some(&*self.thresholds),
            conventions: self.conventions,
            tree_list,
            read: None,
            slot_prefab: Some(&*self.slot_prefabs),
            variant: None,
        }
    }

    /// The database in effect for a kind of tile (`battle`, `campaign`): the first pack's that has one, a mod's before the game's.
    pub fn database(&self, kind: &str) -> Option<&TileDatabase> {
        self.kinds.iter().position(|k| k.eq_ignore_ascii_case(kind)).map(|i| &self.databases[i])
    }

    /// The destruction levels of a building key.
    pub fn levels_of(&self, key: &str) -> Option<u32> {
        (self.levels)(key)
    }

    /// Whether the packs' `battlefield_buildings` row of a key has `height_map_mesh` set (`None`: no row, or no schema).
    pub fn height_meshes(&self) -> &(dyn Fn(&str) -> Option<bool> + Send + Sync) {
        &*self.height_meshes
    }

    /// The compiler's lookups over this data (destruction levels and thresholds).
    pub fn compile_context(&self) -> super::compile::CompileContext<'_> {
        super::compile::CompileContext {
            building_levels: Some(&*self.levels),
            building_thresholds: Some(&*self.thresholds),
            conventions: self.conventions,
            ..Default::default()
        }
    }
}
