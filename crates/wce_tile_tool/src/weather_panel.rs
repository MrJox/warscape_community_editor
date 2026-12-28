//! The Tile panel's Weather section: which environment files the game picks for the tile (the kit's environment_map.xml under the filters; for
//! a tile outside a kit, like an exported one decompiled into the workspace, or with a mod pack that overrides the variation database, the
//! packs' variation database),
//! searchable by text, and the one that lights the tile. Nothing here needs the Weather tool: the file is read from the packs (see
//! `Editor::set_weather_preview`); when the Weather tool has the same file open, the tile follows its edits.
//!
//! Each tile keeps its choice and its filters in the settings (`[tools.tile] weathers`, by the tile's folder). A tile without a weather file
//! gets the first dry one without snow the filters allow.
//!
//! The climate and the season are set in one place, the climate and season chips: they are the tile's terrain look (the ground's textures,
//! its trees and grass), and the weather's climate and season filters follow it (`follow_look`), as the game lights a battle with its
//! climate's and season's weather. The rest are chips too (precipitation, time of day, climate change with its auto), or in the cloud chip's
//! popup with the files (campaign, snow attrition); battle type is land. The Weather panel this was is gone.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::asset_variation_db::{AssetVariationDb, VariationMatches, VariationQuery};
use wce_editor::chips::{begin_chip_popup, chip};
use wce_editor::editor::Editor;
use wce_editor::{gui, icons, theme};
use wce_editor_core::document::Document;
use wce_foundation::log;
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::tile_document::TileDocument;
use wce_vfs::normalize;

use crate::settings::{SETTINGS_ID, TileSettings, TileWeather};
use crate::styled;
use wce_tool_ui::pills::{ChipValue, popup_chip, value_chip, value_rows};

/// The game's variation database in the packs (what the Weather tool's picker reads too).
const PACKS_DB: &str = "warscape_asset_variation_db/warscape_asset_variation_db.bin";

/// The filters: as the panel labels them, their categories in environment_map.xml, and what the game sends for them when it picks a
/// battle's weather (docs/re/variation_db.md, "What the engine asks for").
pub const FILTERS: [(&str, &str, &str); 8] = [
    (
        "campaign",
        "map",
        "The campaign the battle is fought in (its map's name): each has its own set of weathers. The game asks again with default_map \
         when its map has none, so default_map is every other campaign (Attila's main one among them) and custom battles. Follows the \
         Map context's map while it shows one.",
    ),
    ("climate", "climate", "The tile's climate, set by the climate chip over the viewport (the ground follows it too)."),
    ("season", "season", "The tile's season, set by the season chip over the viewport (the ground follows it too)."),
    (
        "climate change",
        "climate_change_index",
        "The campaign's climate change phase (cc0 at its start; Attila's darkening world raises it with the turns, or with the \
         leading player's imperium). cc0 outside a campaign.",
    ),
    ("precipitation", "precipitation", "Dry, rain, snow or fog: the battle's weather as the campaign rolled it."),
    ("time of day", "time_of_day", "A day or a night battle."),
    ("battle type", "battle_types", "Land or sea. A tile is a land battle, so it is always land here."),
    (
        "snow attrition",
        "snow_attrition",
        "Whether the battle is where the campaign has snow attrition: on picks among the snow weathers (snowfall in any season, dry \
         winter days), off among the others.",
    ),
];

/// The filters that follow the tile's terrain look (set by the climate and season chips), not set on their own.
const LOOK_FILTERS: [&str; 2] = ["climate", "season"];

/// The filters in the cloud chip's popup (the others have chips of their own, follow the tile's look, or are fixed).
const POPUP_FILTERS: [&str; 2] = ["map", "snow_attrition"];

/// The climate change chip's auto: seconds per phase.
const AUTO_PHASE_S: f64 = 30.0;

/// The filters fixed for a tile: (category, the value it always has).
const FIXED_FILTERS: [(&str, &str); 1] = [("battle_types", "land")];

/// A filter's value's short name (no key after it), for a segmented choice.
fn short_value_name<'a>(category: &str, value: &'a str) -> &'a str {
    match (category, value) {
        ("snow_attrition", "snow_attrition_on") => "on",
        ("snow_attrition", "snow_attrition_off") => "off",
        _ => value,
    }
}

/// A filter's value as the panel shows it.
fn value_name(category: &str, value: &str) -> String {
    if category == "climate_change_index"
        && let Some(n) = value.strip_prefix("cc")
    {
        return format!("phase {n} ({value})");
    }

    let named = match (category, value) {
        ("map", "cha_attila_map") => "Age of Charlemagne",
        ("map", "bel_attila_map") => "The Last Roman",
        ("map", "default_map") => "any other: the main campaign (TDD's too), custom battles",
        ("season", "sp") => "spring",
        ("season", "su") => "summer",
        ("season", "ha") => "harvest",
        ("season", "au") => "autumn",
        ("season", "wi") => "winter",
        ("snow_attrition", "snow_attrition_on") => "on",
        ("snow_attrition", "snow_attrition_off") => "off",
        _ => return value.to_owned(),
    };
    format!("{named} ({value})")
}

