//! File > Export > To mod pack's dialog, and the custom battle map a tile in no tile map gets with it (docs/re/custom_battle_maps.md,
//! "Summary: a map that loads and plays", seen in game 2026-12-05).
//!
//! The dialog: the pack (kept per tile, `[games.<id>.tools.tile] pack_exports`), and for a tile in no tile map of the mounted packs
//! (`tile_maps.rs`, scanned on a thread when the dialog opens, kept for the mount; the dialog's checkbox overrides it) its custom battle
//! map: the key (its folder's name), its name in the list, its type. A tile in a tile map is written as before: the tile and the
//! `tile_database.bin`.
//!
//! With a custom battle map the pack gets, besides the tile's compiled files:
//! - the tile's entry as XML, `terrain/tiles/battle/_ak_bf_tile_database/tiles/<the entry's file name>` (the game loads that folder's
//!   entries into its tile database, `FUN_11902ff0`), and **no** `tile_database.bin`, unless other tiles of the pack have entries in it:
//!   then it stays, with this tile's entry too;
//! - per exported variation `terrain/battles/<key>/`: `map_info.xml` and the built map of `wce_terrain_io::attila::custom_map` (the tile
//!   at the centre, every other cell empty; its sea at 0 m when the tile has one, `Tile::has_sea`), replaced whole on every export;
//! - out: the first trial's `battles_tables` rows and loc (`db/battles_tables/wce_tile_*`, `text/db/wce_tile_*.loc`, whose keys hide a
//!   map of the same name), and the maps an earlier export of the tile wrote into the pack under another key.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use rpfm_lib::files::db::DB;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use rpfm_lib::schema::Schema;
use serde::{Deserialize, Serialize};
use wce_editor::editor::Editor;
use wce_editor::file_dialogs;
use wce_editor::{gui, icons, theme};
use wce_editor_core::document::Document;
use wce_foundation::{activity, log};
use wce_terrain_io::attila::custom_map::{self, CustomMap};
use wce_tile::battle_map::tile_db::{Tile, TileDatabase};
use wce_tile_editor::tile_document::TileDocument;
use wce_vfs::GameProfile;
use wce_vfs::files::Files;

use crate::settings::{SETTINGS_ID, TileSettings};
use crate::styled;
use crate::tile_maps::TileMaps;
use crate::tool::{ExportInputs, TileTool, document, document_id};
use wce_tile_io::attila::workflow::{self, Game};

/// The map types `map_info.xml` takes (the game drops a map of any other), and what the dialog says of each.
pub const MAP_TYPES: [(&str, &str); 3] =
    [("land", "A land battle."), ("siege", "A siege: the defender holds the settlement."), ("naval", "A naval battle (untested).")];

/// The team sizes the maps offer (TEd's custom battle maps have 4 a side).
const TEAM_SIZE: u32 = 4;

/// The tile database the export writes; a pack with nothing in it but a tile with a custom battle map has none.
pub const TILE_DATABASE_BIN: &str = "terrain/tiles/battle/tile_database.bin";

/// The folder of the tile entries the game adds to its tile database.
const ENTRIES: &str = "terrain/tiles/battle/_ak_bf_tile_database/tiles";

/// A tile's To mod pack, kept per tile by its folder (`Document::source_key`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PackExport {
    /// The mod pack.
    pub pack: String,

    /// Whether the tile gets a custom battle map; `None`: when it is in no tile map of the mounted packs.
    pub map: Option<bool>,

    /// The map's folder name (`terrain/battles/<key>/`); a combined project's other variations get `<key>_<variation>`.
    pub key: String,

    /// `map_info.xml`'s type ([`MAP_TYPES`]); empty until the user chooses it (never chosen for them: a settlement exported or
    /// launched as `land` crashed the game's AI). Launch in game uses the same value.
    pub map_type: String,

    /// The map's name in the custom battle list; empty: the key.
    pub name: String,

    /// The variations whose siege map has 15 m walls (`map_info.xml`'s `has_15m_walls`; a map of another type writes 0).
    pub walls_15m: BTreeSet<String>,
}

/// `map_info.xml`'s type of a kept value; `None`: not chosen (empty) or not one of [`MAP_TYPES`].
pub fn map_type(t: &str) -> Option<&'static str> {
    MAP_TYPES.iter().map(|(k, _)| *k).find(|k| k.eq_ignore_ascii_case(t.trim()))
}

/// Why a tile can't be exported as a map or launched: its type was never chosen.
pub const TYPE_NOT_CHOSEN: &str = "the map's type is not chosen: choose land, siege or naval in File > Export > To mod pack, or with tile_launch_game --type / save_to_pack --type (the editor never chooses it)";

