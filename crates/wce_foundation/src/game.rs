//! Everything that is specific to one Total War game, in one place: [`GameProfile`] has a constant per supported game, and the rest
//! of the editor reads the facts it needs from the current game's profile instead of naming a game.

use std::path::{Path, PathBuf};

use crate::mod_packs::read_lines;

/// How far a tool is with a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolState {
    /// Complete enough to ship.
    Finished,

    /// It works in part: only builds with unfinished editors show it (`wce_app`'s `unfinished` feature; releases and nightlies lack it).
    Unfinished,
}

/// The tools of the games whose editors ship.
const SHIPPED_TOOLS: &[(&str, ToolState)] = &[
    ("weather", ToolState::Finished),
    ("prefab", ToolState::Finished),
    ("tile", ToolState::Finished),
    ("ui", ToolState::Finished),
    ("audio", ToolState::Finished),
    ("unit", ToolState::Finished),
    ("cinematic", ToolState::Finished),
    ("terrain", ToolState::Unfinished),
    ("vfx", ToolState::Unfinished),
];

/// The facts about a game the editor needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameProfile {
    /// Key of the game, in rpfm and in the settings, like `attila`.
    pub key: &'static str,

    /// Name of the game for people.
    pub display_name: &'static str,

    /// Folder of the game under `steamapps/common`.
    pub steam_folder: &'static str,

    /// Steam's app id of the game (the Proton prefix on Linux is `compatdata/<id>`).
    pub steam_app_id: u32,

    /// Folder of the game's user files under `%APPDATA%/The Creative Assembly` (its `scripts/preferences.script.txt`).
    pub appdata_folder: &'static str,

    /// Folder of the packs, under the game's folder.
    pub data_dir: &'static str,

    /// The game's executable, in the game's folder: what tells one game's folder from another's (their data folders look alike), and
    /// what Launch in game starts (with the folder as its working directory; docs/re/game_command_line.md).
    pub exe: &'static str,

    /// File of the launcher listing the enabled mods, under the game's folder: `mod "<name>.pack";` lines, first listed wins, after
    /// an `add_working_directory "<folder>";` line for each mod outside the data folder (a Workshop item's folder).
    pub used_mods_file: &'static str,

    /// Which packs are the game's own.
    pub vanilla: VanillaPacks,

    /// File name of rpfm's schema of the game's db tables.
    pub rpfm_schema: &'static str,

    /// The languages one installation has sound banks and voice files of (the folders under `audio/wwise/`), the default first; none where
    /// a language is a pack of its own (Attila's `local_*.pack`, which the game's own language setting picks).
    pub audio_languages: &'static [&'static str],

    /// The language packs (`local_*.pack`) that bring another language's voices than the first of `audio_languages`, and that language.
    /// One that `audio_languages` doesn't have lies directly in `audio/wwise/`, at the same paths in each of these packs.
    pub voice_packs: &'static [(&'static str, &'static str)],

    /// Folder of the campaign's battle map in the packs (`tile_map.index`, `locations.blm`, ...).
    pub campaign_battle_map: &'static str,

    /// The environment the weather tool opens first.
    pub default_environment: &'static str,

    /// What the game and its Assembly Kit have.
    pub features: GameFeatures,

    /// The tools (`Tool::id`: "weather", "tile", ...) that work with this game, and how far each is. The editor hides any other while the
    /// game is the current one, so a tool ships for a game only once it is listed here as finished.
    pub tools: &'static [(&'static str, ToolState)],

    /// Launch in game: the test battle's vanilla armies and what the game's battle XML has.
    pub launch: LaunchFacts,

    /// The game's graphics options and presets.
    pub graphics: &'static crate::graphics::GraphicsCatalogue,

    /// The battle maps' files (the Terrain tool).
    pub map: MapFacts,
}

/// How the game's own packs are found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VanillaPacks {
    /// The packs of a manifest under the data folder (`<pack>\t<...>` lines), after DLC packs it doesn't list. The pack of the player's
    /// language goes before the English one when the manifest doesn't list it (Three Kingdoms' lists English only).
    Manifest { file: &'static str, extra: &'static [&'static str] },

    /// A fixed list (the game's manifest is wrong).
    List(&'static [&'static str]),
}

