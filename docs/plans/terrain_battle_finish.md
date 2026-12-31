# Terrain tool: finishing it for battle maps

## Status

2026-12-30, branch `feature/terrain-battle-finish`. Phases 0 to 4 and 6 done (Phase 3's step 2: a packs' battle map opens as a project;
not played in game yet), and Phase 5 (its step 3, *Put its battle tile here*, 2026-12-30: not seen in game yet). Phase 7's in-game
round on `main_attila_map` is done (the user, no problem reported): a hill, a siege, a river crossing, an ambush, a coastal landing and
a protected area, launched from the new dialog (`~/wce_re/scratch/terrain_battle/p7/`: `round/start.sh` opens the editor on it,
`edit.txt` makes its edits again). Fixed on the way: the sculpt brushes' radius on battle maps, shown as a quarter of what it covered
(the default is now 1200 m, the same size), and the Scene panel's filters, under which matches and headings didn't open or close
(checked with clicks in the panel, `p7/ui.sh`). `bca_check` not run (Thrones' kit isn't on this machine; the generator's own code is
unchanged). Next: the rest of Phase 7 (docs, README, `terrain` in `release`). Harness: `scripts/terrain_battle_check.sh`,
`terrain_areas_check.sh`, `terrain_game_tiles_check.sh`, `terrain_checks_check.sh`, `terrain_towns_check.sh`,
`terrain_extract_check.sh` and `terrain_launch_check.sh` (gates), the examples `bca_regenerate_bench`, `tile_game_base_check`,
`tile_map_compare` and `settlement_battles_check` (a game's or a mod's battle map from the packs), and
`~/wce_re/scratch/terrain_battle/` (`bca_stats.py`: the BCAs of a `.terry`; `l.txt`: the three launches, dry; `ship/`: the packs'
`main_attila_map`).