/// `s` as a part of a key: letters, digits and `_`.
pub fn key_part(s: &str) -> String {
    s.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

/// A battle map's folder in the pack.
pub fn map_folder(key: &str) -> String {
    format!("terrain/battles/{key}")
}

/// The variation of a tile's variation folder (its last folder).
fn variation_of(folder: &str) -> &str {
    folder.trim_end_matches('/').rsplit('/').next().unwrap_or_default()
}

/// One custom battle map: its key, type, the tile's variation folder in the pack and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapRow {
    pub key: String,
    pub map_type: &'static str,
    pub folder: String,
    pub name: String,

    /// `has_15m_walls`: a siege map whose variation is ticked.
    pub walls_15m: bool,
}

/// The maps of an export's variation folders: the first takes the key and the name, the others `<key>_<variation>` and
/// `<name> (<variation>)`.
///
/// # Errors
///
/// The map's type was not chosen ([`TYPE_NOT_CHOSEN`]).
pub fn map_rows(export: &PackExport, folders: &[String]) -> Result<Vec<MapRow>, String> {
    let map_type = map_type(&export.map_type).ok_or(TYPE_NOT_CHOSEN)?;
    let key = export.key.trim();
    let name = if export.name.trim().is_empty() { key } else { export.name.trim() };
    Ok(folders
        .iter()
        .enumerate()
        .map(|(i, folder)| {
            let variation = variation_of(folder);
            let (key, name) = if i == 0 {
                (key.to_owned(), name.to_owned())
            } else {
                (format!("{key}_{}", key_part(variation)), format!("{name} ({variation})"))
            };
            let walls_15m = map_type == "siege" && export.walls_15m.contains(variation);
            MapRow { key, map_type, folder: folder.clone(), name, walls_15m }
        })
        .collect())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A map's `map_info.xml`, in the form of TEd's custom battle maps.
pub fn map_info_xml(row: &MapRow) -> String {
    format!(
        "<map_info>\n    <display_name>{}</display_name>\n    <description>{}</description>\n    <author></author>\n    <type>{}</type>\n    \
         <team_size_1>{TEAM_SIZE}</team_size_1>\n    <team_size_2>{TEAM_SIZE}</team_size_2>\n    <defender_funds_ratio>1</defender_funds_ratio>\n    \
         <historical>0</historical>\n    <large_settlement>0</large_settlement>\n    <has_15m_walls>{}</has_15m_walls>\n</map_info>\n",
        esc(&row.name),
        esc(&format!("The tile {}, exported by the Warscape Community Editor.", row.folder)),
        row.map_type,
        u8::from(row.walls_15m),
    )
}

/// Whether a pack's file is one the first trial of this export wrote (a `battles_tables` row and its loc, which hide a map of the same
/// key). `path`: normalized.
pub fn legacy_battle_file(path: &str) -> bool {
    path.starts_with("db/battles_tables/wce_tile_") || (path.starts_with("text/db/wce_tile_") && path.ends_with(".loc"))
}

/// The keys of the loaded `battles_tables` rows (lower case), but the trial's: a map of one of these keys is not added by the game.
pub fn battle_row_keys(files: &dyn Files, schema: &Schema) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for path in files.list("db/battles_tables/", "") {
        if legacy_battle_file(&wce_vfs::normalize(&path)) {
            continue;
        }

        let Ok(bytes) = files.read(&path) else { continue };
        let mut extra = DecodeableExtraData::default();
        extra.set_schema(Some(schema));
        extra.set_table_name(Some("battles_tables"));
        let Ok(db) = DB::decode(&mut Cursor::new(&bytes), &Some(extra)) else { continue };
        let Some(i) = db.definition().fields_processed().iter().position(|f| f.name() == "key") else { continue };
        keys.extend(db.data().iter().filter_map(|r| r.get(i).map(|c| c.data_to_string().to_lowercase())));
    }

    keys
}

/// The maps an earlier export of the tile (`kept`) wrote into the same pack under another key: taken out with the new export.
pub fn gone_maps(kept: Option<&PackExport>, now: &PackExport, variations: &[String]) -> Vec<String> {
    let Some(k) = kept.filter(|k| k.pack.trim() == now.pack.trim() && !k.key.trim().is_empty()) else { return vec![] };
    if k.key.trim() == now.key.trim() {
        return vec![];
    }

    let mut out = vec![k.key.trim().to_owned()];
    out.extend(variations.iter().map(|v| format!("{}_{}", k.key.trim(), key_part(v))));
    out
}