/// What a game and its Assembly Kit have, where the editor has to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameFeatures {
    /// The Assembly Kit has the battle tiles (`raw_data/terrain/tiles`), TEd and the BOB that builds them: tiles are edited as kit
    /// projects and saved for the kit. Without it tiles are read from the packs and saved into mod packs only.
    pub kit_tiles: bool,

    /// A tile has variations: folders in its folder that share its database entry, and that can be one project (Combine). Off for a game
    /// whose every tile is one folder with an entry of its own, which can lie in another tile's folder (Three Kingdoms: `4x4_a` and
    /// `4x4_a/forest0`).
    pub tile_variations: bool,

    /// The tiles' civilians (`CivilianShelter`, `CivilianDeploymentZone`: Attila's FASTBIN civilian files).
    pub civilians: bool,

    /// The escalation layers (TEd's `Escalation1..3` export types: Attila's escalation BMDs).
    pub escalation: bool,

    /// Lite building zones (`LiteBuildingZone`: the building list's `lite` flag, Attila's version 12).
    pub lite_buildings: bool,

    /// The weather selection database (`warscape_asset_variation_db`), which picks a battle's environment file, is there and read. Rome 2's
    /// engine has none (no such name in its dll): its battles take the environment from the weather folders (`weather/<climate>/...`).
    pub variation_db: bool,

    /// A renderer is made for this game. Off for one whose shaders it can't load yet: the viewport says so, and only tools that edit
    /// without a scene are of use.
    pub rendering: bool,

    /// Tiles can be made new: another tile, size or variation, the generator's. Off for a game whose tiles are exported on the files of
    /// the game's tile they were extracted from.
    pub new_tiles: bool,

    /// Launch in game: the battle XML is written as this game reads it.
    pub launch: bool,

    /// The editor knows the game's pieces for what it lays by itself: shores, lakes, walls, a road's bridges and fences (`tables/<key>`)
    /// and the built-in biomes. Off: none of these is offered or laid.
    pub piece_tables: bool,
}

/// What Launch in game needs to know of a game (docs/re/game_command_line.md): the vanilla keys of its test battle's armies, and the
/// elements of the battle XML that its engine has (the dll's strings: Rome 2's has neither of the two below).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaunchFacts {
    /// The defender's (alliance 0, the player) faction and unit, the attacker's, and the battle's subculture.
    pub defender_faction: &'static str,
    pub defender_unit: &'static str,
    pub attacker_faction: &'static str,
    pub attacker_unit: &'static str,
    pub subculture: &'static str,

    /// The alliances' indices: `deployment_area_alliance_index` in an army and `battlefield_owner_alliance_index` in the description.
    pub alliance_indices: bool,

    /// `tile_upgrade` (tile_upgrades.xml keys) in the map definition of a settlement battle.
    pub tile_upgrades: bool,

    /// A siege's extras: the walls' and buildings' health, assault equipment and wall artillery (docs/re/battle_xml.md: gates G5e and G6,
    /// Attila's only; another game's are untested and left out).
    pub siege_extras: bool,
}

