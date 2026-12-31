# Terrain tool (`wce_terrain_tool`)

Behind the `terrain` feature (on by default, not in releases); the plan, its decisions and what is open are
[plans/terrain_editor.md](../plans/terrain_editor.md). It replaces the Assembly Kit's Terry: a battle or campaign map
(`terrain/battles/<map>`, `terrain/campaigns/<map>`) opens as a `MapDocument`, read on a worker (a kit map is filled as BOB fills it)
and streamed around the camera (`wce_map_view::MapView`). Kit maps of Attila and Thrones of Britannia are edited in their raw form;
Rome 2's maps, which exist only built, are edited in that form. The **Map** panel shows the map from above; the **Terrain** panel picks
the map and has the editing, in pages. Save writes into the projects folder: a kit map into its
kit layout (`assembly_kit/raw_data/terrain/battles`, `.../campaigns`), a built map its working files. Commands start with `terrain_`
(`help` lists them).

## Opening a map

The panel's top has two lists (`tool/map_list.rs`): where from (the projects, each Assembly Kit, the game's packs with the chosen
mods', each with its number of maps), then which map. The projects come first when they have any map. Choosing another place keeps the
map chosen if that place has it.

- **A battle map of the packs** (`tile_map.index` of version 8 or 9: Attila's, TDD's) is made into a project when it is opened, as the
  Tile tool does with tiles (`tool/extract.rs`, `attila::from_packs`): its kit files go to `raw_data/terrain/battles/<map>` of the
  projects, and it is edited, saved and exported like any kit map. Exported unedited, TDD's `rom_third_age_map` is the packs' files
  byte for byte. `wce_source.xml` beside them says which pack it came from, a digest of its files, and the colours made for tile sets
  and climates no kit has. Its tiles are the packs'. A map without normal chunks (TDD's) gets none in an export either, which says so.
- **The packs' campaign maps, and Rome 2's maps**, are edited in their built form: only saving writes into the projects.
- **Questions** (`tool/open_prompt.rs`), when the projects have the map already and another place's is opened: open the project's, or
  go on. For a battle map of the packs, going on overwrites the project at once; for the others, saving would. Opening the packs'
  version of a map that only a kit has asks too, as the kit's own files say more (the areas' names).
- **Saving over the project's version** of a map removes the sources only that version had; files that are no source stay.
- **From a script:** `terrain_open` / `terrain_start <map> [project|kit|game] [fresh]`. Nothing is asked: the project's version is
  opened when there is one, unless `fresh`. Gate: `terrain_extract_check.sh`.

## The Terrain panel and the tiles' chips

The panel has what is done to the map as a whole (`tool/pages.rs`): a battle map's is one page, a campaign map has two. The left button
selects, unless a chip of the viewport's mode strip gave it to something else: the sculpt brushes ("The heights"), or the layers and
the tiles below them (`tool/tiles.rs`), whose settings are in the Inspector meanwhile. Esc, the chip again, the Inspector's X or Select
give it back; so does making or placing something else, or picking something in a list.

- **Campaign** (campaign maps, their first page): the start's armies, navies, agents, settlements and factions, below.
- **The layers' chips**, those the map has: the tile map, the climates, the cultures, the no-go map (made there when a battle map has
  none), the layout guide, the trees; the snow and the season masks have one chip each, which opens their seasons. Each keeps the
  colour it was painted with last. **Place tiles** puts tiles at a cell of their own and lists them; a built map has its *Placements*
  there. What the button takes is outlined on the ground before the click (`cell_marks`): the cells of the brush, the area or the fill
  in green (a fill's number of cells at the cursor, up to 40,000 outlined), big tiles that would break in red, a tile to place in green
  or red, those placed in blue. *Only on slopes* keeps any of the tools to ground steeper than an angle, as the map is seen, and off
  roads, rivers, coasts and tiles of several cells (*Keep roads, rivers and mountains*): the whole brush is then outlined in white, the
  cells it paints in green. `terrain_brush_cells` sets all of it from a script. For rock on plain hills there are no sets in the game:
  `campaign_rock_tiles` (a `wce_tile_io` example) makes three, light to heavy, and a pack with them for the mod the map is played with.
- **The Map panel** has two chips over the map: what it shows (heights, the tiles placed, a cell layer) and whether the viewport's
  ground has it too, with its opacity; and fit. While a layer other than the tile map is painted (the climates), it shows that layer,
  on the ground too, and goes back to what it showed afterwards (`MapPanel::follow_paint`). The cell under the cursor is described at
  the cursor. A brush or rectangle over a part of a tile that has no smaller ones of its set (a mountain) outlines the whole tile and
  says how many of its cells would stay empty: painting any of it takes all of it away.
- **Places:** the viewport's coordinates have the map's cell (columns from the west, rows from the **north**) beside the editor's units
  and the game's metres (from the map's middle, z north). A tile placed by hand (*Place tiles*) is listed by its north-west cell;
  its tooltip has the game's metres on a battle map, and a double click brings the camera there.
