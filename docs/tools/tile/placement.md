# Tile tool: Create panel and placement

## Create panel

(`create_panel.rs`; the list itself is `wce_editor::create_list`, shared with the Terrain tool): a rail of icons, one per type of item
(the name and count in the tooltip, `create_type <type>`), beside the list: one lists that type alone, as its folders and items; again,
none. The favourites and the recent items stay at the top, of the chosen type; with none chosen only they show. The search box looks
through every type, grouped; a type chosen on the rail narrows it to that type (the types it finds nothing in are dimmed), and Enter
takes the first found there. What is being made and how to stop show under the list, which gives up the room at its end, so that
nothing moves from under the mouse. A building's folder is its category, from the kits' `battlefield_buildings`, then the packs' (a
mod's buildings: `Tile::building_db`, read with rpfm's schema); without one it is in `no category`. The generic buildings have
subfolders by the first word of their keys (their culture or style, a mod's too); words with fewer than 5 keys go to `other`. In the
grid view (`create_view grid`, which also brings the panel to the front), an entry with no model to picture (a line, a polygon, a
marker, a logic type) shows its icon over its name, wrapped in the picture (`wrap_name`).

The **Create** panel (`create_panel.rs`) lists everything that can be put in a tile, in the working layer: buildings, trees, decals,
models and effects (every valid key, `TileDocument::key_catalogue`, read once per tile from the game's files: building keys from the
kit's `battlefield_buildings` and the building model folders, trees `species.variant`, decal models as TEd writes them, models, effects
`vfx/*.xml`; `keys <type> [filter]` lists them), lights, prefabs, the gameplay markers and areas, the AI regions and hints, the siege's
types (Siege AI nodes, edges and polygons, procedural walls), rivers and roads, by category, with favourites (the star) and the recent
ones, searched by words over all of them (`create_filter [words]` from a script). As in TEd, the buildings and the prefabs are in
folders, listed before the entries without one and opened while a search has words: a building in its `battlefield_buildings` category
(`Tile::building_db`: the tile's own kit's table, then the projects' kit layout's and the Assembly Kits'; the Inspector's fort wall
properties read the same tables; a key in no table is at the top), a prefab in its folders below `art/prefabs`. A prefab of the
projects folder (the editor's `.wce`, whose prefabs placed inside stay references) is green with a link icon, and its tooltip and the
placing Inspector say so. **Space** over the viewport opens the same search at the mouse (Enter takes the first; `quick_add`).

A click on an entry starts making it: a placed type with clicks on the terrain (R / Shift+R turn it by the rotate step, Esc stops), a
drawn one with clicks: a closed shape (a polygon) finishes with a click on its first point (within 12 pixels on screen; the point is
ringed and the line goes to it while the mouse is there, `closes_drawing`), an open line (a river, a road, a wall, a separator, a siege
AI edge) with *Finish drawing* (`tile.finish_drawing`: Enter or a middle click by default, which also closes a closed shape), and Esc
cancels; the Create panel's footer says which.

While placing, what a click places is **previewed under the mouse** (`TileDocument::set_preview`: the models, decals and effects of the
text that will be inserted, markers and polygon outlines on the ground; not pickable, not in the document), and the **Inspector** shows
it as "New <type>" (`TileDocument::inspect_draft`: TEd's Property Editor rows with the kit's defaults and its rules, and the turn); its
values go into every copy and are kept per type until *Reset to the defaults* (`Draft`).

**Random placement** (`place_random.rs`; in the Inspector while a building is placed, one of a set too; kept in the Tile settings, off by
default): *Random rotation* turns each copy at random, *Random scale* gives each a scale between the two of *Scales*. The next copy's are
picked when the one before is placed, so the preview shows them and R, Alt and the Inspector still change them. Turning one off puts it
back to its default. A building dropped from the list follows them too. The scale needs the non-vanilla features (twdll's building scale)
or a building that exports as a prop. *Random height* sinks each by a share of its height (as it is scaled) between the two of *Depths*
(0.5: half buried). `place_random [rotation on|off | scale on|off|<from> <to> | height on|off|<from> <to>]`.

Script commands: `draw_finish` (Enter), `draft_set <attribute> <value>`. The preview and a click insert the same text (`draft_text`,
`place_text`). `create <type> <x> <z> [key]`, `add_polygon`, `draw_polygon <type> [hint]`, `place_preview <type | building | prefab>
<x> <z> [key]` from scripts.

While placing or grabbing, **placement chips** at the top right of the viewport (`placement_modes.rs`, kept in the Tile settings;
`place_modes`) say what it stands on — *Freeform* and *Landscape: Above* (TEd's, on the terrain under the mouse) or *Entity: Above* (on
whatever is under the mouse: the pick pass also writes each pixel's world position, `Renderer::pick_surface`, and the item itself is
left out while grabbing; kept as freeform at that height with `wce_surface="entity"`; it does not follow the thing below) — and how it
is turned: upright, or *Follow surface* (tilted so that its up is the surface's normal, the terrain's or the thing's, the R turn kept;
`wce_rotation="surface"`), or *Follow slope* (upright: pitched to the terrain's slope along its length only, never leaning to a side, a
fence on a hillside; stood on the slope where the click puts it, the preview shown so (`Tile::slope_preview_tilt`, the preview's tilt
matrix); `wce_rotation="slope"`). TEd gets both as what they are (freeform at the height, the tilted orientation): the polyfills only
drop the marks. Per item, the Inspector's **surface_mode** has the three (Entity: Above marks the item and keeps its height; G then
puts it on what is under the mouse) and its **rotation** is *Free* (as given, the default) or *Follow surface* (tilted to the terrain
under it now, its heading kept, `TileDocument::tilt_to_surface`; a grab tilts it again to what it is moved onto), or *Follow slope*
(`TileDocument::tilt_along_slope`, `Tile::slope_rotation`: the building spline's tilt without *Tilt across slope*,
`building_spline::slope_tilt`: the terrain read at the ends of its long axis, from the building's footprint, along that line only; its
heading kept; a grab stands it on the slope it is moved onto; anything not a building counts as 5 m long along its x).

Placing goes on until Esc, a click a copy (TEd's way): the new one is not selected (the click's release is not a pick) and the
selection is cleared, as the insert renumbers the elements.

**Alt** held while placing keeps it where it was when Alt went down and turns it with the mouse (left / right, 0.5 degree a pixel;
Shift: by the rotate step), so that it is placed already turned; with **Ctrl + Alt** it grows or shrinks instead (what has a scale; the
same rate and Shift steps as the drag); with a terrain brush, **Alt + the mouse** turns its image (a fixed turn) and **Ctrl + Alt**
resizes it, its outline staying where Alt went down; a click places it there, letting Alt go puts it back under the mouse, turned
(`AltTurn`; Dear ImGui's Alt-to-menu-bar is cancelled meanwhile).

**Shift** held while a building is placed keeps it where it was when Shift went down and raises it (mouse up) or sinks it (down), about
as far as the mouse goes on screen (`Raising`); a click places it there. Shift pressed and let go alone puts the height back at 0 (not
after the camera moved, R or a click with it held). The height goes on to the next copies (`Draft::rise`), is typed in the Inspector
(*height*) and picked up by the eyedropper. `place_height [<m>]`.

**A left drag in Select mode** that starts off the gizmo draws a selection box (`Tool::left_drag_selects` / `box_drag`; as B's: Shift
adds, Ctrl takes away) instead of turning the camera; a click without a drag still selects what is under the cursor. **Alt + a left
drag** in Select mode turns the selection about the vertical through its common centre (0.5 degree a pixel; Shift: whole rotate steps;
one undo entry per drag; `AltRotate`). **Ctrl + Alt + a left drag** grows (right) or shrinks (left) the selected items that have a
scale, each about its own place as the Scale gizmo does (x2 per 200 pixels; Shift: in steps of the gizmo's scale snap; one undo entry
per drag; `AltScale`). `start_making <type | building | prefab> [key]` starts placing from a script as the Create panel does.

## Placement

(Phase 2; the rules were measured in TEd, `docs/formats/tile_ted.md`): an instance is *Landscape* (`surface_mode="MSM_LANDSCAPE"`,
TEd's `Landscape: Above`) or *Freeform*. A landscape instance stands on the terrain: moving it in x / z (gizmo, G grab, the Inspector's
world position, `tile_move`) puts it on the terrain at the new place, and a y that is dragged or typed is ignored (the y handle does
nothing, as TEd refuses a typed y); a freeform one has any y. A landscape building can stand **over or under the ground** by
`wce_ground_offset` metres (`Tile::landscape_y`, `TileDocument::set_ground_offset`; the Inspector's *over ground*,
`tile_ground_offset [<m>]`): moved, copied, or its ground sculpted, it keeps that height. TEd and the exports get it freeform at the
height it has (`project_files::to_ted`). One placed *Freeform* or *Entity: Above* with a height is only put that much higher or lower. Landscape -> Freeform keeps y, Freeform -> Landscape snaps. **A height
stroke carries the landscape instances under the brush with the terrain** (their y changes by the change of the height under each; the
same undo entry as the stroke, so undo puts both back; hidden and locked ones follow too; freeform ones stay). `lf_offset` is not used:
it is 0 in every tile TEd wrote and equals the y in the older CA tiles. The **Inspector** has TEd's `placement` combo (Landscape: Above
/ Freeform) for instances and says how far a landscape instance is from the terrain; the **Tile panel**'s *Debug* section has the
placement (counts, Landscape / Freeform / Snap to terrain for the selection, layers included, and *Report off-terrain* with a
tolerance: a list of the landscape instances that are further off, *Select them*, *Snap them*; polygons, lines and what only holds them
are left out: they have the mode, but no height of their own), a combo next to *Add* for the placement of new buildings (default
Landscape), and *Drop to terrain* (one with a height over the ground: to that height) snaps the selection whatever its mode. Duplicating a landscape instance puts the copy on the terrain.
Commands: `tile_placement <what> landscape|freeform`, `tile_snap <what | all> [freeform]`, `tile_set_world <x> <y> <z>`,
`tile_report_off_terrain [tolerance] [layer]`; tests `assert_placement`, `assert_on_terrain <what> 0|1 [tol]`,
`assert_off_terrain_count <tol> <n>`, `assert_placement_counts <landscape> <freeform>`.

## Eyedropper

(`eyedropper.rs`; `tile.eyedropper`, held: **I** by default, Settings > Shortcuts; or right click > *Pick this*; `tile_pick <layer
path | #elem | selected>` / `tile_pick <x m> <z m>`): hold the key and click. On an element (Select, placing or not): what it is
becomes what is placed or drawn next, as its Create panel entry is (the entry of its type and key, else one made for it): its type, its
key (an effect's `vfx`) and its values (every property of its type but where it is, its name, its links and what its shape works out:
destruction level, dirt, burn, scale, placement, an AI hint's type...) go into the type's sticky draft, whose turn is kept; a part of a
placed prefab picks the prefab; a shape drawn from a holder's Inspector (a deployment region, a siege AI shape, a capture location's
boundary) is not picked (the status line says to pick the holder). With a brush on, it reads the ground at the click instead: Paint
(and Smooth textures, which turns into Paint) takes the strongest texture there, Ground types the ground type (none: the brush erases),
a sculpt brush the height, as Flatten's height (the brush turns into Flatten). The status line says what was picked. A click with the
key held is the eyedropper's alone: no dab, no point, no selection.

Decals have pictures in the key picker and the Create panel's grid, as the models do (seen nearly from above on the grey ground). A
**new decal** (placed from the Create panel, or any the editor makes from a key) starts at its own size: the kit's most common `scale`
of it (`wce_tile::decal_sizes`, generated by `scripts/re/decal_sizes.py` over the kit's tiles: a puddle 5 x 10 m, a field 22 x 11 m),
not the type's 12 x 3 m border strip that stretched every other decal; one the kit does not place is an 8 m square.