/// A label or a heading with its first letter upper case (the filters' and chips' names are lower case for running text).
fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// What "any" of a popup filter gives.
fn any_tip(category: &str) -> &'static str {
    match category {
        "map" => "Any: the files of every campaign.",
        "snow_attrition" => "Any: the files with snow attrition on and off.",
        _ => "Any: the files of every value.",
    }
}

/// The weather's own chips over the viewport (after the climate and season ones): icon, category, what it is.
const CHIPS: [(&str, &str, &str); 2] =
    [(icons::CLOUD_RAIN, "precipitation", "precipitation"), (icons::CLOCK, "time_of_day", "time of day")];

/// The battle seasons, as the terrain look and the weather database spell them: four, and Three Kingdoms' harvest (`ha`) where the
/// database has it.
fn battle_seasons(env: Option<&AssetVariationDb>) -> Vec<&'static str> {
    let harvest = env.and_then(|env| env.category("season")).is_some_and(|season| season.values().iter().any(|v| v == "ha"));
    ["sp", "su", "ha", "au", "wi"].into_iter().filter(|s| *s != "ha" || harvest).collect()
}

/// The environments the game picks from under `query`. Three Kingdoms' database has every battle's in the namespace `battle`, beside those
/// of single maps in namespaces of their own.
fn environments_for<'a>(env: &'a AssetVariationDb, query: &VariationQuery) -> VariationMatches<'a> {
    match env.entry_in("battle", "environment") {
        Some(_) => env.matches_in("battle", "environment", query),
        None => env.matches("environment", query),
    }
}

#[derive(Default)]
pub(crate) struct WeatherUi {
    /// The kit's environment_map.xml, else the packs' variation database.
    env: Option<AssetVariationDb>,
    status: String,

    /// The tile shown (its folder, the document's `source_key`); its choice and filters are in the settings.
    tile: String,
    choice: TileWeather,

    /// Words (and-ed) the listed files must contain.
    search: String,

    /// The terrain look's climate and season the filters were last set from (`follow_look`).
    look: (String, String),

    /// The Map context's map the campaign filter was last set from (`follow_campaign`).
    campaign: Option<String>,

    /// The climate change chip's auto: when the phase last changed (`update` steps it every `AUTO_PHASE_S`).
    cc_auto: Option<f64>,
}

/// True when `file` holds every word of `search` (case-insensitive).
fn matches_words(file: &str, search: &str) -> bool {
    let file = file.to_lowercase();
    search.to_lowercase().split_whitespace().all(|w| file.contains(w))
}

impl WeatherUi {
    /// The open tile's weather: its file and its list's filters.
    pub(crate) fn choice(&self) -> &TileWeather {
        &self.choice
    }

    /// The tile the choice is for (the document's `source_key`).
    pub(crate) fn tile(&self) -> &str {
        &self.tile
    }

    /// A tile became the one the tool works on: read its kit's environment map, take up its remembered weather (or the filters of its look),
    /// and light it.
    pub(crate) fn tile_changed(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let dir = d.project().dir.clone();
        let look = d.tile().terrain_look().clone();
        self.tile = d.source_key();
        self.load_database(e, &dir);

        self.look = Default::default();
        self.campaign = None;
        let remembered = e.tool_settings::<TileSettings>(SETTINGS_ID).weathers.get(&self.tile).cloned();
        self.choice = remembered.unwrap_or_else(|| {
            // Only what the database has: a value it lacks matches nothing (Three Kingdoms' has no maps).
            let mut query = BTreeMap::new();
            for (category, value) in [("map", "default_map"), ("climate", &look.climate), ("season", &look.season)] {
                if let Some(v) = self.value_of(category, value) {
                    query.insert(category.to_owned(), v);
                }
            }

            TileWeather { file: String::new(), query }
        });

        for (category, value) in FIXED_FILTERS {
            let value = self.value_of(category, value).unwrap_or_default();
            self.choice.query.insert(category.to_owned(), value);
        }

        if self.choice.file.is_empty()
            && let Some(file) = self.first_dry()
        {
            match self.set_file(e, &file) {
                Ok(_) => log::info(format!("the tile's weather: {file} (the first dry one)")),
                Err(m) => e.status(&format!("the tile's weather: {m}"), true),
            }

            return;
        }

        let file = self.choice.file.clone();
        if let Err(m) = e.set_weather_preview(Some(&file).filter(|f| !f.is_empty()).map(String::as_str)) {
            e.status(&format!("the tile's weather: {m}"), true);
        }
    }

    /// The tile's climate or season changed (the chips, its map context's placement, `tile_terrain`), or the tile was opened: the
    /// weather's climate and season filters become the terrain look's (any when the database has no such value), and a weather they no
    /// longer let through gives way to the first dry one without snow they do, as the game lights a battle with its climate's and season's
    /// weather.
    pub(crate) fn follow_look(&mut self, e: &mut Editor, climate: &str, season: &str) {
        if self.tile.is_empty() || self.env.is_none() || (self.look.0 == climate && self.look.1 == season) {
            return;
        }

        self.look = (climate.to_owned(), season.to_owned());
        let mut changed = false;
        for (category, value) in [("climate", climate), ("season", season)] {
            let value = self.value_of(category, value).unwrap_or_default();
            if self.choice.query.get(category) != Some(&value) {
                self.choice.query.insert(category.to_owned(), value);
                changed = true;
            }
        }

        if !changed {
            return;
        }

        self.remember(e);
        self.relight(e, &format!("{climate}, {}", crate::ground_views::season_name(season)));
    }