- **Export** (a battle map's first page): *Check the map*, *Export built files...* (also File > Export > Built files...,
  `terrain_export`) and *Launch in game...* (`tool/launching.rs`, `terrain_launch_dialog`; also *Launch in game here...* in a battle
  area's menu): the Tile tool's battle setup dialog (`wce_tool_ui::launch_dialog`) at the selected area, else the first, with the
  area's own type and its last setup, then the question about stray movie-type packs, and an export when the map changed. The launch
  pack also has the minimaps of turned settlements, turned. A script's `terrain_launch` has a fixed setup. For a battle map, *Generate
  battle catchment areas...* ("A battle map's catchment areas"), the campaign's settlements ("A battle map's settlements")
  and *Bed the tiles...* ("The ground under a battle map's tiles").

`terrain_page` shows a page from a script, `terrain_tiles <layer|place|built|off>` is a chip.

**Tiles without files.** An export names its tiles and carries none, so a tile in no pack is a hole in game. The fill never picks a
variation of the kits' databases whose files are in no pack and no kit (a tile deleted while its `TILES` entry stayed; the log says how
many). One that is only in a kit is used, and *Check the map* warns about it: export the tile to a mod pack and choose that pack.

The mouse is the Tile tool's: the left button selects and works, the right one turns the camera, the middle one moves it.

## Where battles may be fought: the no-go map

A battle map's `nogo.dds` is a layer (the *No-go map* chip), a colour a cell: **land battles** (green), **sea
battles** (blue), **no battles** (red, and any other colour). It is painted like the climates, and seen over the ground meanwhile.

- An open field or sea battle is fought at the nearest place where all the 8 x 8 cells about it allow it; an ambush at the nearest
  ambush area whose 8 x 8 cells all allow land battles ([../re/terry.md](../re/terry.md), "The no-go map"). Battle areas of the other
  types don't look at it.
- *Check the map* counts the ambush areas the game never uses for it (10,762 of `main_attila_map`'s 23,578; 5,304 of TDD's 21,315),
  and warns of a campaign's battle map without a no-go map.
- *Generate* leaves those ambushes out, by the no-go map as it is painted then (`Plan::on`), and removes the ones it made before. The
  ones with only some of their cells blocked come first in their list, with how many, as painting those green (and generating again)
  brings them back. Protected areas stay, and a map made from the packs has them all protected. *Rules...* > *Whole map* > *Leave out
  unused ambushes* turns it off, for the areas the kit's Terry makes (`wce_keep_unused_ambushes` of the rules' `<global>`).
- **A map without one** has *New no-go map* under the layers' list: made from its tiles' sets (`wce_terrain::nogo::of_set`), as one undo
  step. On `main_attila_map` it agrees with 95 % of the land battles' cells and nearly all the sea's, and allows land battles on many
  cells CA kept free of them, most of them off the campaign's map: to be painted over.
- A map made from the packs has it from the built map's masks, exactly.
- **From a script:** `terrain_cells nogo ...`, `terrain_nogo_new`. Example: `nogo_check` (`wce_terrain_io`).

## The ground under a battle map's tiles

*Bed the tiles...* (the Export page; `beds.rs`, the rules in `wce_terrain_io::attila::bedding`) looks for ground that doesn't suit the
tile on it, for the whole map, *Selected only...* (the tiles under the selected battle areas) or *Near the camera...*, and lists it by
kind, the worst first, before anything changes. A row takes the camera there; *Apply* puts right the kinds with a tick, as one undo
step. The list is made again when the heights or the tiles change.

- **Settlements** are made level to the tile's edge at the middle height of their ground, and the land goes back to what it was in two
  cells. **Bridges** are level under the tile, **fords** about their middle, **lakes** under their tile's own water.
- **Ports** go to 0.14 m; **beaches** and **river mouths** to 1.88 m beside the sea. A lake painted with the sea's tiles, over 20 m
  up, is left alone.
- **Swamps** are made level, the cells that touch as one, but for one that varies by more than 10 m: listed in grey, to be sculpted.
- **Climbing rivers** (by more than 5 m on the way down) are only told of.

*Check the map* counts the same by kind, with the worst's place; the game's own `main_attila_map` has some of each. From a script:
`terrain_beds [all|selected|near]` lists, then `terrain_beds apply [<kind>...]`. What the game's maps keep to is in
[../re/terry.md](../re/terry.md), "The heights under the tiles".

## A battle map's catchment areas