/// What the maps are built from: the tile as the battle tile database reads its entry and the database's sets and climates, the climate
/// the editor draws it in, the kit's `environment_map.xml`, whether it has a sea, and its entry file (name, bytes).
pub struct MapInputs {
    pub db: Arc<TileDatabase>,
    pub tile: Tile,
    pub climate: String,
    pub environment_map: Vec<u8>,
    pub sea: bool,
    pub entry: (String, Vec<u8>),
}

/// What of [`MapInputs`] the tile's document says.
struct MapFacts {
    raw: PathBuf,
    entry: wce_formats::tile_entry::TileEntry,

    /// The entry's file name.
    name: String,
    climate: String,
    sea: bool,
}

/// The files of the maps of `rows` and the tile's entry, and the paths they replace.
///
/// # Errors
///
/// A map can't be built (`custom_map::build`).
pub fn map_files(rows: &[MapRow], inputs: &MapInputs) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut files = vec![(format!("{ENTRIES}/{}", inputs.entry.0), inputs.entry.1.clone())];
    for row in rows {
        let climate = (!inputs.climate.is_empty()).then_some(inputs.climate.as_str());
        let (built, messages) = custom_map::build(&CustomMap {
            db: &inputs.db,
            tile: inputs.tile.clone(),
            variation: variation_of(&row.folder),
            climate,
            environment_map: &inputs.environment_map,
            sea: inputs.sea,
        })
        .map_err(|m| format!("map {}: {m}", row.key))?;
        let dir = map_folder(&row.key);
        for m in messages {
            log::info(format!("{dir}: {m}"));
        }

        files.push((format!("{dir}/map_info.xml"), map_info_xml(row).into_bytes()));
        files.extend(built.into_iter().map(|(name, bytes)| (format!("{dir}/{name}"), bytes)));
    }

    Ok(files)
}

/// Puts the maps and the entry into the pack: the maps' folders and `gone`'s replaced whole, the trial's rows taken out, and the
/// `tile_database.bin` if no other tile of the pack needs it (module doc).
///
/// # Errors
///
/// A map can't be built, or the pack can't be written.
pub fn write_maps(
    game: &GameProfile,
    pack: &Path,
    rows: &[MapRow],
    inputs: &MapInputs,
    gone: &[String],
    keep_database: bool,
) -> Result<(), String> {
    let files = map_files(rows, inputs)?;
    let mut replace: Vec<String> = rows.iter().map(|r| map_folder(&r.key)).chain(gone.iter().map(|k| map_folder(k))).collect();
    replace.sort();
    replace.dedup();
    let replace: Vec<&str> = replace.iter().map(String::as_str).collect();
    wce_vfs::mod_pack::write_files_removing(
        game,
        pack,
        &replace,
        &|p| p == TILE_DATABASE_BIN && !keep_database || legacy_battle_file(p),
        &files,
    )
}

/// A To mod pack's work, made on the editor's thread ([`TileTool::pack_job`]) and run there (the command) or on a thread (the dialog).
pub struct PackJob {
    pub(crate) inputs: ExportInputs,
    pub export: PackExport,

    /// An earlier export's maps under another key, taken out.
    pub gone: Vec<String>,

    /// What the maps are built from; `None`: no custom battle map.
    pub map_inputs: Option<MapInputs>,

    /// What the tile places (path, the tile), and what takes the project's own among it along; `None`: whoever has the pack written sees
    /// to it.
    pub uses: Vec<(String, String)>,
    pub along: Option<wce_editor::PackAlong>,
}

impl PackJob {
    /// Compiles the tile into the pack, then writes its maps, telling `step` what it starts (what, steps done, steps). Returns the status
    /// line and the game's tile data, to keep.
    ///
    /// # Errors
    ///
    /// The compile fails or makes no terrain, a map can't be built, or the pack can't be written.
    pub fn run(self, step: &dyn Fn(String, usize, usize)) -> Result<(String, Arc<Game>), String> {
        let Self { inputs, export, gone, map_inputs, uses, along } = self;
        let pack = Path::new(&export.pack).to_path_buf();
        let extra = usize::from(map_inputs.is_some());
        let (folders, count, game) = inputs.run_into_pack(&pack, &|what, done, total| step(what, done, total + extra))?;
        let mut note = String::new();
        if let Some(inputs) = &map_inputs {
            step("Writing the custom battle map".to_owned(), folders.len(), folders.len() + 1);
            let rows = map_rows(&export, &folders)?;
            let database = wce_vfs::mod_pack::read_files(&game.profile, &pack, &|p| p == TILE_DATABASE_BIN)?;
            let location = folders.first().and_then(|f| f.trim_end_matches('/').rsplit_once('/')).map_or("", |(location, _)| location);
            let others = match (database.first(), game.data.database("battle")) {
                (Some((_, bytes)), Some(base)) => workflow::has_other_entries(base, &workflow::read_database(bytes)?, location),
                _ => false,
            };
            write_maps(&game.profile, &pack, &rows, inputs, &gone, others)?;
            let maps = rows.iter().map(|r| format!("{} ({})", r.key, r.map_type)).collect::<Vec<_>>();
            note = format!("; custom battle map {}", maps.join(", "));
        }

        if let Some(along) = along {
            for line in along.add(&pack, vec![], uses)? {
                note += &format!("; {line}");
            }
        }

        Ok((format!("saved {} into {}{note} ({count} notes in the log)", folders.join(", "), pack.display()), game))
    }
}

