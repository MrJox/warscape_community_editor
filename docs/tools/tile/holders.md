# Tile tool: Holders (siege AI shapes, deployment regions, capture boundaries)

## Holders

(`wce_tile::parents`, as in all 917 tiles of the ATTILA kit): a deployment region goes only inside a deployment zone, a siege AI shape
only inside a siege AI node or edge, a capture location's boundary only inside its capture location, and those hold nothing else. These
shapes are not in the Create panel (nor its Space popup): they are drawn only from the buttons under their holder's Inspector, shown
while that holder alone is selected (*Draw a deployment region*, *Draw its Bounding Box*, *Draw a street boundary*...; one the holder
has all it may of is greyed out, the tooltip says why; `TileTool::inspect_holder`; `holder_draw [shape]` from a script). While one is
drawn the Inspector shows the holder's own values below the new shape's (changed at once, as when it is selected); a siege AI shape
gets a **shape** choice, its name in TEd (a node's *Bounding Box* and *Boundary*; an edge's *Street* and, a street edge, its two
*Street boundary* lines), the button's, and one of a role it has once replaces it in place.

A node's **Bounding Box** is read by the game as a rectangle (its first 4 points: any size, turned any way; its area is how many units
the node holds): it is drawn as its first side's two corners and a point at its depth, made a true rectangle (`bounding_rectangle`; 4
points: the 4th is put right; 2, or more than 4: the box around them), as the Inspector says while it is drawn and under a node's
buttons.

