# Tile tool: Splines, water and rivers

## Splines

**Splines** (rivers, `SplineRiverInstance`, and roads, `SEGMENTED_SPLINE_INSTANCE`; `wce_tile::splines`) are drawn the same way, laid
out as TEd does (the instance at the first point, handles a third of a segment along the line through the neighbours, at the point's
height, the ends' unused handles `0,0,0`), drawn as their Bezier curves. A selected spline shows its points and blue handles: a point
drags with its handles, a handle drags at its point's height with the other one mirrored, Alt+click within 4 m of an edge (along its
curve) or shift+click inserts a point (shift+click beyond an end: the spline grows there), Alt+click on a point or `Del` removes one (2
stay); Alt+click elsewhere, and Alt + a drag, turn the selection as before.

The editor's own splines, the **procedural roads and walls** (`splines::OWN_KINDS`), have the handles too (user 2026-11-08: a point
could be moved, not turned): a handle not written (missing, or empty after an insert) is the uniform Catmull-Rom one
(`splines::catmull_handles`, a sixth of the way from the point before to the one after), the curve they had: a road's exactly
(`roads::centre_line_handled`), a wall's near it (its centripetal Catmull-Rom stays where nothing is written,
`wce_walls::solver::centre_line_marked`). A handle dragged is written with its mirror (its first writing a text splice of its own, so
that its undo takes the attributes away again), a point moved takes its written handles along, a point inserted gets none, and a point
with handles is no corner unless marked sharp (however sharp the turn between its neighbours).

