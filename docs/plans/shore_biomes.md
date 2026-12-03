# Tile editor: shore biomes, lakes, sea coasts and waterfalls (2026-12-01)

The rivers' shores (`wce_tile::shores`, [rivers.md](rivers.md) step 10, [river_bridges.md](river_bridges.md) step 6.5) become biomes
laid along a water's edge instead of a separate generator. Lakes get the shore features rivers have (rapids and fords excepted). Sea
coasts get shores of their own. Rivers can have waterfalls.

Status (2026-12-02): built, steps 0 to 9 (1: `wce_tile::scatter`; 2: `wce_tile::layers`, biome areas laid by it; 3: the shores laid by it, equal to the reference; 4: one pipeline of parts in the tile; 5: shore presets, their Inspector row and window, layers in files; 6: lakes' banks, Lake beach, lake cliff banks; 7: sea coasts; 8: waterfalls) (the unit reference `crates/wce_tile/tests/shore_reference.rs`; the real tiles' harness in
`~/wce_re/scratch/shore_biomes`: a generated river tile and a drawn lake, `compare.sh` against `ref/`). Branch `feature/shore_biomes`.

## Decisions (user, 2026-12-01)

| Question | Answer |
|---|---|
| Shores on the biome system | **Yes.** One generator and one pipeline for biome areas and shores |
| Existing biome areas' contents changing (the new sampler) | **Accepted.** Woods reshuffle once after the update; nothing else about them changes |
| Proof the port changes nothing for rivers | **Yes.** A reference of today's shore output is recorded first; rivers and lakes must match it exactly after the port (step 0) |
| Lakes | **Everything rivers have but rapids, fords and surf**: shore and bed decals, bank rocks and mounds, cliff banks, beaches |
| Lake cliff banks | **A per-lake setting**: none, steep banks (automatic, where the ground behind rises steeply), all round. No viewport editing |
| Sea coasts | **Included.** One coast setting per tile (preset, amounts, seed) in the Tile panel, kept in the tile's `biomes.wce`. Sea, sea_coast, sea_coast_landing and river_mouth tiles |
| Waterfalls | **Composed** (upper water, cliff, VFX curtain, plunge pool), made by **a river point mark** (falls, drop in metres) |
| The rivers' amount rows (reeds, stones, decals, bed decals, rapids) and the point variations | **Kept, as multipliers** over the water's shore preset. Existing tiles keep working unchanged |

## What is there now

- **Shores** (`wce_tile::shores::place`): a half-metre grid round the water, a hash per cell (`cell_numbers`) and value noise
  (`noise`) for beds and runs. Each cell places at most one thing, the first that applies, in order: ford end stones, reeds, lilies,
  waterline stones or a bank stone. Conditions: signed distance to the water's edge, depth under the water, height over it. Then a
  walk along the river's line every 4 m (shore decals, bed decal clumps, bank rocks, mounds), then the river features: cliff pieces and
  end rocks, rapids, ford splashes, ford floor clumps. Lakes (`Water::Lake`) get only the grid part. Keys from `tables/<game>/shores.toml`
  and the mods' `shores_*.toml`.
- **Shores in the tile** (`tile_document/shores.rs`): one job remakes every water's shore after any edit; items are `BiomeItem`s, shown
  locked, exported in the `WCE shores` layer with the reeds' exclusion polygons. `river_bake.rs` takes a river's items by `area`.
- **Biomes** (`wce_tile::biomes::generate`): random darts over an area's bounding box from one sequence per area (`Random`), an edge
  band by distance to the boundary, trees / undergrowth / rocks, texture rules bound to the area (`AreaMask`). In the tile
  (`tile_document/biomes.rs`): per-area signatures, only changed areas remade, the `WCE biomes` export layer. Presets in
  `raw_data/art/biomes`, built-in ones from the kit's vegetation, the tile's copies in `biomes.wce`.
- **Texture rules** already have a water-distance condition fed by the tile's water map (rivers, planes, sea by tile set:
  `roads.rs` `water_map`).
