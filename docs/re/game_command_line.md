# The game's command line (Attila, 2026-10-27)

What `Attila.exe` accepts at start-up, for Launch in game ([plans/launch_in_game.md](../plans/launch_in_game.md)). Sources: the strings
of `empire.retail.dll` (Attila 1.6, build 13356 Curator), the launcher's native module
(`launcher/resources/app.asar.unpacked/node_modules/greenworks/lib/greenworks-win32.node`), the game's own `docudemon` dump and launches.

## Form

The command line is a script: commands with their arguments, each ended by `;`. The launcher builds it from `mod "%1";` and
`add_working_directory "%1";` entries, and can also pass `game_startup_mode campaign_load <save>;` and `-dx11` / `-dx12`. Run with the
game folder as the working directory; `steam_appid.txt` is there, so Steam (running) accepts a direct start without the launcher. A second
instance is refused ("Another instance of %s is running").

## Commands that matter here

| Command | What it does | Checked |
|---|---|---|
| `game_startup_mode <battle\|campaign\|campaign_edit\|frontend\|naval> opt:<xml name> opt:<xsd name> opt:<building list>` | the mode the application starts in; `battle <xml>` loads that battle at once, no menu (default xml: `data/TestData/world/DemoLandBattle.xml`); the xml is a VFS path, found in packs and in working directories | yes: the benchmark's XML from data.pack, and a loose XML (`script/wce/wce_launch.xml` under a working directory), both straight into the battle |
| `mod <file name>` | adds a mod pack to the start-up list (the launcher writes `mod "<pack>";`) | yes: `mod "tdd_pack1_main_v1.1.0.pack";` ... loaded TDD (its units on the loading screen); `used_mods.txt` untouched |
| `add_working_directory <directory name>` | "redirect the non-pack (and mod pack) file search": loose files (the launcher adds `assembly_kit/working_data/`); an absolute path with `/` and a trailing `/`, quoted, works | yes for a file no pack has; against a mod pack's file of the same path: open (below) |
| `docudemon` | writes `docudemon.txt` (UTF-16) in the game folder: every tweak with its default, the command library, Lua commands; the game then starts as usual | yes |
| `import_all_mods`, `exclude_pack_file <pack>`, `set_pack_file_precedence <a> <b>`, `load_pack_files <true\|false>`, `show_paths`, `audit_vfs` | the VFS's pack list and search paths | no |
| `quit` | quits | no |