/// What the Terrain tool needs to know of a game's battle maps (docs/plans/terrain_editor.md, docs/re/terry.md): the versions of the
/// built files its BOB writes and its game reads, and what its Assembly Kit has. Per-map values (sizes, the LF's pixels per cell, the
/// tile database's `lf_height` and `vertical_offset`) are read from the map and the tile database, not kept here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapFacts {
    /// World units a side of a map cell (`.terry` positions; a settlement tile of 8 x 8 cells spans 2048).
    pub cell_units: u32,

    /// `tile_map.index` / `.tiles`, `terrain.tile_list`, `locations.blm`.
    pub tile_map_version: u32,
    pub tile_list_version: u32,
    pub blm_version: u32,

    /// The kit's Terry projects (`raw_data/terrain/<battles|campaigns>/<map>/<map>.terry`) and the BCA generator's rules
    /// (`editor_working_data/Terry/bca_generation_spec.xml`); Rome 2's kit has no Terry.
    pub kit_terry: bool,

    /// The campaign camera's vertical field of view, in milliradians (RenderDoc, `camera_VS_PS.g_vertical_fov` at every zoom: Attila's,
    /// TDD's and Thrones' 1.4 rad, Rome 2's 1.2).
    pub campaign_fov_mrad: u32,

    /// The campaign map draws every faction's trade routes, coloured by what they are to the player (Rome 2: RenderDoc, the Etruscan
    /// League's and Egypt's routes with Rome chosen); else only the player's (Attila).
    pub campaign_all_trade_routes: bool,

    /// An army's banner on the campaign map is the battle-style standard, at the army's own point, unscaled, and armies at sea carry
    /// it too (Rome 2: RenderDoc, capture A); else the campaign flagpole and the emblem's decorator, beside the army (Attila).
    pub campaign_standard_banner: bool,

    /// The campaign map's ships (fleets, armies' transports) are drawn at this scale, in thousandths (Rome 2: 0.45, RenderDoc, every
    /// skinned instance at the sea's level in captures A, S and L1; Attila: 1).
    pub campaign_ship_scale_milli: u32,

    /// The campaign camera's limits when the game's `campaign_variables` have none, in thousandths: distance (world units) in, out, tilt
    /// below the horizon (radians) least, most. Rome 2's are its DLL's tweakables (`CAMPAIGN_CAMERA_MINIMUM_DISTANCE` 8,
    /// `_MAXIMUM_DISTANCE_HIGHER` 68: the captures' setting, `_MINIMUM_TILT_ANGLE` / `_MAXIMUM_TILT_ANGLE` 0.15 / 1.15 from straight down,
    /// docs/re/rome2_renderer.md "Campaign camera").
    pub campaign_camera_milli: Option<[u32; 4]>,

    /// The campaign map's custom-mesh tiles' albedo (its normal map beside it, `_normal`): Rome 2's
    /// `terrain/textures/campaign/cliff/0_su` (RenderDoc, captures A and F1: every `custom_geom_mat` draw, the cliffs' and the sea tiles'),
    /// Attila's `campaign/default/rock_b/3_su`.
    pub campaign_custom_albedo: &'static str,

    /// The campaign map's custom-mesh tiles' height: scene units per unit of their model's y, in thousandths (Rome 2: 2000, RenderDoc F1,
    /// the cliffs' instance rows scale y as x, which the shader's doubling makes twice x: a coast's cliff drops 51 m, from the land's LF
    /// to the sea's bed; at 1 the cliffs stopped 25 m short and the far coasts showed the sky through the gap; Attila: 1000).
    pub campaign_custom_y_milli: u32,

    /// The campaign map draws its sea tiles in a sea pass of their own (`rigidterrain` `ps_sea_geom`, on the sea's LF: Attila); else they
    /// are terrain as the rest (Rome 2: no `ps_sea_geom` in its packs) and the far ground runs on from the land to the sea's bed unbroken.
    pub campaign_sea_pass: bool,

    /// A battle map's sea tiles stand on the map's other LF, the sea's (`lf_sea_height_map`: Attila); else on the land's, as every tile
    /// does (Three Kingdoms names it by tile, `use_alt_lf`, off on all its battle tiles: docs/formats/three_kingdoms_tile_database.md).
    pub battle_sea_lf: bool,

    /// The campaign camera's tilt follows its distance (Rome 2's fn 0x107979f0, docs/re/rome2_renderer.md "Campaign camera": captures F1
    /// and E fit it); else the two are free within their limits (Attila).
    pub campaign_camera_coupled: bool,

    /// The campaign's weather (its definition name) among the lighting spheres is picked by a cross-fade fold in the spheres' order (a
    /// next one's when its share of the weight so far reaches a half: Thrones, RenderDoc V2 over Anglesey); else the heaviest input's,
    /// the earlier on a tie (Attila's `SCENE_ENVIRONMENT::accumulate`).
    pub campaign_weather_fold: bool,

    /// The campaign battle map's LF is hilly under a tile (Three Kingdoms), so a map context draws the open tile's objects on it, as its
    /// ground; else they keep the tile's own heights (Attila's and Rome 2's are flat under a battle's tile, docs/re/battle_maps.md).
    pub context_lifts_objects: bool,

    /// The climate a tile is shown in until another is chosen: of the names in the game's tile databases.
    pub tile_climate: &'static str,
}

/// A pack in the priority order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackRef {
    /// File name of the pack.
    pub name: String,

    /// Path of the pack on disk.
    pub path: PathBuf,

    /// If the pack is a mod.
    pub is_mod: bool,
}

/// The packs of a game, highest priority first, and the enabled mods that aren't on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackOrder {
    pub packs: Vec<PackRef>,
    pub missing_mods: Vec<String>,
}

/// The kind of a pack, from its header (`PFHFileType` in rpfm).
const PACK_TYPE_PATCH: u32 = 2;

