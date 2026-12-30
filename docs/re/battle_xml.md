# Battle XML in game (Attila): the launch gates

What the game does with a battle XML started by `game_startup_mode battle <xml>;` (docs/re/game_command_line.md), found one change at
a time from a vanilla XML that is known to load. These are the gates of the Launch in game rework
([plans/launch_in_game_rework.md](../plans/launch_in_game_rework.md), "Phase 0"). Each finding says how it is known: **game** (seen in
game), **code** (read in the engine) or **inferred**.

## How a gate is run

`tile_launch_game --xml <file> [--xml-only]` (the Commands panel, with any battle tile open) launches with the file as the battle XML,
as it is. `--xml-only` ships only the XML in `wce_launch.pack` and exports no tile: the map comes from the game or a mod pack chosen
in the editor. Without it, the open tile is exported as usual and the XML replaces the generated one. The gate files are written by a
scratch script from `script/benchmarks/siegeoflondinium/siegeoflondinium.xml` (data.pack), each changing one thing from the one before.
They are not kept in the repo, because they are CA's file.

## The vanilla siege (code, game files)

`siegeoflondinium.xml`: alliance 0 is the defender (Western Roman Empire, `deployment_area_alliance_index` 1, ten units with
`<unit_experience level>`, two `<building_mountable_artillery>` `att_rom_onager_bastion`). Alliance 1 is the attacker (Saxones, with
`<assault_equipment><assault_equipment_item equipment_name="battering_ram_heavy">` and its position, and the
`<victory_condition><capture_settlement>`). The battle is `settlement_standard`, with `<skip_deployment>`, `<boiling_oil>`, wall damage
0.05 and the map `Terrain/battles/main_attila_map/` at `tile_map_position` (0.152559, 0.22547) with `<tile_upgrade>level1` and
`escalation3`. Its `<battle_script>` Lua sits beside it in `script/benchmarks/siegeoflondinium/`.

The benchmark skips deployment, so its AI attacker never plans one: the approach-line planner where the 2026-12-08 siege launch
divided by zero (docs/re/battle_ai.md) does not run.

## A walled settlement names its escalation (code, game, 2026-12-30)

Without `<tile_upgrade>escalation<n>` a tile that has its gates in `bmd_data_escalation<n>` stands without them, and an attacking AI
crashes the game as it deploys ([siege_ai.md](siege_ai.md), "The engine"): TDD's Minas Tirith fought on `middle_men_city_c/small`. The
game's own tiles have each escalation as `.xml` and `.bin`, TDD's the `.bin` alone: Launch in game looks for both.

## Settlement maps need their map type (user, 2026-12-11)

The siege launch crashes of 2026-12-08 came from a settlement tile loaded as a **land** map (`map_info.xml` type `land`; before
that, the tile as the map with `<type>land_normal</type>`). A settlement tile has to be a `siege` map. `wce_gondorianfieldcity` in
`wce_tiles.pack`, used by G3a to G3c, is type `siege`.

