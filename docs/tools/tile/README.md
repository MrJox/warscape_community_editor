# Tile tool (`wce_tile_tool`)

A tile's root is its tile database entry (`_tile_database/TILES/*.xml`, [formats/tile_database.md](../../formats/tile_database.md)): it
names the folder of `tile.ted` (location + variation) and holds the size, colour, ground groups, height / normal parameters and links.
Open one with the **Tiles** panel (the kits' entries from an index, no scan; word filter; double-click opens the first variation, a
button per variation; above the list, **Favourites** (the star at a row's right, `tile_favourite <key>`) and **Recently opened** (the
last 10 tiles opened, with the variation, which a double-click opens again), both of the panel's source and under the same kind and
word filters, kept in `[tools.tile] favourites` / `recent` (`tile_marks` logs them); an exported tile opened into a workspace counts as
the packs'), File > Open tile... (an entry `.xml`, a `tile.ted`), `--tile <target>` or the `tile <target> [variation]` command, where
the target is an entry file, a name (`assembly_kit/osgiliath_test`, or the entry's file name), a variation folder, a tile folder (opens
its first variation) or a `tile.ted`. A folder or `tile.ted` resolves its entry from the path; outside a kit there is none and the tile
opens with a warning and no height scale. While a tile opens, an **Opening tile** modal (`open_progress.rs`, centred) shows the step
and a bar: an open from the panels and menus (Tiles, the tile database, File > Open tile... / Open exported tile..., the Tile panel's
variation chooser) waits until the modal has been drawn (Dear ImGui hides a self-sizing window in the frame it appears), so it is on
screen during the freeze; any new tile document (a command, a prompt, a reload) then shows putting it on the scene, its first frame,
and what still streams in (models, trees, grass, the map context's first ring); it closes once nothing has loaded for 0.3 s (after 120
s at most). Fixed-step runs never draw it (their UI opens still wait a frame). The **Tile** panel shows the entry read-only (colour,
size, flags, ground groups, a variation chooser that opens the other variation in this one's place, the variations' height / normal /
overlap values, links and targets). A `TileDocument` wraps a `TileProject` (the lossless `TedScene` and the `HeightField`), and
everything it does is a `Command` on the document's stack: attribute edits on the scene (moves, rotations, polygon points) merge per
gesture, structural edits (duplicate, delete, add building, polygons, layers) keep whole-document snapshots, and a brush stroke is one
entry however many steps it took. Items are element indices + 1 (item 0 is the terrain), so the shared selection, inspector, gizmo and
history work on them.

## Topics

- [checks.md](checks.md): the Problems check pass, trees outside the exclusions, AI hint checks, platform and wall walk checks.
- [saving_and_launch.md](saving_and_launch.md): where tiles are saved, several Assembly Kits, Launch in game, Fixes, tables in files,
  Changes since saved.
- [terrain_layers_and_rules.md](terrain_layers_and_rules.md): terrain layers and texture rules (conditions, Simple / Advanced views).
- [biomes_and_area_brush.md](biomes_and_area_brush.md): biome areas and painting closed polygons with the area brush.
- [variations.md](variations.md): combined projects of a tile's variations: combine, view, editing, terrain patches, exports, separate.
- [roads.md](roads.md): procedural roads (`WceRoadSpline`).
- [buildings_and_flip.md](buildings_and_flip.md): export as prop, building technology (TEd's Building Settings), Flip and Flip the
  whole tile.
- [new_tile_and_links.md](new_tile_and_links.md): the New tile dialog and the Tile links section.
- [view_ground_and_minimap.md](view_ground_and_minimap.md): what the viewport shows, viewport settings per tile, units (scene vs game),
  contour lines, ground, minimap.
- [editing_and_controls.md](editing_and_controls.md): the table of Tile Studio (legacy) features and where they are in the Tile tool;
  how edits publish.
- [scene_panel.md](scene_panel.md): the Scene panel (layer tree), the working layer, layer commands, the Inspector.
- [placement.md](placement.md): the Create panel, drafts and previews, placement chips, Alt turn / scale, box select, placement rules,
  eyedropper, decal pictures and sizes.
- [holders.md](holders.md): shapes held by a node, edge, zone or capture location; Bounding Box, Boundary, street boundaries, capture
  location presets, deployment polygons.
- [vegetation.md](vegetation.md): the vegetation brush, vegetation sets, procedural trees, grass.
- [rivers.md](rivers.md): splines (rivers, roads), Bake, water, river links, river beds, water checks, profile, widths, generated river
  tiles, joining, crossings, cliff banks.
- [tile_generator.md](tile_generator.md): height patches (`WceHeightPatch`) and the tile generator: profiles, stages (relief,
  features), `tile_gen`, rerolls, its record.
- [shores.md](shores.md): a river's shore by its points, rapids, lakes, shores, shore biomes, lake shores and cliffs, sea coast,
  waterfalls.
- [prefabs.md](prefabs.md): prefabs: the library, references, copies into references, overrides.
- [scripting.md](scripting.md): entry, mouse, coordinate and assert commands; render regression.
- [references_and_measures.md](references_and_measures.md): reference image and screenshot, `ref_human` / `ref_unit`, tape measure,
  angle finder.
- [sight_and_battle_checks.md](sight_and_battle_checks.md): sight points, shooting range and the firing check, battle checks.
