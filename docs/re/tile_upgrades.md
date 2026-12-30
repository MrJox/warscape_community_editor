# Which tile a battle is fought on: `tile_upgrades.xml`

How Attila changes the painted tiles of a battle map when a battle starts. Read in the symbolized Linux build (2026-12-30):
`PENDING_BATTLE::calculate_battle_upgrade` (which groups are asked for), `TERRAIN_SETUP::load_upgrades` and `process_upgrades` (what
they do). Not checked in the game, but for `level1`/`level2` giving `small`/`medium` ([battle_xml.md](battle_xml.md), G4). The editor
replays it in `wce_terrain_io::attila::town_upgrades`.

## The files

- `terrain/tiles/battle/tile_upgrades.xml` (`tiles.pack`; no kit has it): `TILE_UPGRADES` > `UPGRADE_GROUP name` > `UPGRADE src dst`,
  with an optional `enable_sprawl` (it sets the tile's flag 0x1000; no file has it). A group with an `id` (and `red`, `green`, `blue`)
  is a custom battle's ([below](#custom-battles-on-the-campaigns-map)).
- `terrain/tiles/battle/tile_upgrades_ex.xml`: `UPGRADES` > `UPGRADE name optional_layer infield_climate enable_destruction_climate`.
  It changes no tile: it switches a tile's layer on. The game's three are `escalation1` to `3`, the last with the destruction climate.
- `terrain/tiles/campaign/tile_upgrades.xml`: the same format, for the campaign map's roads and farmland ([terry.md](terry.md)).

## What a campaign battle asks for

In this order:

1. `naval_normal`, for a sea battle.
2. Not groups but switches: the nomads' tents (`att_cult_nomadic` on either side), the destruction climate.
3. By the nearest settlement: `level<N>_<subculture>`, `level<N>_<culture>`, `<subculture>`, `<culture>`. The people are those of the
   faction that **built its main building**, not of its owner; the owner's, when that faction is gone. N is the main building's level
   by 0.5 in a province's capital, by 0.33 elsewhere, rounded up: levels 1 to 4 give 1, 1, 2, 2 and 1, 1, 1, 2. A capital is the
   startpos's province's: TDD's db table (`region_to_province_junctions`) has none of its 52.
4. In the settlement's own region: abandoned, its outfield buildings destroyed and `escalation3`; else, with walls,
   `escalation<n + 1>`.
5. `encampment_<culture>` of the defender's, encamped, on land.
6. Near farmland or a town's outskirts, by the people the region was **first** of: `farm_sassanid` (`att_cult_eastern`), `farm_nordic`
   (`att_cult_barbarian`), `farm_eastern` (`att_sub_cult_roman_east`), `farm_western` (`att_sub_cult_roman_west`). These are fixed in
   the code: a mod's own cultures have no farms (TDD's `farm_good`, `farm_evil`, `farm_dwarves`, `farm_elves` are never asked for).
7. `road`, on a road.

Without a campaign the front end asks for a bare `level1` or `level2`.

## What a group does

- Only the **first** group of a name is looked in. Attila's file has 12 later ones (512 lines), TDD's has them too.
- Each tile takes the first line about it in the order of the groups asked for, and no other after: lines don't chain.
- A source is compared as it is written with the database's `<location>\<variation>`: `\`, and the same capitals. A target's case and
  slashes don't matter.
- A source given more than once in a group has several targets, up to 7: the place of the battle chooses (a hash of its centre cell).
- A target that is no variation of the tile database is passed over without a word: the next group is looked in, else the painted tile
  stays.
- A source can be a tile set's name, alone: the target then takes its place in the tile's path (`roads` to `roads_stone`).
  `naval_normal`'s one line, in Attila's file and TDD's, has the set's path (`terrain\tiles\battle\sea_coast_landing`): it does
  nothing.
- A group whose first source is empty puts its target in the middle of the battle (the encampments).
- The new tile is turned until its links fit its neighbours; its size is not compared with the old one's.

## Custom battles on the campaign's map

Compiling a map, the k-th group of the file with an `id` and a colour gives its bit (0x400, 0x800, 0x1000, 0x4000, 0x8000) to the
mask's cells of that colour in `culture_map.png`: five at most. In the game `BATTLE_LOCATIONS_MAP::get_culture_id` gives the bit's
number, 0 to 4, and `TERRAIN_SETUP::load_upgrades` asks for the group whose `id` is that number too: so an `id` has to be its group's
place among those with a colour. Only the front end asks for them (a custom battle placed on the campaign's map, multiplayer). The
masks of `main_attila_map` and of TDD's `rom_third_age_map` have none of the bits: there these groups do nothing until the map is
exported with the colours painted.

## Measured

`tile_upgrades_check` (example, `wce_terrain_io`), settlements by the peoples that have one at the start by levels 1 to 4:

| | groups, lines | settlements | cases | tiles | wrong |
|---|---|---|---|---|---|
| Attila | 41, 1292 | 186 | 6696 | 68 | 12 groups never looked in; `naval_normal`'s line |
| TDD 1.2.0 | 73, 3820 | 156 | 7488 | 109 | the same; 4 groups nothing asks for; 38 settlements' layouts change |

The layouts that change are `rom_cult_good`'s: its `level2_` group gives `middle_men_city_c` where the others give `middle_men_city_b`,
and the other way round (`dunedain_city_a` to `c` go round as well). `rom_cult_dwarves` has the same for two Easterling layouts painted
`small`, which no settlement is. Not known if it is meant.
