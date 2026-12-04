# Tile tool: New tile and tile links

## New tile

(`wce_tile::new_tile`, `new_tile_dialog.rs`; the review of TEd's New Tile in
[plans/workflow_review.md](../../plans/workflow_review.md)): **File > New tile...** asks for a name (no spaces, lower-cased), the size
(1..64 cells a side, default 8), the terrain height (default 10, in the height map's units as TEd's: wce shows 5 m) and the density
(32, 64 or 128; above 16 cells a side it drops to 32 unless chosen), shows the files' size, and writes a **project** at once: the entry
`terrain/tiles/battle/_tile_database/TILES/assembly_kit_<name>.xml` (tile set `assembly_kit`, variation `battlefield`, TEd's flags,
texture groups and colour, min_height = the height, scale 50) and in `terrain/tiles/battle/assembly_kit/<name>/battlefield` `tile.wce`
(empty), a flat `height_map_0.png`, `blend_map.tif` (all the first texture group) and `ground_type_map.png`, each `(cells + 2) *
density` pixels a side; then it opens. A name a project, the kit's raw_data or its working_data already has is refused.
`tile_database.bin` is not touched (the export compiles it from the entries). Command `new_tile <name> [x] [y] [height] [density]`.
**The height range follows the terrain**: the heights are kept in metres, so the brushes are not held to the entry's range; a save that
writes the height map fits min_height / scale to its lowest and highest samples as TEd does (a flat map: scale 50; kept when within
half a step of the old range, so an unedited map keeps its numbers) and writes them into the entry next to the saved tile (the message
says the new range). Only a folder the entry points to (its location and the variation) gets the range: saved into another one
(`save_to <folder>`, a tile without an entry) the heights keep the range they are stored with unless they left it, no entry is written,
and the message says the folder opens again without its height range, size and colour. File > Save as is off for a tile
(`Document::save_as_blocked`); a copy as another tile in a `battle/<set>/<name>/<variation>` folder of the projects is **File > Save
tile as...** (a new tile with its own entry; `TileDocument::save_as_new_tile`).

## Tile links

(Phase 6a; `docs/re/tile_links.md`; each change one undo entry, `TileDocument::set_links`): the Tile panel's *Tile links* section is a
map of the entry's link targets and rules (`links_editor.rs`: the tile's cells, the ring of neighbours' cells round them, a colour per
link set; a click picks a link and moves the view along to its cell, at the height, angle and distance it had, or adds a target on the
tile and a rule around it; a right click removes one) and *show on the ground* draws the cells they name coloured by link set. The
tiles that can follow are looked for in the tile's own database over the projects', the kits' and the packs', mods included. Commands:
`tile_links [on|off]` (no argument: log them); tests `assert_links <targets> <rules> [drawn 0|1]`, `assert_link_cell <x> <y> <x0 m> <z0
m>`.