    /// The Map context's map changed (`None`: it shows none): the campaign filter becomes that map, else `default_map` when the database
    /// has no such map (as the game asks again with it). Only on a change, so a campaign picked by hand stays until the next map.
    pub(crate) fn follow_campaign(&mut self, e: &mut Editor, map: Option<&str>) {
        if self.tile.is_empty() || self.env.is_none() || self.campaign.as_deref() == map {
            return;
        }

        self.campaign = map.map(str::to_owned);
        let Some(map) = map else { return };
        let value = self.value_of("map", map).or_else(|| self.value_of("map", "default_map")).unwrap_or_default();
        if self.choice.query.get("map") == Some(&value) {
            return;
        }

        self.choice.query.insert("map".to_owned(), value.clone());
        self.remember(e);
        self.relight(e, &format!("campaign {value}"));
    }

    /// The filters changed: the file lighting the tile stays if they still let it through, else (precipitation any) the first dry one
    /// without snow, else the first one; `what` names the change in the status line when nothing passes.
    fn relight(&mut self, e: &mut Editor, what: &str) {
        let files = self.passing();
        let current = e.weather_preview().map(str::to_owned);
        if current.as_deref().is_some_and(|c| files.iter().any(|f| normalize(f) == c)) {
            return;
        }

        let precipitation = self.choice.query.get("precipitation").is_some_and(|v| !v.is_empty());
        let pick = if precipitation { None } else { self.first_dry() }.or_else(|| files.first().cloned());
        match pick {
            Some(file) => self.apply(e, &file),
            None => e.status(&format!("no weather file for {what} on this map"), true),
        }
    }