impl GameProfile {
    /// Total War: Attila.
    pub const ATTILA: GameProfile = GameProfile {
        key: "attila",
        display_name: "Total War: Attila",
        steam_folder: "Total War Attila",
        steam_app_id: 325_610,
        appdata_folder: "Attila",
        data_dir: "data",
        exe: "Attila.exe",
        used_mods_file: "used_mods.txt",
        vanilla: VanillaPacks::Manifest {
            file: "manifest.txt",
            extra: &["charlemagne.pack", "belisarius.pack", "blood.pack", "slavs.pack"],
        },
        rpfm_schema: "schema_att.ron",
        audio_languages: &[],
        voice_packs: &[],
        campaign_battle_map: "terrain/battles/main_attila_map",
        default_environment: "weather/charlemagne/med_sp_land_day_dry.environment",
        features: GameFeatures {
            kit_tiles: true,
            tile_variations: true,
            civilians: true,
            escalation: true,
            lite_buildings: true,
            variation_db: true,
            rendering: true,
            new_tiles: true,
            launch: true,
            piece_tables: true,
        },
        tools: SHIPPED_TOOLS,
        launch: LaunchFacts {
            defender_faction: "att_fact_western_roman_empire",
            defender_unit: "att_rom_legio_comitatenses",
            attacker_faction: "att_fact_saxones",
            attacker_unit: "att_nor_saxon_spears",
            subculture: "att_sub_cult_roman_west",
            alliance_indices: true,
            tile_upgrades: true,
            siege_extras: true,
        },
        graphics: &crate::graphics::ATTILA,
        map: MapFacts {
            cell_units: 256,
            tile_map_version: 9,
            tile_list_version: 11,
            blm_version: 8,
            kit_terry: true,
            campaign_fov_mrad: 1400,
            campaign_all_trade_routes: false,
            campaign_standard_banner: false,
            campaign_ship_scale_milli: 1000,
            campaign_camera_milli: None,
            campaign_custom_albedo: "terrain/textures/campaign/default/rock_b/3_su_diffuse.dds",
            campaign_custom_y_milli: 1000,
            campaign_sea_pass: true,
            battle_sea_lf: true,
            campaign_camera_coupled: false,
            campaign_weather_fold: false,
            context_lifts_objects: false,
            tile_climate: "ROME_Continental",
        },
    };

    /// Total War: Rome II. Its manifest lists neither the patch packs (`*_rome2.pack`) nor the right sizes, so the packs are rpfm's list.
    pub const ROME_2: GameProfile = GameProfile {
        key: "rome_2",
        display_name: "Total War: Rome II",
        steam_folder: "Total War Rome II",
        steam_app_id: 214_950,
        appdata_folder: "Rome2",
        data_dir: "data",
        exe: "Rome2.exe",
        used_mods_file: "used_mods.txt",
        vanilla: VanillaPacks::List(&[
            "blood_rome2.pack",
            "boot.pack",
            "data.pack",
            "data_rome2.pack",
            "divided.pack",
            "gaul.pack",
            "greeks.pack",
            "invasion.pack",
            "local_en_shared_rome2.pack",
            "local_cz.pack",
            "local_en.pack",
            "local_fr.pack",
            "local_ge.pack",
            "local_it.pack",
            "local_pl.pack",
            "local_ru.pack",
            "local_tr.pack",
            "local_sp.pack",
            "models.pack",
            "models_rome2.pack",
            "models2.pack",
            "models2_rome2.pack",
            "models3_rome2.pack",
            "movies.pack",
            "movies_rome2.pack",
            "music.pack",
            "music_rome2.pack",
            "music_en_shared_rome2.pack",
            "music_fr.pack",
            "music_ge.pack",
            "music_it.pack",
            "music_ru.pack",
            "music_sp.pack",
            "punic.pack",
            "sound.pack",
            "sound_rome2.pack",
            "terrain.pack",
            "terrain_rome2.pack",
            "terrain2.pack",
            "terrain2_rome2.pack",
            "terrain3_rome2.pack",
            "tiles.pack",
            "tiles_rome2.pack",
            "tiles2.pack",
            "tiles2_rome2.pack",
            "tiles3.pack",
            "tiles3_rome2.pack",
            "tiles4.pack",
            "tiles4_rome2.pack",
        ]),
        rpfm_schema: "schema_rom2.ron",
        audio_languages: &[],
        voice_packs: &[],
        campaign_battle_map: "terrain/battles/main_rome_map",
        default_environment: "weather/rome_med/land/day/dry/day_dry_01.environment",
        features: GameFeatures {
            kit_tiles: false,
            tile_variations: true,
            civilians: false,
            escalation: false,
            lite_buildings: false,
            variation_db: false,
            rendering: true,
            new_tiles: true,
            launch: true,
            piece_tables: true,
        },
        tools: SHIPPED_TOOLS,
        // Rome against the Suebi (keys of the release's factions and main_units tables).
        launch: LaunchFacts {
            defender_faction: "rom_rome",
            defender_unit: "Rom_Hastati",
            attacker_faction: "rom_suebi",
            attacker_unit: "Ger_Spear_Levy",
            subculture: "sc_rom_roman",
            alliance_indices: false,
            tile_upgrades: false,
            siege_extras: false,
        },
        graphics: &crate::graphics::ROME_2,
        map: MapFacts {
            cell_units: 256,
            tile_map_version: 6,
            tile_list_version: 9,
            blm_version: 7,
            kit_terry: false,
            campaign_fov_mrad: 1200,
            campaign_all_trade_routes: true,
            campaign_standard_banner: true,
            campaign_ship_scale_milli: 450,
            campaign_camera_milli: Some([8000, 68000, 421, 1421]),
            campaign_custom_albedo: "terrain/textures/campaign/cliff/0_su_diffuse.dds",
            campaign_custom_y_milli: 2000,
            campaign_sea_pass: false,
            battle_sea_lf: true,
            campaign_camera_coupled: true,
            campaign_weather_fold: false,
            context_lifts_objects: false,
            tile_climate: "ROME_Continental",
        },
    };