*Generate battle catchment areas...* (the Export page, or a right click in the Scene panel) works out Terry's areas from the tiles, for
the whole map, *Selected only...* or *Near the camera...*, and lists what it would do before anything is written: new, changed,
removed, left out (with their errors), protected, unchanged. A row takes the camera to its area; *Apply* is one undo step. Only what
differs is written: the rest keeps its bytes and ids. The list follows edits made while it is open. A map too small for the generator's
border (32 cells along each edge, so every `settlement_*` map) says so.

**The rules** (which tiles make which type of area, and what each is kept away from) are Terry's `bca_generation_spec.xml`: the
projects' own (`<projects>/assembly_kit/editor_working_data/Terry/`), else the Assembly Kit's, else the editor's own
(`wce_terrain::bca::rules`), worked out from the map's tile database. The Export page says whose they are, and warns when the map has
settlement sets they make no areas of (a mod's, with the kit's rules), as *Check the map* does. *Rules...* (`area_rules.rs`) opens
their window:

- A type's lists, each entry with how many of the map's tiles it is of; the search finds what to add, too. Its region's margin and its
  deployment zones. *Whole map* has the free border and what else is for all of them.
- **Add them** gives the map's unnamed settlement sets their entries: the settlement and port types, and the others kept away.
- *Use the kit's* and *Use the editor's own* start again from those.
- **Save** writes the projects' file, used for every battle map edited there; the kit's is never written. What wasn't edited keeps its
  text. To go back to the kit's rules for good, delete the projects' file.

The editor's own rules make the settlement, port, coast and river areas the game's map has; more ambushes, as they take every 4 by 4
and 8 by 8 tile with ambush zones (not swamps), also those of the steppe and the desert plains, which the kit's leave out. They make
no `land_normal`.

**Protected areas** are left as they are, with their region and zones, and no area of the same type is made on the tile one stands on.
Areas made by hand and copies start protected; *protected* in the Inspector or *Protect from Generate* in the Scene panel's menu does
it for the others (*Give to Generate* takes it off). They have a shield in the Scene panel (its filter knows "protected") and a white
line inside their outline. If generating would undo areas edited by hand since the map was opened, the list says so and offers *Protect
them*. In the `.terry` a protected area is one without an active `ECProcedural`, which Terry respects too.

**By hand.** The Create panel has an area of each type the rules name. Over a tile that makes the type (a
settlement, a bridge, a coast) it goes to the tile's centre, where the generator would put it; elsewhere to the nearest corner of
cells, as the outline under the mouse shows. It is made with the deployment zones the generator gives the type there
(`wce_terrain::bca::one`); if the ground gives none, it has none and the status line says why. A second one of a type at a place is
refused. The Inspector has an area's type, cell, region, tile and zones, and a zone's side, category and configuration; *Make its
zones* (there or in the menu) makes them again.

**Moving.** An area goes by whole cells and takes its zones with it; a zone alone goes freely. The first side's zones are green, the
second's magenta. *Edit its points* on a region: drag a point where it goes, Shift + click a side to add one, Ctrl + click a point to
remove it. The Scene panel lists the areas by type.

From a script: `terrain_terry generate` (the whole map at once), `terrain_terry plan [selected|near]` (the list alone), `terrain_terry
protect|unprotect <id>...`, `bca <x> <z> [type]`, `zones <id>...` (made again), `edit <id>` (its points). `terrain_rules` edits the
rules.

## A battle map's settlements

The Export page of a campaign's battle map lists the campaign's settlements as the project has saved them (`battle_towns.rs`), first
those it made, moved or deleted and those without a tile; they are outlined and named on the ground and in the Map panel. A click on
one takes the camera there and shows its tile (`town_place.rs`, the rules in `wce_terrain_io::attila::town_tiles`):

- **Put its battle tile here**, for one without a tile. The tile suggested is what the map's other settlements would have there: the
  set of the owner's people, the ports' in a region with a port, the size by whether it is its province's capital, one with a river
  through it if the place is on a river. Any other can be chosen.
- **Move its battle tile to the town** (or *to the port*), for one moved more than 4 cells off. The old place is painted as what is
  around it, with its river or its coast.
- **Change its battle tile**, in the same place; one with a river for one without looks for another place.
- **Take its battle tile away**, for a deleted one.