- **Water rendering**: lakes are `water_plane` meshes drawn with `waterplane.hlsl`, which has no foam input: no surf on lakes (not in
  this plan). The sea is `ocean.hlsl`, which foams along the shore itself (docs/re/water.md).
- **Waterfall assets**: no battle waterfall model in Attila's packs. `vfx/campaign_vfx_waterfall.xml` and
  `campaign_vfx_waterfall_splash.xml` exist (campaign effects: their size in a battle is unknown). The engine's rigid material list
  names `decal_waterfall`; no model using it is known.

## The model

- **Layer**: what a biome lays, one kind each: its keys (a set or inline), the element kind (vegetation, building, decal, VFX), how
  many (per square metre, or per metre for an edge layer), its **zone** (ranges of: signed distance to the region's edge, depth under
  the water, height over the water, slope), its **clumping** (a noise size and how much of it is filled: the reed beds, the stone runs),
  spacing, scale range, how it stands (on the ground; on the water; sunk by a depth; tilted to the ground or not), its edge band.
  Layers are in order, and a layer may be **exclusive**: a cell it places in is taken for the exclusive layers after it (the shores'
  "first that applies").
- **Edge layers**: walked along the region's edge every N metres instead of over the grid, at an offset from the waterline (the shores'
  decals, bed clumps, bank rocks and mounds), turned along the edge.
- **Region**: what a biome is laid over. An **area** (a polygon: today's biome areas) or a **water's edge** (a river, a lake, the sea's
  coastline). Each gives the signed distance to its edge, the water's height, and for a river how far along and where across.
- **Sampler**: the shores' per-cell hash and noise, for every layer. Areas use it too (the accepted reshuffle).
- **Biome** = its layers plus its texture rules. Today's trees / undergrowth / rocks fields become three layers; v1 files read into
  them, files are written as v2 (`<layer>` elements).
- **Shore presets**: built-in biomes made from `shores.toml` (so the per-game and mod tables keep working): *River shore*, *Lake shore*,
  and the coast ones (step 7). A water picks one (`wce_shore_biome`; missing: the default for its kind). The amount rows scale its
  layers by group (reeds, stones, decals, bed decals).
- **River features stay river code**: fords (end stones, splashes, floor clumps), cliff banks (pieces, end rocks; for lakes too, step
  6), rapids, waterfalls. They run after the biome's layers, on the same region.

## Steps

Each step ends with `cargo fmt --all`, the step's tests, a commit on the branch, and a short report to the user. Checks on a few tiles
with filters; full corpus runs only when the plan is done.

### 0. The reference

- A test in `wce_tile` that runs today's `shores::place` on a set of synthetic waters (straight and bent rivers, a ford, cliff banks
  each side, rapids, point stretches, a bridge cover, a lake, a lake with a bay) and keeps each output's hash and counts. The hashes are
  written into the test now; the port must keep them.
- A harness in `~/wce_re/scratch/shore_biomes/` that dumps every shore item (`shore_items_in`, `WCE_SHORE_TEXT=1`) of a few real tiles
  (a kit river tile with a ford, one of the user's river tiles, a tile with a lake) into text files, for a diff after the port.

### 1. The shared sampler (built)

- `wce_tile::scatter`: `cell_numbers`, `noise`, `Random`, `inside`, `boundary_distance`, `segment_distance`, moved from `shores`,
  `biomes` and `placing` (which re-export theirs, so callers are unchanged). Step 0's hashes, the unrounded dumps and the real tiles'
  items and exports are unchanged.
- Left where they are: the editor's `lakes::inside` (f64, the lakes' own measures, not generated detail) and the other features' own
  hashes and noises (roads, height field, the vegetation brush): not this plan's, and moving them would risk their outputs.

### 2. Layers and regions (built)