    /// Total War Saga: Thrones of Britannia: Attila's engine and Assembly Kit, other builds (docs/re/thrones_renderer.md). Its manifest
    /// lists every pack but `blood.pack`.
    pub const THRONES_OF_BRITANNIA: GameProfile = GameProfile {
        key: "thrones_of_britannia",
        display_name: "Total War Saga: Thrones of Britannia",
        steam_folder: "Total War Saga Thrones of Britannia",
        steam_app_id: 712_100,
        appdata_folder: "ThronesofBritannia",
        data_dir: "data",
        exe: "thrones.exe",
        used_mods_file: "used_mods.txt",
        vanilla: VanillaPacks::Manifest { file: "manifest.txt", extra: &["blood.pack"] },
        rpfm_schema: "schema_tob.ron",
        audio_languages: &[],
        voice_packs: &[],
        campaign_battle_map: "terrain/battles/vik_attila_map",
        default_environment: "weather/vikings/at_sp_land_day_dry.environment",
        features: GameFeatures {
            kit_tiles: true,
            tile_variations: true,
            civilians: true,
            escalation: true,
            lite_buildings: true,
            variation_db: true,
            rendering: true,
            new_tiles: true,
            launch: true,
            piece_tables: true,
        },
        tools: SHIPPED_TOOLS,
        // Wessex against East Engle (keys of the release's factions and main_units tables).
        launch: LaunchFacts {
            defender_faction: "vik_fact_west_seaxe",
            defender_unit: "eng_fyrd_spearmen",
            attacker_faction: "vik_fact_east_engle",
            attacker_unit: "dan_spearmen",
            subculture: "vik_sub_cult_english",
            alliance_indices: true,
            tile_upgrades: true,
            siege_extras: false,
        },
        graphics: &crate::graphics::THRONES_OF_BRITANNIA,
        map: MapFacts {
            cell_units: 256,
            tile_map_version: 9,
            tile_list_version: 11,
            blm_version: 8,
            kit_terry: true,
            campaign_fov_mrad: 1400,
            campaign_all_trade_routes: false,
            campaign_standard_banner: false,
            campaign_ship_scale_milli: 1000,
            campaign_camera_milli: None,
            campaign_custom_albedo: "terrain/textures/campaign/default/rock_b/3_su_diffuse.dds",
            campaign_custom_y_milli: 1000,
            campaign_sea_pass: true,
            battle_sea_lf: true,
            campaign_camera_coupled: false,
            campaign_weather_fold: true,
            context_lifts_objects: false,
            tile_climate: "ROME_Continental",
        },
    };