A tile goes within 8 cells of the settlement: a dry one where no river touches it and it cuts no coast, one with a river where the
river runs straight through its middle, a port's on a straight coast facing the sea. It covers no other settlement's and none of the
map's large pieces, and stays 32 cells from the edges. If there is no such place, the panel says why, and where the nearest is. The
ground under it is made level (a port's at the ports' height, a river town's at the river's bed) and goes back to what it was in two
cells; under a tile taken away it stays level (where a port was, *Bed the tiles...* brings the shore up to the beaches' height). The
rest of a cut swamp or forest tile is painted as the ground beside it.

Each is one undo step, and the battle areas about it are generated after, as another; if any there was edited by hand, the list of
what would change is left to be looked at instead. From a script: `terrain_battle_towns`, `terrain_battle_town_put <region> [<tile>
[size]]`, and `terrain_refill_wait` waits for the areas too.

### Their tiles by owner and level

*Battle tiles by owner and level...*, in the same section, shows, and changes, what the game makes of the painted tiles
(`town_upgrades.rs`; the rules in [../re/tile_upgrades.md](../re/tile_upgrades.md)), from the projects' own `tile_upgrades.xml`, else
the packs', else a kit's.

- **Settlements**: a row each, a column for each level of the main building, for the people chosen on the left (*All peoples*: those
  with no settlement at the start too). A tile that needs a look is in the warning colour, one the same as the level before is dim. A
  click shows its picture and the line that says so; *Go there* takes the camera to the settlement. *Change it to* gives the case
  another tile of the painted one's size, for the people alone or all of its culture: its line is changed, or one is added (and the
  group, when there is none). A line is about every settlement painted with that tile at that level: how many is told before, and what
  changed after. *Take its line away* leaves it to the next group. Edited cells have a pencil.
- **Tiles**: the tiles they are all fought on, with who is fought on each.
- **Problems**: targets and sources that are no tile, sources spelled another way than the database, targets of another size, groups
  the game never looks in or asks for; then the settlements a missing target or no line is about, whose layout changes or whose size
  shrinks as the building grows, or with several targets. Those with one way out have a button (a source's spelling, lines and groups
  that do nothing); a missing or ill-sized target has a picker.
- **Missing**: the painted tiles no line is about for a people, or for a level above the first (the town then never grows), and those a
  people with groups of its own takes from its culture's: what a new tile or a new people needs (`attila::upgrades_fill`). A layout is
  offered only where the file's other lines agree: those for its other levels, every other culture keeping it, the other named towns of
  its set, or its series going letter to letter (`_a`, `_b`...). The rest is left to be chosen, one by one or *as for* another people;
  a town with a name can keep its own tile whoever has it. *Add lines* writes those with a layout, each painted size and level with the
  size the rest of the file gives it, where the peoples' other lines are.
- **Lines**: the whole file (`upgrade_lines.rs`; `attila::upgrades_lines`), its groups by what the game asks them for: settlements,
  encampments, farms, roads, sea battles, custom battles, and those never used. A line is a tile or a whole tile set, and what it
  becomes; it is added, changed, moved, taken out, or given another target. What the game would pass over is refused (no such tile,
  another size, the same line twice, an eighth target); a group nothing asks for is only warned of. *Group...* offers the names the
  game asks for that the file lacks. A custom battle's group has a colour, and how much of the map's culture map has it; its `id`
  follows its place. The *Cultures* chip lists those colours by name. *Culture...* makes a culture's (or a people's) groups
  from another's: a tile set takes another's place, letter to letter, any layout can be chosen again, and every line is seen before it
  is added; those without a tile are left out, and those the culture has already stay. A problem's *Show* goes to its line here.

*Try it...* opens *Launch in game*'s setup at the settlement's own battle area; the battle names the groups the campaign asks for in
that case (`tile_upgrade`, before the escalation), so the game itself picks the tile, and the minimap's picture is that tile's. The
file has to be saved first; the window comes back when the setup is launched or closed. The cases share one setup. *Seen* ticks a tile
off, on every map (`<projects>/launch/<game>/seen_tiles.txt`), and *Not seen yet* lists the rest: a tile is looked at once, not once a
case. A tick stays when the tile is changed later.

It is a draft with its own *Undo*. *Save* writes the projects' own copy (`raw_data/terrain/tiles/battle/tile_upgrades.xml`), the other
lines byte for byte (`attila::upgrades_file`); it is every battle map's, goes into the pack and the loose files of each one's export,
and is what the map's checks go by. *Use the packs' file* puts theirs in its place, as an edit: while the project has its own, a newer
one of the mod's is not seen. From a script: `terrain_upgrades`.

## How the map is shown: the viewport's chips

What only changes the view is in chips over it (`tool/view_chips.rs`), made with the Tile tool's (`wce_tool_ui::pills`). Nothing here
edits the map.

- **Top left, a campaign map's look:** the season; the climate stage (its snow masks and lighting, `terrain_season <season> <stage>`; a
  stage without files in the season is greyed); the weather (the map's lighting areas blended at the camera, with what is lighting it
  now, or one of its lighting files, which the pencil then opens in the Weather tool); and the borders, seen by a faction, with its fog
  of war.
