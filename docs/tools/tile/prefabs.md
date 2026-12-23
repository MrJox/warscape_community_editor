# Tile tool: Prefabs in tiles

## Prefabs

(`prefab_panel.rs`, `wce_tile::prefabs`): TEd's saved groups, `<kit raw_data>/art/prefabs/**.xml` (an `INSTANCE_SELECTION` holding one
`UserInstanceGroup`) of the kits the Tiles panel lists and of the tile's kit, after the Tile settings' **prefab folders** (a collection
kept elsewhere, like a checkout of a prefab repository; new prefabs go into the first one; the panel's *Add a prefab folder...* adds
one). The library is read again for another tile and after the settings change.

A reference to a prefab (`wce_prefab`) is a copy of it: a *Prefab* row in the tree, which opens like a group (a click on one of its
items there opens the copy for overrides); in the viewport a click on its contents selects the copy. A selected group, layer or copy is
outlined (and framed, F) by the items below it (`Document::outline_items`, `Editor::selection_entities`). The copies stay in tile.ted
as TEd's groups (linked copies, not references: the memory a copy takes is its text, as before). Prefabs are placed from the Create
panel (`prefab_place` places one at a point or the view's centre) as references (above).

The editor's prefabs are `<key>.wce` in the projects' `raw_data/art/prefabs` (a superset of TEd's file, its root marked, references
inside kept without contents); a `.wce` takes the place of the kit's `.xml` of the same key. An edit (in the **Prefab tool**,
[tools/prefab.md](../prefab.md)) is saved there, never in the kit (the first time, a `.wce` is made from the kit's file); *Save prefab
for Assembly Kit* (`prefab_save_kit <key>`) writes TEd's `.xml` into the kit's `art/prefabs`, the prefabs in it baked. A group only
named after a prefab is a plain group (it becomes a reference when its contents are the prefab's, below).

Three Kingdoms' prefabs come from the packs (`prefabs/<key>.bmd`, `three_kingdoms::prefabs`): converted into the cache as
`three_kingdoms/<key>` (the default variant, the prefabs they place inlined), again when the mounted packs' prefabs change. Their edits
are not written back into the packs' form yet.

## Copies into references

(`wce_tile::prefab_refs`): an instance group named after a prefab (its key, case aside) whose contents are exactly that prefab's (every
element, attribute and value, positions within 0.1 across, `prefab_refs::POSITION_TOLERANCE`, the drift of TEd's copies, and polygons'
`area` left out, the flat area of their points that follows that drift; whatever the group's own place and turn; the height of what
stands on the terrain, Landscape: Above items and such a polygon's points, is not compared, a copy on other ground being still the
prefab's; tile.wce keeps every value that differs from the prefab's text, those heights and that drift included, as overrides, so a
reference filled in again is byte for byte what the tile had: TEd and the game draw a landscape item at its file's height,
`prefab_refs::saved_overrides`) becomes a reference to it when a tile opens from the Assembly Kit (outermost copies first; it opens
unmodified), and again with *Turn copies of prefabs into references* in the Tile panel's Debug section (`prefab_recognise`, one undo
entry); groups named after a prefab that differ from it stay plain groups (counted in the log).

## Overrides

what a reference's items differ by from its prefab's, values only. A click on an item of a selected copy **opens** it (`opened_copy`:
its items are listed in the Scene tree and selected; it closes when the selection leaves it), and what is edited there is an override,
found when the tile is saved and kept in tile.wce as `<WceOverrides><WceOverride path element attr value/></WceOverrides>` after the
reference's empty `children` (`path`: the element indices down from the contents' top); filling the reference in applies them (one that
no longer fits its prefab is left out, logged), *Save for Assembly Kit* bakes them, and a save in the Prefab tool keeps the references'
overrides on top of the new contents. The Inspector marks an overridden value's label in the warning colour (its tooltip: the prefab's
value; `Inspector::mark_fields`) with *Revert to the prefab's values*, and a reference shows how many it has (*Revert all overrides*);
both buttons are always there, greyed out when there is nothing to revert. In the Scene tree an item that overrides is in the warning
colour, marked *(override)*, and the reference and the groups in it show how many of their items do. Adding, taking away, moving or
grouping items inside a reference is refused (`TileDocument::check_structure`; Open in Prefab tool or Unpack prefab for that); a
reference whose items still differ by more keeps its own contents in tile.wce.

On a copy, *Open in Prefab tool* (also in its Inspector; `prefab_open_in_tool`) opens its prefab on the Prefab tool's stage
(docs/plans/prefab_tool.md), where a save writes the prefab (its contents and its height layer) and gives every copy in the open tiles
the new contents (one undo entry per tile); *Unpack prefab* renames it `<key> (unpacked)` and drops its reference: a plain group with
the contents it has. *Save as prefab...* on an instance group writes it as
`<projects>/assembly_kit/raw_data/art/prefabs/<folder>/<name>.wce` and makes the group a reference to it. Commands `prefab_list`,
`prefab_rescan`, `prefab_place`, `prefab_open_in_tool`, `prefab_unpack`, `prefab_save`; the Prefab tool's `prefab_tool_open`,
`prefab_tool_new`, `prefab_tool_save`, `prefab_tool_revert`, `prefab_tool_save_kit`, `prefab_tool_close`.
