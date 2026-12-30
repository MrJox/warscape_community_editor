# Terrain tool: finishing it for Attila

**Status (2026-12-28, branch `feature/terrain-editor-finish`):** Phase 0 done: the campaign readers' digest gate (`campaign_check`),
`attila::esf`, `attila::hex::HexGrid`, `attila::start::CampaignSource` (one source of files, schema and startpos for every campaign
worker), `wce_foundation::worker` (an export, fill, read or view that dies no longer leaves the tool busy), the launch preflight and
Proton folder shared with the Tile tool, one byte reader / DDS / TIFF decoder, `picker` and `tool.rs` split by job. The tool was run
unattended on a battle and the campaign map afterwards; that found, and fixed, an export that panicked on every kit settlement map with
an edited LF (its leftover 256 x 256 `normal.dds`). Phase 1 done, its hills seen in game: normals, trees, camera and coarse heights
after an LF edit, kit and pack maps (`campaign_heights_check`). Phase 2 under way: the local refill (`terrain_editor.md`, "After a tile
map edit") and the pack maps' cells ("A pack map's cells") are done. "Check the map" tells of tiles that disagree with the armies' map
(`attila::movement`). Phase 2 is done, `main_attila_map`'s painted patch seen in game (TDD's was in Terra Incognita, which no faction
sees: made again beside Caras Gorgryth, to be looked at). Phase 3's code is done (steps 1 to 4): both `main_attila` and TDD go
startpos, tables, files, startpos with the same tables and the same view (`startpos_check`); and an unedited start of each loads and
works in game (step 5). Phase 4's code is done and checked unattended on both maps (below), not in game yet (with the rest, at the
end). Phase 5, settlements: steps 1 (controls) and 2 (what the start's tables hold of the settlements) done, and names and provinces
(taken out of step 6), not in game yet. Its steps 3 to 6 waited for CAIME's authors, who gave their permission on 2026-12-27 ("CAIME"
below): **steps 3 (the map's source, `attila::map_source`, `map_source_check`), 4 (moving towns, ports and slots), 5 (the borders'
brush, and the AI's ways over changed borders, `ai_ways`) and 6 (making and deleting settlements, `founding`) are done**, checked
unattended on both maps, not in game yet; Phase 6e is done. Meanwhile, asked for by the user: the cell brush
tells of the big tiles it breaks, names and provinces, and the factions at the start (Phase 6), and the props and trees (Phase 6b), all
done and checked unattended on both maps, not in game yet. An edit now updates only what it touched (Phase 6c: no more "something
changed, make it all again"), and the scene and what is added to it have the Tile tool's panels (Phase 6d). Phase 6f gives the heights and the
placing the Tile tool's controls: its three steps are done, and the
View page is chips over the viewport. **The in-game tests are done but for
the names (Phase 6g). Next: Phase 7.** TDD's start had crashed the load: four armies without a home had a history whose place name
had an empty key and no text after it, which the game always reads after an empty key. The first `main_attila` one had crashed on an
array item without children. rpfm's generator now refuses to write either (`check_readable`), for Attila. Also fixed: the armies'
tradition sets came from the subculture's name, which no mod follows (now from `character_skill_node_sets`), spies had a bodyguard, and
the AI took landless factions for hordes. The generator was then checked against the game's code (the symbolised Linux build): the
start date and its season, starting effect bundles, building health, legion names, trade income and tributes, and eight columns that
did nothing when edited (GDP, population, wealth, ...) are now written as the game does; starting prestige isn't, and the build warns
of it. TDD's start was tried in game before that, and its pack made again after it. The rpfm side (the crate
`rpfm_startpos`) is on rpfm's `develop`, which `Cargo.toml` uses. Harness: `~/wce_re/scratch/terrain_finish/` (`check.sh`: both maps' digests against `base/`;
`heights.sh`; `sp.sh`: `startpos_check` on both; the packs to try in `app/export/`), `~/wce_re/scratch/terrain_plan/` (`nfit2.py`: the
normals' fit; TDD's extracted `map_data.esf` and `startpos.esf`); the startpos lab notebook is `~/startpos_research/NOTES.md`.