- **Top left, a battle map's:** the weather, one of the packs' battle weathers (with a filter), else a dry day of the climate at the
  map's centre. Launch in game takes it too, unless its setup names another. *Fog* there is on as in the game; off, a view from high
  up isn't lost in it (`view_fog`, the Camera chip's amount). `terrain_weather` sets either kind's.
- **Top right, left of the camera's:** the ground (roads and farmland at the start, the layout guide), the marks of the things placed,
  how far things are drawn, and what the map has. The placement chips are left of them while something is placed.

## The heights

The sculpt brushes are the Tile tool's, from the same code (`wce_tool_ui`; [tile/editing_and_controls.md](tile/editing_and_controls.md)
says how they work): the Sculpt chip and its flyout, the brush in the Inspector, the falloff curve, image brushes, each brush's
settings kept, Shift for Smooth, Ctrl + Shift + click for a straight stroke and Alt / Ctrl + Alt to turn and size it. They work on the
map's LF (`tool/paint.rs`; `lf_edit.rs` does the arithmetic, tested against the tiles' `HeightField`). The Inspector adds what a map
needs: *Land* or *Sea bed*, *Stretch*, *Rotation* and *Spacing*. The strokes along a selected line are the Tile tool's only. The
settings are kept apart from the tiles', as a map's brush is far larger; a battle map and a campaign map share them, and a battle map
shows the radius in its own metres (its heights have a sample every 64 m, `BATTLE_ACROSS`).

The **Map** menu has what is done to the heights without a brush: *Heights as a picture...* (a part of the land as a 16-bit PNG, out
and in) and *Apply the tiles' height patches* (`lf_mask.tif`). Commands: `terrain_brush` picks a brush, `terrain_paint` paints with it.

## The Scene and Create panels

They are the Tile tool's, drawn by the same code (`wce_editor::scene_tree` the rows, `wce_editor::create_list` the list, its rail,
search, favourites and grid; [tile/scene_panel.md](tile/scene_panel.md) and [tile/placement.md](tile/placement.md) say how they work).
They hold what has a place of its own on the map: a battle map's `.terry` project, and a campaign map's landmarks (gates, beacons,
statues, wonders), effects, lighting volumes and the trees placed one by one. The woods painted on the Trees layer are not among them:
as the ground, they are neither listed nor picked, and a click goes through them. A kit map's are its `.terry`'s; a pack map's props
are read out of `prop_marker.markers` (`built::markers`). Armies, settlements and factions are on the Campaign page.

- **Scene** (`scene_panel.rs`; what it lists is `outline.rs`): by kind, then by the folders of the model's path; tree props are
  *Vegetation*. Click, Ctrl and Shift select, a double click frames, F2 renames, the funnel filters by type. The eye and the arrow hide
  and lock **for this session only**: a map's files have no such flags, and what is hidden is still exported. A row is made only when
  it is seen, and an edit updates the rows it touched, not the list (`Outline::follow`). A name filter opens what holds a match, and
  any row still closes and opens; a match itself opens to all it holds. What an entity holds is listed whatever types are shown
  (greyed).
- **Create** (`create_panel.rs`): Vegetation, Models, Effects and Lighting on a campaign map, Gameplay on a battle map. Entries that
  the map already has are green. The thing being placed is drawn under the mouse as it will stand; clicks place it, Esc stops, and the
  Inspector has its settings meanwhile. As in the Tile tool, R / Shift+R turn it, Alt holds it where it is and turns it with the mouse,
  Ctrl + Alt sizes it (Shift: by steps), and a click then places it there. The chips at the viewport's top right choose what it stands
  on (the ground, or whatever is under the mouse) and, for a model, whether it is tilted to that. A model that is on the map starts at
  its size there. Space over the map opens the search at the mouse. *Place more like it* is in a thing's right-click menu.
- **A tree placed here is a prop** of the `.terry` like any other, as the 15 CA placed on `main_attila_map`: the forest, `trees.png`
  and the hex it stands on know nothing of it, painting there leaves it, and farmland doesn't clear it. The game's shader for tree
  models takes a place and a turn, so they have no size or tilt here (0.4 is written, the size they are drawn at). Woods are painted,
  cleared and thinned out on the Trees layer ("The trees' image").

On the map, while no chip has the left button: a click selects the thing under it, a drag that starts on one moves it, a drag that
starts on nothing (or one after B) draws a box; Shift adds, Ctrl takes away. What is selected is moved, duplicated (Ctrl+D) and deleted
together (`picked.rs`), a gesture being one undo step. "To the ground" puts it on the ground as drawn.

An effect moved takes what it has in the air along (`Particles::carry`), the bursts it started too: a cloud lives for 40 s, and the
next bursts come up to a minute later. One deleted stops, and what it has in the air lives out its time.