/// What the export's thread sends back.
enum Msg {
    Step(String, usize, usize),
    Done(Result<(String, Arc<Game>), String>),
}

/// A To mod pack running on its thread, and what its window shows.
pub(crate) struct PackRunning {
    rx: Receiver<Msg>,
    pack: String,
    step: String,
    done: usize,
    total: usize,
    started: Instant,
    step_started: Instant,
}

/// The dialog's state while it is open.
pub(crate) struct PackDialog {
    /// The open tile's key in the settings, its values, those kept before (their maps go when the key changed), the tile's location and
    /// variations.
    tile: String,
    values: PackExport,
    kept: Option<PackExport>,
    location: String,
    variations: Vec<String>,

    /// The variations that get a map: a combined project's, else the tile's own.
    map_variations: Vec<String>,

    /// The loaded `battles_tables` keys (lower case): a map of one of them would not be added. Empty without rpfm's schema.
    row_keys: BTreeSet<String>,
}

impl TileTool {
    /// The tile maps of the mounted packs (`tile_maps.rs`), when scanned for this mount; else starts the scan on a thread.
    pub(crate) fn tile_maps_for(&mut self, e: &Editor) -> Option<Arc<TileMaps>> {
        let files = e.files()?;
        let mount = files.mount_id();
        if let Some(m) = self.tile_maps.as_ref().filter(|m| m.mount == mount) {
            return Some(m.clone());
        }

        if let Some((for_mount, rx)) = &self.tile_maps_job
            && *for_mount == mount
        {
            if let Ok(m) = rx.try_recv() {
                for (f, why) in &m.unreadable {
                    log::warn(format!("tile maps: {f} could not be read: {why}"));
                }

                let m = Arc::new(m);
                self.tile_maps = Some(m.clone());
                self.tile_maps_job = None;
                return Some(m);
            }

            return None;
        }

        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::tile_maps::scan(files.as_ref()));
        });
        self.tile_maps_job = Some((mount, rx));
        None
    }

    /// What the open tile's custom battle maps are built from (`MapInputs`): its entry as the battle tile database reads it, with the
    /// database's sets and climates (the Map context's: the projects', the kits' and the packs'), the climate the editor draws it in, the
    /// first kit's `environment_map.xml`, `has_sea`, its entry file.
    ///
    /// # Errors
    ///
    /// No tile, no database entry or entry file, no tile database, or a game without kit tiles.
    pub(crate) fn map_inputs(&mut self, e: &mut Editor) -> Result<MapInputs, String> {
        if !e.game().features.kit_tiles {
            return Err(format!("{}: a custom battle map is made for a game whose kit has battle tiles", e.game().display_name));
        }

        self.prepare_neighbours(e);
        let id = document_id(e).ok_or("no tile is open")?;
        let d = e.docs.find_as::<TileDocument>(id).ok_or("no tile is open")?;
        let facts = self.map_facts(d)?;
        self.map_inputs_with(e, facts)
    }

    /// [`TileTool::map_inputs`] of a tile that is not open.
    ///
    /// # Errors
    ///
    /// As [`TileTool::map_inputs`].
    pub(crate) fn map_inputs_of(&mut self, e: &mut Editor, d: &TileDocument) -> Result<MapInputs, String> {
        self.prepare_neighbours(e);
        let facts = self.map_facts(d)?;
        self.map_inputs_with(e, facts)
    }

    /// What a map needs of the tile's document.
    fn map_facts(&self, d: &TileDocument) -> Result<MapFacts, String> {
        let raw = self.context.raw_of(d).ok_or("the tile is not in an assembly kit layout: no tile database")?;
        let entry = d.project().entry.clone().ok_or("the tile has no database entry")?;
        let name = entry.file().file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("the tile's entry has no file name")?;
        let climate = d.tile().terrain_look().climate.clone();
        Ok(MapFacts { raw, entry, name, climate, sea: d.tile().has_sea() })
    }

    fn map_inputs_with(&mut self, e: &mut Editor, facts: MapFacts) -> Result<MapInputs, String> {
        let MapFacts { raw, entry, name, climate, sea } = facts;
        let db = crate::context_panel::database(&mut self.context, &raw)?;
        let tile = db.tile_from_entry(&entry);
        let environment_map = self
            .kit_roots(e)
            .iter()
            .find_map(|r| std::fs::read(r.join("warscape_asset_variation_db/environment_map.xml")).ok())
            .unwrap_or_else(|| {
                log::warn("to mod pack: no kit has warscape_asset_variation_db/environment_map.xml: the map's climates list no weather");
                vec![]
            });
        Ok(MapInputs { db, tile, climate, environment_map, sea, entry: (name, entry.save()) })
    }

    /// The open tile's To mod pack values: those kept for it, else the game's last pack, a key and name from the tile's name (its
    /// location's last folder), `land`, the map by the tile maps.
    pub(crate) fn pack_export_values(e: &mut Editor) -> Option<(String, PackExport, Option<PackExport>)> {
        let doc = document(e)?;
        let key = doc.source_key();
        let location = doc.project().info.location.replace('\\', "/");
        let name = location.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
        let kept = e.tool_settings::<TileSettings>(SETTINGS_ID).pack_exports.get(&key).cloned();
        let values = kept.clone().unwrap_or_else(|| PackExport {
            pack: Self::default_mod_pack(e).display().to_string(),
            map: None,
            key: format!("wce_{}", key_part(&name.to_lowercase())),
            map_type: String::new(),
            name,
            walls_15m: BTreeSet::new(),
        });
        Some((key, values, kept))
    }

    /// Opens the dialog for the open tile, and starts the tile maps' scan when it is not there.
    pub(crate) fn open_pack_dialog(&mut self, e: &mut Editor) {
        let Some((tile, values, kept)) = Self::pack_export_values(e) else { return };
        let Some(d) = document(e) else { return };
        let location = d.project().info.location.clone();
        let variations = d.tile().variations().to_vec();
        let map_variations = if variations.is_empty() { vec![d.project().info.variation.clone()] } else { variations.clone() };
        let row_keys = e
            .files()
            .zip(crate::tool::walls_schema(e).ok())
            .map(|(files, schema)| battle_row_keys(files.as_ref(), &schema))
            .unwrap_or_default();
        let _ = self.tile_maps_for(e);
        self.pack_dialog = Some(PackDialog { tile, values, kept, location, variations, map_variations, row_keys });
        self.pack_dialog_open = true;
    }

    pub(crate) fn draw_pack_dialog(&mut self, e: &mut Editor) {
        const TITLE: &str = "Export to mod pack";
        const WIDTH: f32 = 520.0;
        if std::mem::take(&mut self.pack_dialog_open) {
            gui::open_popup(TITLE);
        }

        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let Some(mut d) = self.pack_dialog.take() else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        gui::dummy(gui::v2(WIDTH, 0.0));

        // The pack.
        let pack_tip = "The pack the tile goes into: created if missing, the tile's folder in it replaced. Kept for this tile.";
        let r = styled::row("Mod pack", pack_tip);
        let browse_label = format!("{}  Browse##pack_export", icons::FOLDER_OPEN);
        let browse_w = gui::button_width(&browse_label) + gui::item_spacing().x;
        gui::set_next_item_width((r.width - browse_w).max(60.0));
        gui::input_text("##pack_export_pack", Some("the .pack file"), &mut d.values.pack, 1024, 0);
        if gui::is_item_hovered() {
            gui::set_tooltip(pack_tip);
        }

        gui::same_line();
        if gui::button(&browse_label) {
            file_dialogs::ask_file("pack_export.pack", true, Path::new(&d.values.pack), &[("Mod pack".to_owned(), "*.pack".to_owned())]);
        }

        // The pack chosen (the dialog answers in a later frame).
        if let Some(p) = file_dialogs::answer("pack_export.pack") {
            d.values.pack = p.display().to_string();
        }

        if gui::is_item_hovered() {
            gui::set_tooltip("Choose the .pack file.");
        }

        // The map: by the tile maps, unless ticked or cleared here.
        let maps = self.tile_maps_for(e);
        let placed = maps.as_ref().map(|m| m.maps_of(&d.location));
        let by_scan = placed.as_ref().map(BTreeMap::is_empty);
        let mut map = d.values.map.or(by_scan).unwrap_or(false);
        gui::begin_disabled(d.values.map.is_none() && by_scan.is_none());
        let (_, clicked) = styled::toggle_row("pack_export_map", "Custom battle map", &mut map, "");
        gui::end_disabled();
        if clicked {
            d.values.map = Some(map);
        }

        if gui::is_item_hovered_allow_disabled() {
            gui::set_tooltip(
                "Adds a map of the tile to the game's custom battle list. On by default for a tile in no tile map of the loaded \
                 packs.",
            );
        }

        if d.values.map.is_some() && by_scan.is_some_and(|b| b != map) {
            if gui::reset_button("pack_export_map", false, "Back to the default: on only for a tile in no tile map of the loaded packs.") {
                d.values.map = None;
            }

            gui::same_line();
        }

        gui::push_text_wrap_pos(0.0);
        match &placed {
            None => gui::text_colored(theme::dim(), "Looking for the tile in the packs' tile maps..."),
            Some(p) if p.is_empty() => gui::text_colored(theme::dim(), "In no tile map of the loaded packs."),
            Some(p) => {
                let list = p.iter().map(|(m, v)| format!("{} ({})", m.rsplit('/').next().unwrap_or(m), v.join(", "))).collect::<Vec<_>>();
                gui::text_colored(theme::dim(), &format!("In the tile map(s): {}.", list.join("; ")));
            }
        }

        gui::pop_text_wrap_pos();
        let key = d.values.key.trim().to_owned();
        let bad_key = map && (key.is_empty() || key_part(&key) != key || d.row_keys.contains(&key.to_lowercase()));
        if map {
            let r = styled::row("Key", "The map's folder in the pack (terrain/battles/<key>/). Kept for this tile.");
            gui::set_next_item_width(r.width);
            gui::input_text("##pack_export_key", Some("the map's folder"), &mut d.values.key, 256, 0);
            if key.is_empty() || key_part(&key) != key {
                r.next_line();
                gui::text_colored(theme::warning(), "Letters, digits and _ only.");
            } else if d.row_keys.contains(&key.to_lowercase()) {
                r.next_line();
                gui::text_colored(theme::error(), "A battles table row has this key: the game would not add the map.");
            }

            let r = styled::row("Name", "The map's name in the game's custom battle list.");
            gui::set_next_item_width(r.width);
            gui::input_text("##pack_export_name", Some("the key"), &mut d.values.name, 256, 0);
            let r = styled::row("Type", "The kind of battle the map is for.");
            gui::set_next_item_width(r.width);
            let shown = map_type(&d.values.map_type);
            if gui::begin_combo("##pack_export_type", shown.unwrap_or("Choose...")) {
                for (t, what) in MAP_TYPES {
                    if gui::selectable(&format!("{t}##pack_export_type"), shown == Some(t), 0) {
                        d.values.map_type = t.to_owned();
                    }

                    if gui::is_item_hovered() {
                        gui::set_tooltip(what);
                    }
                }

                gui::end_combo();
            }

            if shown.is_none() {
                r.next_line();
                gui::text_colored(theme::warning(), "Choose the type: a settlement is siege. Launch in game uses it too.");
            } else if shown == Some("naval") {
                r.next_line();
                gui::text_colored(theme::warning(), &format!("{}  Naval maps are untested.", icons::TRIANGLE_ALERT));
            }

            // A siege map's walls: 15 m or not, per variation.
            if shown == Some("siege") {
                let one = d.map_variations.len() == 1;
                let r = styled::row(
                    "15 m walls",
                    "The map's walls are 15 m stone walls, not 8 m ones; the game chooses the siege equipment by it. Kept for this \
                     tile.",
                );
                for (i, v) in d.map_variations.iter().enumerate() {
                    if i > 0 {
                        r.next_line();
                    }

                    let mut on = d.values.walls_15m.contains(v);
                    let label = if one { "##pack_export_15m".to_owned() } else { format!("{v}##pack_export_15m") };
                    if gui::checkbox(&label, &mut on) {
                        if on {
                            d.values.walls_15m.insert(v.clone());
                        } else {
                            d.values.walls_15m.remove(v);
                        }
                    }
                }
            }

            if d.variations.len() > 1 {
                gui::text_colored(theme::dim(), "A combined project: each other exported variation gets <key>_<variation>.");
            }
        }

        gui::separator();
        let undecided = d.values.map.is_none() && by_scan.is_none();
        let (enabled, tip) = if d.values.pack.trim().is_empty() {
            (false, "Give the mod pack first.")
        } else if bad_key {
            (false, "Give the map a key that is free and has letters, digits and _ only.")
        } else if map && map_type(&d.values.map_type).is_none() {
            (false, "Choose the map's type first.")
        } else if undecided {
            (false, "Waiting for the scan of the packs' tile maps.")
        } else if map {
            (true, "Saves the tile and compiles it into the mod pack, with its custom battle map.")
        } else {
            (true, "Saves the tile and compiles it into the mod pack.")
        };
        let export = styled::wide_button(&format!("{}  Export", icons::PACKAGE), 0.0, enabled, tip);
        gui::same_line();
        let cancel = gui::button("Cancel") || gui::is_key_pressed(gui::KEY_ESCAPE, true);
        if export {
            d.values.pack = d.values.pack.trim().to_owned();
            d.values.key = key;
            let kept = d.values.clone();
            e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| {
                s.pack_exports.insert(d.tile.clone(), kept.clone());
            });
            // What is exported: the map resolved.
            let values = PackExport { map: Some(map), ..d.values.clone() };
            let gone = if map { gone_maps(d.kept.as_ref(), &values, &d.variations) } else { vec![] };
            if !self.terrain_blocked(e, crate::terrain_prompt::Then::Pack(values.clone(), gone.clone()))
                && let Err(m) = self.start_pack_export(e, &values, &gone, None)
            {
                e.status(&format!("export failed: {m}"), false);
            }
        }

        if export || cancel {
            gui::close_current_popup();
        } else {
            self.pack_dialog = Some(d);
        }

        gui::end_popup();
    }
}