Not a bug after all: the shroud's world bounds stay a constant for `main_attila_map`. The captured `g_campaign_world_bounds` ends at
555.625, `map_data.esf`'s world at 556.144, so the map file does not give it; how the game gets it is unknown (other maps: half the
content).

Goal: edit a campaign in the Terrain tool, save it, and export files the game loads: its heights, tiles, settlements and provinces, and
armies. Attila first (`main_attila`, then TDD's `main_attila_map` on `rom_third_age_map`). It builds on
[terrain_editor.md](terrain_editor.md), [terrain_save_export.md](terrain_save_export.md) and
[startpos_editing.md](startpos_editing.md), and replaces the latter's phases 3 to 6 and its open question 1 (no startpos is ever
patched).

## Rule: sources, not compiled files

A compiled file (`startpos.esf`, `map_data.esf`, ...) is never edited. It is **extracted** once into source files in the project, the
tool edits those, and **export** compiles them again.

| Data | Source edited | Compiled output | Extract | Compile |
|---|---|---|---|---|
| Heights | `lf_heights.tif`, `normal.dds` (kit map); the built LF (pack map) | `lf_height_map*.dds`, `.data`, `lf_normal.dds` | exists | exists |
| Tiles | `tile_map.png`, `explicit_tiles.txt` (kit); the placement table (pack) | `terrain.tile_list` | exists | exists |
| Armies, characters, owners, buildings | `start_pos_*` tables | `campaigns/<key>/startpos.esf` | RPFM, with losses | RPFM |
| Provinces | `region_to_province_junctions`, `provinces` | the db tables and the startpos | plain db | RPFM reads them |
| Settlement cells, region borders | a new map source (Phase 5) | `map_data.esf` and what derives from it | to write | to write |

## Findings (2026-12-27)

### Heights

- **Fixed:** an edited *campaign* LF exported the battle map's normal chunks, which nothing reads, and left `lf_normal.dds`, the trees
  and the camera's heights stale; the pack form also wrote `lf_height_map.data` in the battle maps' layout and left
  `lf_height_map_lq.dds` as it was. Now `attila::campaign_heights` moves each of the game's files by the LF's change since the
  `lf_height_map.dds` shipped with it, every byte outside the edit unchanged. The baseline is the packs' pair, so Save and reopen
  between edits give the same export (checked byte for byte). A map the packs don't have gets a message instead.