Moved things keep their height over the ground, and trees follow the land when its heights are edited. The trees are the game's until
the first edit, then the project's: `working_data/campaign_maps/<map>/display/trees/trees.campaign_tree_list`. Export writes the props'
and the trees' files when they are edited (the trees' also when the land is).

### The trees' image

BOB plants a campaign map's trees from an image, `trees.png`, a colour a kind (the rule: *Forests* in
[../re/terry.md](../re/terry.md)). Every campaign map has it here, as the layer **Trees**: in the Map panel, and as a chip. It always
says which trees stand where. *Painted trees* in the Ground chip, over the view, hides them.

- **Painted** (the *Trees* chip; Brush, Area, Fill, Pick and Thin, by whole hexes): a hex painted with a kind gets one tree of it, in
  place of whatever trees stand there; painted with *no trees*, it is cleared. Kinds aren't painted in the sea. Trees painted far from
  the view stand on the land without its tiles' relief when those aren't loaded; the status line says how many, and until the map is
  closed the Inspector has *To the ground* for them, to press once the view is there.
- **Thinned out** (*Thin*, on this layer only): the brush clears a share of the hexes with trees it goes over (*Take away*, 30 % unless
  changed; at least one a stroke, each hex judged once a stroke), of every kind.
- **The image says what stands**: only what is done on this layer, or to its kinds, changes the forest. A hex of a forest read with
  trees of several kinds keeps its colour if one of them is of it, else has the most common one's; BOB would plant one tree there, the
  map's own list keeps them all. Trees that are props change nothing.
- The cells and the trees are one undo step.
- **The kinds** are the map's own `tree_database.xml`. The one painted with is edited in the Inspector, under the brush, one undo step
  an edit: its *Colour* (its hexes take the new one; no two kinds share one), the folder its *Models* come from (its trees get models
  of the new one, at random), the *Snow* folder (only in the file: the map's trees don't show it) and *Farmland clears them* (its trees
  follow). *New kind* is under the list of kinds, *Duplicate* and *Delete* in the Inspector; deleting a kind that is on the map asks
  whether its trees are removed or turned into another kind. A kind with other models in other seasons keeps them as the file has them.

It is read from `raw_data/EmpireDesignData/campaign_maps/<map>/trees.png` of the projects, then of the Assembly Kits. Without one it is
made from the map's trees, which gives the image back exactly for a map BOB planted (TDD's too). Its colours are those of the
`tree_database.xml` there, else those of Attila's own maps; a kind that has none (TDD's mallorns) gets a new one. *Save* always writes
both files into the projects; in a database that is there only what was edited changes, and new kinds go at its end. An image of
another size than the map's `tile_map.png` is left alone: the map then has no such layer, and the log says why. A map without a tree
list starts with no trees. From a script: `terrain_cells trees brush|rect|fill|thin ...`. Code: `wce_terrain::trees_image` (the rule,
both ways, and the database), `wce_terrain_editor::trees_image` (reading, planting, editing the kinds, saving), `cell_paint.rs`,
`tree_kinds.rs`.

A settlement's own buildings are not props: they come with its tiles and its start. Commands:
`terrain_scene`, `terrain_make`, `terrain_terry`, `terrain_trees` and `terrain_tree_kinds`.

## Armies, navies and agents

The Campaign page. The start is read as tables when the map opens: the project's, else the kit's, else those read out of the game's
startpos. The game's become the project's with the first edit; until then nothing of them is saved or exported. Every edit is one undo
step on the `start_pos_*` tables; the figures are drawn from the tables, so they show it at once. Export makes the campaign's
`startpos.esf` from the tables.

- **On the map:** click a figure to select it; drag it, or its gizmo (the Move button), to move it. The hex under it is green where it
  may start and red where not: armies and agents on land or in a settlement of their faction's, navies at sea, one to a hex. The other
  generals of its faction on its hex go with an army. Nobody starts on an impassable area of the map's (mountains, lakes).
- **Right click:** on a figure, duplicate, disband or delete it (Ctrl+D, Delete); on the ground, a new army, navy or agent of the
  faction whose land it is.
- **New army, navy or agent** (`new_window.rs`, the button over the list): a window asks for the faction, army, navy or agent (the kinds
  the faction has), and for a force who leads it: a new general, with one of the faction's names, or one of its generals who leads
  nothing. "Place on the map" closes it, and the next click on the map puts it there; until then the button (or Esc) stops it. A new
  navy has one ship besides its flagship, as the game takes none without.
- **Inspector** (a selected one): faction, name, family name, looks (the character art set; empty: the game draws one), where it
  starts, the general's own unit, and the units: add, replace, copy, remove, the percentage of its men it starts with. Up to 20 units
  with the general's. Units the faction can't recruit are listed on request and allowed ("Check the map" tells of them). The game
  orders the units.
