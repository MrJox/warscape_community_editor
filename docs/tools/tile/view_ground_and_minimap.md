# Tile tool: What the viewport shows, ground and minimap

What it shows: the terrain from the height map (patches of the shared terrain pass), BUILDING_INSTANCEs as their real models
(`rigidmodels/buildings/<key>/` pieces; a key without a drawable model is a wire box and is listed in the log), every other instance as
a small marker batched per type with distance culling (vegetation 450 m, decals 300 m, others 3000 m, adjustable in the Tile menu),
polygons (each type in its colour, `polygon_colour`: closed ones filled, as the Areas chip says, their edges as soft ribbons (full
colour along the middle, fading to nothing at their sides) with a line along them, each point of a polygon a disc in the line's colour,
a little wider than the ribbon, and nothing drawn twice (the ribbons run from disc to disc, a curve's ribbon is one mitred strip:
overlapping, the blending made joins and corners darker; `areas::edge_strip`, also the line being drawn, narrower); painted on
whatever surface is seen there, the ground, walls, roofs, props and trees alike (see *Painted areas*); their handles stand on the
ground), the tile's rectangle, and highlights for the selection (box, axes, polygon point handles) and the brush ring. Where the height
map sits is in `docs/formats/tile_ted.md`.

## Painted areas

The polygons, their edges, the line being drawn and the sight views are flat shapes (x, z: `Overlay::surface`, made by
`tile_document/areas.rs`), which the renderer paints on the picture (`wce_render`'s `renderer/painted.rs`): one full-screen draw that
takes each pixel's world point from the depth and blends the shapes over it. So nothing hovers, an edge climbs a wall and crosses its
top, and neither a stroke on the ground nor a moved building makes a shape again. A fill tints: its colour is brought to the brightness
the picture has at each pixel, so shadows and the models' detail stay; edges, lines and points keep their own colour. A line is at
least a pixel wide however far it is. A selected area's outline goes round what is painted. Water is not in the depth: an area over a
river goes by its bed's place, not its surface's. The points keep their stored heights (display only).

## Viewport settings per tile

(`view_memory.rs`): what the ground views, Areas and building technology chips show is kept for each tile (`[tools.tile] views`, by the
tile's folder, per game, as its weather is) and comes back when the tile is opened again: the ground's view and blend, the rivers, the
sea and its state, the trees and grass, the no-go areas, line of sight, the contour lines and their step, the polygons (shown, their
outlines and fills) and the technology overlays. A change is kept once the mouse is up (a slider's drag once); a tile never seen opens
as the last one was left. Scripted (fixed-step) runs neither read nor write them.

## Units

(`units.rs`, 2026-11-29): the tile's scene is TEd's tile frame, half the game's metres on a battle tile (`Tile::unit`, the tile
database's `unit_scale` 2; docs/re/renderer.md), and the Tile tool shows and takes lengths in the game's metres, which TEd and the game
show: the brushes' radius, strength, heights, steps and feature size, the paint filters' heights, the snapping grid and tolerance, the
cursor's place and height, the Inspector's world position (its local position is the file's, TEd's numbers, as before), the gizmo's
numbers while dragging (ImGuizmo is given the scene scaled by `RenderScene::game_units`, drawn the same, its result scaled back; its
own Steps are in those units too), a point's place, the off-terrain report, the draw distances, the building range, a node Boundary's
range, the vegetation, area and biome brushes' radius (and the vegetation brush's spacing and clearance), the contour lines' step and
labels, the tape measures and angle finders, the reference image's place and size, the height import's black and white, the flip's
plane, the Changes' regions, the tile's and the browser's sizes (a cell 256 m), the grab's steps (0.25 m and 1 m). They are kept in the
scene's units (the settings, the saved brushes and the files do not change): times the unit shown, divided by it typed. The commands
take the scene's units as before (a script's numbers are unchanged); the coordinates readout's first columns are the scene's, its
*game* columns the game's (the battle's frame). Also in the game's metres: the texture rules' conditions in metres, their edges' size
and a hollow's reach (the height condition's choices are the tile's heights in the game's metres: before, they were set against the
scene's heights, twice as high), the biomes' tree spacing and edge band, the river profile and fords, the river checks', links' and
joins' messages, a kit wall's cut and fill, the Inspector's terrain lines. A stored attribute's row shows the value as stored, as TEd
shows it (a river's or a road's width, a lake's water, a bed's depth). Not converted: the biomes' densities (per 100 scene square
units), the wall joins' message (the engine's tolerances), the map context's LF figures.

## Contour lines

