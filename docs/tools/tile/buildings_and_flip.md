# Tile tool: Buildings: export as prop, technology, flip

## Export as prop

(`wce_tile::export_as_prop`, a checkbox of a building in the Inspector, kept in tile.wce as `wce_export_as_prop`; newer games' tools
have it, Attila's TEd does not): the building stays a building in the editor, and an export writes it as plain models, one
`SIMPLE_MESH_INSTANCE` per piece at the building's place, scale and destruction level (without twdll's building scale hook the game
ignores a building's scale, docs/re/buildings.md; with it, `Tile::building_scale`, the **scale** row, the Scale gizmo and the viewport
take every building's scale, which the building lists carry, docs/plans/building_scale.md; without it they work on a building only
while it exports as a prop, off again the value is kept and greyed out, and the viewport draws scale 1, as the game does), so that it
has no collision, destruction, effects or logic and leaves the building lists, the terrain stamps and the capture locations
(`TileDocument::text_for_export`: the game export and Save for Assembly Kit read the same converted text; tile.wce keeps the
building). A building's **capture location** row is a choice of the map's capture locations by name (none first, those not exported
said so; none leaves `capture_location` out of the file); one it names that is missing or not exported is marked on the row and is a
scene integrity problem (`Tile::capture_reference_errors`: such links have crashed the game). A building with a `capture_location` has
the checkbox greyed out, with a tooltip saying why (that one, with a piece that has no plain mesh (the siege engines), or without
models in the mounted files stays a building, and the log says why). BOB takes every simple mesh for a water plane and stops at the
first that is not one: the models' names end in `__wce_prop` and the editor's stage B leaves them out (`compile::water_planes`), so
the water map does not change; TEd's own export has no such exception, and Save for Assembly Kit warns when water planes come after
such a model. In a prefab: the box on an item of a placed copy is that copy's override, Edit prefab's is the prefab's and reaches
every tile that places it; both convert when the tile is exported. Save prefab for Assembly Kit converts them too
(`PrefabLibrary::save_for_kit`), as a tile's save does, and says in the log that a tile placing the prefab loses the water planes
after those models in TEd's own export: the prefab cannot know them.

## Generate LODs

The selection's right-click menu > *Generate LODs...* (command `tile_lods`): the levels of detail of the selected buildings' and props'
pieces ([../lods.md](../lods.md)).

## Building technology

