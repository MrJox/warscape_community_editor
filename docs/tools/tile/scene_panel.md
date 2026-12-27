# Tile tool: Scene panel

## Scene panel

(Phase 1, the layer tree laid out like TEd's Scene tab; its rows are `wce_editor::scene_tree`, shared with the Terrain tool): a name,
then at the right edge the **type's icon** (`entity_types.rs`; the types and what the editor does with each are in
[tile_entity_types.md](../../tile_entity_types.md)), **where it is exported** (the export type of the nearest layer above that is not
Normal, dimmed when inherited, red when Don't Export; a click on a layer's sets it), an **eye** (`OIF_VISIBLE`) and a **cursor arrow**
(`OIF_ACTIVE`, selectable), greyed when off (dimmer when only a layer above is off). The name filter keeps what matches with everything
below it (closed as it was left) and opens the layers above it. Opening a tile brings the Scene tree to the front. Beside the name
filter, the **types' filter** (a funnel, gold with the count while some types are hidden) opens the types on the tile with their icons
and counts (right click: that type alone, again: all; All / None; `tile_type`): a type turned off is neither listed nor shown (a view
setting of this tool, not a flag of the file). A hidden layer hides everything below it (models, markers, polygon outlines; it is still
exported); a locked one cannot be picked with the mouse or moved with the gizmo. Click selects (Ctrl toggles, Shift extends) and brings
the Inspector to the front; the arrow keys, while the panel has the keyboard, move through it as a tree view's: Up / Down the row above
or below (Shift extends from the anchor), Right opens a layer and goes into an open one, Left closes an open one and goes to the layer
holding anything else (Dear ImGui's own keyboard navigation is off in the panel): what was being placed or painted stops (a brush mode
goes back to Select) and a line being drawn is finished with the points it has (with fewer than two it is dropped), the pick staying
selected (`tree_pick`; `draw_point` adds a point to a line, as a click on the ground). F2 or the right-click menu renames (Esc
cancels); a double click makes a layer the working layer (TEd's) and frames anything else in the viewport; a click leaves the keyboard
with the tree (Up / Down), the Inspector's tab only coming to the front, Del deletes (a confirmation above 200 elements), Ctrl+G groups
the selection into a new instance group (`UserInstanceGroup`, TEd's group, at the centre of the items, which keep their place in the
world) in the **working layer**, Ctrl+U takes the selected instance groups apart into the working layer (groups only, not layers),
*Group into a new layer* is in the right-click menu, drag and drop moves into a layer (middle of a row) or in front of / behind a row
(top / bottom quarter) keeping the world positions, the right-click menu has New layer inside, Group, Move selection here, Rename,
Duplicate, Delete, Hide / Show, Lock / Unlock and Export (TEd's Export, Don't Export, Export Separately, Escalation 1..3; also a combo
in the Inspector). Every action is one undo entry (text splices); open layers are remembered by their name path.

The **working layer** (TEd's): a layer set with *Set as the working layer* (right click; `tile_working_layer`), marked with a pen and
shown above the tree, takes every new item: placed buildings, drawn polygons, groups and ungrouped items; without one they go to the
root (on the Prefab tool's stage, to the prefab's group, which is the working layer by default: the root never is there, and nothing
goes outside the group). It is kept by its name path for the session (a rename keeps it; a move or a delete clears it).

Layer commands: `tile_flag`, `tile_new_layer`, `tile_rename`, `tile_move_to <what> <layer> [before <x>]`, `tile_group`, `tile_delete`,
`tile_duplicate_layer`, `tile_export_type`, `tile_select_layer`, `tile_select_in <layer> <type> [frame|click]`, `tile_tree`; tests
`assert_flag`, `assert_shown`, `assert_selectable`, `assert_layer <path> children|exists|export|child ...`, `assert_selection_names`,
`assert_cam_same` / `assert_cam_moved` (after `cam_mark`), `gizmo_drag`. A layer is named by its path from the scene graph
(`Walls/Standard_Walls`), `#n` is an element index, `selected` the selection.

The Inspector shows visible / selectable check boxes for layers and instances and **position (world, m)** (TEd's X / Y / Z fields).

With **several items selected** (`Document::inspect_many`, `TileDocument::inspect_elements`) it shows how many there are of each type
and the properties all of them have (the same attribute of the same kind, shown for each by its rules), but their place (position,
orientation, scale) and name; a value they do not share is marked in the warning colour and shows the first item's. An edit sets it on
all of them as one undo entry (a drag merges; elements lacking the attribute get it in a text splice first); the flags and seasons
change only the box clicked, each element keeping its others. `tile_set_common <attribute> <value>` does it from a script.

The gizmo works with the mouse (ImGuizmo's `CanActivate` is told the viewport's button may be the hovered item), handles are 60 %
larger, and while a gizmo is shown a left drag that misses it does not orbit (Alt + left or the right button do).