Since 2026-12-30 the other developers' feedback is worked on, a branch each. `feature/campaign-tree-paint` (on top of this one): *Thin
out* takes a share of the trees, and every campaign map has its trees' image (`trees.png`) as a layer that plants them and follows
their edits, made from the tree list when there is none ([../tools/terrain.md](../tools/terrain.md), *The trees' image*), and the
kinds of its `tree_database.xml` are edited in the Inspector (`terrain_tree_kinds` in scripts). Not tried: a map with no tree list at
all (it starts with an empty one), a database with split seasons in the panel, and the results in the game.

`feature/battle-bedding` (on top of that one): *Bed the tiles...* finds the ground that doesn't suit its tiles and puts it right, by
kind, and *Check the map* tells of it ([../tools/terrain.md](../tools/terrain.md), *The ground under a battle map's tiles*). Not tried:
the results in the game. Then the battle area rules (same page, *A battle map's catchment areas*): whose they are is shown, a window
edits them into the projects' own `bca_generation_spec.xml`, and there are rules of our own when there is no file. Not tried: TDD's
own rules file (the user asks its developers for it), the results in the game. Then `nogo.dds` as a painted layer,
*New no-go map* for a map without one, and the ambush areas it leaves unused in *Check the map*, left out by *Generate* (same page, *Where battles may be
fought*); not tried: the results in the game. Left out until asked for: new empty tilemaps.

Goal: what [terrain_finish.md](terrain_finish.md) did for campaign maps, for battle maps (`terrain/battles/<map>`): edit one, save it,
generate its battle catchment areas (BCAs) without losing the ones made by hand, export it, and play it. Attila first:
`main_attila_map`, then TDD's `rom_third_age_map`, then the 68 `settlement_*` maps. What exists is in
[terrain_editor.md](terrain_editor.md); the file rules are in [../re/terry.md](../re/terry.md).

## Findings (2026-12-29)

**M** measured or seen in a run, **C** read in the code, **D** from the docs or the modding notes, not checked again here.

### BCA generation

As it was before Phase 1; what it is now is under that phase.

- It is built already: `wce_terrain::bca`, a port of Thrones' Terry that agrees with its output on all 636 BCAs (D). What it lacks is
  protection, speed and a usable UI.
- **What it deletes** (C, `bca::procedural`): the BCAs with an `ECProcedural` component, with their regions and zones. The shipped
  `main_attila_map.terry` has 24,907 BCAs, 25 of them without it, all hand-made: Thermopylae, MP_between_lakes and 23 `naval_normal`
  (M).
- So a BCA made in the editor survives today (C, `new_bca` writes no `ECProcedural`), but nothing says so, and these don't:
  - a generated BCA moved, retyped or given other zones by hand;
  - a duplicate of a generated one (`copy_entities` copies the component);
  - one whose `ECProcedural` *active* switch was turned off in the Inspector: only the component's presence counts.
- **What survives isn't looked at** (C): the generator makes its own BCA of the same type on top of a kept one, and gives out names
  that kept ones already have.
- **It hangs** (M, `bca_regenerate_bench`): on `main_attila_map` about 37 ms an area, so some 15 minutes for its 24,882 (extrapolated
  from 50 to 500), the editor frozen. `TerryProject::remove_entities` cuts over 53,000 elements out of a 32 MB text one at a time, 13
  ms each; cut in one splice (`remove_elements_inplace`) they take 0.06 s. The rest is quick: the generator 2.4 s, the new entities 0.4
  s.
- It replaces everything even when nothing changed: about 50,000 entities, new ids, one huge undo step.
- Settlement maps: 64 x 64 cells with a 32-cell border, so it can never make one there (M). The button is offered all the same.
- Its errors are the first 20 lines of a status text. BCAs left out for an error aren't listed anywhere to click.
- **Terry keeps protected ones too** (C, Attila's own DLL; re/terry.md): it removes a BCA only when it has `ECProcedural` and that is
  active. The modding notes' "Generate wipes hand-added BCAs" holds for copies of generated ones. Ours goes by the component alone:
  `active="false"` must count.

### Tiles and heights

- **An export changes battlefields nobody touched** (D; fixed, Phase 3): the kit's `main_attila_map`, filled as BOB does, agrees with
  the game's own placements in 72 % of origins. Campaign maps no longer have this problem, as their edits are spliced into the
  shipped placements.
- **Packs' battle maps are read-only** (C). TDD's ships as `tile_map.index` / `.tiles`, without a `terrain.tile_list` (M, v1.2.0
  packs), which the campaign maps' path (`built::painted`, version 11 lists) does not take. Its raw map isn't on this machine.
- **Normals are lost by a reopen** (M; fixed, Phase 3): heights edited, saved and exported give their normal chunks; the same project
  opened again exports none, nor did a further edit, saved and exported. Everything else exports the same. The original they are
  moved from is kept only while the map is open (C): after a reopen it was the project's saved file. Campaign maps use the packs' own
  files as the baseline.
- Unedited kit maps show fill errors that are CA's own: 4 on `main_attila_map`, 16 on `settlement_western_city_a_small` (M).

### Campaign and battle map together

The campaign pass lets a settlement be made, moved or deleted. Its battle is fought at the same place on the battle map, which knows
nothing of it: no settlement tile, no BCA. The game then borrows the nearest settlement's BCA (D), so a new town fights in another's
streets.

### The tool

- Launch in game: a fixed setup (one unit a side, summer, day, dry). Only ever dry-run (D).
- The Inspector lists a BCA's raw components. Its type list has 9 of the 19 types the kit's spec names (C).
- From `b.txt`'s shot (M): check messages are cut off at the panel's edge, the map list names another map than the one open, and an
  overview is mostly fog. The weather can't be chosen on a battle map (D).

## Protected BCAs: the design

**A protected BCA is one without an active `ECProcedural`**: Terry's own rule, so Terry keeps it as well. Nothing new is stored: it
lives in the `.terry`, and BOB ignores it. CA's 25 have no such component.

- **Marking:** *Protected* in the Inspector (one or many), in the right-click menu, and `terrain_terry protect|unprotect <id>...`, one
  undo step. A generated BCA is protected by `active="false"` on its component (one attribute changes); a hand-made one is unprotected
  by adding the component. The raw `ECProcedural` section is no longer shown.
- **Hand-made BCAs start protected**, and so do duplicates. Unprotecting one hands it to the generator, which deletes it at the next
  run; the tooltip says so.
- **Seeing it:** a shield in the Scene panel's rows (a lock there already means "can't be selected"), a white line inside the outline
  on the ground (its colour already tells the type), and "protected" in the Scene panel's filter.
- **The whole BCA is kept:** its catchment region, zones, name and ids, byte for byte.
- **The generator works around it:** it makes no BCA of the same type from a tile that a protected one's centre stands on. Other types
  are still made there (CA's MP_between_lakes, `land_normal`, shares its cell with a generated `land_ambush`). Generated names skip
  taken ones.
- **Editing a generated BCA** doesn't protect it by itself, but the preview names those edited since the map was opened, with *Protect
  them*.
- **Zones gone stale:** if the tiles under a protected BCA change, "Check the map" tells of it, and *Make its zones again* does that
  one alone.
- **Pack maps** have no `.terry`, so no mark. The protected ones are kept in a file of ours beside the map (`wce_protected_bcas`). On
  the first open, those the generator would make count as generated and the rest as protected.

## Phases

Each ends in a state that can be merged. "In game" steps are the user's, on a prepared pack.

### 0. Baseline

1. (Done) Generate profiled: "Findings".
2. (Done) Terry's rule read: "Findings".
3. **In game, unedited:** `main_attila_map` launched at Thermopylae (land), `BCA 01102` (settlement) and `BCA 02237` (river). The
   export and the three launches work dry; the user's to play. If one fails, it comes first. First try (2026-12-29): Thermopylae
   crashed (`+0x1c3b50`), as any launch of this tool would have: its battle XML had no weather
   ([../re/battle_xml.md](../re/battle_xml.md)). It now takes the game's summer day for the climate at the BCA. Second try
   (2026-12-29): all three play, with three faults, fixed, and right in game since:
   - Thermopylae's minimap had broken borders: the playable area (2929) was larger than the ground loaded (2048). Now 1802.
   - `BCA 01102`'s minimap was the wrong way round: the port is turned 180 degrees there, and the game turns the picture only in a
     campaign's battles ([../re/battle_maps.md](../re/battle_maps.md), "Radar"). The launch pack carries it turned.
   - `BCA 02237` had a hole: the fill had used 8,760 river and farm tiles that only the user's project tile database names, their
     folders gone. The fill leaves such entries out, and *Check the map* tells of tiles in no pack.
4. (Done) The gate: a battle map edited, saved, exported, opened again and exported (`terrain_battle_check.sh`).

### 1. BCA generation

Done, 2026-12-29 (`wce_terrain::bca::plan`, `wce_terrain_editor::areas`, the tool's `areas.rs`). On `main_attila_map`:

- The generator takes 3.3 s, on a worker; comparing 0.09 s, writing 0.4 s. Removing all 24,882 takes 0.14 s (it was some 15 minutes).
- A BCA is the same when its type, cell, sizes and zones are (within 6 cm; heights aren't compared). A changed one is replaced and
  keeps its name. Generated a second time, nothing changes.
- **The unedited map isn't unchanged:** 586 new, 765 changed (their zones), 593 removed, 23,524 the same, 25 protected, 4,234 left out
  for their errors. Not because of our tile fill: over the game's own tiles (Phase 3, step 1) it is 582, 576 and 575. The kit's
  `.terry` was made from other inputs; which, isn't looked into. *Selected only* or *Near the camera* suit a small edit better than
  the whole map.


1. **Speed:** entities removed in one splice, the generator on a worker. Target: under 5 s on `main_attila_map`, with no frozen window.
2. **Protection**, as designed above.
3. **Only what differs is written:** a generated BCA that comes out the same (type, cell, zones) keeps its bytes and its ids.
   Generating twice in a row changes nothing.
4. **A preview before it is applied:** how many are kept, new, gone, changed and protected, and which were left out with their error.
   Each is a row that takes the camera there.
5. *Generate here*: only for the selected BCAs, or the part of the map in view.
6. The button explains itself on maps too small for BCAs.
7. Checks: with nothing protected, the generator's list is the one it makes today (`bca_check`). Tests: protected bytes unchanged, no
   second one on the same tile, generate twice, undo, save and reopen.

### 2. BCAs and zones by hand

1. An Inspector for them: type (all of the spec's), size, protected, its zones by alliance, its tile. Raw components stay for unknown
   ones.
2. Create asks for the type, and snaps to the settlement, bridge or coast tile under the mouse. *Make its zones* uses the generator's
   rules.
3. Zones and their points moved with the gizmo; which alliance is which shown by colour.
4. The Scene panel by type, with 24,900 rows kept quick.

Done, 2026-12-29 (`wce_terrain::bca::one`, `wce_terrain_editor::areas`, `terry_view.rs`). An area deleted and made again by hand, a
little off its place, is the generator's own to the point: given back to Generate, nothing changes (`terrain_areas_check.sh`). Other
than planned: points are dragged themselves, not with the gizmo.

### 3. Tiles and heights

1. **The game's own placements as the base** of a map the packs have (terrain_editor.md, decision 5): an edit changes the tiles at it
   alone, as on campaign maps. BOB's full fill stays as a command.

   Done, 2026-12-29 (`TileMap::list_to_repair`, `FillInputs::with_game`). A map whose folder doesn't say its placements opens with the
   packs' `tile_map.tiles`, repaired against its images (0.4 s): 8 cells of 5.8 million have another tile than the game's (one shared
   geometry over a swamp), where BOB's fill has 2 million, and no cell is bare (BOB's: 4). 61,187 cells have another climate, as the
   kit's `climate_map.png` paints whole areas otherwise than the game's map; the image is what is shown and edited, so it holds. After
   *Choose every tile again* the project says so with an empty `wce_placements.tile_list`. A project saved before without tile edits
   opens with the game's tiles from now on. Checks: `terrain_game_tiles_check.sh` (gate), the example `tile_game_base_check`.
2. **Packs' battle maps edited** (TDD's): the cells made from `tile_map.index` / `.tiles`, painted, spliced back, and the BCAs from
   `locations.blm` and `deployment/`. Gate: unedited, every file comes back byte for byte.

   Changed, 2026-12-30: such a map becomes a kit map project instead, its sources made from the packs' files, as a tile's are
   (`attila::from_packs`). Done: the conversion, and its check (`from_packs_check`: made, built again unedited, painted in three places).
   - TDD's `rom_third_age_map`: all 244 files come back byte for byte; 5 x 5 cells painted change tiles up to 15 cells away.
   - `main_attila_map` (it has kit sources; a test only): `locations.blm` and its masks come back, and the 889 deployment files in use
     but for their CRLF line endings. Not the same: 232,781 heights one step off (values BOB's conversion can't write; CA's file came
     from another one), `tile_map.png` (75,551 cells named another tile set than the tile on them), and 137 cells' tiles. The packs have
     1,185 more deployment files that no location names.
   - The small custom maps (`lossarnach`, `soissons`) convert, but their `terrain.tile_list` doesn't come back: `lossarnach`'s has a
     placement of a tile the packs' database doesn't have, which is lost; `soissons`' not looked into.

   Done too: opening such a map makes the project, with the panel's source list and the questions before anything is overwritten
   ([../tools/terrain.md](../tools/terrain.md), "Opening a map"; gate `terrain_extract_check.sh`). Rome 2's maps not checked (no game
   here).

   To do: which areas count as made by hand (until then, *Generate* for the whole map replaces TDD's); telling when the pack a project
   came from has changed (its digest is kept).

   **Parked, 2026-12-30: normals for a map that ships none** (TDD's). Its exports have none either, so edited hills are lit like the
   rest of the map. In the editor, flat normals against those of the heights change little (1.6 to 5.2 of 255 a pixel on average,
   midday and evening): the slopes are gentle, half of the map under about 7 %. Only cliffs lose much. That is the editor's rendering;
   what the game does without the chunks is not known.
   - Making them for the whole map is little code (`attila::normals` makes a chunk from the heights alone), but 736 chunks of about
     440 KB, some 325 MB unpacked, and plainer than CA's, which carry more than the heights. The slope scale is an assumption.
   - Cheaper: only the chunks around steep edits, if the game takes a partial set. To test first: a small pack with a steep hill on
     TDD's map and the chunks around it, and one battle there (are they read, is the strength right, does a partial set work).
3. Normals (**first of this phase**: what an edit loses today): the packs' files as the baseline, so save and reopen between edits
   gives the same export. The gate then takes them in.

   Done, 2026-12-29, with another baseline: the Assembly Kit's own `lf_heights.tif` (`BuildInputs::original_lf`). The packs' won't do:
   `main_attila_map`'s has 20 million samples a step lower than the kit's (rounding) and 55,643 in 21 chunks that really differ, so an
   unedited map would export chunks, and the settlement maps are in no pack. A map no kit has keeps the file it was opened from, and
   the export says so.
4. Bedding: flattening to the beach, port and sea heights as brush presets (map pipeline item 4).

   Done, 2026-12-29: *Flatten for* Beach, Port or Sea under the Flatten brush of a battle map's land heights (`paint::BEDDING`), and
   `terrain_paint beach|port|deep`. The heights are what most of the kit's `main_attila_map` has there (M): coast and landing tiles raw
   478 (52 % of their samples), ports 440 (56 to 71 %), sea 0 (84 %). Swamps and lakes are flat at a height of their own each, so they
   take the Level brush.

### 4. Checks

Each finding with its place, whole messages, and those of the unedited map set apart as the game's own.

1. A settlement of the campaign with no settlement tile or no BCA of its own, and why (TDD's Gobel Annabon and Brassion are within the
   32-cell border).
2. The painted size against `tile_upgrades.xml`; `settlement_unfortified` on walled sizes (about 30 in TDD).
3. An ambush tile without `deployment_areas.xml`: that battle crashes.
4. BCAs that no longer match the tiles, and two of one type on one tile.
5. Custom battle presets whose place has changed tile.

**Done** (`attila::battle_checks`; the Check section, on a worker: about 1 s on `main_attila_map` the kit's own copy read as well).

- **Where a settlement's battle is fought** (M, all 186 of Attila's and TDD's 157): its share of the campaign world is its share of the
  battle map. A town with a port has one tile, at the port. Phase 5's step 1 starts from here.
- **What a settlement needs** (the game's rule, [battle_maps.md](../re/battle_maps.md)): `settlement_standard` if its buildings ever give
  it walls, `settlement_unfortified` if they ever don't; with a port, `port_assault` and `unfortified_port` the same way, for custom
  battles only. Its own is the one nearest to it that is nearer to no other settlement. A missing one is named, with the
  32-cell border when that is why. The battle then goes to the nearest other settlement's.
- **The game's own findings**: those the Assembly Kit's own copy of the map gives, in a section of their own, closed. The unedited
  `main_attila_map` has 576 there and nothing else: 574 `land_ambush` areas on a tile that no longer makes one, Thermopylae and
  MP_between_lakes. A map no kit has (a mod's) has none set apart.
- A custom battle needs an area of its type, but for `land_normal` and `naval_normal`: the game's own stand on none.
- **In TDD v1.2.0** (M, `settlement_battles_check`, its packs' map): Esgaroth, Erebor and Dunharrow (all `minor`) have no
  `settlement_standard` area; the one at 863, 751 looks like Dunharrow's, left where its tile was. Osgiliath's east and west banks
  share a tile. The custom battle `preset_ambush_tom_bombadils_house` is on no `land_ambush` area. Gobel Annabon and Brassion are no
  longer among them, nor any `settlement_unfortified` on a walled size.
- Not checked: whether those TDD battles do go wrong in game; BCAs whose infield holds restricted tiles.

### 5. Following the campaign map

1. The rule from a campaign hex to a battle cell, checked on every settlement of `main_attila` and TDD. `main_attila_map` has 1437 rows
   against the campaign's 1441: which 4 are missing is to be found.
2. The campaign's settlements shown on the battle map, with the ones made or moved in the project marked.
3. *Put its battle tile here*: the settlement tile of the right culture and size, flat ground under it, its BCAs. On request, never by
   itself.

**Steps 1 and 2 done**, 2026-12-29 (`attila::battle_checks`, the tool's `battle_towns`).

- **The rule** (M): a place's share of the campaign world is its share of the battle map, of its own rows. Attila's custom battles
  agree with 1437 rows (0.07 cells off, sd 0.65), not with 1441 (1.55, sd 1.87).
- **The 4 missing rows are the southernmost** (M): the settlement tiles were painted a cell to a cell of the campaign's tile map, from
  the north (scale 1441.9 +- 0.65 rows, the same offset as in TDD's, which has all 1441). So the southern towns are up to 4 cells off
  their tile's middle, and still on it. In TDD both agree.
- **Shown** on a battle map, the packs' too: the settlements outlined and named on the ground, in the Map panel, and listed in the
  Export page, those the project's saved campaign made, moved or deleted first and in their colours. The Marks chip hides them.
  Scripts: `terrain_battle_towns`.
- **Checked** too: a moved town more than 4 cells from its tile, and a deleted one whose battle areas are still there. A finding about
  a settlement is never set apart as the game's own: the kit's map has none.
- An area on its settlement's tile and off the middle (TDD's Erebor, 2 cells) is said to be so, no longer that no tile makes it.
- The campaign is read as saved: an edit shows on the battle map after Save.

**Step 3 done**, 2026-12-30 (`attila::town_tiles`, the tool's `town_place`; "A battle map's settlements" in
[terrain.md](../tools/terrain.md)). It is learnt from the map's own settlements. Measured on the two maps (M,
`settlement_battles_check`, each settlement as if it had no tile):

- **Which tile:** the set is the map's for 177 of Attila's 186 and 141 of TDD's 156, the size for 184 and 149. Attila paints capitals
  `small`, TDD nearly all `minor`.
- **Rivers:** some tiles have a river through them (`western_city_a`, `nordic_city_c`, `sassanid_city_b`, `eastern_city_c`...), and the
  fill takes them nowhere else. The game's 22 have it straight through cells 3 and 4 of two opposite sides; of its 97 other towns one
  touches a river. The ground is level at the river's bed.
- **Ports:** all 67 have sea along one side and, on both flanks from the sea, four cells of sea and two of coast. Erased and looked for
  again, 66 go back to the same cell facing the same way; the other finds none. **Most of the coast takes none as it is painted**: 13
  of 278 cells of coast taken evenly have a place within 8 cells. The panel then says where the nearest is, and the coast has to be
  painted straight by hand first. Open: whether the tool should straighten it.
- **The ground:** the game has a town's 8 by 8 cells level to their edges, and a port's at 0.14 m but for its last cell inland.
- Some grounds have no tile of one cell (swamps, cliffs, pieces of up to 40 by 36 cells): a small one that is cut is painted over, a
  large one is never touched.
- Not done: nothing is made of the rest of the campaign map's edits (a deleted region's land, roads).

### 6. Launch and view

1. Launch at the selected BCA with the Tile tool's launch dialog (armies, weather, siege or field), instead of the fixed setup.
2. The weather chip on battle maps; the overview without the fog; the map list naming the open map.
3. A look at the frame times while painting on `main_attila_map`, against the 16 ms budget.

**Done**, 2026-12-29.

- **The dialog** is one for both tools now (`wce_tool_ui::launch_dialog`): each says what it knows of the place and launches when told.
  The Tile tool's is as it was: the same script, before and after, gives the same battle XML and the same launch pack, byte for byte.
- **At a battle area:** *Launch in game...* in the Export page, or *Launch in game here...* in an area's menu. The area's own type is
  chosen first and can be changed; an area whose type is no battle's (`unfortified_port`) leaves it to the user. The walls'
  escalations are the ones of the tile there, from its project and from the packs. Its last setup is kept
  (`<projects>/launch/<game>/battles/<map>/<area>.toml`). The question about stray packs comes after *Launch*, still before the export.
- Changed from the fixed setup: a general leads each side, and deployment isn't skipped (*Skip deployment* is in the dialog). A
  script's `terrain_launch` keeps the fixed setup; `terrain_launch_dialog` is the dialog's.
- **The weather:** the setup's file, else the one chosen for the view, else the climate's summer day. The season, the time of day and
  the rain written in the battle are the file's own, by the game's variation database.
- **The view:** the weather chip on battle maps has the packs' 489 battle weathers with a filter, and *Fog*, on as in the game. Off, a
  view from high up shows the map (the Camera chip's fog amount is the same setting). The map list names the map that is open.
- **Frame times** (M, release build, live clock, the RTX 5070 Ti, a coast by Constantinople with everything loaded, 120 dabs):

  | | mean | worst before | worst after |
  | --- | --- | --- | --- |
  | Raising the land | 5.7 ms | 20.9 ms | 12.0 ms |
  | Painting cells | 4.4 ms | 20.6 ms | 7.5 ms |

  The spikes were the settlements' outlines (Phase 5), laid on the ground again all at once twice a second, painting or not: now a few
  a frame. Left: after a stroke ends, or an undo, single frames of 19 to 29 ms while the edited chunks are put in. Not measured: the
  integrated GPU.

### 7. In-game round and release

One pack a map with every kind of edit, as campaign Phase 6g: a field battle on an edited hill, a siege, a river crossing, an ambush, a
coastal landing, a protected BCA. Then `docs/tools/terrain.md`, the README, and the `terrain` feature in `release`, together with
terrain_finish.md's Phase 7.

## Out of scope

Rome 2 and Thrones beyond not breaking them; editing a tile from the map; new custom battle maps from nothing.

## Risks

- **The packs' battle maps** (Phase 3) are the largest unknown: `tile_map.tiles` holds bytes BOB leaves uninitialised, which have to be
  carried through.
- **Phase 5's tile choice** depends on who owns the settlement, which changes in play. It may end as a check and a suggestion only.
- The deployment masks were never compared with Terry's own result: Thrones' kit has none.

## Decisions (user, 2026-12-29)

1. **TDD's raw battle map:** probably exists; the user will try to get it. Until then step 3.2 (the packs' form) waits, and the rest
   goes on with `main_attila_map`.
2. **BCAs deleted on purpose** come back at the next Generate. A way to mark places as "no BCA" may come later; not in this pass.
3. **Editing a generated BCA** doesn't protect it: the preview warns.
4. **Phase 5:** steps 1 and 2 (the rule, and the settlements shown and checked) in this pass; step 3 (*Put its battle tile here*) after
   the in-game round.