- `wce_tile::layers`: `Layer` (grid or edge), `Region` (`Area`; the waters in step 3), `Features` (what is not a layer: a river's fords,
  cliffs) and `lay`, the one generator: the shared places (salt 0: one thing a place, the first layer that lays takes it, the shores'
  rule) and the layers drawing on their own, then the walk along the edge. Every shore rule is expressible with the same float
  operations (thresholds, draws from either end of a place's number, thinning up the bank, the waterline search), checked by step 3.
- **Changed from the plan**: the biome's plain fields (trees, undergrowth, rocks, densities, the edge band) stay as they are, so the
  window is unchanged; they give its three standard layers (`Biome::standard_layers`). Layers of their own (the shore presets') are
  not written to files until step 5, when the window edits them: until then the shore presets are made in code from `shores.toml`.
- Biome areas are laid by `lay` (each standard layer on its own numbers): their contents changed once (accepted). The biome tests'
  properties hold (inside, on the ground, the edge band sparser and smaller, spacing, keep-off), and a place keeps its things when the
  area is blocked elsewhere. A 180 000 m² wood: 81 ms (release).

### 3. Shores ported (built)

- `shores::shore_layers`: the reeds, lilies, stones and bank stones (grid layers sharing the places, in that order) and the shore
  decals, bed decal clumps, bank rocks and mounds (edge layers), from the table's keys. `Water` is a `Region` (its stations along a
  river's line, both sides); `WaterFeatures` holds the rest: the grid's reach, the cliff banks' faces, the fords' end stones, banks
  and floor clumps. The cliff pieces, rapids and ford splashes still follow in `place` as before. `shores::Placed` is
  `placing::Placed`.
- **Gate passed**: step 0's hashes and unrounded dumps equal; the real tiles' items equal; their exports equal layer by layer but
  `WCE biomes` (`river_tile_gen` lays woods: the step 2 change, 158 items against 182, the same keys). `compare.sh` now splits the
  exports by layer for that.
- Not yet presets: the water still takes its layers from `shore_layers`; choosing a shore biome per water is steps 4 and 5.

### 4. One pipeline in the tile (built)

- `tile_document/generated.rs`: `Parts`, a part a region with the signature of its own inputs, made off the editor's thread once a
  change stayed so for a look, kept (items and entities) while its signature holds, renumbered when its element moves. The biome areas
  (`biome_parts`) and the shores (`shore_parts`) both use it; the shores' old job, items list and their show and settle code are gone.
- A water's signature (`shore_signatures`): its line, widths, fords, cliff banks, stretches and settings, its seed and splashes, the
  heights within 24 m of it, the real buildings and bridges near it, the roads' layers, the table. Before, any edit anywhere made every
  shore again; now only the waters it reaches (test `an_edit_away_from_a_river_leaves_its_shore`). The shores' cheap gate (nothing
  changed: nothing looked at) and their rule of no remake during a drag stay.
- A cleared scene shows the shores again as it does the biome areas (`biome_view_cleared`).
- **Fixed after the user's report (2026-12-01)**: an edit that makes a water or an area again without changing its contents (a river's
  *flow follows width*) dropped its part's entities with the element's (they are sourced to it) and the kept part was never shown
  again: the shores vanished. `Parts::shifted` follows the element map as the scene does (`Tile::renumber`): a region made again shows
  its part again, one renumbered takes its new number.
- The export layers stay `WCE biomes` and `WCE shores`, in the same order; `river_bake.rs`, the counts and the scripted looks read the
  parts' items.
- **Gate passed**: the real tiles' items and exports equal (the woods equal to step 2's, kept as `ref/gen_export_biomes_step2.ted`);
  the editor's and the tool's tests pass.

### 5. The Inspector and the biomes window (built)

- **Model**: a biome has `shore` and `layers` (`<layer>` elements in its file, every field, numbers written exactly so a saved copy
  lays the same; a biome of neither writes as before). Built-in *River shore* and *Lake shore* (`shores::shore_presets`, from the
  table: the same layers as before, so the gate holds). A water's `wce_shore_biome` names its shore biome (missing: its kind's); the
  shore job lays its layers (`shores::place_layers`), their keys resolved among the sets (`Keys::of_props`), and the water's signature
  holds them.