(`tile_document/tech.rs`, `tech_chip.rs`; TEd's Building Settings): a chip at the viewport's top right, left of the ground views' (a
dashed square, lit while something is drawn), opens a popup that picks what of the buildings' logic files (`<key>_tech.cs2.parsed`,
read once per key through rpfm's `Cs2Parsed`) and their pieces' `.meta` files is drawn over them. Nothing is drawn until something is
ticked (all off at the start, kept for the session only: a view setting of the tile like the polygons', not in `settings.toml`; the
Game view hides it like the other overlays). The kinds, by group, each with a colour swatch and a tooltip: *Collision* (the collision
mesh's triangle edges, gate collision, the hard outlines that block units, soft collision cylinders), *Walking and fighting* (the
footprint outlines, platforms filled and coloured by flag, pipes by type, formation lines by action with their facing, docking lines),
*Siege and effects* (arrow emitters, action effect nodes, attached buildings, the `.meta` particle emitters: bright when they play
while the building stands, dim on events, a box for volumetric ones) and *Frames* (the bounding boxes, the minimap flag).
**Buildings**: *In range* (every building within a range of the camera, 30..1000 m, the nearest first, at most 600 000 lines; drawn
again when the camera moved a sixth of the range) or *Selected* (the selected buildings, or those in a selected layer or group); *Draw
through the models* (on by default: the hulls are inside the models) turns the depth test off. **Checks**: *Overlapping buildings*
(TEd's `detect_building_collisions`) outlines in red, with a pole above, the buildings whose footprints (the hard outlines, else the
state's box) overlap, and joins each pair by a line; footprints that only touch (within 0.2 m) do not count, two on the same spot do,
and a selection is tested against what stands near it; *Most destroyed state* (TEd's `force_show_highest_destruct_level`) draws every
piece's last destruction state instead of the one the building shows (the models do not change). Footprints are laid on the ground
(their files have no heights; the game lays them on the terrain), a point every unit, and drawn again when the heights change.
**Procedural walls** are drawn as buildings too (user, 2026-11-04: to find their pathfinding and formation line bugs): their preview
pieces' logic files, made with the pieces (the meshes' intact state), each piece at its frame; a wall is as far as its nearest piece,
*Selected* takes a selected wall, the overlap check leaves them out (they stand against their towers), and a wall made again draws its
new pieces (`scripts/tile_wall_tech.txt`); `wall_tech_check [gaps stacked loose]` checks the selected walls' pieces together in the
world (stretches no footprint covers, platforms over one another, formation line ends on no platform; with numbers, a test). The state
drawn is the instance's: its saved `destruction_level`, a piece's own (the Inspector), and a hidden piece draws nothing; a piece whose
`show_collision` is ticked draws its collision whatever the chip says. ASSUMPTION: a soft collision's `radius_height` is (radius, height); a
docking line lies 0.2 above its piece's ground plane (no shipped Attila file has one). Commands: `tile_tech [all | none | on|off
<kind>... | scope all|selected | range <m> | xray|highest|detect on|off | fill <0..1>]` (no argument logs the settings; kinds
`collision gates outlines soft footprints platforms pipes formation docking arrows actionfx attached emitters bounds flag`), test
`assert_tech <buildings> [min lines] [collisions n]`; `scripts/tile_tech.txt` (in `tile_check.sh`) and the gate `tech_check` (every
logic file of the game reads into shapes).

## Flip

(`flip_tool.rs`, `tile_document/flip.rs`; the selection's menu, Ctrl+Shift+F; `tile_flip_mode`, `tile_flip_plane`, `tile_flip [copy]`):
a vertical plane, through the selection's centre to begin with, with a gizmo of its own (the tool's, `Tool::tool_gizmo`: arrows across
and along the plane, the square between them and a ring that turns it, shown whatever the toolbar's gizmo mode is; `gizmo_reach`'s
`Handles::Ground`); a press off the gizmo puts the plane on the ground there. The Inspector has Move / Copy, its place and angle, Align
X, Align Z, Move plane into view and Flip. Each item goes to its mirrored place with its heading reflected, as a rotation: a model
keeps its own handedness (the game draws a mirrored model inside out, docs/plans/building_scale.md). A group's items each go to their
own mirrored place, polygons and splines have their points mirrored (a spline's unused handles stay 0,0,0), a procedural wall changes
`wall_flip` so that its outer face stays the outer one (left and right of its line change places), a shelter's target goes with it,
landscape items stand on the terrain where they land, and landscape polygons and splines stay as high above it, point by point. A river
of TEd's goes where the game has it (its file's height) and takes its real heights. One undo entry. Only what moved is published again;
items added or removed renumber the elements after them, which the scene and all that is kept by element follow
(`tile_document/shift.rs`) instead of publishing the tile again.

## Flip the whole tile

(the Flip panel's *Whole tile* section, *X* / *Z*; `tile_flip_tile x|z`; Flip mode opens without a selection, its plane then at the
tile's middle): the tile mirrored about its middle, west and east (x) or north and south (z) changing places, one undo entry
(`TileDocument::flip_tile`). Every item of every layer goes as Flip moves it (hidden and locked ones too), landscape items keeping
their height since the ground goes with them; the height map, the blend map and the ground type map are mirrored pixel for pixel, as
the editor places them (`pixel_layer::mirror_source`: the blend and ground type maps' pixels are cells, `n - 1 - i`; the bordered
height map's samples sit at its pixels' corners, sample `i` at `i * mpp - 128 m`, so it mirrors to `n - i` and its first row or column,
whose mirror is past the map, stays); the terrain layers (base and every layer, the roads' too) mirror with their map; the database
entry's link targets and rules move to the mirrored cells (the neighbour column -1 and the width change places; a rule's base point is
in its linking tile's space and stays). The plane plays no part. Not mirrored: the camera, the prefab references' own height layers (a
reference turns, as its models do).
