# The battle `tile_upgrades.xml`: checked, edited, filled

## Status

2026-12-30, branch `feature/tile-upgrades` (on top of `feature/battle-bedding`). The four steps are done: the window *Settlement battle
tiles*, its checks, its editing, its *Missing* lines, and its cases tried in the game. The first case tried in the game, Minas Tirith,
crashed it: TDD's escalations were not found, so the walls had no gates ([../re/battle_xml.md](../re/battle_xml.md)); mended, and it
plays (user, 2026-12-30). The rules are read in the game's code ([../re/tile_upgrades.md](../re/tile_upgrades.md)). For later: a
*Lines* view of the whole file, to add any line or group (encampments, farms, roads, custom battles, several targets). Harness: the
examples `tile_upgrades_check` (the packs' file, and every kind of case edited) and `tile_upgrades_fill_check` (lines taken out of it,
and what is offered for them), `scripts/terrain_checks_check.sh` and `scripts/terrain_launch_check.sh` (gates), and `terrain_upgrades`
in scripts.

Asked for by the mods' developers: the file is easy to get wrong, no error is told, and its variations are too many to try.

## Steps

1. **Table and checks.** Every settlement's tile by who built it and its level, with its picture and the line that says so; the tiles
   they are all fought on; what is wrong with the file.
2. **Editing.** A result changed in the table is a line changed or added; the projects' own copy is written
   (`raw_data/terrain/tiles/battle/tile_upgrades.xml`), the rest of the file byte for byte. Exported with the map.
3. **Filling.** The lines a new tile or people lacks are proposed, and looked at before they are written.
4. **Trying.** A case launched in the game from the table; the tiles seen ticked off.

## Decided (2026-12-30, the user)

- The table is of the peoples that have a settlement at the start; a switch shows them all.
- Filling never guesses: a people without a counterpart of a layout leaves a gap to be chosen.
- A layout that changes with the level is a warning: it may be a mistake of TDD's, its developers are to be asked.
- The special towns (Erebor, the Hornburg...) keep their own tile whoever has them, unless changed for that town.
- The campaign's file is left out.

## Measured: the offers (2026-12-30)

`tile_upgrades_fill_check` takes out a layout's lines, a culture's, one culture's for one layout, or its second level's: 102 times on
Attila's file, 213 on TDD's. No offer says another layout than the file did, and the lines written give the same tiles, but for the 76
cases of TDD's (38 settlements, Middle Men and Rohirrim) whose layout changes with the level: the first level's is offered. New layouts
and new cultures leave most to be chosen: the peoples' towns don't match one to one.
