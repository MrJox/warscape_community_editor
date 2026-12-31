# Terrain tool: Thrones of Britannia's campaign

**Status (2026-12-31, branch `feature/thrones-terrain`; rpfm branch `startpos-thrones-extract`):** `vik_attila_map` opens from the
packs, its start is read out of the startpos as tables, edited, saved, opened again, checked and exported with a new `startpos.esf`,
all unattended. Estates, governors, skills and experience are edited in the Inspector. An edited start loads in the game (Wessex). The
rpfm side must reach rpfm's `develop`, and `cargo update -p rpfm_startpos` be run, before the editor has it. **Next:** one
look in the game at the towns with moved ports, their zones being by the game's own rule now.
Harness: `~/wce_re/scratch/tob_checks` (`build.sh`, `all.sh`: cargo against the local rpfm; `sp.sh`: `startpos_check` on Thrones and
Attila; `app/`: the scripts of the editor's runs, by `run2.sh`), over the installed Windows version.

Gates: `thrones_*` of `scripts/gates.sh` (with `WCE_THRONES`).

## What differs from Attila

- **Tables it doesn't have:** `start_pos_naval_units`, `start_pos_technologies`, `start_pos_horde_details`,
  `start_pos_faction_effect_bundles`, `start_pos_regions_to_unit_resources`, `start_pos_settlement_garrisons`,
  `start_pos_character_ancillaries` and the diplomacy deals. The extractor leaves them out when they are empty; the editor doesn't
  offer navies or starting technologies (`CampaignTables::lacking`).
- **Tables of its own:** `start_pos_character_estates` (who holds a region's estates, when it isn't the leader of its owner),
  `start_pos_governors`, `start_pos_character_skills`, and `start_pos_characters.xp`. They are read, written and kept in step with the
  characters and regions they name. A region given away drops its estates' rows: they are its new owner's leader's.
- **What the shipped start does with them** (the panels follow it): only living generals and their wives have skills, a background
  (`is_background_skill`) and perhaps a follower, all in the node set of their faction, or of none where it has no set; governors are
  living men who lead no force, one a faction and province, where their faction has a region; estates come from the buildings' effects
  (`effect_bonus_value_estate_junctions`), numbered among their kind over the region's slots, and are held by men of its owner's;
  ranks are the thresholds of `character_experience_skill_tiers`.
- **Any number of skills:** the shipped start gives two at most, but the game saves and loads as many as the count before them says
  (`empire.retail.dll`, `0x10789cef` and `0x107785a2`). rpfm's layouts keep them out of the record's fields, as a counted list.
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

- **In the game:** an edited start crashed while loading (2026-12-31, Wessex). Every `FAMILY_MEMBER` was written as Attila's version 9
  under Thrones' version 11, which has one flag less after the adult one and the heir flag at the end (`empire.retail.dll`,
  `0x106d0440`), so the game read the family tree out of step. Read the same way, the founder and bastard flags were lost. Playable
  factions also lacked the two id lists they end with (their own, their vassals'). `startpos_check` now fails when a made record has
  leaves no record of the game's has. With that fixed, the edited start loads.
- **Money in the game:** a human player gets the start's treasury plus `bonus_start_of_campaign_income_for_humans_on_*_difficulty` of
  `campaign_variables`: 500 on normal, 1000 on easy.
- **Governors in the game:** on a new campaign each character's own province name (`CHARACTER_DETAILS`) makes them its governor
  (`empire.retail.dll`, `0x107e40c0`); the governor's id in `FACTION_PROVINCE_MANAGER` is 0 in a start. Only the player's order and
  a routine of the AI's appoint one otherwise (callers of `0x10b72970`).
  Confirmed in the game: Aelfric, who lost Wiltscir in the edited start, governs nothing.
- **All kinds of edits at once** (`test_packs/thrones_startpos_full.pack`, Wessex, 2026-12-31): the campaign loads, and what was made,
  moved and given is as edited, but for the cards of Suthhamtun.
- **Ports and the province panel** (2026-12-31): the cards of a town stay blank when the game can't give it the hexes of its main slot
  and port ([re/settlement_zones.md](../re/settlement_zones.md)). Played on what was exported, the rule fails for the moved ports of
  Dofere, Gipeswic (a way one hex wide left beside the town) and Gyruum, and passes for Din Prys, as in the game; Suthhamtun's first
  place cuts its region in two. The editor widens the town's sprawl where that is enough and refuses the place otherwise, and "Check
  the map" reports towns that break the rule. Not yet seen in the game with the fix.
- **The fog of war:** a player's shroud lacks what the game's sees along the trade routes and in its ports' sea (Wessex sees 2.0 % of
  the map, the game's 10.7 %); all of ours is in the game's. The game works sight out again as it runs.
- What the generator still writes differently from the game's start is in
  [startpos_editing.md](startpos_editing.md): trade routes, the AI's analysis, orders and hashes.
- **The kit** (2026-12-31): Steam installs it beside the game (`Total War Saga Thrones of Britannia 817480`), where the settings now find
  it. Its two maps read and write back byte for byte, and its area rules make the shipped areas. It has the campaign map's Terry sources,
  no `map.hex`.
- **The start's tables against the kit's own:** the same units, governors, slots, relationships and living characters' skills and traits.
  The rest is what the shipped startpos doesn't hold: estates of a region's own leader, skills, traits and homes of the dead, ambition, a
  granary at Dun Cailden, a wife's name in Connacht, a second capital of Tuadmuma, each province's fertility but its sum.
- **Settlement battles:** by the game's rule ([re/battle_maps.md](../re/battle_maps.md)) 8 of the shipped villages have no area of their
  own (Axanbrycg, Cluain Mor, Dofere, Dun Eachainn, Herutford, Imblech Ibair, Linns, Oxnaforda): the game's own, not the editor's.
- **The native Linux port** has another folder layout (`share/data/data`) and isn't supported: the editor says to use the Windows
  version through Proton.
- `startpos_check` fails on Attila's `cha_attila_map` by one value (`turns_died_before_start` of one character), before this work too.
