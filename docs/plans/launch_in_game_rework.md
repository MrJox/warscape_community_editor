# Launch in game: the battle setup dialog (rework)

Replaces the one-click launch's fixed preset (one unit a side, `land_normal`) with a modal dialog in which every configurable part of
the battle is chosen: the map's battle type, the wall level, the weather, and the armies of both sides (factions, units, experience,
assault equipment, wall artillery), with army presets saved to files. **Launch in game (Quick)** launches again with the last
configuration used for that map. What the launch does today: [launch_in_game.md](launch_in_game.md) and
docs/tools/tile/saving_and_launch.md, "Launch in game".

## Status (2026-12-12)

Branch `launch-rework`. Phase 0 done: the gates ran in game (re/battle_xml.md); every one passed but G7 (three alliances: two sides
only) and G3a (gondorianfieldcity crashes as the AI moves, parked); G10 (*Big armies*, 40 units in game) and G11 (the player attacking)
not run yet. What they settled: "What the gates settled" below. Phase 1 (`bb56f3dc`): `wce_launch::config` (`LaunchConfig`, its file
per variation, the checks), `battle_xml` from a configuration with golden XMLs per battle type, `tile_launch_game --config <file> |
--quick`, `launch_config path|show|save`; in game (P1) a full siege configuration played as written. Phase 2 (`d28b312b`):
`wce_game_lists` (units, factions, cards, generals, assault equipment with its wall heights, wall artillery per faction, a tile's
escalations; gate `game_lists_check`), the table and loc reader in `wce_vfs::db`, the item picker and unit cards in `wce_editor`. Phase
3 (`a6602f3e`): Tile > Launch in game... opens the dialog (`wce_tile_tool/src/launch_dialog.rs`), every action also the `launch_dialog`
command; after the user's first look *Walls* became the escalation level (decision 13), the selected cards' experience got a row under
their army and the keys 0 to 9, and *Big armies* came in (decision 14). Two-column layouts are child windows: a table cell offsets
`same_line_at`, which the styled rows use. Phase 4 and *You play* (`f3c084f6`): the siege extras windows (mockup 3) and the player's
side (decision 15). Phase 5 (`a55723fd`): army presets (`wce_launch::presets`, the army menu's *Save as preset...* / *Load preset...*,
mockup 4; `launch_dialog preset list|save|load|delete|window`); Tile > Launch in game (Quick) on F5 replaces the old one-click entry
(the variation's last configuration; none, or an error in it now: the dialog opens with it shown; its tooltip the summary and the
date), Launch in game... on Ctrl+F5 (shortcuts `tile.launch_quick`, `tile.launch_dialog`); `launch_dialog quick [--dry-run]|summary`.
Scripted runs: presets saved, replaced, listed, loaded and deleted, both windows drawn, Quick's dry run launched the kept siege, and a
kept setup with an unknown faction opened the dialog with the error. Differences from the design: a preset records no mods (the lists
don't say which pack a key comes from); the Load window marks the keys the loaded packs lack instead; the preset commands are
`launch_dialog preset ...` (they act on the open dialog), not `army_preset`; dates are UTC. Built after it, not committed: mockup 1's
card items that were missing, Shift-click selecting a range in an army and *Replace unit...* (right-click: the Add units list, a row's
*Use* replacing the selected units, their experience kept; `launch_dialog unit replace|select`, `replace_window`), checked by a
scripted mouse click. Then: the battle types reworked (decisions 16 to 18): *Map type* and *Battle type*, every engine type offered,
ships by battle type (the Add units list and the checks), naval tiles alone on a `naval` custom map (`wce_launch_naval`), wall
artillery limited to the bastions of the walls loaded, the pack of each unit in its tooltip and in Add units (`Files::source`,
`GameLists::pack_of`); the old *Coastal* was `land_normal`, so the old types read back as they wrote. Scripted runs: the naval battle's
checks refused the land units and Add units listed the faction's ships with their pack, 9 onagers against western_city_a/small's 7
bastions were refused, a `settlement_sally` dry run wrote its type. G13 (are the bastions the mounting points) passed: the user had
seen it in game; G12 (each type no gate covered) skipped (user, 2026-12-12). **Next:** phase 6: G7 failed only on its third army's
missing zone; G7b played four alliances on a land tile alone, each with a zone of its own (user, 2026-12-12), so more than two sides
are offered with the non-vanilla features where the tile has a zone per alliance (decision 19; scripted: the errors, a
four-side dry run). *Coastal* is offered already (G8 passed). Phase 7's user manual
page waits for the tool's documentation (user, 2026-12-12). The user's gates G10 and G11 in game.

## Why earlier attempts failed

- **Sieges** (2026-12-08, [launch_in_game.md](launch_in_game.md) Status): a settlement tile launched on its own crashed as the AI
  attacker deployed (`0xC0000094`, a divide by zero in the approach-line planner). **The cause (user, 2026-12-11): the editor loaded
  the settlement tile as a land map**, with `map_info.xml` type `land`. The code shows how:
  - To mod pack's map type defaults to `land`: a tile with no saved export gets `land` (`pack_export.rs`, `pack_export_values`), and
    any type it does not know becomes `land` (`pack_export::map_type`).
  - Launch in game said `<type>land_normal</type>` for every tile until `b3760816` (2026-12-08). Since then it builds a `siege` map
    only when the tile's saved To mod pack type is `siege` or its tile set's name starts with `settlement`. That misses the kit's
    `assembly_kit` tiles without a saved type and TDD's `tdd_settlement_*` sets, which then launch as land.
  - In both, the editor picked the type when the user hadn't chosen one. Hence decision 11: the user always chooses.
- **Reinforcements** (branch `origin/launch-reinforcements`, docs/re/battle_reinforcements.md there): every launch with a
  `<reinforcement_army>` crashed while loading. A slot record found no army (`+0x307c00` returned null).
- What both have in common: the battle XML was **written from the reader's strings and guesses**, then varied in game until it
  stopped crashing. The game ships XMLs that work (the Siege of Londinium benchmark, the Olbia and Catalaunian Plains historical
  battles, TDD's Fords of Isen and Five Armies), and none of them was used as the starting point.

**The rule for this rework:** each kind of battle the dialog offers starts from a vanilla XML that is known to load. The editor
changes one thing at a time: the map first, then the armies. Each step is seen in game before the next one is built on it. The
dialog offers a battle type or option only once its gate (phase 0) has passed. Until then it is greyed out, and its tooltip says
why.

## What the game reads (known so far)

From `script/benchmarks/siegeoflondinium/siegeoflondinium.xml` (data.pack) and the engine header (`EMPIREBATTLE::BATTLE_SETUP_*`):

| Item | Battle XML | Engine field |
| --- | --- | --- |
| Sides | `<alliance id="n">`, each holding `<army>`s | `BATTLE_SETUP_INFO::m_alliances` (a vector); each alliance has **one** `m_opposing_alliance_index` |
| Army | `<faction>`, `<deployment_area_alliance_index>`, `<deployment_area>`, `<unit>`s | `BATTLE_SETUP_ARMY` |
| Experience | `<unit_experience level="0..9"/>` per unit | `BATTLE_SETUP_UNIT::m_experience` |
| General's ability | `<unit_capabilities><special_ability>` | |
| Assault equipment | army: `<assault_equipment><assault_equipment_item equipment_name="battering_ram_heavy">` with position, orientation | `BATTLE_SETUP_ARMY::m_available_assault_equipment` |
| Wall artillery | army: `<building_mountable_artillery>` with `<unit_type>`, `<unit_experience>` | `BATTLE_SETUP_ARMY::m_building_mountable_artillery` |
| Battle type | `<battle_description><type>` (`settlement_standard`, `land_normal`, ...) | `m_battle_type` (`CAMPAIGN_BATTLE_TYPE`) |
| Walls | `<battle_map_definition>` `<tile_upgrade>` (`level1`, `escalation3`), `<fortification_*_damage>`, `<fortification_wall_breaches>`, `<boiling_oil>` | `m_fortification_damage_info`, `m_boiling_oil` |
| Map | the vanilla siege names a **campaign placement** (`main_attila_map`, `tile_map_position`), not a tile on its own | |
| Weather | `<weather><environment_key>`, `<prevailing_wind>`; `<time_of_day>`, `<season>`, `<precipitation_type>` | |
| Unit cap | | `m_max_units_per_army` |

**More than two sides:** the setup keeps a list of alliances of any length, but each alliance names only one opposing alliance, and
the multiplayer lobby UI is fixed at two (`CHECKED_ARRAY<MPBattleSetupAlliance *, 2>`). Three or more alliances are therefore
plausible in the data. Gate G7 failed with a third army on another's zone; G7b, four alliances each in a zone of its own, works
(user, 2026-12-12). More sides are offered with the non-vanilla features (decision 19).

## Decisions (user, 2026-12-11)

1. **Sides:** two (attacker and defender), each with 1 to 4 armies, one faction per army (up to 8 factions). Check whether Attila
   takes more sides; if it does, offer them (gate G7).
2. **Saved armies:** army presets, one file per army (faction, units, experience, assault equipment, wall artillery), loaded into
   any army slot. These are not tile prefabs.
3. **Siege extras:** assault equipment for the attacker and wall-mounted artillery for the defender. Siege artillery units are
   ordinary units in the unit list.
4. **Battle types in the first version:** land battle, settlement siege (with walls), settlement without walls, coastal/naval
   (coastal only after its gate; naval maps are untested, docs/re/custom_battle_maps.md).
5. **Quick:** Launch in game (Quick) reuses the last configuration launched on that map.
6. **A settlement tile with no Map context placement** launches as a tile in an empty tile map, the way To mod pack exports a custom
   battle map (`terrain/battles/<key>/` with `map_info.xml`, the tile at the centre, empty cells around it). It does not borrow
   another settlement's place on the campaign map. So gate G3 has to pass.
7. **One saved configuration per variation:** a combined project keeps one for each of its variations.
8. **The Terrain tool keeps its current launch.** It gets no dialog in this rework; it is far from ready for one. (Since 2026-12-29 it
   has this one, shared as `wce_tool_ui::launch_dialog`: [terrain_battle_finish.md](terrain_battle_finish.md), Phase 6. The fixed setup
   is a script's, `terrain_launch`.)
9. **Generals:** every army gets its faction's general unit by default. The user can replace or remove it.
10. **Shortcuts:** `F5` for Quick and `Ctrl+F5` for the dialog.
11. **The user decides what is a settlement** (2026-12-11). The editor never sets a battle type or a wall level by itself: no
    detection from the tile's contents or its tile set's name, and no default type. Automatic types were one of the reasons two days
    went into debugging the siege crashes. A variation with no saved configuration opens the dialog with *Type* unset, and Launch stays
    disabled until the user chooses it. Today's guess in `launch_in_game` (the To mod pack type or a `settlement*` tile set name) is
    removed.
12. **One type for both tools** (2026-12-11): the type chosen in Launch in game or in To mod pack is the tile's, and the other tool
    uses it. To mod pack has no default type either and exports no map until one is chosen. Done: `pack_exports`' `map_type`, the
    dialog's *Type* (*Choose...*, Export disabled), `save_to_pack --type` and `tile_launch_game --type` (both keep it), and a launch
    without a type refused.
13. **Walls go with the variation** (user, 2026-12-11): the walls are pre-placed in each variation, so the dialog offers no
    `tile_upgrades.xml` group, only the escalation level (the tile's `escalation<n>` layers, the first by default). The
    configuration's `tile_upgrades` then holds that one key.
14. **Big armies** (user, 2026-12-11): armies of up to 40 units, at most 4 factions in the battle; otherwise 20 units an army.
    The editor's checks only: the battle XML writes the units as given (gate G10 checks that the game plays them).
15. **The player's side** (user, 2026-12-11): *You play* the defenders (the default) or the attackers. The player's side is alliance 0;
    the deployment zones, `capture_settlement`, `deploys_first` and `starting_tickets` follow the role, the battlefield owner and the
    timeout winner are the defenders' alliance (gate G11). Rome 2 writes no alliance indices: there the player commands the defenders.
16. **Map type and battle type** (user, 2026-12-12): two selectors, the tile's map type (`land`, `siege`, `naval`, shared with To
    mod pack) and the battle type, the battle XML's `<type>`, listing the map type's own. Every type the engine has is offered, none
    marked, though only `land_normal` and `settlement_standard` passed a gate. Which map type each is
    fought on is the editor's reading of the names (inferred, not tested): `land` the land, fort, arena and `coastal_battle` types,
    `siege` the settlement types, `town_normal` and `port_assault`, `naval` the naval ones. The old *Coastal* was `land_normal` at a
    coast's placement, not the engine's `coastal_battle`; the old types read as `land_normal`, `settlement_standard`, `land_normal`.
17. **Ships** (user, 2026-12-12): the naval types take ships only; `coastal_battle` and `port_assault` are hybrid, ships and land
    units on either side; the rest land units only. Ships are ordinary `<unit>`s with ship unit keys (vanilla Cartagena,
    `naval_normal`). A mismatch is an error.
18. **Wall artillery a bastion** (user, 2026-12-12): at most one piece for each bastion of the walls loaded (the `*bastion*` building
    pieces of the exported layers, the chosen escalation's included), the defenders' armies together.
19. **More sides** (user, 2026-12-12): G7b played four alliances on a land tile alone, each in a zone of its own; G7 had failed on a
    missing zone. The game colours the extra sides as the attackers but they fight each other, so more sides are behind the game's
    *Enable non-vanilla features*: up to 8, the further ones plain sides in the tile's zone of their `alliance_id` (2 and on), refused
    without the setting, at a placement, in a game without alliance indices, or without the zone. The Inspector takes `alliance_id`
    0 to 7 with the setting on.

## Phase 0: the in-game gates (the user runs them; nothing in the dialog depends on a guess)

Each gate is a hand-written XML (first the vanilla one as it is, then one change at a time), launched by a test command
`tile_launch_game --xml <file>` that skips the dialog and ships the file as it is. Each result goes into a new
docs/re/battle_xml.md (what loads, what crashes and where, with the XML that did it).

| Gate | What | Pass | Result (2026-12-11) |
| --- | --- | --- | --- |
| G0 | The Siege of Londinium XML, unchanged, through `game_startup_mode battle` | loads and plays a siege | passed (also with deployment, G0d) |
| G1 | G0 with the armies replaced (our factions and units, 2 armies a side) | plays | passed |
| G2 | G0 with our settlement tile **at a campaign placement** (the Map context's) | plays a siege; the AI attacker deploys | passed (G5e at Londinium with our export of its tile: deployment, gates and towers, the AI uses its equipment) |
| G3 | Our settlement tile **on its own** as a custom map with `map_info.xml` type `siege` | plays a siege `western_city_a/small`: loads with a deployment phase; gates and towers only with a `tile_upgrade` escalation (G3x); gondorianfieldcity crashes as the AI moves (parked) |
| G4 | Wall levels: each `tile_upgrade` of the tile's set; no walls | the walls change | `level2` passed (bigger town, better walls); no upgrade still walled |
| G5 | Assault equipment: rams, towers, ladders, by key and by count | the attacker has them | passed with intact walls and deployment (G5e); ignored at G0's 5 % wall health |
| G6 | Wall artillery on the defender | mounted on the walls | passed |
| G7 | Three alliances (each opposing the next) and four; then 4 armies a side | loads; who fights whom | failed: three alliances load, the player loses at once |
| G7b | Four alliances on a land tile alone, each with its own deployment zone (re/battle_xml.md; control G7c, two alliances): was G7's failure a missing zone? | each alliance deploys in its corner; who fights whom | passed (user, 2026-12-12): four alliances work with a zone each; G7's failure was the missing zone |
| G8 | Coastal tile at a placement (sea surface known to be needed) | plays | passed (deployment, the sea level right, the AI moves); the minimap showed a neighbouring port's radar (re/battle_xml.md) |
| G9 | Experience 0..9, a general with and without `<unit_capabilities>` | ranks shown | passed (ranks shown; general abilities not checked) |
| G10 | *Big armies*: an army of 40 units through the battle XML (no element for the army size is known) | the 40 units play | not run |
| G11 | *You play* the attackers: the attackers in alliance 0 (zone 0), the defenders in alliance 1 owning the battlefield | the player commands the attackers; the AI defends the walls | not run |
| G12 | The battle types no gate covered (decision 16), one launch each on a fitting tile: `land_ambush`, `land_bridge`, `fort_sally`, `fort_relief`, `battle_arena`, `coastal_battle` (ships attacking a land army at a coast's placement), `settlement_sally`, `settlement_relief`, `settlement_unfortified`, `town_normal`, `port_assault` (ships and land units), `naval_normal`, `naval_blockade`, `naval_breakout` (ships only; a sea tile alone on `wce_launch_naval`) | each loads and plays as its name says | skipped (user, 2026-12-12) |
| G13 | Wall artillery on every bastion of `western_city_a/small` (7 at escalation 1): are the bastions the mounting points? | 7 pieces mounted, one a bastion | passed (seen in game by the user before; 2026-12-12) |

G3 is the gate everything else depends on: a settlement tile without a placement launches only as a custom-map tile (decision 6).
The earlier crashes came from a settlement tile loaded as a land map. G3 therefore checks the map type: the same tile as a `siege`
custom map and, as the control, as `land`. The type is always the user's choice (decision 11). G2 (at a placement) is still tested,
for the Map context mode.

## Design

### The configuration

A `LaunchConfig` (`wce_launch`, serde, TOML), game-independent, with the game's keys as strings:

```
LaunchConfig
  map:        Tile | Context                       (today's LaunchMap)
  battle:     None (not chosen) | Land | Siege | Coastal      (an unwalled settlement once a gate passes for it)
  walls:      the tile_upgrade keys, written as they are
  weather:    the environment key (default: the editor's current one), time of day, precipitation, wind
  wall_health, building_health (0..1, default 1: intact; G5e), breaches, boiling oil
  duration, timeout winner, deploys first, skip deployment, unit scale
  sides: [Side; 2..]                                (2 until G7)
    Side { role: Attacker | Defender, armies: [Army; 1..=4] }
      Army { faction, units: [Unit; 1..=cap], assault_equipment: [Equipment], wall_artillery: [Unit] }
        Unit { key, experience 0..=9 }
        Equipment { key, count }
```

- **Where it is kept:** the last configuration of each variation is in `<projects>/launch/<game>/<location>/<variation>.toml`, a
  combined project's variations each with their own (decision 7). It is not inside `tile.wce`: it is the user's test setup, not
  tile data.
- **Army presets:** `<projects>/armies/<game>/<name>.toml`, one `Army` each, plus its name and the day it was saved. (Planned: the
  mods it needs; the game lists don't say which pack a key comes from, so the Load window marks the keys the loaded packs lack.)
- **Defaults:** with no saved configuration, *Type* and *Walls* are unset and must be chosen (decision 11). The weather is the
  editor's, and each side gets one army with its faction's general (decision 9) and today's preset unit. A new army also starts
  with its faction's general. Which unit is a faction's general, read from the game's data, is looked up in phase 2.

### Building the XML

`launch::battle_xml` takes the `LaunchConfig` and writes each element as the gate that passed has it (re/battle_xml.md). Instead of a
template file per battle type, the golden XMLs (`crates/wce_launch/tests/golden/`: a land tile alone, a siege alone, a siege at a
placement with every extra, a coastal placement) pin what each type writes; a change to one is a change to what was tested in game.
Each army's units stand in rows of eight across the centre line (in the army's deployment zone when the tile has one,
`launch::Zone::spot`), a side's armies side by side 360 units apart. Assault equipment stands in front of the attackers, one item a
piece; wall artillery is written at the army's spot (the game mounts it on the walls; G6). The elements a game's engine lacks are left
out (`LaunchFacts`: Rome 2's alliance indices and tile upgrades; `siege_extras`, Attila's only). The walls: a siege of a tile alone
writes the configuration's `tile_upgrade`s, else the tile's first escalation (G3x); a siege at a placement needs them chosen (G4b, G2).
The Terrain tool keeps its fixed setup (decision 8) as a configuration of its own: the preset's armies, deployment skipped, a
settlement placement a siege.

### Checks before launch (in the dialog, live)

- Every unit key, faction key and equipment key exists in the loaded packs (red chip and tooltip, Launch disabled).
- Army size up to the cap: 20 units, 40 with *Big armies*, which allows at most 4 factions in the battle (user, 2026-12-11); at
  least one unit per army.
- A unit the faction cannot recruit (`units_custom_battle_permissions` or its equivalent) is a warning, not an error: tests often
  mix factions.
- A battle type is chosen (no default); a settlement type needs a wall level chosen, from the tile set's upgrades or *No walls*.
- Assault equipment only for the attacker in a walled siege; wall artillery only for the defender with walls.

### Menu and commands

- **Tile > Launch in game...** (`Ctrl+F5`) opens the dialog. **Tile > Launch in game (Quick)** (`F5`) launches with the variation's
  last configuration. If the variation has none, it opens the dialog. If that configuration has errors now (a mod unloaded, a unit
  missing), it opens the dialog with them shown.
- The Terrain tool's launch keeps its fixed setup (decision 8). The Cinematic tool's launch keeps the scene's battle.
- Commands: `tile_launch_game [--config <file>] [--quick] [--xml <file>]` plus today's flags; `launch_config show|save <file>`;
  `launch_dialog preset list|save <side> <army> <name> [--replace]|load <side> <army> <name>|delete <name>|window save|load <side>
  <army>`, `launch_dialog quick [--dry-run]|summary`.

### Reused

The unit and faction lists with names and cards (`wce_cinematic_tool::pickers::GameLists`, `picker`, `Cards`) move to a shared crate
(`wce_editor` or a new `wce_game_lists`) so that the Tile tool uses them. The launch pipeline (`launch_prompt.rs`'s worker,
progress window, delivery, cleanup) stays as it is; the dialog only replaces where the `Battle` comes from.

## UI mockups

Styled like the recently restyled dialogs (the shared `gui` wrappers, `theme::palette()`, Lucide icons, chips, right-click menus).
Modal, about 1100 x 720, resizable. `[x]` is an icon; `( )` a toggle; `v` a dropdown.

### 1. The dialog

```
+- Launch in game: gondorianfieldcity / gondorianfieldcitymedium ------------------------------------------------------ [x] -+
|                                                                                                                            |
|  BATTLE                                                       WEATHER                                                     |
|  Map        (*) Tile alone   ( ) Map context placement          Environment  [ Rohan / day / dry (current)          v ]   |
|  Type       [ Settlement siege                       v ]        Time of day  [ Day   v ]   Rain/snow  [ Dry   v ]           |
|  Walls      [ Level 2 (stone walls)                  v ]        Wind         [ Level 2  v ]                                  |
|  Defences   Walls [ 100 % ]  Buildings [ 100 % ]  ( ) Boiling oil     (shown for settlement types; below 100 % the walls |
|             have holes and the AI ignores its assault equipment)                                                            |
|  Duration   [ 60 min v ]   ( ) Skip deployment                                                                             |
|                                                                                                                            |
|  ATTACKERS  (2 armies, 31 units)                            |  DEFENDERS  (1 army, 18 units)                               |
|  +------------------------------------------------------+   |  +------------------------------------------------------+  |
|  | [flag] Saxones                          16/20  [...]  |   |  | [flag] Western Roman Empire             18/20  [...]  |  |
|  |  [card][card][card][card][card][card][card][card]     |   |  |  [card][card][card][card][card][card][card][card]     |  |
|  |  [card][card][card][card][card][card][card][card] [+] |   |  |  [card][card][card][card][card][card][card][card]     |  |
|  |  Assault equipment: [ram] x2  [tower] x1  [ladder] x4 |   |  |  [card][card]                                    [+]  |  |
|  +------------------------------------------------------+   |  |  Wall artillery: [onager] x2  [ballista] x1  [+]      |  |
|  +------------------------------------------------------+   |  +------------------------------------------------------+  |
|  | [flag] Franks                           15/20  [...]  |   |  [+ Add army]                                              |
|  |  [card][card][card][card][card][card][card][card] ... |   |                                                            |
|  +------------------------------------------------------+   |                                                            |
|  [+ Add army]                                               |                                                            |
|                                                                                                                            |
|  ! Franks: att_fra_mounted_nobles is not recruitable by Franks in custom battles (allowed)                                 |
+----------------------------------------------------------------------------------------------------------------------------+
|  [Reset to defaults]                                     [Cancel]   [Launch (Quick next time)]                             |
+----------------------------------------------------------------------------------------------------------------------------+
```

- A card shows the unit card picture, its experience chevrons in a corner and a red outline if the key is missing. Click it to
  select it; Shift/Ctrl to select several. Delete removes it; right-click gives *Experience 0..9*, *Duplicate*, *Replace unit...*,
  *Remove*. The tooltip has the name, key, class and the pack it comes from.
- An army's `[...]` menu: *Faction...*, *Set experience for all*, *Save as preset...*, *Load preset...*, *Clear*, *Remove army*.
- `Type` starts unset on a variation's first launch and lists every type whose gate passed, whatever the tile holds (decision 11).
  Its tooltip says why an item is greyed out.
- `Walls` is shown for settlement types, unset until chosen, listing the tile set's upgrades plus *No walls*.
- The *Assault equipment* row appears only for the attacking side in a walled siege, and *Wall artillery* only for the defending
  side with walls.

### 2. Adding units (the `[+]` on an army)

```
+- Add units to Saxones ------------------------------------------------------------------------------------------- [x] -+
|  [search: hearth            ]   Faction: (*) Saxones only  ( ) All factions     Class: [ All  v ]                        |
|  +--------------------------------------------------------------------------------------------------------------------+ |
|  | [card] Hearth Guard            att_nor_hearth_guard          Infantry, melee     data.pack          [-] 0 [+]       | |
|  | [card] Saxon Hearth Guard      att_nor_saxon_hearth_guard    Infantry, melee     data.pack          [-] 2 [+]       | |
|  | [card] Hearth Guard (TDD)      tdd_rohan_hearth_guard        Infantry, melee     tdd_pack1_main     [-] 0 [+]       | |
|  +--------------------------------------------------------------------------------------------------------------------+ |
|  Experience for new units: [ 0 1 2 3 4 5 6 7 8 9 ]                               Army: 16 + 2 = 18 / 20                    |
|                                                                                      [Cancel]   [Add 2 units]           |
+--------------------------------------------------------------------------------------------------------------------------+
```

### 3. Assault equipment and wall artillery (the row's click)

```
+- Assault equipment: Saxones ---------------------- [x] -+     +- Wall artillery: Western Roman Empire ----------- [x] -+
|  Battering ram (heavy)   battering_ram_heavy  [-] 2 [+] |     |  [card] Onager (bastion)    att_rom_onager_bastion  [-] 2 [+] |
|  Siege tower             siege_tower          [-] 1 [+] |     |  [card] Ballista (tower)    ...                    [-] 1 [+] |
|  Ladders                 ladders              [-] 4 [+] |     |  Experience: [ 0 v ]                                    |
|  (keys from the game's data; the list is checked by G5) |     |  At most one per mounting point on the walls (G6)       |
+---------------------------------------------------------+     +---------------------------------------------------------+
```

### 4. Army presets

```
+- Load army preset --------------------------------------------------------------------------------- [x] -+
|  [search             ]                                         Show: (*) This faction  ( ) All             |
|  Saxon raid, veterans        Saxones                    18 units   2 rams        2026-12-11    [trash]     |
|  Roman garrison, walls       Western Roman Empire       20 units   2 onagers     2026-12-10    [trash]     |
|  ! TDD Rohan host            Rohan (tdd_pack1_main, not loaded)   20 units                     [trash]     |
|                                                                       [Cancel]   [Load into Saxones]       |
+-----------------------------------------------------------------------------------------------------------+
```

*Save as preset...* asks for a name (it suggests the faction and the date) and warns before overwriting an existing preset.

### 5. The Tile menu

```
Tile
  ...
  Launch in game...            Ctrl+F5
  Launch in game (Quick)       F5        (tooltip: "Siege, walls level 2, Saxones x2 vs Western Roman Empire, last 2026-12-11")
```

## Phases

0. **Gates** (above): `--xml` test switch, docs/re/battle_xml.md, the user's launches. Everything below waits on its gate.
1. **`LaunchConfig`** and its file, `battle_xml` from a config (tests: golden XMLs per battle type); the command-line options.
   Today's launch becomes a config with the preset armies; its automatic siege detection goes (decision 11). *Built (2026-12-11).*
2. **Shared game lists** (units, factions, cards, equipment keys, wall-artillery units, tile upgrades of a tile set) moved out of the
   Cinematic tool. *Built (2026-12-11).* Siege vehicles have no localised names in Attila: the dialog shows their keys as words.
3. **The dialog**: battle and weather section, sides and armies, unit picker, live checks. *Built (2026-12-11).*
4. **Siege extras**: assault equipment and wall artillery (after G5, G6). *Built (2026-12-11).*
5. **Presets and Quick.** *Built (2026-12-12).*
6. **More sides** (after G7), **coastal** (after G8).
7. Docs: saving_and_launch.md, the user manual's page.

### What the gates settled (2026-12-11, re/battle_xml.md)

- Two sides, each up to four armies of any factions (G1); with the non-vanilla features up to eight, each further one in the tile's
  zone of its alliance (G7b, decision 19).
- Deployment on or off both work (G0, G0d); the AI attacker uses assault equipment only with deployment and intact walls (G5e), so
  *Skip deployment* with assault equipment shows a warning.
- Walls: the `tile_upgrade` keys choose the settlement's variation (G4b); the list in *Walls* is the battle `tile_upgrades.xml`
  groups (`level1`, `level2`, culture groups) plus *None*.
- Wall health and building health are written by the dialog (`fortification_wall_damage`, `fortification_building_damage`, health 0
  to 1), intact by default.
- Wall artillery (G6) and experience 0 to 9 (G9) work as written.
- A settlement tile as its own custom map (G3w, G3x): its towers and gates are buildings in the tile's `bmd_data_escalation<n>.xml`
  (2 and 3 add siege barricades), loaded only when the XML names `<tile_upgrade>escalation<n></tile_upgrade>`. Without one the walls
  stand with no gates or towers. So *Walls* for a custom-map tile lists the tile's escalations and always writes one (the first by
  default); for a tile at a placement it lists the `tile_upgrades.xml` groups (G4b).
- At a placement (G2) our tile replaces the game's; a coast tile at a placement plays with deployment and the sea surface (G8).

## Open questions

None (the five of 2026-12-11 are decisions 6 to 10).
