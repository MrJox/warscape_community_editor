# Tile tool: Reference image, references, tape measure, angle finder

## Reference image and screenshot

(`reference_image.rs`; `tile_reference [<png>] [ground|screen|off] [opacity] [x,z,width,turn]`, `tile_screenshot [file.png]`): the Tile
panel's *Reference image* section shows a PNG (a city plan, a sketch) at an opacity, **on the ground** (laid on the tile from above,
north (+z) up and +x right like the Minimap, centre and width in metres and a clockwise turn; a grid of 32 cells along its longer side,
each corner at the terrain's height, projected and drawn over the scene with Dear ImGui, so it stays put while the camera moves and
covers the models: a guide, not part of the tile) or **on the screen** (the Weather tool's reference: fitted to the viewport, lined up
only while the camera is still). A first image is fitted over the whole tile. Each tile's image and placement are kept in the settings
(`[tools.tile] reference_images`, by the tile's folder), never in the tile. *Tile > Screenshot* (F12, `tile.screenshot`) saves the
viewport's last image (the render, without the chips and labels over it, nor the reference image) as `<tile>_<variation>_NNN.png`, the
first free number, in Settings > Tile > Screenshots (empty: `<projects>/screenshots`).

## References

(`ref_human`, `ref_unit`): the Create panel's References category places real soldiers in the tile to measure the scale against, as
many as wanted: `ref_human` is one soldier, `ref_unit` a whole unit, its men from `main_units.num_men` at the game's unit size
(`gfx_unit_size` in its preferences, read again every few seconds), in the ranks and close spacing of its tables; on Three Kingdoms
with its standard bearers among them and its hero or officer before or amid them (`land_units_templates`). They are tile elements like
any other (moved, turned, grouped, undone; a click on any of a unit's soldiers selects it), saved in `tile.wce` as `WceRefHuman` /
`WceRefUnit` and dropped from anything TEd or the game reads. The Inspector picks the unit, faction, animation slot, soldier and
colours; an edit goes to every selected reference. They stand on the ground under each man, or level at their own height when freeform.
They aren't drawn in the Game view. Script: `tile_ref human|unit <x> <z> [unit] [faction] [soldier] [slot]`, `tile_ref status`.

## Tape measure

(`WceMeasureLine`; TEd's Tape Measure, `TAPE_MEASURE_LINE`): the Create panel's References category draws an open line of points on the
ground (clicks; Enter finishes, Esc cancels), as many as wanted. TEd's measure lines never reach a file it writes, and some versions
lose them on save; ours are tile elements like the polygons (points edited, moved, hidden, undone), saved in `tile.wce` and dropped
from anything TEd or the game reads (Save for Assembly Kit lists it as dropped; the game export is byte for byte the same with or
without one). `wce_tile::measure` works out, for each stretch and the whole line, the length along the ground (the terrain sampled
every 0.5 m between the points), straight (3D), on the map (x and z) and the rise and grade (rise over the length on the map; the whole
line's from its first point to its last). The points stand on the ground, as a landscape polygon's do. The viewport labels every line
shown with its length along the ground (and straight, when it differs) at its last point, the selected one each stretch at its middle,
and the line being drawn at the mouse; the Inspector below the grid shows the totals and a table of the stretches. Commands:
`tile_measure` logs the selected line's lengths, `assert_measure <ground> <straight> <map> [tol]` tests them.

## Angle finder

(`WceAngleFinder`; TEd's `ANGLE_FINDER_INSTANCE`): next to the tape measure in References: three clicks on the ground (an arm's end,
the corner, the other arm's end; the third finishes it), kept and dropped as the tape measure is. It has three points always: inserting
or removing one, or making one with another number, is refused. `wce_tile::measure::angle` gives the angle at the corner seen from
above (on the map) and in space (with the arms' rises), and each arm from the corner out as the tape measure's stretches (along the
ground, on the map, grade). The viewport draws an arc at each one's corner (a third of the shorter arm, 1 .. 25 m) with the angle
beside it, the one being drawn included; the Inspector shows both angles and the arms. Commands: `tile_angle`, `assert_angle <on the
map> <in space> [tol]`. TEd's other instance types and what the editor does with them:
[formats/tile_ted.md](../../formats/tile_ted.md).