impl TileTool {
    /// Starts To mod pack on a thread (the tile saved and its parts taken here first) behind its progress window.
    ///
    /// # Errors
    ///
    /// As [`TileTool::pack_job`]; or an export to a mod pack is running already.
    pub(crate) fn start_pack_export(
        &mut self,
        e: &mut Editor,
        export: &PackExport,
        gone: &[String],
        only: Option<&[String]>,
    ) -> Result<(), String> {
        if self.pack_running.is_some() {
            return Err("an export to a mod pack is running already".to_owned());
        }

        let job = self.pack_job(e, export, gone, only)?;
        let (tx, rx) = channel();
        activity::clear();
        let progress = tx.clone();
        std::thread::Builder::new()
            .name("wce-pack-export".to_owned())
            .spawn(move || {
                let r = job.run(&|what, done, total| {
                    let _ = progress.send(Msg::Step(what, done, total));
                });
                let _ = tx.send(Msg::Done(r));
            })
            .map_err(|err| format!("the export's thread: {err}"))?;
        let now = Instant::now();
        self.pack_running = Some(PackRunning {
            rx,
            pack: export.pack.clone(),
            step: "Starting".to_owned(),
            done: 0,
            total: 1,
            started: now,
            step_started: now,
        });
        self.pack_progress_open = true;
        Ok(())
    }