(`wce_tile::contours`, `tile_document/contour_lines.rs`; the ground views chip's *Contour lines* under *Heights*, with its step, 5 m by
default; the minimap's *Contours* overlay; `tile_contours on|off [interval m]`, `minimap contours on|off`): lines along the ground at
every height a step apart, as on a map, every fifth stronger and labelled with its height over the viewport (where it runs, every 120
m, within 1.2 km of the camera); traced by marching squares over the height map (a sample about every 2 m; a saddle cell resolved by
its centre) once the heights settle (again after a stroke, not during it; 0.01 s on western_city_a), drawn a little over the ground,
behind what stands in front of them. The minimap draws the same lines (worked out while either shows them).

## Ground

(Phase 3): the terrain is drawn by the game's own terrain shaders (`docs/re/terrain.md`, "The tool's terrain pass"): the tile's blend /
index maps (from `blend_map.tif`), a normal map from the live heights and the textures of a climate. The **ground views**
(`ground_views.rs`) are a chip at the viewport's top right (the layers icon, lit while the view is not the colour or the automatic
no-go areas show; left of it the placement chips while placing), mirroring the weather chips at its top left. Its popup: the *view*
(colour, blend groups, ground types, protection, water depth: TEd's debug views of the tile's maps, drawn as flat images; picking one
turns the blend on), the water depth view's tools (*shallow from*, *deep from*, *Paint water ground types*), and the *automatic no-go
areas*, *water (rivers)*, *sea at 0 m*, *sea state*, *procedural trees* and *grass*. The Ground brush still shows the ground types view
while it paints and gives the view back after. The **automatic no-go areas** are the ones the export adds by itself (BOB's
`terrain_outlines.xml`: the ground steeper than 30 degrees in the final heights, less the go regions, traced, simplified and filtered
as BOB does, `terrain_outlines::no_go_outlines`), worked out with the water depth from the tile as it is in memory (stage B's
`water_fields`, `water_view.rs`) once it has settled after an edit, and outlined in red on the ground. The chip's popup (laid out as
the other chips': View, Water depth, Water, Vegetation, Checks) also has the *Blended ground* check box and says what is shown or why
the plain tiled texture is used (no blend map, no database entry, no textures), and which game shaders did not load; the chip is lit
while the blend is off too. *Disable leaf culling*, under Vegetation, is there only when a loaded mod's leaf shaders leave out the
leaves near the camera (The Dawnless Days' do, docs/re/vegetation.md): on, the editor draws them (`RenderSettings::near_leaves`; off by
default, kept in the settings, `tile_near_leaves [on|off]`). (The Tile panel's *Ground* section that held these is gone.) The *sea at 0 m* is over every tile, as in
TEd, but over a Three Kingdoms tile only when it has the sea (`Tile::has_sea`, "Minimap" below): the others' low ground is dry, or has
water of its own. Changing climate or season rebuilds the texture arrays. Commands: `tile_terrain blended|flat [climate] [season]`,
`tile_ground_view colour|groups|ground|protection|water`, `tile_auto_nogo [on|off]`; test `assert_ground blended|flat [textures n]
[climate]`.

## Minimap

(`minimap_panel.rs`, `tile_document/minimap.rs`): a panel with the open tile from above, north (+z) up and +x right, over the height
map's area (its border too; the tile's edge is the white frame), with a north arrow (the compass's north). A **base** picture under
**layers** turned on and off. The base is picked from a chip at the map's top left (the north arrow is at its top right); the chip's
tooltip says what the base shows (the climate and season, the heights' range) or why it does not yet (being baked, no height map), with
nothing written over the map, independent of the viewport's view: the ground views (the *colour*, the game-look colour of the look's
climate and season, the CPU stand-in of the blend, `bake_terrain_colour`, with the sea over the ground under 0 m while *sea at 0 m* is
on and the tile has a sea (`Tile::has_sea`: the Tile panel's **Has sea**, `tile_has_sea [on|off]`, the editor's own `wce_has_sea` on
`tile.wce`'s root, one undo entry, dropped from TEd's files; unticked, a coastal set's tile, `tile_sets::coastal_set`. The same answer
for the radar, the coast, the water level, the roads and the texture rules' Water condition, and a custom battle map of the tile has its
sea; whether the game draws a sea depends on the map the tile is in, not its set: a custom battle map with its sea at 0 m has one round
an `assembly_kit` tile, 2026-12-05); *blend groups*, *ground types*, *protection*, *water depth*), each baked on a thread at 1024 pixels
from the maps in memory (`Tile::minimap_ground_bake`; again when the look or the map it reads changed, the last picture shown
meanwhile), the *height* (a colour ramp from the lowest to the highest ground, shaded from the north-west, the ground under 0 m blue when
the tile has a sea; made again at most every 0.3 s while the heights change), the *radar* (the tile drawn as CA's hand-made `loading_screen_radar.jpg` are,
[plans/radar.md](../../plans/radar.md): redrawn at most every second after an edit; every export and launch draws it into the exported
tile, each variation of a combined project its own, unless the project has a hand-made one; `radar_save [path.png]` writes it, a
combined project's into the viewed variation's own folder) or *none*. The layers: the **siege AI** (what `wce_siege::svg` draws, in its
colours: no-go regions, the buildings' hard outlines and the fort pieces, the perimeter, the nodes' rectangles and Boundaries, streets
with their sides, area connections, wall and palisade edges, approaches, separators, a port's deployment lines, beaches and beach
approaches, the captures), the **deployment zones** (every group: the defender's, alliance 1, blue; the attacker's red; additive
filled, subtractive darkened, guerrilla outlined), the tile's **cells** (the entry's: the valid ones outlined in the highlight colour,
the others darkened; the tooltip names the cell), the **automatic no-go areas** (filled red) and the **camera** (its eye, its
horizontal field of view and the orbit's target). The siege AI is read again after an edit once the mouse buttons are up (tens of
milliseconds on a big tile: Rome's 25 000 buildings). The left button moves the camera there (held: it follows; the orbit's target goes
onto the ground there, the free camera keeps its height above the ground), the wheel zooms around the cursor, the middle button pans,
*fit* shows everything again. The Tile panel's *valid cells* show the minimap's colour over them at the opacity of the *ground colour*
slider (default 0.75; 0 hides it). Command: `minimap [colour|groups|ground|protection|water|height|radar|none |
siege|deployment|cells|nogo|camera on|off | zoom <k> [x z] | goto <x> <z>]`.