**A mod outside `data\`** (Three Kingdoms' `used_mods.txt` as its launcher writes it): one `add_working_directory
"<library>/steamapps/workshop/content/<app id>/<item>";` per Workshop mod, with forward slashes, all before the `mod "<file name>";`
lines. Launch in game writes the same for the chosen mods found outside the data folder. Not tried with `game_startup_mode battle` yet.

Tweaks are set the same way (`<name> <value>;`): `show_frontend_movies false;` was accepted (the battle started; movies are not
played in battle mode anyway), `gfx_fullscreen` (an "environment variable" kept in `scripts/preferences.script.txt` as
`gfx_fullscreen false;`, bool words), `win_on_quit_battle`. The launches did not rewrite `preferences.script.txt`.

## Launch results (2026-10-27)

1. Vanilla, `docudemon; game_startup_mode battle <benchmark xml>;`: the battle loaded, then crashed in the NVIDIA driver
   (`nvwgf2um.dll+0xa4473b`, a copy loop, no `crash_report`).
2. TDD by `mod` arguments, loose XML with TDD units: the same crash late in loading.
3. As 2 with vanilla units, after moving `@tdd_dev_buildings_25_10_2026.pack` (a **movie-type** pack, which loads whatever the mod list
   says) out of `data\`: loaded and played, clean exit. The crash was that stray pack (the toolkit's known signature), not the command line.
   A loose `.environment` (red overlay, magenta sky) at the path of a TDD pack's file, named by `<environment_key>`, did **not** show:
   either the mod pack beat the loose file, or the battle does not take its weather from `<environment_key>`.
4. **Loose against a mod pack:** the Londinium XML loose at `script/foi_fords_of_isen/foi_battle.xml`, a path `tdd_pack1_main` also has
   (TDD's Fords of Isen battle, the same format): the game loaded Fords of Isen. **A mod pack's file wins over a working directory's.**
   Loose files serve only paths no pack has.
5. **`mod` with an absolute path** (a pack outside `data\`, listed first): the game stopped at start-up on a breakpoint exception
   (`0x80000003`, `Empire.Retail.dll+0x1637eac`, the engine's fatal-error stop; the crash report's stack is all "unknown"). Mod packs
   must be named by file name, in `data\` or in a folder given with `add_working_directory` (the launcher's way for a Workshop mod,
   above).

6. **A single tile as the map**, delivered as designed (`data\wce_launch.pack` holding `script/wce/wce_launch.xml`, `mod
   "wce_launch.pack";` listed first, TDD after): `<battle_map_definition><name>terrain/tiles/battle/plains/8x8/8x8_aa</name>` (a
   variation folder, no `tile_map_position`), `<type>land_normal</type>`, no fortification or settlement elements, `<playable_area
   dimension="1800">`, the units 800 m apart across the centre: a field battle on that tile, clean exit. (TDD's `foi_battle.xml` has
   the same form commented out, naming a tile that is in no pack.)
7. **Loose against the release's packs** (the editor's loose delivery, 2026-10-28): TDD's `dunedain_city_cair_andros/small` alone, its files
   and a `tile_database.bin` listing every TDD tile loose, with `tdd_pack1` and `tdd_pack5` only: the battle loaded nearly to the end, then
   an access violation (`Empire.Retail.dll+0x1c3b50`, a getter on a null object; the caller, `+0x181e380`, builds something over a
   -100..1000 height range: the battle's terrain was missing). The dump held no TDD tile name but the XML's: the game had read
   `tiles.pack`'s database, not the loose one. **The release's packs win over loose files too**, and a tile's database is always in
   `tiles.pack`, so a tile reaches the game only in a pack.

## Rome 2 (2026-10-28, static only)

Rome 2's `empire.retail.dll` has the same start-up commands with the same help texts (`game_startup_mode <battle|campaign|campaign_edit|
frontend|naval> opt:<xml name> opt:<xsd name> opt:<building list>`, `add_working_directory <directory name>`, `show_frontend_movies`, the
default `data/TestData/world/DemoLandBattle.xml`), and of the battle XML's elements all but three: `deployment_area_alliance_index`,
`battlefield_owner_alliance_index` and `tile_upgrade` are not among its strings (its benchmark, `script/bm_benchmark/bm_battle.xml`, has
none of them either), so Launch in game leaves them out for Rome 2 (`GameProfile::launch`). Its vanilla armies: `rom_rome` with
`Rom_Hastati` against `rom_suebi` with `Ger_Spear_Levy`, subculture `sc_rom_roman` (keys of the release's tables). A tile launched alone shows only water across the map (user report
2026-11-01): Rome 2's battles all name a battle map's folder, and no lone-tile path was found in its loader (docs/plans/rome2.md).

`game_startup_mode` is not in docudemon's command library (it lists the commands of a running game); the start-up commands are in the
dll's strings next to their help texts.

## The battle XML

The benchmarks' format (`benchmarks/londinium.benchmark` is UTF-16 `<benchmark><historical>script/Benchmarks/.../X.xml</historical>`,
pointing at the XML). Root `<battle>`:

- `<alliance id="n">`: `<army>` (`<faction>`, `<deployment_area_alliance_index>`, `<deployment_area>` of `<boundary type='standard
  additive'>` points, `<unit script_name>` with `<unit_type type>`, `<position x y>`, `<orientation radians>`, `<width metres>`,
  `<unit_experience level>`, `<assault_equipment>`, `<building_mountable_artillery>`), `<victory_condition>`, `<starting_tickets>`,
  `<rout_position>`, `<deploys_first>`.
- `<battle_description>`: `<battle_script prepare_for_fade_in>` (a Lua file beside the XML; optional), `<time_of_day>` (day / night),
  `<season>`, `<precipitation_type>` (dry / rain / snow), `<type>` (`settlement_standard`, ...), `<duration>` (s),
  `<timeout_winning_alliance_index>`, `<battlefield_owner_alliance_index>`, `<subculture>`.
- `<fortification_wall_damage>`, `<fortification_building_damage>` (0-1), `<fortification_wall_breaches>`, `<boiling_oil>`.
- `<weather>`: `<prevailing_wind x y>`, `<environment_key>` (an `.environment` path).
- `<Climate><name>`, `<Season><name>` (`season_autumn`), `<skip_deployment>`. **Not read by Attila** (2026-10-30): its battle XML reader
  has no `Climate` or `Season` tag (no such strings in empire.retail.dll). The ground's climate is the battle map's cell climate; a
  tile launched alone gets climate index 0, `default` (summer textures only), whatever the battle asks (checked in game). Launch in
  game no longer writes either.