    /// The window while To mod pack runs: the step (a variation compiled, the map written) with what the compile is doing
    /// (`wce_foundation::activity`), the time taken and a bar of the steps done; the result goes to the status line when it ends.
    pub(crate) fn draw_pack_progress(&mut self, e: &mut Editor) {
        const TITLE: &str = "Exporting to mod pack";
        let Some(job) = self.pack_running.as_mut() else { return };
        let mut finished = None;
        loop {
            match job.rx.try_recv() {
                Ok(Msg::Step(what, done, total)) => {
                    (job.step, job.done, job.total) = (what, done, total.max(1));
                    job.step_started = Instant::now();
                }

                Ok(Msg::Done(r)) => {
                    finished = Some(r);
                    break;
                }

                Err(std::sync::mpsc::TryRecvError::Empty) => break,

                // The thread gone without a word: it panicked.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    finished = Some(Err("the export's thread stopped (see the log)".to_owned()));
                    break;
                }
            }
        }

        if let Some(r) = finished {
            let took = job.started.elapsed().as_secs_f32();
            let pack = job.pack.clone();
            self.pack_running = None;
            let msg = match r {
                Ok((msg, game)) => {
                    self.pack_done(e, &pack, game);
                    format!("{msg} in {took:.0} s")
                }

                Err(m) => format!("export failed: {m}"),
            };
            log::info(format!("to mod pack: {msg}"));
            e.status(&msg, false);
            return;
        }

