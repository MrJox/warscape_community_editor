# The battle `tile_upgrades.xml`: checked, edited, filled

## Status

2026-12-30, branch `feature/tile-upgrades` (on top of `feature/battle-bedding`). Steps 1 and 2 done: the window *Settlement battle
tiles*, its checks and its editing. Next: step 3. Harness: the example `tile_upgrades_check` (the packs' file, and every kind of case
edited), `scripts/terrain_checks_check.sh` (gate), and `terrain_upgrades` in scripts. Not tried in the game: the rules are read in its
code ([../re/tile_upgrades.md](../re/tile_upgrades.md)).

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