    /// Total War: THREE KINGDOMS: a later engine (PFH5 packs, 64-bit, the Warhammer-era battle tiles: `bmd_data.bin`, prefabs,
    /// `compressed_map` heights, a binary tile database), other weather files (`environment_file` version 12) and other shaders
    /// (docs/plans/three_kingdoms.md). Its Assembly Kit has BOB and TWeak (Terry) but no TEd and no tile sources.
    pub const THREE_KINGDOMS: GameProfile = GameProfile {
        key: "three_kingdoms",
        display_name: "Total War: THREE KINGDOMS",
        steam_folder: "Total War THREE KINGDOMS",
        steam_app_id: 779_340,
        appdata_folder: "ThreeKingdoms",
        data_dir: "data",
        exe: "Three_Kingdoms.exe",
        used_mods_file: "used_mods.txt",
        // The manifest lists every pack but the other languages' (`local_*.pack`; on an English install `local_en.pack` only).
        vanilla: VanillaPacks::Manifest { file: "manifest.txt", extra: &[] },
        rpfm_schema: "schema_3k.ron",
        audio_languages: &["english", "chinese"],
        voice_packs: &[
            ("local_cn.pack", "chinese"),
            ("local_zh.pack", "chinese"),
            ("local_fr.pack", "french"),
            ("local_ge.pack", "german"),
            ("local_it.pack", "italian"),
            ("local_kr.pack", "korean"),
            ("local_pl.pack", "polish"),
            ("local_ru.pack", "russian"),
            ("local_sp.pack", "spanish"),
        ],
        campaign_battle_map: "terrain/battles/3k_main_map",
        default_environment: "weather/blue_01.environment",
        // `variation_db`: the Weather tool does not work on this game's database (version 3) yet; the Tile tool lights its tiles by it.
        features: GameFeatures {
            kit_tiles: false,
            tile_variations: false,
            civilians: false,
            escalation: false,
            lite_buildings: false,
            variation_db: false,
            rendering: true,
            new_tiles: false,
            launch: false,
            piece_tables: false,
        },
        // What each lacks: docs/plans/three_kingdoms.md.
        tools: &[
            ("tile", ToolState::Unfinished),
            ("ui", ToolState::Unfinished),
            ("audio", ToolState::Unfinished),
            ("vfx", ToolState::Unfinished),
        ],
        // Cao Cao against Yuan Shao (keys of the release's factions and main_units tables). `alliance_indices`: the executable knows
        // `battlefield_owner_alliance_index` but not `deployment_area_alliance_index`.
        launch: LaunchFacts {
            defender_faction: "3k_main_faction_cao_cao",
            defender_unit: "3k_main_unit_metal_sabre_infantry",
            attacker_faction: "3k_main_faction_yuan_shao",
            attacker_unit: "3k_main_unit_wood_spear_warriors",
            subculture: "3k_main_chinese",
            alliance_indices: false,
            tile_upgrades: false,
            siege_extras: false,
        },
        graphics: &crate::graphics::THREE_KINGDOMS,
        // Read from the game: the tile map's version (three layers of cells), the tile lists' (`tile_list.bin`, FASTBIN0), no
        // `locations.blm` (it has `battle_locations_map.bin`), and the campaign camera's field of view, 0.638 rad
        // (`camera.g_vertical_fov` 0.6374 and 0.6395 in two RenderDoc campaign captures at different zooms). The other values are
        // Attila's, not checked for this game; `campaign_custom_albedo` names no file of this one: the campaign map's change sets it.
        map: MapFacts {
            cell_units: 256,
            tile_map_version: 11,
            tile_list_version: 1,
            blm_version: 0,
            kit_terry: true,
            campaign_fov_mrad: 638,
            campaign_all_trade_routes: false,
            campaign_standard_banner: false,
            campaign_ship_scale_milli: 1000,
            campaign_camera_milli: None,
            campaign_custom_albedo: "terrain/textures/campaign/default/rock_b/3_su_diffuse.dds",
            campaign_custom_y_milli: 1000,
            campaign_sea_pass: true,
            battle_sea_lf: false,
            campaign_camera_coupled: false,
            campaign_weather_fold: false,
            context_lifts_objects: true,
            tile_climate: "temperate",
        },
    };

    /// Total War: WARHAMMER III: a later engine (PFH5 packs, 64-bit, other shaders). The Weather tool edits its environment files
    /// (`<environment_file>`, docs/plans/warhammer_3.md) without drawing them; the others don't read its files yet.
    pub const WARHAMMER_3: GameProfile = GameProfile {
        key: "warhammer_3",
        display_name: "Total War: WARHAMMER III",
        steam_folder: "Total War WARHAMMER III",
        steam_app_id: 1_142_710,
        appdata_folder: "Warhammer3",
        data_dir: "data",
        exe: "Warhammer3.exe",
        used_mods_file: "used_mods.txt",
        // The manifest lists every pack of the release, all the languages' too.
        vanilla: VanillaPacks::Manifest { file: "manifest.txt", extra: &[] },
        rpfm_schema: "schema_wh3.ron",
        audio_languages: &[],
        voice_packs: &[],
        // Only the hidden tools use it, and no map of this game is checked: none.
        campaign_battle_map: "",
        default_environment: "weather/default.environment",
        // `variation_db`: the packs have `warscape_asset_variation_db/`, which the editor does not read yet (its version is not checked).
        features: GameFeatures {
            kit_tiles: false,
            tile_variations: true,
            civilians: false,
            escalation: false,
            lite_buildings: false,
            variation_db: false,
            rendering: false,
            new_tiles: false,
            launch: false,
            piece_tables: false,
        },
        // What it lacks: docs/plans/warhammer_3.md.
        tools: &[("weather", ToolState::Unfinished)],
        // The Empire against Bretonnia (keys of the release's factions, main_units and cultures_subcultures tables). The switches are off:
        // not checked in this game's executable, and no tool that launches a battle is shown.
        launch: LaunchFacts {
            defender_faction: "wh_main_emp_empire",
            defender_unit: "wh_main_emp_inf_spearmen_0",
            attacker_faction: "wh_main_brt_bretonnia",
            attacker_unit: "wh_main_brt_inf_men_at_arms",
            subculture: "wh_main_sc_emp_empire",
            alliance_indices: false,
            tile_upgrades: false,
            siege_extras: false,
        },
        graphics: &crate::graphics::WARHAMMER_3,
        // Attila's, not checked for this game: only the hidden tools use them.
        map: Self::ATTILA.map,
    };