- **Age, family and traits** (`kin.rs`), of agents too but for the family. A general's father, mother, wife or husband and children
  are others of the faction, or new ones made there (son, daughter, spouse), who start off the map. One father, one mother and one
  spouse, all of one faction. A child joins as the parents' own, adopted or a bastard. Nobody is a parent of someone older. A faction's
  first ruler with an adopted child under 16 crashes Attila (not Thrones): "Check the map" gives an error. A trait is given at one of
  its levels and takes the place of its other levels and of those it excludes; only those the kind of character can have are listed.
- **Disband** takes the force away and the general off the map; **Delete** the character with it. A faction's leader can't be deleted
  or given to another faction.
- **Command:** `terrain_army` (its usage lists the forms), for scripts.
- **Thrones of Britannia** has no navies and no starting technologies: neither is offered there
  ([plans/terrain_thrones.md](../plans/terrain_thrones.md)).

## Settlements

The Campaign page too (its second list), over the same tables. Settlements can be made, edited, moved and deleted, and their regions'
borders painted.

- **On the map:** click a settlement, or one of its slots, to select it; the hexes of what the gizmo moves are marked. A figure there
  is picked first. Right click has "Make it the capital", "Delete the settlement" and "New settlement here".
- **New settlement** (`founding.rs`, the button over the list): a window asks for a name, a faction (or whose the land is) and whether
  it has a port, then "Place on the map", as for an army. Under the cursor the town's hexes and the edge of the land it would take are
  marked in green, or its hex in red with the reason in the panel. It takes the land within 12 hexes that is nearer to it than to any
  other town, whoever has it, never a town's own hexes. Its port goes to the nearest shore of that land, its slots (4 with the main one
  and the port, as the game's villages) to the nearest room, and it gets a road and a sea route. It starts like the nearest village of
  its faction (else of its people): its numbers, religions, slots' templates and unit resources, with the first town and port its
  faction builds. Its province is the one it stands in, or, when that has 4 regions, a new one with the same mercenaries and seasons.
  On a map whose towns are stacked (TDD's) all its slots stand in the town itself.
- **Delete** (the end of the Inspector's page, or the Delete key): the region goes too, its land to a neighbour, "Land goes to": of its
  province, the one that shares the longest border, unless another is picked. Those who start in it start beside where it was, its
  faction's capital passes on, and victory conditions no longer ask for it. "Check the map" lists the scripts, events and objectives of
  the game that still name it: those are the modder's to mend.
- **Moving:** "Move" in the Inspector says what the gizmo takes: the town, its port or one of its slots (the one that was clicked). It
  goes from hex to hex, the hexes it would take in green, or its hex in red and the reason in the Inspector. A building needs its hex
  and the six around it in its region, inland, walkable, with no river and no other slot; a port stands on the shore, two of the six at
  sea, next to each other. A town takes its slots along, not its port; a slot without room beside it goes to the nearest place that has
  it. Sprawl joins them, and the hexes of a port or slot that would touch none of the town's reach to it. A town may not leave a way one
  hex wide beside it nor cut its region in two, or the game leaves its cards blank
  ([re/settlement_zones.md](../re/settlement_zones.md)): its sprawl is widened by up to 24 hexes where that helps, and the place is
  refused otherwise; "Check the map" reports towns that do. A town without a road (a port without a sea route) gets one to the nearest
  there is. That road is the armies' map's: "Check the map" says where to paint it. Those of the start who stand where a building goes
  start beside it. TDD's slots all stand in the town itself: only the town and the port move. A landmark placed as a prop (TDD's Edoras)
  is a thing of the scene, and is moved as one.
- **Borders** (`borders.rs`): "Paint its borders" in the Inspector turns the left button into a brush, its radius in hexes. The
  region's outline is shown on the ground, and that of what a stroke would give in green; the hexes are the region's when the button is
  let go, one step of the history. "Give to" is the settlement's region or a sea (seas have nothing to select on the map). Land goes to
  land regions and sea to seas; a town keeps the hexes it stands on, and no region loses its last. Esc or another page leaves the
  brush.
- **Owner:** a faction or nobody. Those of the old owner's who start in it start on the nearest free hexes instead. If it was a
  capital, another settlement of the old owner's becomes it. (Thrones of Britannia has no ruins: a settlement can't be nobody's.)
  Nobody's settlement is in ruins: its main building and port become the campaign's ruins and the rest go, as in every abandoned
  settlement of the game's and TDD's starts. Given to a faction, ruins become the first town (and port) of that faction's people.
- **Public order, growth, fertility, wealth, slaves.** The game adds the first three up over a province, for each owner. Population
  isn't offered: the tables have it, the same everywhere, and the game shows none of it.
- **Buildings:** the main one, the port if the map has it, and as many slots as the map has. A slot takes a building when its
  template allows the building's superchain and its owner has the chain (`attila::estates`; every starting building of `main_attila`
  follows it). Those its owner can't have, after a change of owner, are in the warning colour; "Make them its owner's" puts the
  owner's own of the same kind and level in their place, or nothing where it has none.