        if std::mem::take(&mut self.pack_progress_open) {
            gui::open_popup(TITLE);
        }

        if !gui::begin_popup_modal(TITLE, None, gui::WINDOW_ALWAYS_AUTO_RESIZE) {
            return;
        }

        let Some(job) = self.pack_running.as_ref() else {
            gui::close_current_popup();
            gui::end_popup();
            return;
        };

        gui::text_disabled(&job.pack);
        gui::separator();
        let line = gui::text_line_height();
        gui::spinner(line * 0.5, 2.0, theme::text());
        gui::same_line();
        gui::text(&format!("{}...  {:.1} s", job.step, job.step_started.elapsed().as_secs_f32()));
        crate::launch_prompt::draw_activity(line);
        gui::spacing();

        // The steps done, and the current one creeping on (never quite full) so that the bar moves.
        let within = 1.0 - 1.0 / (1.0 + job.step_started.elapsed().as_secs_f32() / 8.0);
        let fraction = (job.done as f32 + within * 0.9) / job.total as f32;
        let elapsed = job.started.elapsed().as_secs_f32();
        let overlay = if job.total > 1 {
            format!("step {} of {}, {elapsed:.0} s", (job.done + 1).min(job.total), job.total)
        } else {
            format!("{elapsed:.0} s")
        };
        gui::progress_bar(fraction, crate::open_progress::PROGRESS_WIDTH, &overlay);
        gui::end_popup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn export(key: &str, name: &str, t: &str) -> PackExport {
        PackExport { pack: "x.pack".into(), map: Some(true), key: key.into(), map_type: t.into(), name: name.into(), ..Default::default() }
    }