    /// The files the filters let through (the search is not applied).
    fn passing(&self) -> Vec<String> {
        let Some(env) = &self.env else { return vec![] };
        let query = self.choice.query.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.clone(), v.clone())).collect();
        environments_for(env, &query).variations.iter().map(|v| v.filename().clone()).collect()
    }

    /// The first dry weather without snow under the tile's filters: among the files the game picks with precipitation `dry` (else the files
    /// named dry, else all of them), the first one not named snow, else the first one (the search is not applied).
    fn first_dry(&self) -> Option<String> {
        let env = self.env.as_ref()?;
        let query: BTreeMap<String, String> =
            self.choice.query.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.clone(), v.clone())).collect();
        let files = |query: &BTreeMap<String, String>| {
            environments_for(env, query).variations.iter().map(|v| v.filename().clone()).collect::<Vec<_>>()
        };
        let named = |f: &String, word: &str| f.to_lowercase().contains(word);
        let mut dry = self
            .value_of("precipitation", "dry")
            .map(|value| {
                let mut q = query.clone();
                q.insert("precipitation".to_owned(), value);
                files(&q)
            })
            .unwrap_or_default();

        if dry.is_empty() {
            let all = files(&query);
            dry = all.iter().filter(|f| named(f, "dry")).cloned().collect();
            if dry.is_empty() {
                dry = all;
            }
        }

        dry.iter().find(|f| !named(f, "snow")).or_else(|| dry.first()).cloned()
    }

    /// The database's spelling of a value of a category (case-insensitive), if it has it.
    fn value_of(&self, category: &str, value: &str) -> Option<String> {
        let values = self.env.as_ref()?.category(category)?.values().clone();
        values.into_iter().find(|v| v.eq_ignore_ascii_case(value))
    }

    /// Which environment files the game picks: the packs' variation database when a mod pack overrides it (the kit's environment_map.xml is
    /// the vanilla one, without the mod's weather), else the first environment_map.xml of the tile's own kit, the projects' kit layout and
    /// the Assembly Kits in the settings' order, else the packs' database.
    fn load_database(&mut self, e: &Editor, tile_dir: &Path) {
        let roots = wce_tile::sources::kit_raw_roots(e.settings_ref());
        let kit = Self::kit_environment_map(tile_dir, &roots).filter(|_| !Self::mod_overrides_database(e));
        let (loaded, source) = match kit {
            Some(Ok(db)) => (Ok(db), "the kit's environment_map.xml"),
            Some(Err(err)) => (Err(err), "the kit's environment_map.xml"),
            None => match Self::packs_database(e) {
                Ok(db) => (Ok(db), "the packs' variation database"),
                // Rome 2 has none: the weather's folders say the same.
                Err(_) => (Self::folders_database(e), "the packs' weather folders"),
            },
        };

        match loaded {
            Ok(mut db) => {
                // The game's .bin names the category `battle_type`, the kit's environment_map.xml `battle_types`: the panel uses the
                // latter (the names change nothing in the matching, which goes by the values' bits; this copy is not saved).
                if db.category("battle_types").is_none() && db.category("battle_type").is_some() {
                    let _ = db.rename_category("battle_type", "battle_types");
                }

                let files = db.entry("environment").map_or(0, |entry| entry.variations().len());
                self.status = format!("{files} environment files ({source})");
                self.env = Some(db);
            }

            Err(err) => {
                self.status = format!("{source}: {err}");
                self.env = None;
            }
        }
    }

    /// The environment_map.xml of the kit around the tile; `None` when the tile is in no kit or the kit has none.
    fn kit_environment_map(tile_dir: &Path, roots: &[std::path::PathBuf]) -> Option<Result<AssetVariationDb, String>> {
        let g = tile_dir.display().to_string().replace('\\', "/");
        let own = g.find("/raw_data/").map(|at| std::path::PathBuf::from(&g[..at + 10]));
        let mut all = own.into_iter().collect::<Vec<_>>();
        all.extend(roots.iter().cloned());
        let p = wce_tile::sources::first_file(&all, "warscape_asset_variation_db/environment_map.xml")?;
        let bytes = std::fs::read(&p).ok()?;
        Some(AssetVariationDb::from_environment_map(&String::from_utf8_lossy(&bytes)).map_err(|err| err.to_string()))
    }

    /// If the winning variation database is a mod pack's (the vanilla one is what the kit's environment_map.xml was made from).
    fn mod_overrides_database(e: &Editor) -> bool {
        e.vfs().is_some_and(|vfs| vfs.owner(PACKS_DB).and_then(|i| vfs.packs().get(i)).is_some_and(|pack| pack.is_mod))
    }

    /// The variation database the game uses: the winning pack's .bin.
    fn packs_database(e: &Editor) -> Result<AssetVariationDb, String> {
        let vfs = e.vfs().ok_or("the game packs are not mounted")?;
        let bytes = vfs.read(PACKS_DB).map_err(|err| format!("{PACKS_DB}: {err}"))?;
        AssetVariationDb::decode(&mut Cursor::new(bytes), &None).map_err(|err| format!("{PACKS_DB}: {err}"))
    }

    /// A variation database made from the packs' weather folders, for a game without one (Rome 2), as the game chooses (fn
    /// 0x114ecc90): it lists `weather/<climate>/<season>/land/<day|night>/<precipitation>/*.environment` with the battle's season, and only
    /// when that folder has none the `default` season's (and last `weather/default/default/...`), then picks one at random. So a `default`
    /// season file is listed for the seasons whose own folder lacks its kind; the paths without a season level are never read by the game.
    /// The climate folder is the climate (`default`: every climate).
    fn folders_database(e: &Editor) -> Result<AssetVariationDb, String> {
        let vfs = e.vfs().ok_or("the game packs are not mounted")?;
        const SEASONS: [&str; 4] = ["sp", "su", "au", "wi"];

        // (climate, season, land|sea, day|night, precipitation, path)
        let mut files = Vec::new();
        for path in vfs.list("weather/", ".environment") {
            let parts = path.split('/').collect::<Vec<_>>();
            let [_, climate, season, battle, time, precipitation, _] = parts[..] else { continue };
            if !["land", "sea"].contains(&battle) || !["day", "night"].contains(&time) {
                continue;
            }

            files.push((climate.to_owned(), season.to_owned(), battle, time, precipitation, path.replace('/', "\\")));
        }

        let own: std::collections::BTreeSet<(String, String, &str, &str, &str)> =
            files.iter().filter(|f| SEASONS.contains(&f.1.as_str())).map(|f| (f.0.clone(), f.1.clone(), f.2, f.3, f.4)).collect();
        let mut xml = String::from("<environments serialise_version='1'>\n\t<environment_files>\n");
        let mut n = 0;
        for (climate, season, battle, time, precipitation, path) in &files {
            let seasons: Vec<&str> = if SEASONS.contains(&season.as_str()) {
                vec![season.as_str()]
            } else {
                SEASONS.into_iter().filter(|s| !own.contains(&(climate.clone(), (*s).to_owned(), *battle, *time, *precipitation))).collect()
            };

            if seasons.is_empty() {
                continue;
            }

            xml += &format!(
                "\t\t<environment_file serialise_version='1' filename='{path}' map='default_map' climate='{climate}' season='{}' climate_change_index='cc0' precipitation='{precipitation}' time_of_day='{time}' battle_types='{battle}' snow_attrition='snow_attrition_off,snow_attrition_on'/>\n",
                seasons.join(",")
            );
            n += 1;
        }

        if n == 0 {
            return Err("no weather files in the packs".to_owned());
        }

        xml += "\t</environment_files>\n</environments>\n";
        AssetVariationDb::from_environment_map(&xml).map_err(|err| err.to_string())
    }

    /// The files the game picks under the filters that hold the search's words, each once with the number of its variations (a file the
    /// database lists twice, for different maps or climates, is picked twice as often), and whether the game asked again with `default_map`.
    pub(crate) fn matching(&self) -> (Vec<(String, usize)>, bool) {
        let Some(env) = &self.env else { return (vec![], false) };
        let query = self.choice.query.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.clone(), v.clone())).collect();
        let res = environments_for(env, &query);
        let mut files: Vec<(String, usize)> = vec![];
        for file in res.variations.iter().map(|v| v.filename()).filter(|f| matches_words(f, &self.search)) {
            let key = normalize(file);
            match files.iter_mut().find(|(f, _)| normalize(f) == key) {
                Some((_, n)) => *n += 1,
                None => files.push((file.clone(), 1)),
            }
        }

        (files, res.used_default_map)
    }

    /// Every weather file of the list (the kit's environment map, else the packs' variation database), each once, sorted.
    pub(crate) fn environments(&self) -> Vec<String> {
        let Some(env) = &self.env else { return vec![] };
        let res = environments_for(env, &BTreeMap::new());
        let mut files: Vec<String> = res.variations.iter().map(|v| v.filename().clone()).collect();
        files.sort_by_key(|f| normalize(f));
        files.dedup_by(|a, b| normalize(a) == normalize(b));
        files
    }

    fn remember(&self, e: &mut Editor) {
        if self.tile.is_empty() {
            return;
        }

        let (tile, choice) = (self.tile.clone(), self.choice.clone());
        e.update_tool_settings(SETTINGS_ID, |s: &mut TileSettings| {
            s.weathers.insert(tile, choice);
        });
    }

    /// Lights the tile with `file` (a path in the packs; empty: the default light) and remembers it for the tile.
    ///
    /// # Errors
    ///
    /// No tile, or the file can't be read.
    pub(crate) fn set_file(&mut self, e: &mut Editor, file: &str) -> Result<String, String> {
        if self.tile.is_empty() {
            return Err("no tile open".to_owned());
        }

        let msg = e.set_weather_preview(Some(file).filter(|f| !f.is_empty()))?;
        self.choice.file = e.weather_preview().unwrap_or_default().to_owned();
        self.remember(e);
        Ok(msg)
    }

    /// Sets a filter (empty: any) and remembers it for the tile.
    ///
    /// # Errors
    ///
    /// No tile, or no such category or value.
    pub(crate) fn set_filter(&mut self, e: &mut Editor, category: &str, value: &str) -> Result<(), String> {
        if self.tile.is_empty() {
            return Err("no tile open".to_owned());
        }

        if LOOK_FILTERS.contains(&category) {
            return Err(format!(
                "the {category} is the tile's: set it with the climate and season chips (or tile_terrain), the weather follows"
            ));
        }

        if let Some((_, fixed)) = FIXED_FILTERS.iter().find(|(c, _)| *c == category) {
            return Err(format!("the {category} of a tile is always {fixed}"));
        }

        let env = self.env.as_ref().ok_or_else(|| self.status.clone())?;
        let values = env.category(category).ok_or_else(|| format!("no filter '{category}'"))?.values().clone();
        let value = if value.is_empty() {
            String::new()
        } else {
            let known = values.join(", ");
            values
                .into_iter()
                .find(|v| v.eq_ignore_ascii_case(value))
                .ok_or_else(|| format!("{category} has no '{value}' (it has: {known})"))?
        };
        self.choice.query.insert(category.to_owned(), value);
        self.remember(e);
        Ok(())
    }

    pub(crate) fn set_search(&mut self, search: &str) {
        search.clone_into(&mut self.search);
    }

    /// The cloud chip's popup (it replaced the Weather panel): the light, the campaign and snow attrition filters (the others are chips),
    /// the files the filters let through (searchable); a click lights the tile with one, a right click opens it in the Weather tool.
    fn draw_files_popup(&mut self, e: &mut Editor) {
        // The light: the chosen file, followed live while the Weather tool edits it.
        let live = e.weather_preview_document().and_then(|id| e.docs.find(id)).map(|d| d.modified());
        let lit_by = e.weather_preview().map_or_else(|| "the default light".to_owned(), str::to_owned);
        gui::text_disabled("Lit by");
        gui::same_line();
        gui::text(&lit_by);
        if e.weather_preview().is_some() {
            gui::same_line();
            if styled::icon_button(icons::X, "noweather", "Back to the default light.") {
                self.apply(e, "");
            }

            match live {
                Some(true) => gui::text_colored(theme::modified(), "with the unsaved edits of its open document"),
                Some(false) => gui::text_disabled("from its open document"),
                None => {}
            }
        }

        let Some(env) = &self.env else {
            gui::text_disabled(&self.status);
            return;
        };

        let mut filter_changed = None;
        for (label, category, tip) in FILTERS.into_iter().filter(|f| POPUP_FILTERS.contains(&f.1)) {
            // Three Kingdoms' database has no maps.
            let Some(vals) = env.category(category).map(|m| m.values().clone()) else { continue };
            let value = self.choice.query.get(category).cloned().unwrap_or_default();
            let r = styled::row(&capitalised(label), &format!("{tip}\n{}", any_tip(category)));
            if category == "snow_attrition" {
                // A few short values: segmented, any first.
                let names = vals.iter().map(|v| capitalised(short_value_name(category, v))).collect::<Vec<_>>();
                let options = std::iter::once("Any").chain(names.iter().map(String::as_str)).collect::<Vec<_>>();
                let current = if value.is_empty() { Some(0) } else { vals.iter().position(|v| *v == value).map(|i| i + 1) };
                if let Some(k) = styled::segmented(category, &options, current, r.width) {
                    filter_changed = Some((category, if k == 0 { String::new() } else { vals[k - 1].clone() }));
                }

                continue;
            }

            gui::set_next_item_width(r.width);
            let shown = if value.is_empty() { "Any".to_owned() } else { value_name(category, &value) };
            if gui::begin_combo(&format!("##{category}"), &shown) {
                if gui::selectable("Any", value.is_empty(), 0) {
                    filter_changed = Some((category, String::new()));
                }

                for v in &vals {
                    if gui::selectable(&value_name(category, v), *v == value, 0) {
                        filter_changed = Some((category, v.clone()));
                    }
                }

                gui::end_combo();
            }
        }

        if let Some((category, value)) = filter_changed {
            self.chip_changed(e, category, &value);
        }

        gui::set_next_item_width(560.0);
        gui::input_text(
            "##weather_search",
            Some(&format!("{}  search the files (words are and-ed)", icons::SEARCH)),
            &mut self.search,
            256,
            0,
        );

        let (files, used_default_map) = self.matching();
        let map = self.choice.query.get("map").cloned().unwrap_or_default();
        if used_default_map {
            gui::text_colored(theme::warning(), &format!("Nothing matched map '{map}', so the game asks again with map 'default_map'."));
        }

        let variations = files.iter().map(|(_, n)| n).sum::<usize>();
        gui::text_disabled(&format!(
            "{} files{} ({variations} variations)",
            files.len(),
            if self.search.trim().is_empty() { "" } else { " found" },
        ));
        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The game picks a variation at random. Click a file: light the tile with it; right click: open it in the Weather tool.",
            );
        }

        gui::begin_child("envlist", gui::v2(560.0, 260.0), gui::CHILD_BORDERS, 0);
        let chosen = e.weather_preview().map(str::to_owned);
        let mut pick = None;
        let mut open = None;
        for (i, (file, n)) in files.iter().enumerate() {
            gui::push_id_int(i as i32);
            let key = normalize(file);
            let label = if *n > 1 { format!("{file}  (x{n})") } else { file.clone() };
            if gui::selectable(&label, chosen.as_deref() == Some(key.as_str()), 0) {
                pick = Some(file.clone());
            }

            if *n > 1 && gui::is_item_hovered() {
                gui::set_tooltip(&format!(
                    "The database lists this file {n} times (for different maps or climates): the game picks it {n} times as often."
                ));
            }

            if e.can_open(file) && gui::begin_popup_context_item("##ctx") {
                if gui::menu_item("Open in the Weather tool", None, false, true) {
                    open = Some(file.clone());
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip("Opens the file in the Weather tool.");
                }

                gui::end_popup();
            }

            gui::pop_id();
        }

        gui::end_child();
        if let Some(file) = pick {
            self.apply(e, &file);
        }

        if let Some(file) = open {
            match e.open_path(&file, true, true) {
                Ok(m) => e.status(&m, false),
                Err(m) => e.status(&m, true),
            }
        }
    }

    /// Sets a filter from a chip and lights the tile with a file it lets through (`relight`).
    fn chip_changed(&mut self, e: &mut Editor, category: &str, value: &str) {
        if let Err(m) = self.set_filter(e, category, value) {
            e.status(&m, true);
            return;
        }

        self.relight(e, &format!("{category} {value}"));
    }

    /// Whether some file passes the filters with `category` set to `value`.
    fn passes(&self, category: &str, value: &str) -> bool {
        let Some(env) = &self.env else { return false };
        let mut query: BTreeMap<String, String> =
            self.choice.query.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.clone(), v.clone())).collect();
        if value.is_empty() {
            query.remove(category);
        } else {
            query.insert(category.to_owned(), value.to_owned());
        }

        !environments_for(env, &query).variations.is_empty()
    }

    /// A climate or season chip: its value's name in the tooltip, its popup listing `items` (value, name); a value no weather file has is
    /// marked, and can be picked all the same (the ground has it). The value picked.
    fn look_chip(&self, icon: &str, category: &str, current: &str, items: &[(String, String)]) -> Option<String> {
        let name = items.iter().find(|(v, _)| v.eq_ignore_ascii_case(current)).map_or(current, |(_, n)| n.as_str());
        let tip = format!(
            "{}: {name}\nThe tile's {category}: the ground's textures, its trees and grass, and the weather files the game picks.\nClick: change it.",
            capitalised(category)
        );
        let picked = value_chip(false, icon, category, &tip, &capitalised(category), || {
            items
                .iter()
                .map(|(value, name)| {
                    let weather = self.env.is_none() || self.value_of(category, value).is_some_and(|v| self.passes(category, &v));
                    ChipValue {
                        label: if weather { name.clone() } else { format!("{name}  (no weather)") },
                        current: value.eq_ignore_ascii_case(current),
                        enabled: true,
                        tip: if weather {
                            ""
                        } else {
                            "No weather file of this map has it (with the other filters): the ground takes it, the weather is not filtered by it."
                        },
                    }
                })
                .collect()
        });
        picked.map(|k| items[k].0.clone())
    }

    /// A filter's values as its chip lists them, any first; one no file passes is greyed (`none` says so). `auto`: none is the current one.
    fn filter_values(&self, category: &str, values: &[String], current: &str, auto: bool, none: &'static str) -> Vec<ChipValue> {
        let any = ChipValue { label: "Any".to_owned(), current: current.is_empty() && !auto, enabled: true, tip: "" };
        std::iter::once(any)
            .chain(values.iter().map(|v| {
                let enabled = self.passes(category, v);
                let label = if category == "climate_change_index" { value_name(category, v) } else { v.clone() };
                ChipValue { label, current: v == current && !auto, enabled, tip: if enabled { "" } else { none } }
            }))
            .collect()
    }

    /// The climate and season chips: the tile's terrain look (the climates of its tile database, the battle seasons); the weather
    /// follows a change (`follow_look`).
    fn draw_look_chips(&mut self, e: &mut Editor) {
        let Some(id) = crate::tool::document_id(e) else { return };
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let mut look = d.tile().terrain_look().clone();
        let mut climates = d.tile().climates().climates.iter().map(|c| (c.name.clone(), c.name.clone())).collect::<Vec<_>>();
        if climates.is_empty() {
            let values = self.env.as_ref().and_then(|env| env.category("climate")).map(|m| m.values().clone()).unwrap_or_default();
            climates = values.into_iter().map(|v| (v.clone(), v)).collect();
        }

        let seasons = battle_seasons(self.env.as_ref())
            .into_iter()
            .map(|s| (s.to_owned(), crate::ground_views::season_name(s).to_owned()))
            .collect::<Vec<_>>();
        let climate = self.look_chip(icons::GLOBE, "climate", &look.climate, &climates);
        let season = self.look_chip(icons::LEAF, "season", &look.season, &seasons);
        if climate.is_none() && season.is_none() {
            return;
        }

        look.climate = climate.unwrap_or(look.climate);
        look.season = season.unwrap_or(look.season);
        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        d.tile_mut().set_terrain_look(&mut e.scene, look.clone());
        self.follow_look(e, &look.climate, &look.season);
    }

    /// The chips over the viewport: climate and season (the tile's, `draw_look_chips`), the weather's precipitation and time of day (a
    /// value no file passes is greyed), then the file lighting the tile (icons, the values in their tooltips; a click on the cloud opens
    /// its popup: the files and the rarer filters) and a pencil that edits it in the Weather tool (the tile follows the edits).
    pub(crate) fn draw_chips(&mut self, e: &mut Editor) {
        self.draw_look_chips(e);
        let Some(env) = &self.env else { return };
        let mut changed = None;
        for (icon, category, label) in CHIPS {
            let value = self.choice.query.get(category).cloned().unwrap_or_default();
            let values = env.category(category).map(|m| m.values().clone()).unwrap_or_default();
            // Icon only (lit while it filters); the value in the tooltip.
            let tip = format!("{}: {}", capitalised(label), if value.is_empty() { "any" } else { &value });
            let picked = value_chip(!value.is_empty(), icon, category, &tip, &capitalised(label), || {
                self.filter_values(category, &values, &value, false, "No weather file has this value with the other filters as they are.")
            });
            if let Some(k) = picked {
                changed = Some((category, if k == 0 { String::new() } else { values[k - 1].clone() }));
            }
        }

        // The climate change phase (where the database has them), and its auto (a phase every AUTO_PHASE_S, the tile lit with a file of
        // each).
        let cc = "climate_change_index";
        let value = self.choice.query.get(cc).cloned().unwrap_or_default();
        let values = env.category(cc).map(|m| m.values().clone()).unwrap_or_default();
        let auto = self.cc_auto.is_some();
        let shown = if auto {
            "auto".to_owned()
        } else if value.is_empty() {
            "any".to_owned()
        } else {
            value_name(cc, &value)
        };
        let tip = format!(
            "Climate change: {shown}\nThe campaign's climate change phase (cc0 at its start; Attila's darkening world raises it with the turns, \
             or with the leading player's imperium). Click: pick one, or auto."
        );
        let mut cc_auto = None;
        if !values.is_empty() && popup_chip(auto || !value.is_empty(), icons::CLOUD_FOG, "cc", &tip) {
            let items = self.filter_values(cc, &values, &value, auto, "No weather file has this phase with the other filters as they are.");
            if let Some(k) = value_rows("Climate change", &items) {
                changed = Some((cc, if k == 0 { String::new() } else { values[k - 1].clone() }));
                cc_auto = Some(false);
            }

            gui::separator();
            if gui::selectable(&format!("Auto: each phase in turn, {AUTO_PHASE_S:.0} s each"), auto, 0) {
                cc_auto = Some(true);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Steps through the phases (cc0, cc1, ... and back), lighting the tile with a weather of each, to see how the world darkens.",
                );
            }

            wce_editor::chips::end_chip_popup();
        }

        let file = e.weather_preview().map(str::to_owned);
        let tip = format!(
            "Lit by {}\nClick: the files the filters let through (search, campaign, snow attrition); a click lights the tile with one.",
            file.as_deref().unwrap_or("the default light")
        );
        if chip(false, icons::CLOUD_SUN, "weatherfile", &tip) {
            gui::open_popup("chipweatherfile");
        }

        if begin_chip_popup("chipweatherfile") {
            self.draw_files_popup(e);
            wce_editor::chips::end_chip_popup();
        }

        // Where the game has the Weather tool.
        if let Some(f) = file.filter(|f| e.can_open(f)) {
            gui::same_line_touching();
            if chip(
                false,
                icons::PENCIL,
                "editweather",
                "Edit it in the Weather tool: the tile follows the edits; Save writes the file into the project, which every tile reads from then on.",
            ) {
                self.edit(e, &f);
            }
        }

        if let Some((category, value)) = changed {
            self.chip_changed(e, category, &value);
        }

        match cc_auto {
            Some(true) if self.cc_auto.is_none() => {
                self.cc_auto = Some(f64::NEG_INFINITY);
            }
            Some(false) => self.cc_auto = None,
            _ => {}
        }
    }

    /// Every frame: the climate change chip's auto steps to the next phase every `AUTO_PHASE_S` (the first step at once).
    pub(crate) fn update(&mut self, e: &mut Editor) {
        let Some(at) = self.cc_auto else { return };
        let now = e.clock.time();
        if self.tile.is_empty() || now - at < AUTO_PHASE_S {
            return;
        }

        self.cc_auto = Some(now);
        let cc = "climate_change_index";
        let Some(values) = self.env.as_ref().and_then(|env| env.category(cc)).map(|m| m.values().clone()) else { return };
        let phases = values.iter().filter(|v| self.passes(cc, v)).cloned().collect::<Vec<_>>();
        if phases.is_empty() {
            return;
        }

        let current = self.choice.query.get(cc).cloned().unwrap_or_default();
        let next = phases.iter().position(|v| *v == current).map_or(0, |i| (i + 1) % phases.len());
        let phase = phases[next].clone();
        self.choice.query.insert(cc.to_owned(), phase.clone());
        self.remember(e);

        // A file of this phase: a dry day's where precipitation and time of day are any (as `first_dry` prefers), else any the filters
        // let through; the phase's index picks among them, so the phases do not all show the one file every phase allows.
        let mut query: BTreeMap<String, String> =
            self.choice.query.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.clone(), v.clone())).collect();
        for (category, value) in [("precipitation", "dry"), ("time_of_day", "day")] {
            if !query.contains_key(category)
                && let Some(v) = self.value_of(category, value)
            {
                query.insert(category.to_owned(), v);
            }
        }

        let mut pool = self
            .env
            .as_ref()
            .map_or_else(Vec::new, |env| environments_for(env, &query).variations.iter().map(|v| v.filename().clone()).collect::<Vec<_>>());
        pool.dedup();
        if pool.is_empty() {
            pool = self.passing();
        }

        if let Some(file) = pool.get(next % pool.len().max(1)).cloned() {
            match self.set_file(e, &file) {
                Ok(_) => e.status(&format!("climate change {} (auto): {file}", value_name(cc, &phase)), false),
                Err(m) => e.status(&m, true),
            }
        }
    }

    /// Opens the weather file in the Weather tool (the project's copy when it has one): the tile follows its edits, and Save writes it
    /// into the project's loose folder, which every tool reads before the packs.
    pub(crate) fn edit(&mut self, e: &mut Editor, file: &str) {
        match e.open_path(file, true, true) {
            Ok(m) => e.status(&m, false),
            Err(m) => e.status(&m, true),
        }
    }

    /// `set_file` with the result in the status line.
    fn apply(&mut self, e: &mut Editor, file: &str) {
        match self.set_file(e, file) {
            Ok(m) => e.status(&m, false),
            Err(m) => e.status(&m, true),
        }
    }
}