- **Inspector**: a river's or a lake's Shores section has a *shore biome* choice (the built-in ones and the tile's copies).
- **Biomes window**: shore biomes are marked with waves in the list; for one, *Give the selected water this shore* (a changed one or a
  preset becomes the tile's copy; a built-in one as it is stays the built-in one, following the table) replaces Draw and Paint (a
  shore biome is never drawn as an area, nor offered in the Create panel). Simple: each layer's keys (decals' and effects' keys picked
  among theirs). Advanced: the layer list (copy, remove, earlier, later) and the selected layer's name, keys, amount group, density,
  zone (from the edge, depth, over the water), sizes, how it stands, clumps, spacing; an edge layer's chance, offset, size or radius.
  The texture band (the biome's `edge`) and its texture rules.
- **Texture rules along the water**: `AreaMask::water` (`WaterBand`): a shore biome's rules hold within its band of each water with
  it, fading over the band's last half (4 m at most). Quickly nothing when no shore biome of the tile has rules.
- `drop_unused_biomes` keeps the shore biomes the waters use. Script: `biomes window [simple | advanced] [preset]`.
- Tests: a shore biome's text round trip, the water band's weights, a river laying the tile's shore biome it is given.
- **Left for later**: layers of their own in area biomes (the window shows them for shore biomes only).

### 6. Lakes (built)

- **Banks walked**: a lake's stations walk its outline with its water on the right (`river_bed::lake_walk`: counter-clockwise outlines
  the other way round), so the river's edge layers lay along it unchanged: shore decals over the waterline, bed decal clumps, bank
  rocks and mounds. The reference's lakes changed on purpose (decals and bank pieces; the old hashes noted in it); the drawn lake's
  harness reference re-recorded (`ref/lake_pre6.*` kept). Test: both windings, decals by the waterline, clumps under the water, rocks
  on the bank.
- **Lake beach** (built in): Lake shore's layers with a third of the reed and lily beds, a wider band of small stones along the
  waterline (2 m out to 3 m up, long runs), twice the shore decals, no mounds, and a sand band 8 m wide (`sand|mud`: the kit's tiles
  have sand in about half their texture groups; checked on plains 4x4, which has none: mud, 4.5 % of the blend map).