A node's Inspector also has **Adjust the Boundary to what is around it** (`TileDocument::adjust_node_boundary`, `node_adjust_boundary
[range m]` from a script; one undo entry), with its **range** beside it (metres from the node's centre, at least to its Bounding Box's
corners; 0, the default, is automatic: the generator's, 150 units; kept in the Tile settings, `boundary_reach`): the Boundary made
again as the generator makes each node's (`wce_siege::generate::node_boundary`): the free ground (no no-go region, steep ground,
building, fort piece or sea) nearest to the node along the ground, within the range, with its rectangle (tendrils under 6 units wide
taken off), grown 3 units onto the faces of the buildings around it. It stops at the edges of the no-go regions (a map's no-go regions
are often drawn to ease the buildings' line for the pathfinder), on the fort pieces' faces, and at the other nodes' Boundaries, within
the raster's 2 units: it comes up to another node's Boundary (they touch, as CA's neighbours do, which is what an area connection
crosses) and leaves the ground hidden behind it seen from its centre, so that it never goes round it; a node without a Boundary has the
ground nearer to it. Where it runs into a street (a run of its sides off every face), it is **capped**: cut by the shortest straight line
from a face before the run to one after, nearest the node, that misses its Bounding Box, stays on free ground and crosses none of its
other sides; the rest of its sides off the faces are straightened within 3 units. Last it is **laid on the outlines** it runs along (the
no-go regions, the fort pieces' collision outlines, the steep ground): a point within 3.5 units of one goes onto it, and between two
such points it follows the outline's corners the short way round, never onto another node's Boundary (and not when that would leave
out its Bounding Box's centre). It replaces the Boundary in place. Drawing a shape from a holder's buttons, or adjusting its Boundary, leaves the holder
selected (its shapes are picked only to be edited by hand), on redo too.

A street edge's Inspector has **Fit the street boundaries to the nodes it joins** (`TileDocument::fit_street_sides`, `street_fit` from
a script; one undo entry; street edges only, an area connection, wall or palisade edge has no boundaries; greyed out, with why, when
its Street's ends are not in two nodes' Bounding Boxes, the nodes the game joins it to, `street_nodes`): its two Street boundaries made
from the street's walkable ground (`wce_siege::generate::street_sides`): the free ground (no no-go region, building, fort piece, steep
ground, sea or node Boundary) reachable from its Street between the two nodes' Boundaries, within the generator's 80 units of that
stretch of it (`STREET_SIDE_MAX`), outlined; the outline is split where it runs along each node's Boundary (a notch of a point or two
off it counted along it), and the two stretches between are the sides, each end joined to the nearest point of the Boundary and a short
way inside it (`seal`). So all the walkable ground between the two nodes is the street's: marched out from the Street every few units,
as the generator does, a side left gaps where a march was cut short next to a Boundary. When the outline does not run along each
Boundary once, the sides are marched out as before. they replace the ones it has.

A procedural wall blocks as its walkway, its depth, and its towers, bastions and end caps (the game's pieces, from their logic files,
as a fort building's; the generator's input, `siege_input`, so the generator sees them too).

A holder's shapes are **local to it**, as in TEd's files (every vanilla tile: their positions are offsets from the node, edge, zone or
capture location, turned with it), so moving or turning a holder takes its shapes along, and they are drawn again with it (`set_local`
publishes what is below a holder as it does a group's). A click picks a polygon or a line, the last resort after the models and the
markers (a building there, selectable, wins): the one whose drawn outline is within a handle's size of the click, else the smallest
closed one the click is inside (`Tile::pick_polygon`; shown, selectable ones of shown types), so a holder's shapes are picked by a
click on them.

A **capture location's type** (`database_type`) is a choice of the game's capture point types (`capture_point_types_tables`, read
with rpfm's schema once per game; Attila's list without it, `tile_document::capture_types`), each with the battle UI's icon of the type
on its left (`ui/battle ui/capture_point_icons/<icon_name>.png`, read from the packs when the list first shows: `Inspector::
edit_choice_icons`, `choice_icon`).

A **capture location's boundary** has presets, TEd's own shapes: *Circle* (`PS_CIRCLE`, its `radius` and 20 points), *Semicircle*
(`PS_SEMICIRCLE`, its `radius` and 21 points over half a turn) and *Square* (`PS_RECTANGLE`, 4 corners), beside *Polygon*
(`PS_POLYGON`, its points freely edited). The capture location's Inspector has them as a row of buttons (the boundary keeps its size;
one undo entry, the capture location stays selected); the boundary's own Inspector shows **shape**, **size** (a radius, a square's half
side) and **turn** (degrees, 0 towards +z: where a semicircle's round side and a square's sides face) in place of TEd's shape and
radius rows, and a change makes its points again (a drag at its end). TEd keeps no more than the shape: the size and turn are read back
from it (a semicircle's turn from its middle point, a square's from its first side), so the file stays as TEd writes it; a semicircle
or square made from a circle or a polygon faces the way the capture location's flag does (`flag_facing`). While a capture location is
placed, its draft's Inspector has the same **Boundary** rows (shape, size, turn; kept for the next ones until *Reset to the defaults*),
and the preview and every copy placed get that boundary (`DRAFT_BOUNDARY`: the draft's values, not the element's; without them, TEd's
20 m circle). The new boundary keeps the old one's own attributes and place (`TileDocument::set_boundary_shape`, `boundary_shape`,
`boundary_preset`; `boundary_preset circle|semicircle|square|polygon [size m] [turn deg]` from a script).

In the **Scene panel** a holder opens like a layer: its shapes are rows of their own, picked, renamed, hidden and edited in the
Inspector like any item (a shape picked in the viewport opens its holder). New siege AI nodes come with a 20 m *Bounding Box* and a 24
m *Boundary*, new edges with their drawn *Street* and, street edges, a *Street boundary* 8 m to each side. Moves, drags in the Scene
panel (onto a holder's row too), pastes (into the selected holder), groups and flipped copies keep to the same rules
(`TileDocument::check_fits`). The line being drawn is shown on the ground in the colour the item will have, a little thinner than its
finished edges, the way back to the first point of a closed shape fainter.

**Deployment polygons** are coloured by their zone's alliance as on the minimap (the defender's, 1, blue; the attacker's, 0, red; any
other yellow) and by their type (standard subtractive darker, guerrilla exclusion additive paler, guerrilla exclusion subtractive paler
and darker; entries of their own in the overlay colour table, `deployment_variant`).