- `<sea_surface_name>` (top level, a key of `sea_surfaces_tables`, e.g. `wind_level_2`; the coastal historical battles Olbia and the
  Catalaunian Plains have it). **Required when the map has sea** (2026-10-30): without it a coast tile crashes the game while loading
  (access violation), alone or at its campaign placement, with the game's own tile data too. Launch in game writes the sea surface of
  the tile's battle wind.
- A coast tile launched alone (the tile as the map) loads with the sea line but has no sea level: dry ground to its edges, the sea
  around it, its sea-bed plants in the air (the game's own tile as well). At a campaign placement (`tile_map_position`) it is right.
- `<battle_map_definition>`: `<name>Terrain/battles/<map>/</name>`, `<tile_map_position x y>` (fractions of the map's tile map:
  Londinium 0.152559, 0.22547 on `main_attila_map`), `<tile_upgrade>` (`level1`, `escalation3`: tile_upgrades.xml keys).
- `<playable_area dimension="1924">`.
- **The battle's frame** (2026-10-31, a coast tile at its campaign placement, a screenshot and two memory dumps with the main camera): the
  game's coordinates are north-aligned (a tile alone: the tile's own +z; at a map placement: the map's north), centred on the tile, height
  0 at the sea. At this placement the tile is turned 180 degrees in it: the camera maps onto the editor's scene only turned, and the
  environment's sun (`lighting_VS_PS.sun_direction`, the azimuth from +z towards +x) is the battle frame's. The editor turns the
  environment's world directions by the map context's north (`RenderScene::world_yaw`: the sun's azimuth, the wind, the ambient cube's
  sides) and `where` reads the game's coordinates turned (`BattleFrame::yaw`); before, at that placement, the sun shone from the
  opposite side.

Other names in the dll near it: `next_battle`, `intro_movie_file`, `gate_opened`, `placed_deployables`, `is_tutorial`.

## What loads before the mods

There is no filter by pack type on reads: `FUN_1161a040` looks in the tree of mounted packs and, in mode 3, in the loose files only if the tree had nothing. What differs is when a pack is mounted. Start-up is `FUN_100d2510`, whose tasks each run as they are queued (`FUN_100ca6b0` calls the task at once), in the order of that function:

1. `FUN_100d1580` (queued at d25ab), the file system's `+0x8` `FUN_116460d0`, log `Finished VFS load_release`: release and movie packs (types 1 and 4), then patch packs (type 2).
2. `FUN_100d1c00` (d25d4), log `Finished ws_create`: creates the graphics device (`FUN_11735c10`), and with it `FUN_11861ba0` lists `vfx\*.xml` and fills the table of effect templates, once.
3. `FUN_100cff30` (d26b7) opens the database (`FUN_10e0b6c0`), whose first step is the file system's `+0x14` `FUN_11645320`, log `Done m_vfs.load_mods`: the mod packs (type 3).

So **what the graphics device reads when it is made cannot come from a mod-type pack**, as those are mounted after it: effects, whether new names or replacements, and **shaders**. A movie-type pack is mounted in step 1 and does.

**Shaders load from movie-type packs only** (seen in game 2026-11-28): the battle river pixel shaders (`fxc/dx11_*rigidriver.hlsl_ps_ps30_main_battle_river.fxc`), patched to tint the water, changed nothing from a mod-type pack chosen in the launch's mod list, and tinted every battle river from the same pack with its type set to movie (PFH type 4). A shader in a mod pack is never used; TDD's `tdd_pack1_main` ships the vanilla river shaders in its mod pack, byte for byte the game's, so it never showed. A movie pack loads whatever the mod list says, so it changes every battle of the game while it is in `data\`. The editor's river shader ships that way (docs/re/water.md). A battle lists `vfx/*.xml` again (`FUN_1192e6a0`), and by then that finds a mod's files, but the template is looked up in the table of step 2 (`FUN_11910d00`, `FUN_1183f140`), so the name gets no effect. Seen in game the same way (docs/re/buildings.md). What else step 2 reads was not surveyed.