    /// Every game with a profile, the default first. The editor offers those it has a tool to show for ([`Self::offered`]).
    pub const ALL: [&'static GameProfile; 5] =
        [&Self::ATTILA, &Self::ROME_2, &Self::THRONES_OF_BRITANNIA, &Self::THREE_KINGDOMS, &Self::WARHAMMER_3];

    /// How far a tool is with this game; `None` when it doesn't work with it.
    pub fn tool_state(&self, id: &str) -> Option<ToolState> {
        self.tools.iter().find(|(tool, _)| *tool == id).map(|(_, state)| *state)
    }

    /// Whether the editor shows a tool for this game: a finished one, or with `unfinished` any that works in part.
    pub fn shows_tool(&self, id: &str, unfinished: bool) -> bool {
        match self.tool_state(id) {
            Some(ToolState::Finished) => true,
            Some(ToolState::Unfinished) => unfinished,
            None => false,
        }
    }

    /// The games an editor with these tools built in offers: those it shows at least one of them for ([`Self::shows_tool`]).
    pub fn offered<'a>(tools: impl IntoIterator<Item = &'a str> + Clone, unfinished: bool) -> Vec<&'static GameProfile> {
        Self::ALL.into_iter().filter(|game| tools.clone().into_iter().any(|id| game.shows_tool(id, unfinished))).collect()
    }

    /// False for a game whose particle effects the editor doesn't draw yet: Three Kingdoms' compute shaders simulate them, which the
    /// particle system doesn't run.
    pub fn draws_particles(&self) -> bool {
        self.key != Self::THREE_KINGDOMS.key
    }

    /// The game with a key, if it's supported.
    pub fn by_key(key: &str) -> Option<&'static GameProfile> {
        Self::ALL.into_iter().find(|game| game.key == key)
    }

    /// The game with a key, or the default one (Attila) for an unknown key.
    pub fn by_key_or_default(key: &str) -> &'static GameProfile {
        Self::by_key(key).unwrap_or(&Self::ATTILA)
    }

    /// Why `dir` is not this game's folder (no data folder, or another game's: no executable of this game); None when it is.
    pub fn folder_problem(&self, dir: &std::path::Path) -> Option<String> {
        if !dir.join(self.data_dir).is_dir() {
            // Feral's ports keep the packs there.
            if dir.join("share").join("data").is_dir() {
                let what = "is the game's native Linux version: the editor needs the Windows one";
                return Some(format!("{} {what} (in Steam, Properties > Compatibility, force a Proton version)", dir.display()));
            }
            return Some(format!("{} has no {} folder", dir.display(), self.data_dir));
        }

        let has_exe = std::fs::read_dir(dir).ok()?.flatten().any(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(self.exe));
        (!has_exe).then(|| format!("{} is not {}'s folder (no {})", dir.display(), self.display_name, self.exe))
    }

    /// The player's preferences of the game. On Linux the game runs under Proton: its `%APPDATA%` is in the prefix of the game's app (the
    /// default Steam library), unless `$APPDATA` points elsewhere.
    pub fn preferences_file(&self) -> Option<PathBuf> {
        let appdata = std::env::var("APPDATA").ok();
        let roaming = if cfg!(windows) {
            PathBuf::from(appdata?)
        } else {
            match appdata {
                Some(appdata) => PathBuf::from(appdata),
                None => PathBuf::from(std::env::var("HOME").ok()?).join(format!(
                    ".local/share/Steam/steamapps/compatdata/{}/pfx/drive_c/users/steamuser/AppData/Roaming",
                    self.steam_app_id
                )),
            }
        };

        Some(roaming.join("The Creative Assembly").join(self.appdata_folder).join("scripts").join("preferences.script.txt"))
    }

    /// The game of `$WCE_GAME_KEY` (a key, like `rome_2`), else Attila: the examples and gates use it to choose the game.
    pub fn from_env() -> &'static GameProfile {
        std::env::var("WCE_GAME_KEY").ok().and_then(|key| Self::by_key(key.trim())).unwrap_or(&Self::ATTILA)
    }

    /// Returns the packs of the game in priority order: the enabled mods in the order the launcher lists them (first listed wins),
    /// then the vanilla packs (see [`Self::pack_order_with`]).
    ///
    /// # Arguments
    ///
    /// * `game_dir` - Folder of the game.
    /// * `use_mods` - If the enabled mods are included.
    pub fn pack_order(&self, game_dir: &Path, use_mods: bool) -> PackOrder {
        let mods = if use_mods { self.launcher_mods(game_dir) } else { vec![] };
        self.pack_order_with(game_dir, &mods)
    }

    /// The packs of the game's release (the vanilla packs), without any mod.
    pub fn release_pack_names(&self, game_dir: &Path) -> Vec<String> {
        self.pack_order_with(game_dir, &[]).packs.into_iter().map(|p| p.name).collect()
    }

    /// Like `pack_order`, with the mods named by the caller (first listed wins; each is taken from the first of [`Self::mod_sources`] that
    /// has it) instead of the launcher's list. The vanilla packs follow
    /// the mods: the patch packs first (their header says so: they replace files of the release), then the rest; each group in the
    /// order of the manifest (after the DLC packs it doesn't list) or of the profile's list. Repeated packs (ignoring case) keep their
    /// first place.
    ///
    /// The engine's exact order between mods and between vanilla packs of one kind is not verified.
    pub fn pack_order_with(&self, game_dir: &Path, mods: &[String]) -> PackOrder {
        self.pack_order_in(game_dir, mods, &self.text_language(game_dir))
    }

    /// [`Self::pack_order_with`] in a given text language (see [`Self::text_language`]).
    pub fn pack_order_in(&self, game_dir: &Path, mods: &[String], language: &str) -> PackOrder {
        let data = game_dir.join(self.data_dir);
        let (mods, missing_mods) = self.find_mods(game_dir, mods);
        let packs = mods.into_iter().map(|m| PackRef { name: m.name, path: m.path, is_mod: true }).collect();
        let mut order = PackOrder { packs, missing_mods };
        let add = |name: &str, order: &mut PackOrder| {
            let path = data.join(name);
            if path.exists() && !order.packs.iter().any(|pack| pack.name.eq_ignore_ascii_case(name)) {
                order.packs.push(PackRef { name: name.to_owned(), path, is_mod: false });
            }
        };

        let mods_end = order.packs.len();
        match &self.vanilla {
            VanillaPacks::Manifest { file, extra } => {
                for name in *extra {
                    add(name, &mut order);
                }

                let lines = read_lines(&data.join(file));
                let listed = lines
                    .iter()
                    .map(|line| line.split('\t').next().unwrap_or_default())
                    .filter(|name| name.len() > 5 && name.to_ascii_lowercase().ends_with(".pack") && !name.contains('/'))
                    .collect::<Vec<_>>();
                let own = format!("local_{language}.pack");
                for name in &listed {
                    if name.eq_ignore_ascii_case("local_en.pack") && !listed.iter().any(|n| n.eq_ignore_ascii_case(&own)) {
                        add(&own, &mut order);
                    }

                    add(name, &mut order);
                }
            }

            // In name order (ASCII, case aside): of two packs of a type the first in that order wins, as the engine loads them (mods named
            // `!...` to win). Rome II's `models3_rome2.pack` has the soldiers' parts that `models_rome2.pack` empties (removes): in the
            // list's own order those were gone, and units showed only what other packs had (2026-11-12).
            VanillaPacks::List(names) => {
                let mut names = names.to_vec();
                names.sort_by_key(|n| n.to_ascii_lowercase());
                for name in names {
                    add(name, &mut order);
                }
            }
        }

        // A stable sort: the order inside each group stays.
        order.packs[mods_end..].sort_by_key(|pack| pack_type(&pack.path) != Some(PACK_TYPE_PATCH));
        order
    }
}

/// The type of a pack from its header (the low bits of the u32 after the `PFHx` magic), if the file starts like a pack.
pub fn pack_type(path: &Path) -> Option<u32> {
    use std::io::Read;

    let mut header = [0u8; 8];
    std::fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
    header.starts_with(b"PFH").then(|| u32::from_le_bytes([header[4], header[5], header[6], header[7]]) & 0xF)
}