A wall's outline is drawn along its curve; the Inspector edits the selected point's values (width, foam, alpha fade, flow speed,
terrain offset; *all points* for every one), one undo entry per drag; the line selected with no point picked, the Inspector's *Points*
section under its rows (`TileTool::inspect_line`) has its count (a polygon's area), how its points are edited, a spline's *Level the
ground* and *Flip direction* (a river's is its panel's *Reverse river*) and a wall's layout; the Tile panel has no points section
(2026-11-28). A river's values the game does nothing with are greyed out with why: terrain offset always (the river's height is its
points'), and foam, alpha fade and flow speed on an Attila battle tile's Assembly Kit rivers (its battle water shader reads none of
them; Rome 2's and the campaign map's do).

**Bake** (the river's panel, beside *Reverse river*; `river_bake.rs`, `river_bake [ask]`), after a question warning that changing,
baking or exporting the river again may leave the baked elements out of place or duplicated and so lose the hand edits to them: what
the editor makes of the river on its own, its shore's items (reeds, stones, decals, rapids and their splashes, cliff pieces and their
end rocks, the fords' splashes), its AI hints and its reeds' exclusion polygons, made elements of their own in a new layer `<name>
(autogen)` beside it, to edit by hand; its bed in the ground, its height, texture and ground type layers, handed to the user as terrain
layers of their own (`<name> (baked) height`, `... texture`, `... ground type`; the ground as it was); the river moved into a new Don't
Export layer `<name> (baked river)`, where it makes none of them any more (a water in a Don't Export layer has no shore, hints or
terrain layers made, `siege::exported`); its water stays the river's. One undo entry; a river in a Don't Export layer can't be baked.

A river's panel has *Flow*: *follows the width* makes each point's flow the river's flow at its mean width times the mean width over
the point's (`wce_flow_by_width`, `wce_flow_base`; the point's `flow_speed` row then shows it, read-only). Foam, flow and fade stay
editable on every Attila battle river: editing one marks the river `wce_river_shader` (the rivers the editor makes, `wce_river_height`,
are marked already); the export carries their foam in the river's vertices and the editor's river shader, a movie pack built by
`scripts/river_shader.sh` (docs/re/water.md, "The editor's river shader"), draws their foam, flow and fade, in the game and in the
editor (which draws a battle river's vertices in the game's layout) when the pack is in its mod list. `polygon_point
move|insert|remove|in|out|prepend`, `spline_value <attribute> <value> [index|all]`. A save writes `river_spline<n>.xml` for each river
that changed ([docs/re/water.md](../../re/water.md)); roads are not exported (a TEd painting guide).

## Water

(Phase 4): river ribbons from the `SplineRiverInstance` elements and a sea / lake plane for the sea, coast, lake and river-mouth tile
sets, drawn by the renderer's water pass with the game's own shaders (`docs/re/water.md`: `rigidriver`, `waterplane` and
`waterrefraction`: refraction of the lit scene, environment reflection, sun glint, fog); the Tile panel's *Ground* section has the
*water* check box and says what was found. Rivers are drawn whatever the spline layer's eye says (TEd does too). Commands: `tile_water
on|off`; tests `assert_water <n>`.

## River links

(docs/plans/rivers.md, step 1; `river_links.rs`, `river_beds.rs`, `wce_tile::river_bed`): a river's point drawn or dragged onto the
edge of a river link's cell (within half the cell along the edge, 24 m across it; the entry's `river` / `river_shallow` targets, on the
edge side a rule of a river set is past) goes 6 m past the middle of the cell's side, and the river is then snapped to it whole in the
same undo entry: the end at the link's water height (its file's y -6.2 deep, 0.42 shallow: the kit's standard connections in the game's
height units, half that in the editor's metres; docs/re/tile_links.md), width 45, its handle square to the edge, the point marked
`wce_link="x,y"` and the river given a `wce_river_id`. A river with an id owns a height layer (not listed, made again off the editor's
thread like a road's, under the roads' layers) that holds the link's cross-section, the one the export writes there, over the cell's
side for 16 m in and fades into the ground (or the river's own bed) over the next 48 m, the export's blend zone: the river meets the
neighbour's whatever was sculpted there. A point after the first drawn onto a tile link (a river's or, for a procedural road, a road
link) finishes the river or road there, as Enter would; one starting on a link goes on. An end dragged off its link loses the mark and
its join. A point of the selected line takes the press over the move gizmo's centre (a river's instance is at its first point, TEd's
layout: that point used to move the whole river). While a drag is under way the rivers' layers wait for its end. The links show as
rings while a river is drawn or selected; the snap chip's *snap rivers to river links* (on by default), `snap rivers on|off`. *Snap
river ends to link targets* in the Problems (`river_snap`) snaps every river end within half a cell of a link the same way, kit rivers
included, but an end of a river with its terrain patch off (the kit's) that already meets its link (in its target cell, within 8 m of
its centre) keeps its place and handle: its bed was carved for its line (centring and squaring one bent a Rome 2 kit river off its bed,
its water 0.8 m over the banks for 39 m). The Problems' river link list gives each problem its fix where one does: *Add river link* (an
end at an edge cell with no link: a target and the rule past the edge, `river` or `river_shallow` by the end's height), *Draw river
from here* (a target no river reaches: a river drawn from its link), and, in a map context, *Match neighbour*: each end at a link is
compared with the neighbour tile's river end there (its `river_spline<n>.xml`, turned into this tile's frame), and one more than 8 m
away along the edge, 1 m off in water height or 10 m in width is moved to it; a link no neighbour's river comes to is reported.
`river_fix <n>` applies the n-th problem's fix.

## River beds

(step 2, `wce_tile::river_bed::Channel`): everything a river does to the terrain (its bed, its joins to the links, its fords, its
texture and ground type) is its *apply terrain patch* (`wce_river_patch`): on for the rivers the editor draws, off for the others (the
kit's and TEd's rivers, which may be there for their flowing water alone) until turned on in the Inspector (*Cut its bed* and adding a
ford turn it on). a river the editor draws runs 2 m under the ground it is drawn on and cuts its bed (`wce_bed="1"`; the kit's rivers
do not unless the Inspector's *River bed* turns it on): the kit's river cross-section (bed 5.7 under the water for 45 m wide in the
game's height units, 2.85 m in the editor's), scaled to the river's width and its *bed depth* (default in proportion to the width, 0.5
.. 8 m), within the river's width; from its edges its banks climb at the *bank slope* (30°) until they meet the ground (the kit's
profile runs on past the water as a gentle shore its ground was shaped to, which the bed does not cut to). It only cuts, and its joins
lie over it. In the river's own height layer, made again when the river or the ground under it changes. Its bed is painted with the
*bed texture* (a blend layer of the river's): where the ground it leaves is under its water or up to 0.3 m over it, fading out by 1.5 m
over it (its banks keep their own texture, and the shore's decals show on it), within its width and 4 m past each edge (at a link, the
river's width the same way: the rest of a join only levels the ground); and the ground under its water takes the kit's ground type, by
the water's depth over the ground there as the river leaves it: *deep water* where it is 3 or more of the game's units deep (the kit's
`river` tiles), *shallow water* where it is shallower or at a ford (`river_shallow`'s), and none where the ground is not under the
water, even under the edges of its ribbon (wider than the water it shows: the game's water types only slow units, so a dry bank typed
as water slowed them on dry ground, docs/re/river_hints.md); the same at a link's join, by the connection's water: one of the tile's
texture groups, by default the first named like mud, dirt, rock or sand; none leaves the ground's. The ground stands at least 0.3 m
over the water at its drawn edge (the edge never hangs over lower ground). Battle rivers are drawn at their file's width (the game's),
half the point's for today's TEd; a click on a river's water selects it, as a click inside a polygon does. Grass and trees are left out
wherever the ground is under a river's or a lake's water (`water_mask.rs`), drawn again when the water changes.

## Water checks

(step 7, `river_checks.rs`; in the Problems' river list and `river_check`): where a river's water stands more than 0.5 m over the
ground at its ribbon's edge (it floats; the edge under another river's water, a junction, is not counted), where the ground stands more
than 0.25 m over its water's middle (it vanishes; fix: *Cut its bed*), and where its water drops more than 0.5 m at a grade over 15 %
between two samples (a kink); one problem a stretch, with its worst place. The kit's river tiles come out clean.

## River profile

(step 3, `river_profile.rs`, `river_ui.rs`): below a selected river's properties (its Inspector: its type, Properties, River profile,
River bed, Shores, Other attributes at the bottom), its water (blue) and the ground under its middle (brown) along it; its points drag
up and down there (one undo entry a drag), those joined to a link fixed (grey). *Make downhill* evens the water from the higher end to
the lower one (no point higher than the one before it; joined points keep theirs, so a river between two links at one height runs
level); *Reverse river* turns its points round; *Gradual change along the river* sets width (the game's), flow speed, foam or terrain
offset from one point to another by the distance along (a river widening towards its mouth). The selected river shows arrows on its
water every 40 m, the way its points run. Commands: `river_profile`, `river_height <point> <y>`, `river_downhill`, `river_ramp <attr>
<from> <to> <a> <b>`.

## River widths by point

(`river_widths.rs`): a selected river shows, at each point, a line across its water and a square on either edge (orange); a square
dragged across the river sets the point's width to twice how far the mouse is from the point that way (the water as drawn, no narrower
than 2 m; one undo entry a drag). The Inspector's *Width variation* randomizes the widths: each point's (but those joined to a river
link, which keep the link's) times one plus a deviation drawn between two percentages (default -25 .. 25) by a seed (default the
river's id; the reroll button draws another and applies it), one undo entry; the deviation and seed are kept on the river
(`wce_width_dev_min`, `wce_width_dev_max`, `wce_width_seed`). A randomized point keeps the width it had (`wce_width_base`) and
randomizing again starts from it, so draws do not pile up; a width set by hand (a handle, the point's row) clears it, that width the
one randomized from then on; *Reset widths* puts the bases back. The bed, its texture, the shores and the water ground types follow the
widths. Commands: `river_width <point> <metres>`, `river_width_drag <point> <metres>` (with the mouse), `river_widths_random <min %>
<max %> <seed>`, `river_widths_reset`, `river_width_handles`.

## A river tile generated by a seed

(`river_tile_gen.rs`, `wce_tile::river_tile_gen`; docs/plans/river_bridges.md): `river_tile_gen <seed> [clear] [road=all|none|<link>]`
on a tile with two river links: fresh rolling relief with the river's valley in it, a river from link to link along a meandering line,
level from one link's water to the other's, its widths varied; on every other seed a cliff bank on the outer side of its sharpest bend
(stopping short of the road's crossing); woods away from the water; a dirt road routed round steep ground from road link to road link
(`road=<link>`: from that one over the river to the far side), bridged where the river is deep; with no road, a ford near the middle on
a straight stretch. `clear` first takes the tile's instances away and resets its paint. One undo entry. `water_at <x> <z>` logs the
water and ground at a place; `set_attr <attr> <value>` sets an attribute of the selected element. The tile generator's `rivers` stage
([tile_generator.md](tile_generator.md)) does the same on the kit's river tiles from a profile, keeping the kit river's ends and the
rest of the tile.

## Joining rivers

(step 4, `river_joins.rs`): a river's point drawn or dragged onto another river (within half its width of its middle line) goes onto
its middle line, and an end left there takes its water height (in the same undo entry): a tributary, whose bed merges with the other's
(each only cuts). *Split here* (the point picked in the viewport, not an end) makes the part after it a river of its own (a new id,
`wce_link` cleared at the cut); *Join rivers* (two rivers selected whose ends meet within 2 m) makes them one, turning either round as
needed. Commands `river_split <point>`, `river_join`.

## Crossings

(step 6): *Fords* in a selected river's panel (`wce_fords`, `wce_ford_depth`), edited where they are: *Draw ford*, then
a press on the river's water dragged along it makes one from there to where it is let go (one undo entry; the mode ends with it); the
selected river shows each ford's outline on the water (its curved ends) with three handles, its start, middle and end, dragged along
the river (one undo entry a drag), and its band in the profile drags the same way (its edges, its middle); the list takes one away
(scripts: `river_ford <along> <length>`, `river_ford remove <i>`, `river_ford draw`, `river_ford list`). A ford: its bed flat at its
depth to 4 m short of the water's drawn edges (narrower than its river) and climbing to the land at 25° (out of the water it only ever
lowers the river's own profile); the bed rises (or is cut) to a wading depth over that stretch, the kit's (a quarter metre of water in
the editor, 0.5 in the game's units, `river_ford/*`'s), its two ends slightly curved across the river (a metre or two of bow and skew,
each ford its own: `river_bed::Ford::ends`) and sloping down to the river's bed at 8° (over half its length at least), ; on a river
that cuts no bed, the ford alone. The fords show as bands on the profile. A kit bridge (a building of a `bridge` category) placed over
a river with *snap rivers to river links* on goes onto the river's middle line, freeform 1 m over its water, turned to span it (its
model's longer side, else its local z: the kit's `bridge_wood_complete` spans its rivers along z). `place_here` places what
`place_preview` shows.

## Cliff banks

(`river_cliffs.rs`, `wce_tile::river_bed::CliffBank`; docs/plans/river_bridges.md, step 6.5): the river's *cliffs* in its Shores
(shown, and in effect, with its *shores* on; `wce_shore_cliffs`: none, *outer bends*: the outer bank where it turns 20° or more at a
point, or the left, the right or both banks along it all, as the river runs) and a point's own *cliffs* over it (its *Shore at this
point* rows: as the river, none, left, right or both; `wce_cliff`): that bank is a cliff from halfway to the point before to halfway to
the one after (the river's ends at its first and last points; neighbouring points with a cliff on one side, one cliff). Its terrain
patch turned on, the river's height layer raises the ground behind it to 5 m over the water, held 8 m back and easing down to the land
over 25 m, the river's bank in front of it as it was and its bank cut kept off the land behind (higher land stays); at each end, inside
its stretch, its face falls to the water over 24 m (a stretch shorter than 48 m never stands its whole height) its pieces sunk and
tilted with it, and the ground behind follows their tops (each a straight 18 m slab: by the ramp's smooth line it stood up to 1.5 m
over some and under others), easing into the smooth line 2.5 to 8.5 m behind them; nothing is raised past their ends; by the inside of
a bend, where the cells nearest one leg meet those nearest the next, the land takes the cliff of the other leg within 20 m too, from 14
m behind its own bank (a cliff ending at a bend stood as a wall along the bend's bisector). Its shore lays the game's cliff pieces
along it (`cliffs` in `shores.toml`: Attila's `attila_cliff_01..03`, 18 m long, their rock face from their foot under the water to
their grassy top over the raised ground; one every 11.5 m at most along the bank's own line, overlapping as the kit's settlements chain
them, their middles 3 m inside the water's drawn edge, and the bank in front of their foot cut a metre under the water over 10 m, so
that their faces stand in it whatever the river's width (its bank meets the water further in on a wider river: 10 m in on a 90 m one);
along its ends' ramps sunk and tilted with the face's top; none where the bank's line folds by the inside of a bend tighter than it),
freeform, two rocks at each end where its face is half its height, one at its foot and one on the bank a little on (`cliff_ends`:
Attila's `attila_rock_01/03/04`, 5 to 6 m; none in open water), and no reeds, stones, rocks or decals on that bank. A cliff is parted
round a bridge over its river (a kit bridge's footprint, a road bridge's deck, across the water and 15 m onto either bank) and stays 8
m clear of it (a part shorter than 12 m left out), its ground as well as its pieces, its face falling to the water there over its ramp.
Rome 2 and Thrones of Britannia have no pieces or end rocks listed: the ground is raised alone. `river_cliffs
none|outer|left|right|both`, `river_cliff <point>|all none|left|right|both|outer|river`, `river_cliff list` (its stretches).