    #[test]
    fn walls_15m_per_variation_and_for_sieges_only() {
        let folders = ["terrain/tiles/battle/_ak/fort/minor".to_owned(), "terrain/tiles/battle/_ak/fort/major".to_owned()];
        let mut siege = export("wce_fort", "Fort", "siege");
        siege.walls_15m.insert("major".into());
        let rows = map_rows(&siege, &folders).unwrap();
        assert_eq!((rows[0].walls_15m, rows[1].walls_15m), (false, true));
        assert!(map_info_xml(&rows[0]).contains("<has_15m_walls>0</has_15m_walls>"));
        assert!(map_info_xml(&rows[1]).contains("<has_15m_walls>1</has_15m_walls>"));
        let land = PackExport { map_type: "land".into(), ..siege };
        assert!(map_rows(&land, &folders).unwrap().iter().all(|r| !r.walls_15m), "a land map never has them");
    }

    #[test]
    fn maps_per_variation() {
        let folders = ["terrain/tiles/battle/_ak/hill/aa".to_owned(), "terrain/tiles/battle/_ak/hill/b-2".to_owned()];
        let rows = map_rows(&export("wce_hill", "Hill", "siege"), &folders).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].key.as_str(), rows[0].name.as_str(), rows[0].map_type), ("wce_hill", "Hill", "siege"));
        assert_eq!((rows[1].key.as_str(), rows[1].name.as_str()), ("wce_hill_b_2", "Hill (b-2)"));
        assert_eq!(map_rows(&export("k", "", "land"), &folders[..1]).unwrap()[0].name, "k");
        // No type, or one the game does not know: never one chosen for the user.
        assert!(map_rows(&export("k", "", ""), &folders[..1]).is_err());
        assert!(map_rows(&export("k", "", "classic"), &folders[..1]).is_err());
    }

    #[test]
    fn map_info_reads_as_teds() {
        let row = MapRow {
            key: "k".into(),
            map_type: "siege",
            folder: "terrain/tiles/battle/a/b/c".into(),
            name: "A & B".into(),
            walls_15m: false,
        };
        let x = map_info_xml(&row);
        assert!(x.contains("<display_name>A &amp; B</display_name>") && x.contains("<type>siege</type>"));
        assert!(x.contains("<team_size_1>4</team_size_1>"));
    }

    #[test]
    fn legacy_rows_are_the_trials_only() {
        assert!(legacy_battle_file("db/battles_tables/wce_tile_battle_assembly_kit_x_battlefield"));
        assert!(legacy_battle_file("text/db/wce_tile_battle_assembly_kit_x_battlefield.loc"));
        assert!(!legacy_battle_file("db/battles_tables/battles"));
        assert!(!legacy_battle_file("text/db/wce_tile_notes.txt"));
    }

    #[test]
    fn a_changed_key_takes_the_old_maps_out() {
        let kept = export("old", "", "land");
        assert_eq!(gone_maps(Some(&kept), &export("new", "", "land"), &["aa".into()]), ["old", "old_aa"]);
        assert!(gone_maps(Some(&kept), &export("old", "", "land"), &[]).is_empty());
        let mut elsewhere = export("new", "", "land");
        elsewhere.pack = "y.pack".into();
        assert!(gone_maps(Some(&kept), &elsewhere, &[]).is_empty());
    }
}
