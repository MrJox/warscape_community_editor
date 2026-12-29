# Terrain tool: finishing it for battle maps

## Status

2026-12-29, branch `feature/terrain-battle-finish`. Planned; Phase 0 under way. Harness: `~/wce_re/scratch/terrain_battle/` (`a.txt` the campaign battle map, `b.txt` a settlement map, `bca_stats.py` the
BCAs of a `.terry`; settings and projects of its own).

Goal: what [terrain_finish.md](terrain_finish.md) did for campaign maps, for battle maps (`terrain/battles/<map>`): edit one, save it,
generate its battle catchment areas (BCAs) without losing the ones made by hand, export it, and play it. Attila first:
`main_attila_map`, then TDD's `rom_third_age_map`, then the 68 `settlement_*` maps. What exists is in
[terrain_editor.md](terrain_editor.md); the file rules are in [../re/terry.md](../re/terry.md).

## Findings (2026-12-29)

**M** measured or seen in a run, **C** read in the code, **D** from the docs or the modding notes, not checked again here.

### BCA generation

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
- **It hangs** (M): on `main_attila_map`, release build, it had not finished after more than 90 s, the editor frozen. The generator
  alone took 3.2 s (D). Likely cause (C, not profiled): `TerryProject::remove_entities` removes elements one at a time from a 32 MB
  text and searches a list for each; `remove_elements_inplace`, written for the same problem with trees, isn't used there.
- It replaces everything even when nothing changed: about 50,000 entities, new ids, one huge undo step.
- Settlement maps: 64 x 64 cells with a 32-cell border, so it can never make one there (M). The button is offered all the same.
- Its errors are the first 20 lines of a status text. BCAs left out for an error aren't listed anywhere to click.
- The modding notes say Terry's Generate also wipes hand-added BCAs; our notes and the shipped file say only procedural ones go. To
  settle in Phase 0, as it decides whether a protected BCA is also safe in Terry.

### Tiles and heights

- **An export changes battlefields nobody touched** (D): the kit's `main_attila_map`, filled as BOB does, agrees with the game's own
  placements in 72 % of origins. Campaign maps no longer have this problem, as their edits are spliced into the shipped placements.
- **Packs' battle maps are read-only** (C). TDD's ships as `tile_map.index` / `.tiles`, without a `terrain.tile_list` (M, v1.2.0
  packs), which the campaign maps' path (`built::painted`, version 11 lists) does not take. Its raw map isn't on this machine.
- **Normals across a reopen** (D): the original they are moved from is kept only while the map is open. Campaign maps use the packs'
  own files as the baseline.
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

**A protected BCA is one without `ECProcedural`.** No new data: it is Terry's own mark, it is what CA's 25 have, it lives in the
`.terry`, and BOB ignores it.

- **Marking:** *Protected* in the Inspector (one or many), in the right-click menu, and `terrain_terry protect|unprotect <id>...`. It
  removes or adds the component, as one undo step. The raw `ECProcedural` section is no longer shown.
- **Hand-made BCAs start protected**, and so do duplicates. Unprotecting one hands it to the generator, which deletes it at the next
  run; the tooltip says so.
- **Seeing it:** a lock in the Scene panel's rows, another colour for the outline on the ground, a filter "protected".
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

1. A profile of Generate on `main_attila_map`, to confirm the cause before fixing it.
2. Does Terry keep the BCAs without `ECProcedural`? Read "Removing old BCAs" in Thrones' DLL, whose generator is already mapped.
3. **In game, unedited:** `main_attila_map` exported and launched at a land, a settlement and a river BCA. If this fails, it comes
   first.
4. A battle-map gate in `gates.sh`: open, edit, save, reopen, export; digests of the files.

### 1. BCA generation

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

### 3. Tiles and heights

1. **The game's own placements as the base** of a map the packs have (terrain_editor.md, decision 5): an edit changes the tiles at it
   alone, as on campaign maps. BOB's full fill stays as a command.
2. **Packs' battle maps edited** (TDD's): the cells made from `tile_map.index` / `.tiles`, painted, spliced back, and the BCAs from
   `locations.blm` and `deployment/`. Gate: unedited, every file comes back byte for byte.
3. Normals: the packs' files as the baseline, so save and reopen between edits gives the same export.
4. Bedding: flattening to the beach, port and sea heights as brush presets (map pipeline item 4).

### 4. Checks

Each finding with its place, whole messages, and those of the unedited map set apart as the game's own.

1. A settlement of the campaign with no settlement tile or no BCA of its own, and why (TDD's Gobel Annabon and Brassion are within the
   32-cell border).
2. The painted size against `tile_upgrades.xml`; `settlement_unfortified` on walled sizes (about 30 in TDD).
3. An ambush tile without `deployment_areas.xml`: that battle crashes.
4. BCAs that no longer match the tiles, and two of one type on one tile.
5. Custom battle presets whose place has changed tile.

### 5. Following the campaign map

1. The rule from a campaign hex to a battle cell, checked on every settlement of `main_attila` and TDD. `main_attila_map` has 1437 rows
   against the campaign's 1441: which 4 are missing is to be found.
2. The campaign's settlements shown on the battle map, with the ones made or moved in the project marked.
3. *Put its battle tile here*: the settlement tile of the right culture and size, flat ground under it, its BCAs. On request, never by
   itself.

### 6. Launch and view

1. Launch at the selected BCA with the Tile tool's launch dialog (armies, weather, siege or field), instead of the fixed setup.
2. The weather chip on battle maps; the overview without the fog; the map list naming the open map.
3. A look at the frame times while painting on `main_attila_map`, against the 16 ms budget.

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