- **Slots for, Port for:** the slots' template, which is what makes a gold or iron region. Buildings it no longer takes go.
- **Estates** (Thrones of Britannia): those its buildings give, and who holds each: a man of its owner's faction, its leader unless
  another is picked. One that a change of buildings takes away goes, and a settlement given away gives its estates to its new leader.
- **Religion:** shares in percent; the game scales them to 100.
- **Names:** the settlement's, its region's and its province's; a region called as its settlement is renamed with it. Empty gives the
  game's own back. A name is one for every language. Only names change: the keys everything refers to stay.
- **Province:** another one of the campaign's, or a new one (`+`), called as the settlement until it is renamed. A province takes 1 to
  4 regions (5 in Thrones of Britannia). A new one gets the mercenaries and seasons of the one the region was in, and goes when its
  last region leaves. Its main town is the settlement whose main building is a provincial capital's; "Check the map" tells of a changed
  province with none or several, and of one left empty that a victory condition asks for.
- **Where names and provinces are kept:** beside the start's tables, only what differs from the game: `region_to_province_junctions`,
  `provinces`, `province_to_mercenary_set_junctions`, `season_province_effect_bundles` and `wce_texts` (`campaign_provinces`), and
  those of the regions made and gone: `regions`, `campaign_map_regions`, `campaign_map_settlements`, `region_religions` and
  `wce_gone_regions` (`campaign_founding`).
- **Exported,** they are db files and `text/db/!!wce_<campaign>.loc` (`attila::lands`). A moved region is a row of the game's (or the
  mod's) own junctions' file, written whole at its path: the pack must load before the mod whose file it is.
- **Where the map is kept:** `raw_data/EmpireDesignData/campaign_maps/<map>/map.hex` in the project (CAIME opens it), written once it
  is another than the game's. The hexes are read after the start, in the background. An export with a changed map adds the files made
  from it ([campaign_map_source.md](../formats/campaign_map_source.md)) and its startpos.
- **The view** follows a second after the last edit: the startpos (and the map's files, when it changed) is made again in the
  background, and its buildings and borders are drawn from it. The roads at the start change when the map is opened again.
- **Check the map** tells of buildings an owner can't have or the map has no slot for, owned ruins, abandoned towns, regions without a
  religion, and factions left with no settlement and no army.
- **Command:** `terrain_settlement` (its usage lists the forms), for scripts.

## Factions

The Campaign page's third list, over the same tables: those the campaign starts with. One picked shows in the Inspector.

- **Treasury and religion** at the start.
- **Relations:** with each other faction it has one with: at war, neutral, military or defensive allies, vassal or master, client or
  protector; and trade, a non-aggression pact and military access. One relation a pair: it shows, and is edited, from both sides. A
  pair without one is neutral, and strangers unless their lands touch. The game makes the rest when it is exported: a vassal joins its
  master's wars and has no pacts or access of its own, and trade needs a route between the capitals ("Check the map" tells of the
  former).
- **Technologies** it starts with, of its own tree (`attila::lore`): adding one adds those it needs, and removing one removes those
  that need it. The game leaves out those of other trees.
- **Characters:** all of the faction's, the dead and those off the map too. A click opens one in the Inspector.
- Starting prestige isn't offered: the generator doesn't write it.
- **Commands:** `terrain_start_faction` and, for ages, families and traits, `terrain_kin` (their usage lists the forms), for scripts.

## Characters of Thrones of Britannia

What only that game's characters start with, on a living character's page (`lords.rs`, over `wce_terrain::campaign_lords`):

- **Experience,** and in its tooltip the rank it gives and the next one's.
- **Skills:** a background and followers, of those the characters of its faction (and sex) can have. Another background takes the
  place of the one it has. A follower has levels.
- **Governs:** the province it governs, one its faction has a settlement in; it takes the place of the faction's governor there.
  Governors are men who lead no force and aren't their faction's leader.
- **Estates** it holds; the X gives one back to its leader, and a click opens the settlement's page. The leader holds all those of the
  faction that nobody else does.
- **Check the map** tells of skills the game or the faction doesn't have, governors of provinces where their faction has nothing or who
  lead a force, and estates that no building gives or that are held by another faction's.
- **Command:** `terrain_lords` (its usage lists the forms), for scripts.

