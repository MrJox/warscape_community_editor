# Prefab tool (`wce_tile_tool::PrefabTool`)

Behind the `prefab` feature (on by default and in releases; it needs `tile`); the plan and its decisions are
[plans/prefab_tool.md](../plans/prefab_tool.md). A Tile tool in its prefab profile: a prefab opens on a flat **stage** tile of its own
(`wce_tile::prefab_stage`), with the Tile tool's Scene panel, Inspector, gizmo, Create panel and keys, but no Tile panel, tile browser,
minimap or texture painting. A prefab is the editor's `<key>.wce` in the projects' `art/prefabs` (the kits' prefabs are read as well);
it has a **height layer** TEd's prefabs lack, the stage's `Prefab ground` layer, shaped with the Sculpt modes (the Ground brush paints
its footprint). Save (Ctrl+S, File > Save) writes the prefab, never the stage's tile; File > Revert reads the prefab again; File >
Export > For Assembly Kit (`prefab_save_kit`) writes TEd's copy. The prefab's own group is its origin, what a tile places at the mouse:
it is not moved or turned (its contents are), and a large cross on the stage's ground through it, red along its x and blue along its z,
shows where it is (`TileDocument::show_stage_cross`). While the stage shows, the tiles are hidden; the Tile tool, activated, puts them
back. A prefab is not autosaved.

**Prefabs panel** (the Prefab tool's library, `prefab_tool.rs`): by folder as the Create panel lists it, a search, and as the Create
panel a **list or a grid of pictures** (`TileSettings::prefab_grid`, `prefab_tool_grid on|off`): each prefab's thumbnail (the Create
panel's, one cache: `prefab|<key>`, `TileTool::prefab_thumbnail`) over its name, green for the projects', lit while on the stage; a
double click opens it, a right click has Open, Duplicate..., Rename..., Delete.... One toolbar row above it: **New prefab...** and
**Port Assembly Kit prefabs...** (icons; each asks in a modal dialog, as Duplicate, Rename and Delete do), the list / grid switch and
the search; the stage's prefab is saved (Ctrl+S), reverted, saved as a new one (File > Save prefab as...) and exported (File > Export >
For Assembly Kit) from the File menu, and with no prefab on the stage the viewport says so. Missing thumbnails are made while a prefab
is on the stage (drawing one needs a tile document); the ones made before show either way. **Port Assembly Kit prefabs...**
(`prefab_port_kits [--dry-run]`, `PrefabLibrary::port_kits`) moves the kits' prefabs to the editor's system so they can be shared with
the art resources: each kit prefab the projects have no `.wce` of gets one in the projects' `art/prefabs` (the art resources' working
tree), at its kit folder, as the first save of an edit makes it; the groups in it that are exact copies of another prefab (TEd saves
them as plain groups) become references to it, as opening a tile from the kit does; each one is scanned again and must give the same
items as the kit's file (else its `.wce` is removed and the failure listed); the kit's files are not touched, a prefab the projects
have is left as it is, a key in two kits is the first one's. Attila's kit (2026-11-16): 331 prefabs, 8 of them with references, 12 MB;
a second run ports nothing.