Keys (data.pack, tiles.pack): assault equipment `battlefield_siege_vehicles_custom_battles` (`battering_ram_light|medium|heavy`,
`siege_ladder_8m|15m`, `siege_tower_8m|15m_light|medium|heavy`); wall artillery `mountable_artillery_units` (an onager bastion per
culture, `att_rom_onager_bastion`...), per faction in `mountable_artillery_units_custom_battles`; the battle `tile_upgrades.xml`
groups `level1` (a settlement's `minor` variation to `small`) and `level2` (to `medium`), plus culture and custom battle groups; no
`escalation*` group (the benchmark's `escalation3` names none).

## Every battle names its weather (game, 2026-12-08, 2026-12-13, 2026-12-29)

Without `<weather><environment_key>` the game crashes while loading, whatever the map: a null read at `Empire.Retail.dll+0x1c3b50`,
called from `+0x181e3ec`. Seen with a tile alone, and at a position of `main_attila_map` (the Terrain tool's launch at Thermopylae).
The call that faults (`+0x181e380`, code) builds the map as a single tile and doesn't find that tile in the database; it is taken when
the map's folder has neither `terrain.tile_list` nor `tile_map.index`. So the map's name seems lost by then; why the weather decides
that is not known. The same address with a weather named: a tile the database lacks
([custom_battle_maps.md](custom_battle_maps.md), [game_command_line.md](game_command_line.md)).

## The ground loaded, and the playable area (code, game, 2026-12-29)

A battle XML at a position of a map loads 2048 units of ground (8 x 8 cells; `BATTLE_MAP_DEFINITION_SETTINGS::m_base_terrain_size`, its
default), whatever `<playable_area dimension>` says. The drawn minimap covers the playable area, so one larger than the ground shows
broken terrain at its borders: seen at Thermopylae with 2929, not with 2028. The Terrain tool takes the size from the catchment area's
own rectangle (2048, so 1802 playable), not from its `Catchment Region`, often larger: 23,813 of `main_attila_map`'s areas have one of
2560. CA's benchmarks use 1924.

## The battle types (code, game files; 2026-12-12)

`<battle_description><type>` (`empire.retail.dll`, the strings beside `land_normal`): `land_normal`, `land_ambush`, `land_bridge`,
`fort_sally`, `fort_relief`, `settlement_standard`, `settlement_sally`, `settlement_relief`, `settlement_unfortified`, `town_normal`,
`naval_blockade`, `naval_breakout`, `port_assault`, `battle_arena`, `coastal_battle`; `naval_normal` sits elsewhere, with `ambush`,
`bridge`, `fort_standard`. The vanilla scripted battles use `land_normal`, `settlement_standard` and `naval_normal` (Cartagena,
`script/ca_cartagena/ca_battle.xml`, at a campaign placement with `tile_upgrade` `level2_att_cult_roman` and `sea_surface_name`).
Cartagena's ships are ordinary `<unit>`s with ship unit keys (`att_shp_*`), `<width metres>` 8.64 to 15, a general as a ship with
`<general>`. The strings include `mp_ready_error_no_land_defender_for_coastal_battle`: a coastal battle wants a land defender.

The custom battle categories (`battles_tables` type, `battle_types_onscreen_<type>` in the loc) are another list: `classic`, `siege`,
`naval`, `ambush`, `coastal_battle`, `river_crossing_battle`, `unfortified_settlement`, `unfortified_port`, `naval_siege`,
`land_bridge`, `capture_point`, `limes`, `historic`, `campaign_battle`, `Tutorial`.

## Results

| Gate | File | Mods chosen | Result |
| --- | --- | --- | --- |
| G0 | `G0_londinium.xml` (the benchmark's script left out) | none | **game, 2026-12-11: loads, a siege, straight into the battle (no deployment phase)** |
| G0d | `G0d_londinium_deploy.xml`: G0 with deployment (the AI attacker plans it) | none | **game, 2026-12-11: a deployment phase, then the AI attacked** |
| G1 | `G1_two_armies_a_side.xml`: G0 with two armies a side, the second of each an allied faction (Eastern Romans, Franks) with units 6-10 / 10-19 | none | **game, 2026-12-11: loads; the two extra armies work as expected** |
| G4a | `G4a_no_upgrade.xml`: G0 without `tile_upgrade` (`level1` gives Londinium's `small`; none leaves `minor`, unwalled) | none | **game, 2026-12-11: loads, has walls, the AI moves** (so `minor` is not unwalled here, or the upgrade is not what makes walls; whether the town differs from G0 not compared) |
| G4b | `G4b_level2.xml`: G0 with `level2` (`medium`) | none | **game, 2026-12-11: loads; a bigger town with better walls; the AI works** (so `tile_upgrade` does pick the variation) |
| G5 | `G5_assault_equipment.xml`: G0 with a ram, an 8 m tower and two 8 m ladders | none | **game, 2026-12-11: loads; the attacker has all four, the AI does not use them** (deployment skipped, as G0) |
| G5d | `G5d_assault_equipment_deploy.xml`: G5 with deployment | none | **game, 2026-12-11: a deployment phase; the AI still ignores the equipment.** User: the settlement starts destroyed, with holes in the defences (G0 has `fortification_wall_damage` 0.05, `fortification_building_damage` 0.25: the walls at 5 % health) |
| G5e | `G5e_equipment_intact_walls.xml`: G5d with `fortification_wall_damage` and `fortification_building_damage` 1.0 | none | **game, 2026-12-11: the AI uses the ram, tower and ladders.** The two values are health (1 intact); the dialog writes them, intact by default |
| G6 | `G6_wall_artillery.xml`: G0 with four onagers on the walls, one at experience 5 | none | **game, 2026-12-11: four onagers on the walls, and they shoot** |
| G7 | `G7_three_alliances.xml`: G0 with a third alliance, the attacker's army again as the Franks, 150 units east | none | **game, 2026-12-11: loads, but the player loses a few seconds after the battle starts.** Not usable: the dialog offers two sides (decision 1) |
| G7b | `G7b_four_alliances.xml`: a land battle on the kit's `plains/2x2/2x2_aa` alone (the editor's dry run, the tile exported), four alliances of one army each (Western Romans, Saxons, Franks, Eastern Romans), each with its own `deployment_area_alliance_index` (0 to 3) and its own corner zone (140 m squares in the four corners, the units inside); G7c is the same tile with the editor's two alliances, as a control. Asks whether G7 failed because its third army had no zone of its own (it shared the attackers' zone 0 on a two-zone map) | none | **game, 2026-12-12: works (user).** So G7 failed on its third army's missing zone: four alliances play when each has a zone of its own. G7c, the control, also works (user) |
| G9 | `G9_experience_9.xml`: G0 with every unit at experience 9 and no general abilities | none | **game, 2026-12-11: loads; every unit shows the top rank; the generals are there** (their abilities not checked) |
| G3w | `G3w_western_a_siege.xml`: G5e on `terrain/battles/wce_g3_western_a/` (To mod pack of the kit's `settlement_western_cities/western_city_a/small`, type `siege`, in `wce_g3_test.pack`) | `wce_g3_test.pack` | **game, 2026-12-11: loads with a deployment phase, but the gates are gone** (user: seen before on maps not loaded as siege maps) |
| G3x | `G3x_western_a_escalation1.xml`: G3w with `<tile_upgrade>escalation1</tile_upgrade>` | `wce_g3_test.pack` | **game, 2026-12-11: the gates and towers are there.** Why G3w lost them: the tile's towers and both `western_fort_small_wall_gateway_a` are buildings in `bmd_data_escalation1/2/3.xml` (2 and 3 add 26 siege barricades); the walls are in the tile itself. No `tile_upgrade` loads no escalation; G5e named `escalation3`. Our export's buildings match the game's tile (`tiles4.pack`) but for float noise |
| G2 | G5e's XML unchanged (`main_attila_map` at Londinium, `level1` + `escalation3`) with `wce_g3_test.pack`: Londinium's placement is `western_city_a\small` at cell (306, 320) (`tile_context` on the shipped tile map), so our export replaces the game's tile there | `wce_g3_test.pack` | **game, 2026-12-11: a deployment phase, the gates and towers are there, the AI attacks with its equipment** |
| G8 | `G8_coast_placement_deploy.xml`: the editor's own launch XML (`tile_launch_game --map context --type land --dry-run` on the kit's `sea_coast/2x2_tt_straight/2x2_aa` at its first campaign placement, `tile_map_position` 0.300689, 0.049408, `sea_surface_name` `wind_level_0`, one unit a side) without `<skip_deployment>`; XML only, so the game's own coast tile | none | **game, 2026-12-11: a deployment phase, the sea at its level, the AI moves.** The minimap showed a port town (user): `settlement_nordic_ports/nordic_port_a/small` at (606, 62), 8 x 8, ends at row 70 just north of the coast tile and is the only folder near it with a `loading_screen_radar.jpg` (248 folders have one). So a battle whose centre tile has no radar shows one from a tile in its area (which one the game picks when several have one: not known). The game's own behaviour, not the launch's; exported tiles carry their own radar |
| P1 | The editor's own XML from a configuration (`tile_launch_game --config`, phase 1): `western_city_a/small` alone as a siege (`escalation1` by default), Western Romans 5 units (experience 0 to 3) and 2 onagers on the walls against Saxons 9 units (one at 9) with a ram, a tower and 2 ladders, and Franks 3 units; deployment, intact walls | `wce_g3_test.pack` not chosen | **game, 2026-12-11: a deployment phase, gates and towers, every unit with its chevrons and none stacked, the onagers on the walls, the AI attacker uses its equipment** |
| G3a | `G3a_gondorian_skip_deploy.xml` (G0 on `terrain/battles/wce_gondorianfieldcity/`) | `wce_tiles.pack`, then the editor's mods (TDD 1.1, `morannon_blackgate_buildings`, `twdll_loader`) | **game, 2026-12-11: crash** after 103 s (below) |
| G3b | `G3b_gondorian_deploy.xml` (G3a with deployment) | `wce_tiles.pack` | not run |
| G3c | `G3c_gondorian_deploy_no_positions.xml` (G3b without unit positions) | `wce_tiles.pack` | not run |

## G3a's crash (2026-12-11, `crash_report/D2026-12-11_T21-15-33.mdmp`)

An access violation executing at `0x696c4645` (ASCII `EFli`): a virtual call through an object whose vtable pointer is text. The
call chain (code): `+402b30` takes a list at `+0x2564` of the object at `[[ebp+8]+0xc4]` and calls `+301450`; that walks the list's
entries (count at `+0xc`) and calls `+314300` on each; `+314300` loops over a pointer array (`[edi+0x50]`, count `[edi+0x4c]`) and
calls each element's vtable `+0x10`. One of those elements is not a live object (freed, or a bad pointer). Not the 2026-12-08
crashes (`+0x1c3b50`, a null read) nor the divide by zero at `+502e7e`. What the lists hold: not yet known.

Run again without `twdll_loader` (the other mods as before): the same crash at the same moment (user: a few seconds after the AI
started moving; `D2026-12-11_T21-19-25.mdmp`, the same chain, `eip` 2), so not twdll. Decompiled (Ghidra, `attila`): `+301450` walks
a list of entries and returns the first whose objects (`+314300`: the pointer array at `+0x50`, count `+0x4c`, each asked its position
through vtable `+0x10`) has one within a radius of a point; `+402b30` asks it while the AI plans a move. One of those objects is
dead. **Parked** (user, 2026-12-11: this map is crashy for some reason; the rework goes on without it). Next time: what the entries and
objects are (RTTI of a live one, a full dump with `attila_live.py`), and the same gate on another settlement map.