- **Cliff banks** (`wce_lake_cliffs`: none, steep, all; with the height patch only; the Lake section's *cliff banks* row):
  - `river_bed::LakeCliff` (a stretch of the walk, wrapping round its start, or all round) on the `Basin`; the ground raised behind and
    cut in front as a river's cliff bank does (its profile: `rise_and_hold_at`, `front_at`); the bed's signature holds them.
  - The pieces and end rocks: the river's `cliff_pieces` and `cliff_end_rocks` along the walk, started halfway round from each
    stretch; all round, past both ends (upright, no end rocks). The grid and the walk keep off their faces.
  - **Steep**: where the ground 12 m out stands 3 m or more over the water, looked at every 2 m on the ground under the lake's own
    layer (its cliffs' raised ground makes no more); runs joined over gaps under 10 m, under 18 m left out, one round the start
    wraps. The numbers are assumptions (the kit's lakes' shores are all gentle): to tune on the user's look.
  - Checked in the editor: all round on plains (a rock rim, faces to the water, the ground held behind and eased down); steep on the
    generated river tile's hillside (only the bank facing the rise, three pieces with end rocks; a 30 m stretch never stands whole: its
    ramps, as a river's).
- Left: bridges and buildings do not part a lake's cliff banks yet (a river's do); the spill check on the patched ground is as before.
- **After the user's look (2026-12-01)**:
  - **Cliff brush** (the user's choice): a lake alone selected has *Paint cliffs* (its Inspector's Cliff banks; the area brush's
    stroke): a left drag along its shore makes it a cliff bank, Ctrl + drag takes it off, its cliffs shown as orange posts. Mode
    `painted`; the marks are places on the shore (`wce_lake_cliff_marks`, every 2 m, world metres: they stay put when the outline is
    edited), a look of the outline within 2.5 m of one a cliff, made stretches as the steep looks are. The first stroke starts from
    where the cliffs stand (steep, all round). One undo entry a stroke. Script: `lake_cliff_brush on|off|add|erase`.
  - **A beach's sand covered**: a lake's bed texture painted a band up its bank over its shore's texture rules. A lake whose shore
    biome has texture rules now paints its bed under its water only (`Basin::bank_paint`).
  - **Lake shore of its own** (it was River shore's copy): bigger, deeper reed beds (to 1 m), many more and larger lily patches out
    to 2.5 m deep, half the waterline's stones, half the muddy rock decals, half again the mud clumps (`shores::lake_layers`). Lakes
    without a shore biome of their own changed; the drawn lake's harness reference re-recorded.
- **After the user's look (2026-12-02)**: *sharp edges where there's a shore*. The basin's side started at the water at the outline and
  the land past it was left as it was: where the land stood over the water the ground fell straight down at the outline (2.8 m in 1 m
  on a hill bank of the harness lake). Its side now goes on up out of the water at the same rise, higher land cut down to it and eased
  back into the land over the shore's 12 m, lower ground raised up it to the rim (`Basin::shape`). A drawn outline's corners stay.

### 7. Sea coasts (built)

- **Survey** (`~/wce_re/scratch/coast_survey/README.md`; 76 variation folders of `sea_coast`, `sea_coast_landing`, `river_mouth`,
  `river_mouth_shallow`): the 2 x 2 coasts are gentle beaches (0.8 m deep 5 m out, 1 m up 10 m in); sand is the ground's texture under
  the sea and most of it to 10 m up, half at 15; `global_terrain_beach_01` (24 m) lies along the coast under the water (2 to 10 m out,
  turned along it); `sea_coast` tiles have some 20 rocks and 28 small ones a 100 m (`attila_rock_*`) in clusters, 30 dirt decals,
  landings beach decals and a few stone clumps only; the 4 x 3 / 6 x 4 cliff tiles and `river_mouth` have next to nothing.
- **The coastline** (`wce_tile::coast::Coastline`): the heights' 0 m contour traced by marching squares every metre over the tile (not
  its border), chained into polylines with the land on their left (as a lake's outline is walked), a signed distance by an 8 m bucket
  index (capped at 40 m), stations along each line; `shores::Water::Coast`, its grid reaching 24 m either side and kept within the tile.
  In the tile (`tile_document/coast.rs`): traced again when the heights change; on the sea's sets only (`SEA_SETS`, as `water_map`).
- **The setting**: `<COAST biome=... reeds stones decals bed_decals seed/>` in `biomes.wce` (`biomes::Coast`, `parse_coast`,
  `text_with`); `TileDocument::set_coast`, one undo entry. The Tile panel's **Sea coast** section on a sea tile: Coast shore on or off
  (a landing tile starts with Sandy beach, others Rocky coast), its biome (the coast presets, then any shore biome), Rocks, Decals, Dirt
  and Plants (the amounts), its seed (New). Script: `coast [off | <biome> [seed n] [rocks|decals|dirt|plants amount]]`.
- **Presets** (`shores::coast_presets`, from the tables' new coast lists, the river's stones and decals in a game without them):
  *Sandy beach* (beach decals, beach rock decals, stone clumps, sand), *Rocky coast* (beach decals, rocks and small rocks in ~30 m
  clusters, dirt decals, rock decals, sand), *Shingle beach* (a thick band of pebbles along the waterline, a few rocks), *Marsh coast*
  (reed beds in the shallows, mud decals, mud). The ocean's own foam is as it was.
- Checked in the editor on `sea_coast/2x2_bb_straight` (261 m of coastline): Rocky coast in two clusters with open beach between,
  Sandy beach's decals and sand, nothing laid outside the tile, off leaves nothing. Tests: the tracing (sides, closed islands, edge,
  stations), the presets' densities against the survey on a 1 km beach, the tile's coast on, saved, undone.
- **After the user's look (2026-12-02)**: a coastal tile's land edges were traced as coast and painted (its heights the game's export,
  every land edge brought down to 0 m). The sea is now ground 5 cm or more under its level (`SEA_MARGIN_M`): on the user's river
  mouth, 774 m of coastline along its two banks instead of 1332 m along its edges too. The kit's cliff coasts (sea ground at 0 m) have
  none so. `coast` (script) lists the traced lines.
- Left: the map context check (the coast stops at the tile's edge; the neighbours' coasts are theirs); Thrones' coast keys unchecked
  against its kit; the kit's `beach01blend` (24 x 12 m, not square) is not laid (the sand rule does its blend).

### 8. Waterfalls (built)

- **The effects** (black box, 2026-12-02): `campaign_vfx_waterfall` (a curtain some 6 m wide: its emitters' spawn box 6 units across)
  and `campaign_vfx_waterfall_splash` (a mist puff some 8 m across in the editor). The editor's particles draw the splash but not the
  curtain (gravity 150 to 200 for 2 s: gone under the ground at once); the user's look in game: usable at their size, several side by
  side across a wide river. No copy, nothing for the export to carry.
- **The mark**: a river point's `wce_falls` (`river_files::FALLS_ATTR`, metres; 0 or missing: none). The water comes to the point at its
  height (the lip) and leaves it that much lower (the foot), towards the river's last point: the game's water runs first to last
  whatever the heights (by the lower end at first, it dropped upstream on the user's river, whose points rose). The point's Inspector *Waterfall at this point* (drop, set when the drag
  ends, one undo entry; the river's patch turned on); script `river_falls [<point> <drop>]`.
- **One river, one file**: the game's river file is already a spline a segment (`SEGMENTED_SPLINE`), so the segment on the falls'
  downstream side starts (or ends) at the foot: no second spline, nothing for the links, Flip or the writer to learn. (The plan had two
  splines.) The kit's rivers write as before (`river_files_check`: the same numbers before and after). How the game joins the two
  segments (a gap, or a sheet of water between them) is the user's look in game.
- **The ribbon** has the lip and the foot at one place (two samples): the editor draws a sheet of water down the drop. The Steps check
  skips it; *Make downhill* keeps the points after a falls under its foot.
- **The bed**: a plunge pool (`river_bed::Pool`) under the foot, some way downstream, as wide as the water or the drop, dug past the
  bed's depth by half the drop (4 m at most). The bed itself steps with the water where the river cuts its bed.
- **The pieces** (`shores::falls_pieces`, the tables' new `falls` and `falls_splash`): curtains every 6 m across the water at the lip,
  splashes every 8 m in the pool, rapids' rocks under the curtain (their tops a metre over the pool: over the lip they walled it off),
  a rock at each end of the lip and either side of the pool; the shore's own things cleared round it (`Shore::clear_round`). Laid with
  the river's shore pieces (its shore on or off).
- Checked on the user's river crossing (a 4 m falls on a 55 m river: ten curtains, five splashes). Tests: the file both ways, the
  pool, the pieces, the tile's falls set, laid and undone.
- The user's first look (2026-12-02): the curtains fell upstream and were too small, too few effects. The curtain falls along its
  effect's +z (its emitter turned x = 90 sends the water out along +z): turned so +z runs downstream. Now as big as `falls_scale`
  (1 + drop / 4, 1.5 to 3) and overlapping by half; the pool's splashes in two staggered rows; new `falls_mist`
  (`enviro_vfx_mist_area_15m_light`) over the pool and `falls_rock_splash` (`campaign_vfx_watersplash_rocks`) on each foot rock; the
  fords' splash as white water just past the pool; no effect on a bank over its water. The river crossing: 10 curtains at scale 2,
  9 pool splashes, 5 rock splashes, 4 mists, 6 white water (15 effects before).
- The user's second look (2026-12-02): still dropping upstream, effects too far apart. The game's water runs from a river's first
  point to its last whatever their heights (its ripples, the editor's arrows), and the user's river's points rose: the falls now drops
  towards the last point always (Make downhill, with a falls, walks the points in order). As drawn, a curtain is a column some 1.3 m
  wide a unit of scale and a splash some 3.2 m: now a curtain every 1.1 m and a splash every 2.5 m a unit of scale, one sheet. Script
  `river_reverse` added (the harness's river reversed to run downhill).
- The user's third ask (2026-12-02): rocks breaking the curtain, less even. Now and then across the lip (every 6.5 m, three in four;
  every 8 m, three in five, the user wanted more; none by the banks) a rapids' rock stands from the pool to 1 to 2 m over the lip,
  the curtain cut 2.8 m either side of it. Spread evenly over the lip, each moved a little (taking some places bunched them).
- Left: the user's look in game again; bridges over a falls are not looked at.

### 9. Docs and the corpus

- docs/editor.md (Shores, biomes window, lakes, coast, waterfalls), docs/re/water.md (the VFX findings, the coast survey), this plan's
  status; the README's user-facing lines for the released Tile tool.
- The full checks: step 0's reference on every river and lake tile the corpus has, the gates.
- **Done (2026-12-02)**: docs/editor.md (Shore biomes, a lake's shore and cliff banks, Sea coast, Waterfalls, in the water section;
  the biomes' layers), docs/re/water.md (*Shores, coasts and waterfalls*: the way a river runs, a falls in the file, the effects, the
  coast survey), the README's shores line. The protection map question for waterfalls noted in
  [editor_todo.md](editor_todo.md).
- **The corpus** (`~/wce_re/scratch/shore_corpus`: `run.sh`, `compare.sh`): every Attila kit tile with a river (107), its first
  river's shores turned on, every shore item dumped by master (2bff1b0b, before the plan) and by the branch: the same on all 107
  (831 941 log lines). The kit's lakes (58 tiles) are `water_plane`s without an outline: no shore on either side; the drawn lake's
  changes are on purpose (step 6), checked on the harness.
- **The gates** (`scripts/gates.sh --corpus --render`, outputs in `~/wce_re/scratch/shore_corpus/gates`): 39 pass, 12 fail, none
  from this branch: this machine's kit is `assembly_kit` (the gates' `assembly_kit_battle_tilemap` paths, the TDD and Osgiliath test
  tiles missing: perf_check, xml_splice_check, tile_entry_check, weather_check, terrain_check, tdb_build, tile_entry_script), `tests`'
  `pack_samples` names a TDD pack renamed since (`tdd_pack2_battles_1.1.0-rc1`), and `tile_tool_check` (the water captures, the
  placement script's height), `app_check` (its shot) fail the same with master's binary (2bff1b0b); `tile_decompile_all` (11
  projects, 133 values) is code the branch does not touch; `cinematic_tool_check` cannot decode its movie here.

Status: the plan is built. Left for the user: the waterfalls' look in game (and the step between the two segments).

## Order

0, 1, 2, 3 (the port is proved before anything new), 4, 5, then 6, 7, 8 in that order (each new look shown to the user before the
next), 9.

## Risks

- **Exact equality in step 3**: the shores' cell order, the "first that applies" rule and float order must be reproduced exactly. The
  exclusive layers exist for that; if a construct can't be expressed as a layer without changing results, it stays a river feature
  rather than the reference being moved.
- **Speed**: the grid pass is per half metre over a band; a whole coast is long. The coast region and biome areas need the band's
  cells only (not the bounding box), and parts are remade per region.
- **The coast in a map context**: the contour crosses the tile's edge; the coast shore stops at the tile, as the biomes do.
- **Lake cliffs on a basin**: raising the ground behind a cliff may make the lake spill elsewhere; the spill check must run on the
  patched ground.
- **Waterfall VFX**: campaign effects may not scale or light well in a battle; the fallback is a copy edited in the VFX tool, which needs
  the export to carry it.
- **Two game splines from one river**: the river files' writer, the link checks and Flip all assume one spline per river element; each
  must handle a split river.

## Open

- [ ] Whether any shipped model (TDD's included) uses the `decal_waterfall` material: a falls curtain model if one exists.
- [ ] Whether a falls needs the protection map at export (its step and pool kept from the mesh's triangle merging): noted in
  [editor_todo.md](editor_todo.md), "Protection maps".