- **Rules measured** (numbers in the module's notes): `lf_normal.dds` is DXT5 with 13 mips, a pixel a sample of the built LF, x in
  alpha and z in green. Its strength is each map's own, fitted: 0.95 of the LF's slope on `main_attila_map`, 2 to 2.3 on TDD, 0.8 on
  Charlemagne's, whose green is turned over. A tree's y is the LF's metres x 5 / 128 x the world's units a cell on all three maps.
  `camera_heightmap.png` was painted in Photoshop from a shrunk and blurred LF (r 0.99): no exact rule, so only the change is blurred.
- **The kit's LF is not the game's** in one place of `main_attila_map` (built samples x 5449 .. 5662, y 4860 .. 5069; up to 11138 raw):
  exporting the kit map, edited or not, brings that place, with its normals and trees, into the game. Elsewhere they differ by
  rounding.
- PR #52 (campaign height deltas) was closed unused. Its point is kept as a check: rebuilding the coarse files from the full grid must
  not change samples outside the edit.

### Tiles

- Kit maps are painted and refilled as BOB does it, so one painted cell reshuffles every placement after it (terrain_editor.md,
  decision 3). For "this tile here" that is the wrong tool: a local refill is needed.
- **Fixed:** pack maps (TDD) had the Placements section only, which refuses Attila's version 11 lists: their tiles could not be edited.
  Now painted by the cell.
- Tiles are looks only. Land or sea, roads and rivers for movement come from `map_data.esf` and `pathfinding.ppd`.

### Startpos

- RPFM (`rpfm_extensions::startpos`, on `develop`, no unmerged work) has both directions: 17 `start_pos_*` tables and the victory
  objectives out, a complete startpos in. By the notebook, `main_attila` generated so loads and plays (`full_gen10`, 2026-10-12, before
  November's commits). About 0.90 of the leaves equal the game's; tables extracted from a generated startpos equal those from the
  game's (characters 0.997).
- **Lost by the extraction:** `portrait_id` (named characters would change model), past events, and the character ids that
  `legacy_override` army names hang on (renumbered from 1). TDD ships loc for those names. To fix before TDD is exported.
- **Garrisons** are computed from buildings, not editable. **Secondary buildings** are packed, not tied to a slot; ones the owner's
  building chains don't allow are dropped silently. Validation doesn't check cells (sea, occupied, off the map).
- **TDD:** ships no `start_pos_*` tables, but ships `region_to_province_junctions`, `provinces`, `campaigns` and their loc. 47
  factions, 157 settlements, 52 provinces, 217 map regions. No full generation of TDD has been tried. RPFM falls back to the kit's
  *vanilla* rows for a table it finds nowhere: an empty extracted table must stay empty.
- **Oracle:** the game compiles a startpos itself (`process_campaign_startpos <campaign>`, about 110 s, writes and quits); the notebook
  has the command line under Proton.
- **Dependency:** the module couples to the rest of `rpfm_extensions` in three files (`Dependencies`, the Lua harness). The whole crate
  brings in a vendored Lua, glTF and HTTP.

### Map data

- Changing an owner, a building or a province needs no `map_data.esf` change. Moving a settlement or a region's border does, with
  `pathfinding.ppd`, `hlp_data.esf`, `borders.pbd`, `trade_routes.ptd`, `dynamic_resources.esf` and the lookup images after it.
- No source of it ships (`map.hex`, made by a CA tool that isn't in the kit). But the kit's `BOB_Campaign.AssemblyKit.dll` has the
  actions "Process regions map", "Process pathfinding", "Process trade routes", "Process metadata", "Process AI map", and it and
  `ToolDataBuilderDll` name `map.hex`. If they run, a `map.hex` of ours gives an oracle. Untested.
- Read today: `map_data.esf` (partly: some hex bytes known), `pathfinding.ppd` (round trip), `borders.pbd` and `trade_routes.ptd`
  (read).

### Duplicated code

Audit of 2026-12-27 (by reading; the saved lines are estimates). In order:

| What | Where | Saves |
|---|---|---|
| ESF walking, repeated in every campaign reader | `cities`, `roads`, `characters`, `diplomacy`, `overlay`, `shroud` -> one `attila::esf` | ~100 |
| Hex cell to world and back | `cities`, `roads` -> one `HexGrid` | ~30 |
| The start's loading: five workers, each decoding the ESFs (about 13 startpos decodes an open, by count) | `tool`, `lines`, `start_figures`, `prop_models` -> one shared `CampaignSource` | ~100 |
| DB rows | `cities::table_rows` -> `wce_vfs::db` | ~25 |
| Nine hand-made workers | -> `Job` / `Poll` of the tile editor, moved to `wce_foundation::jobs` | ~40 |
| Byte readers, DDS headers, LF samples | `borders`, `pathfinding`, `build`, `normals`, `built` -> `wce_formats`, `PagedU16` | ~130 |
| Tile picker, layer names, overlap, cursor to cell, paint commands | the tool's panels | ~120 |
| Launch checks; Map panel pan and zoom | shared with the Tile tool | ~85 |

- Keep apart: `roads::neighbours`' order (the farmland's draws depend on it), `border_fit`'s f32 cell centre and `shroud`'s cell rule.
- `wce_terrain_tool/src/tool.rs` is 3 767 lines, 1 045 of them `register_commands`.
- Bugs seen by reading: a worker that panics leaves the export and the refill busy for good (`poll` drops the disconnect); the Terrain
  tool's launch passes no Proton; the shroud reads Thrones' faction keys at Attila's position.
- `scripts/gates.sh` runs none of the campaign checks (cities, roads, borders, shroud, trade routes, characters).

## Phases

Each ends in a state that can be merged. "In game" steps are the user's, on a prepared pack.

### 0. Safety net and clean-up

1. The campaign checks into `gates.sh`, with baselines from today's code (Attila and TDD).
2. The table above, in order, each its own commit, the gates and a scripted shot of the campaign unchanged. `tool.rs` split into
   commands, LF painting, opening and the campaign view.
3. The three bugs. Dead code and one-off examples removed, after a grep for citations in comments and docs.

### 1. Heights, finished

1. `lf_normal.dds` for an edited campaign LF (kit and pack maps); the original kept in the project, so that saving and reopening
   between edits gives the same result (the open "baseline across reopen").
2. Trees over the edit moved by the ground's change; `camera_heightmap.png` made again where edited (its rule to be found: fit first,
   Ghidra if that fails).
3. Checks: an unedited map exports nothing new; an edit changes only the samples, chunks and mips it reaches; the pack form too.
4. In game: a raised hill and a carved valley on `main_attila_map` and on TDD.

### 2. Tiles, finished

1. **Local refill** for kit maps (done, `tile_repair_check`): the cells painted (and the tiles crossing them) are filled again, the
   rest keep their placement. BOB's full fill stays as a command and as the oracle's path.
2. Pack maps (Attila's lists; done, `pack_cells_check`): the cells' tile sets and climates derived from the placements as they ship,
   painted and refilled as a kit map's.
3. (Done, `movement_check`.) A check that marks painted tiles disagreeing with the movement map (sea tiles on land cells, roads without
   a road).
4. In game: a changed area on both maps.

### 3. The start as tables

1. RPFM (done): the crate `rpfm_startpos`; the extraction keeps `portrait_id` and the character ids army names hang on, and tells the
   objectives' settlements the startpos lost. Past events are not extracted: only what they leave, factions that know each other, as
   neutral diplomacy rows. Garrisons follow the game's rule for named unit groups and upgraded units (TDD 143 of 143, Attila 174 of
   175: Eildon's extra unit is unexplained).
2. `CampaignTables` (done; `wce_terrain::campaign_start`, `wce_terrain_io::attila::tables`): the project's tables, else the kit's rows
   of the campaign (the game's own campaigns; the same rows as BOB's, less 11 of `main_attila`'s that name another campaign's
   settlements), else extracted from the startpos. Kept as the kit's XML text, a row at a time (`wce_terrain::table_xml`).
3. The view drawn from the tables (done): its readers read the startpos made of them. Making it takes 10 to 16 s in a debug build; an
   edit must show before that (Phase 4: a moved figure is moved at once, the startpos made again behind).
4. Export (done but for changed db tables and loc, which nothing edits before Phase 5): the startpos into the pack.
5. In game, **before any editing UI**: an unedited round trip of `main_attila`, then of TDD. If TDD fails here, that is solved first.

### 4. Armies

Done (2026-12-27); what it does: [tools/terrain.md](../tools/terrain.md), "Armies, navies and agents". The model is
`wce_terrain::campaign_characters` (edits of `CampaignTables`), the undo `MapDocument::edit_start`, the game's lists `attila::roster`
and the places `attila::places`, the UI `armies.rs` and `armies_ui.rs`.

- An edit does not make the startpos again (10 s and more): the figures are read from the tables (`characters::of_tables`), and only
  export makes it.
- A character with land unit rows leads an army, with naval ones a navy. The general's own unit is no row: it comes from the faction's
  permissions unless the character overrides it.
- No order of units: the game sorts them by `ui_unit_groupings`.
- Impassable ground is known after all (found 2026-12-27, below): an area's type 7. An army put there isn't refused yet; to do first in
  the next phase.
- New ids start at 2,146,000,000, above the shipped ones.
- Checked: on `main_attila`, new armies, a navy and a spy, a moved army, a deleted navy and spy, exported and read back from the
  startpos; on TDD, the same edits saved and opened again.

### 5. Settlements: edited, moved, created and deleted

Asked for by the user on 2026-12-27, all four for the first release: this takes in the old phases 5 and 6. Approved the same
day, with these answers:

- Controls: the panel was a mess of sections, some that fold and some not; extracting the start and then switching editing on confused;
  so did the lack of a gizmo.
- A new settlement takes the area around it, whatever region it is; the border brush refines it by hand.
- Deleting gives the land to the neighbour of the same province with the longest shared border, which can be changed before confirming.
- Provinces have 1 to 4 regions, and new ones can be made.
- The port and the building slots are placed on their own, each draggable afterwards.
- TDD has CAIME, which writes `map.hex`: to be connected to, or its data read, for step 3.

**CAIME** (<https://github.com/TW-Campaign-Map-Modding-Team/CampaignMapToolkit>; the Total War campaign map modding team's, not CA's):
C# for Windows, with a command line. It makes from `map.hex` most of what step 3 lists; its `map_data.esf` of Attila's map is CA's byte
for byte, its pathfinding equal in the parts tried, its trade routes the same roads in other bytes; `hlp_data.esf` it leaves to the
game. Its licence is non-commercial and copyleft, which the editor's GPL can't take in by itself; its author and lead developer, MrJox,
allowed on 2026-12-27 to port what is needed. Each ported file names CAIME in its header, and `THIRD_PARTY.md` and the README credit it
and its people. What is needed: the code under `CAIME/Classes` for maps (`MapHex`, the exporters, importers and validators) and the
notes on the formats. `map.hex` itself, read and written, needs none of it.

Found (2026-12-27; `main_attila_map`, `cha_attila_map`, `bel_attila_map`, `rom_third_age_map`):

- A settlement has a region of its own, and a region at most one: creating one takes land from others, deleting one gives it back.
- `map_data.esf`'s regions follow from its hexes: the cell counts of all 736 regions, and the counts and boxes of all 5 651 areas
  (boxes of regions: all but 7, on `main_attila_map`). A link between two regions exists for each pair of touching ones (checked on
  Belisarius' and TDD's); its number is about the touching cells whose areas are passable (rule to be made exact).
- An area's type (the game's `REGION_AREA_TYPE`): 0 land, 1 beach, 2 fast beach, 3 ford, 4 sea, 5 river, 6 cliff, 7 impassable, 8 cliff
  at a ford. In `pathfinding.ppd` every impassable cell sampled costs 0 on all edges (Belisarius' and TDD's maps).
- The kit's `ToolDataBuilderDll` has the code that made the file (`REGIONS_DATA_FOR_PROCESSING::create_map_data`,
  `SOURCE_HEX_MAP_DATA::load`; Ghidra project `~/wce_re/tdb_proj`), and the game a command that makes the AI's map
  (`process_campaign_ai_map_data`).
- Limits: 256 regions with the seas (the AI's distance tables are 256 x 256; `main_attila_map` has 224, TDD's 217), 128 areas a region,
  4 slots a settlement in every map. Provinces have 3 regions in the game's maps, 2 to 4 in TDD's.
- `trade_routes.ptd` and `dynamic_resources.esf` can be close to empty (TDD's).

Steps, each ending with something that works:

1. **Controls** (done): the panel in pages, the start read when the map opens, a gizmo and a right-click menu for the figures, nobody
   on impassable ground (`docs/tools/terrain.md`).
2. **What the start's tables hold** (done), for the settlements there are: owner, buildings (from the chains the owner may build),
   capital, growth, public order, fertility, wealth, slaves, religion, resources (`docs/tools/terrain.md`). No map file changes.
   Population is left out: it is the same everywhere and never shown. **Names and provinces** (done): texts and db tables, kept with
   the start's tables and exported as db files and a `.loc` (`docs/tools/terrain.md`). To see in game: that the texts win over the
   game's and a mod's, by the file's name (`!!`), and a province made.
3. **The map's source**: `map_data.esf` extracted to the project as hex layers (region, ground, climate, attrition, roads, rivers) and
   a settlements file (slots, zones, port), and built back. Gate: with nothing changed, the same data on the four maps. Then the files
   that follow from it: `pathfinding.ppd`, `hlp_data.esf`, `borders.pbd` (the fit is ported), `trade_routes.ptd`, the lookup images.
4. **Moving** (done) a settlement within its region, and its slots; the port on a coast. In game: the first map built by the editor.
5. **Region borders** (done): a brush that gives hexes to a region (`docs/tools/terrain.md`).
6. **Creating** (done; `docs/tools/terrain.md`) (a region, its rows in `regions`, `campaign_map_regions`, `campaign_map_settlements`,
   `region_to_province_junctions`, the start's tables, the names) and **deleting** (all of these, and what still points at it: armies
   in it, victory conditions, missions).

`hlp_data.esf`: a campaign plays with the copy in its startpos, so a changed one can't be left to the game
([campaign_map_source.md](../formats/campaign_map_source.md)). The changed regions' parts of it are made again
by the engine's rules (`ai_ways`), the rest kept. If that isn't good enough, the game's command makes it, as CA did: RPFM's startpos
build already runs the game for it (`process_hlp_spd_data`). Scripts naming a deleted region can't be repaired, only listed.

### 6. Factions at the start

Asked for by the user on 2026-12-27: treasury, diplomacy (wars, alliances, trade), the technologies they start with, family trees and
traits. The start's tables have them all.

Done (2026-12-27): `campaign_factions` and `campaign_families` (the edits on the tables), `attila::lore` (technology trees, traits),
and in the tool `factions.rs`, `factions_ui.rs`, `kin.rs`; what they do is in [terrain.md](../tools/terrain.md), "Factions". Checked on
both maps by script: edits and refusals, undo, save and open again (Attila), and the exported `startpos.esf` read back: treasury,
religion, stances on both sides, a new vassal in its master's wars, technologies and the new relatives are in it. To see in game: a new
relative in the family tree, and a new vassal.

### 6b. Props and trees

Asked for by the user on 2026-12-27 (the Black Gate, Gondor's beacons, the forests). What it does is in
[terrain.md](../tools/terrain.md), "The Scene and Create panels". Two more source files: the scene of a pack map's
`prop_marker.markers` as entities and back (`built::markers`), and the tree list (`wce_terrain::forest`, a list byte for byte when
unedited).

- A tree keeps the height of the land its list was made for (`ForestState::land`); the difference with the land as it is now
  (`TreeLift`) is added when it is drawn and when it is written.
- A prop's or tree's y is the LF's metres x 5/128 x the world's units a cell, plus the relief of the tile under it.
- Checked by script on both maps: move, turn, scale, copy, delete, paint, thin, clear, undo, save and open again, and the export.
- TDD's `beacons_of_gondor.lua` goes by units and regions, never by the beacons' props: they can be moved.

### 6c. An edit updates only what it touched

Until now an edit moved one revision, and whoever saw it move made its things again, all of them. Now an edit says what it changed, and
each reader follows that; a new reader does the same. The Tile tool had this treatment before (`edit_performance.md`).

- **What an edit says:** the `.terry` scene, the entities (`MapDocument::scene_since`); the start, the tables
  (`start_revision_of(&[tables])`: a panel names those it reads); the LF, the rectangle of samples (`LfSamples::changed_since`); the
  cells, their rectangle (`tool/paint.rs`). When it is no longer remembered (more edits than the log holds), the reader starts over.
- **Props, effects, trees, settlements** (`prop_models/`, a module each): `Standing::follow` compares by item, so one comes, goes or
  moves alone; an effect that moves keeps its particles. Trees and buildings stand again only on edited land.
- **Marks, the entity list, the layout guide:** marks and guide by squares of the map (`squares.rs`), the list by row.
- **The start's figures, banners and panels:** by their own tables; the parts whose tables didn't change are kept.
- **The renderer:** the fog's low heights take the edited rectangle, and only the terrains over it are placed again. Before, every
  terrain was listed again, and yet kept the culling boxes of its old heights: raised land could go missing at the view's edge.
- **The refill** converts its picture of the map on its worker.

Worst frame of an edit on `main_attila_map`, debug build (ms; "idle" is the worst frame without an edit in the same run):

| Edit | Before | After | Idle after |
| --- | --- | --- | --- |
| A prop's model changed / undone | 318 / 453 | 57 / 76 | 57 |
| A prop duplicated / deleted | 369 / 350 | 88 / 86 | 57 |
| An army moved | 415 | 110 | 100 |
| A faction's gold / a vassal | 321 / 334 | 93 / 99 | 100 |

The brushes, in the parts that were made again (worst, ms): land raised: trees 53 -> 0, buildings 17 -> 0.4, fog 33 -> 0.1, terrain
list 32 -> 5; cells painted: the tool's update 162 -> 10. Painting trees costs what the same view costs idle. The runs repeat to the
pixel, so an edit and its undo were compared with a run without them: they differ only in the edited land's shading, whose normals are
made from the heights after an edit instead of read from the game's file (as before).

### 6d. The Tile tool's Scene and Create panels

Asked for by the user on 2026-12-27, instead of the Entities page (its parts by type, its own lists and "new" forms), which is gone.
What it does is in [terrain.md](../tools/terrain.md), "The Scene and Create panels".

- **Shared:** `wce_editor::scene_tree` (rows, columns, filter, types) and `wce_editor::create_list` (rail, folders, search, favourites,
  recent, grid). The Tile tool was moved onto them, its panels the same to the pixel but for a rendered
  thumbnail's noise.
- **The outline** (`outline.rs`) names every entity and tree by one id, so selection, gizmo, box, copy and delete are the same for
  both.
- **Hide and lock** are the session's: the files have no such flags, and a flag of ours would have to be kept out of the export.
- **Cost** on `main_attila_map` (137,673 rows, debug build): 3 ms a frame idle, 0.2 ms more for a brush stroke, 0.1 ms to hide a type.
- Left out: named sets of trees (a forest's mix is an entry), and armies and settlements in the tree (the Campaign page has them).

### 6e. The Tiles page and the minimap (asked for on 2026-12-27, after the CAIME port)

- **Done: the Tiles page** (what the button takes shown in the viewport; the page as the others), **the Map panel's chips**, both in
  `docs/tools/terrain.md`.
- **Done: the refill.** Every stage went over all the placements. In the unoptimised build two cells took 5.3 s and take 0.6; 13 cells
  beside a river on `main_attila_map` 7.8 s and 1.0; 41 x 41 cells 6.8 to 8.2 s and 1.7 to 2.1; an undo 2.1 s and 0.2. The lists are
  byte for byte the ones it made before (four edits on each campaign map). Not measured in a release build.
- **Done: memory.** The tiles in memory leave the machine a fifth of its memory, up to 6 GB (`stream::allowed`), looked at with every
  tile read and every 2 s. With 8 GB held by another program `main_attila_map` opened and stopped at 6.2 GB free.
- **Done: "paint by slope"**, as a limit on the brush, the area and the fill rather than a tool of its own.
- **Done: rock on the hills**, not in game yet: tile sets `rocky_01` to `rocky_03` (about a fifth, under a half and over a half rock)
  of 1 x 1 to 8 x 8 cells, two variations each, over the shared geometry of `grass_01`: the climate's ground, the rocks of the game's
  mountains (`rock_b` 0 and 2) and dry earth (`mud_a` 3), by a blend map of noise. The example `campaign_rock_tiles` (`wce_tile_io`)
  writes their sources and packs them (45 MB) with the tile database in effect, so one pack for each mod: `app/export/rock_tdd` (and
  the hills around Grimslade painted) and `rock_att`. The colours, names and shares are ours to change there.
- **Found with them, and fixed in the view:** an edit's chunks went on the scene before the large tiles beside them were read (a hole
  for seconds, `Streamer::remade`); a chunk still being built when the next edit came kept its old content for good
  (`Streamer::asked`); and two threads could unpack one tile of the packs into the same folder (`workflow::Making`).

### 6f. The Tile tool's own controls (user, 2026-12-28)

Asked for before the in-game tests: the heights and the placing had a UI of their own where the Tile tool had all of it.

- **Done: one set of sculpt tools** (`wce_tool_ui`), used by both tools. The campaign heights gained Level, Stamp, Terrace, Pinch, image
  brushes, the falloff curve and each brush's settings. The Tile tool is as it was: 14 shots of its brushes and placing, made with the
  build before and this one, differ only in the Log's timings.
- **Done: no Heights page**; its settings are in the Inspector, the rest in the Map menu.
- **Done: one way of placing** for props, effects and single trees. The game keeps a campaign prop's tilt: CA's own `.terry` has 271
  tilted props, and `prop_marker.markers` has their whole matrix.
- **Done: no View page.** What it had is in chips over the viewport ("How the map is shown" in `docs/tools/terrain.md`); the season,
  climate and weather ones are made with the Tile tool's, and the climate stage is new. A battle map opens at Export.
- **Done: one chip on the Map panel** for its picture and the ground's copy of it; a painted layer other than the tile map (the climates)
  is shown over the ground while it is painted.
- **Done: the lists with a filter** (tiles, armies, settlements, factions, people) take the height their panel has left.
- **Done (2026-12-30, branch `feature/terrain-ui`): the Tiles page taken apart** (the user: bring it in line with the other editors). A
  chip a layer in the mode strip, one for the snow's seasons and one for the season masks', one for placing tiles; the settings in the
  Inspector. The panel keeps what is about the whole map. Not looked at by the user yet; more of the interface is to follow.
- **Done (2026-12-30, same branch): one way to make woods**, the Trees layer. The Create panel's "forest: ..." entries and its tree
  brush (paint, thin out, clear) are gone, and a tree placed from it is a prop that leaves the layer alone (the user: a tree put there
  as decoration changed the hex's kind). *Thin* is the layer's fifth tool. The painted trees are out of the Scene panel and no longer
  selected, moved or edited one by one (the user: as the forests of tiles). Lost with the brush: its spacing, and thinning out only
  some kinds. Not in game yet: a tree model as a prop, though CA has them.
- **Done (2026-12-30, same branch): the Campaign page's "New" sections are a button each**, *New army, navy or agent...* and *New
  settlement...*, which opens a window with what was in the panel (`new_window.rs`). *Place on the map* closes it; the button then
  tells what is awaited and stops it.
- **Next:** more adjustments, once the user has looked at these.

### 6g. In-game tests (user, 2026-12-28)

One pack a campaign with every kind of edit (`app/all_t.txt`, `app/all_a.txt`; packs in `app/export/final/`), both played by the user.

- Most of it was tried, and works.
- **Not tried: names.** A mod's texts don't load without workarounds when the game is not in English, and the user's isn't.
- Théoden's new daughter has no portrait: TDD has no women's art sets (`campaign_character_art_sets`) for its own cultures, only the
  game's 93 for the game's cultures, so the start names none for her. Not the editor's.
- **To fix:** `wce_vfs::db::loc_texts` reads the text files by name, not by the packs' order, so the editor shows the game's name where a
  mod's `text/db/*.loc` has another.

### 7. Release

Tool docs (`docs/tools/terrain.md`), user README, `terrain` into the `release` feature, launch checks. A campaign launch stays optional
(terrain_editor.md, decision 8).

## Risks

- **TDD through the generator** (Phase 3) is the biggest unknown for armies and settlements: it has not been tried.
- A startpos made from tables is the generator's, not the original with a change: hash orders, some vision and AI state differ. That
  follows from the rule above.
- Saves keep their own copy of provinces and owners: changes show in new campaigns only.

## Decisions (user, 2026-12-27)

1. **Settlements:** the old Phase 5 was enough for the first release; changed on 2026-12-27: creating, moving and deleting too.
2. **RPFM:** the startpos module becomes its own crate, `rpfm_startpos`, in the rpfm repository, used by RPFM and the editor. Mind the
   disk: one cargo profile, no second target folder.
3. **Tables:** one set a campaign, `raw_data/EmpireDesignData/campaigns/<campaign>/`, as BOB lays them out.
4. **Local refill** is the default for painted tiles; BOB's exact fill stays as a command (changes decision 3 of terrain_editor.md).