#[cfg(test)]
mod tests {
    use rpfm_lib::files::asset_variation_db::{Variation, VariationEntry};

    use super::*;

    /// A database of `seasons`, with a map's own environment before every battle's.
    fn database(seasons: &[&str]) -> AssetVariationDb {
        let mut db = AssetVariationDb::default();
        db.set_serialise_version(3);
        db.add_category("season").expect("added");
        for season in seasons {
            db.add_value("season", season).expect("added");
        }

        let entry = |namespace: &str, file: &str, season: &str| {
            let mut variation = Variation::default();
            variation.set_filename(file.to_owned()).set_flags(db.value_bit(season).expect("a value"));
            let mut entry = VariationEntry::default();
            entry.set_namespace(namespace.to_owned()).set_key("environment".to_owned()).set_variations(vec![variation]);
            entry
        };
        let entries = vec![entry("battle_terrain/battles/a_map", "map", "su"), entry("battle", "every_battle", "su")];
        db.set_entries(entries);
        db
    }

    #[test]
    fn harvest_is_a_season_where_the_database_has_it() {
        assert_eq!(battle_seasons(None), ["sp", "su", "au", "wi"]);
        assert_eq!(battle_seasons(Some(&database(&["su"]))), ["sp", "su", "au", "wi"]);
        assert_eq!(battle_seasons(Some(&database(&["su", "ha"]))), ["sp", "su", "ha", "au", "wi"]);
    }

    #[test]
    fn a_tile_gets_every_battles_environments_not_a_maps() {
        let db = database(&["su", "wi"]);
        let files = |season: &str| {
            let query = BTreeMap::from([("season".to_owned(), season.to_owned())]);
            environments_for(&db, &query).variations.iter().map(|v| v.filename().clone()).collect::<Vec<_>>()
        };
        assert_eq!(files("su"), ["every_battle"]);
        assert!(files("wi").is_empty());
    }
}
