# Terrain tool: Thrones of Britannia's campaign

**Status (2026-12-31, branch `feature/thrones-terrain`; rpfm branch `startpos-thrones-extract`):** `vik_attila_map` opens from the
packs, its start is read out of the startpos as tables, edited, saved, opened again, checked and exported with a new `startpos.esf`,
all unattended. Nothing was tried in the game yet. The rpfm side must reach rpfm's `develop`, and `cargo update -p rpfm_startpos` be
run, before the editor has it. **Next:** a start exported unedited, then an edited one, in the game. Harness:
`~/wce_re/scratch/tob_checks` (`build.sh`, `all.sh`: cargo against the local rpfm; `sp.sh`: `startpos_check` on Thrones and Attila;
`app/`: the scripts of the editor's runs), `~/wce_re/scratch/tob_game` (the native Linux port's packs, linked in the Windows layout).

Gates: `thrones_*` of `scripts/gates.sh` (with `WCE_THRONES`).

## What differs from Attila

- **Tables it doesn't have:** `start_pos_naval_units`, `start_pos_technologies`, `start_pos_horde_details`,
  `start_pos_faction_effect_bundles`, `start_pos_regions_to_unit_resources`, `start_pos_settlement_garrisons`,
  `start_pos_character_ancillaries` and the diplomacy deals. The extractor leaves them out when they are empty; the editor doesn't
  offer navies or starting technologies (`CampaignTables::lacking`).
- **Tables of its own:** `start_pos_character_estates` (who holds a region's estates, when it isn't the leader of its owner),
  `start_pos_governors`, `start_pos_character_skills`, and `start_pos_characters.xp`. They are read, written and kept in step with the
  characters and regions they name. A region given away drops its estates' rows: they are its new owner's leader's.
- **Characters:** the ministerial posts are read as they are (any post was a faction leader's); the dead and widowed keep their party;
  a character's trait category is the active one with the most trait levels; heirs have the loyalty of `became_heir`.
- **Wars:** the shipped start has none, so its layout knows only the empty `CAI_DIPLOMACY_MANAGER`. That record is version 6 (Attila's
  is 5): the same entries for each enemy (its id, 42 pairs), then two more fields at the end, an integer and a flag (native Linux
  build, writer at `0x2ae7300`, reader at `0x2b23c78`). Any start with a war failed to build until these were kept.
- **No ruins:** the first level of its building chains is a building that costs money, also marked `destruction_terminator` at level 0.
  A ruin is one that costs nothing (`attila::estates`). A settlement can't be nobody's there.
- **Provinces** have up to 5 regions (`Lands::most_regions` takes the game's own largest, at least 4).
- **Tile upgrades:** its one custom battle group has the id 4: groups that keep their place keep their id.

## Open

- **In the game:** nothing tried. What the generator still writes differently from the game's start is in
  [startpos_editing.md](startpos_editing.md): trade routes, the AI's analysis, orders and hashes.
- **Not in the panels:** estates, governors, character skills and xp are kept, not shown or edited.
- **The kit:** not on this machine. The kit's own tables, and the battle map's settlements (`settlement_battles_check` needs the kit's
  tile database), are not checked.
- **The native Linux port** has another folder layout (`share/data/data`) and isn't supported: the editor says to use the Windows
  version through Proton.
- `startpos_check` fails on Attila's `cha_attila_map` by one value (`turns_died_before_start` of one character), before this work too.
