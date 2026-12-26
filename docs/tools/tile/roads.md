# Tile tool: Procedural roads

## Procedural roads

(`WceRoadSpline`, Create panel with the roads; `wce_tile::roads`, `tile_document/roads.rs`;
[plans/procedural_roads.md](../../plans/procedural_roads.md)): a line whose road is generated: the ground under it smoothed to a
maximum grade, banks that widen to hold a maximum side slope, a texture and a ground type, each in a layer the road owns, made again
when the road or the ground under it changes; its road type's pieces laid along it, end to end, bent to it by overrides
(`wce_tile::road_layout`: straights, curves, a corner on each sharp point, `road_sharp` or the selected point's *sharp corner* checkbox
(the Inspector, a point picked), an end piece on each free end, fences along either side and round its corners and junctions when
`road_fences` asks for them, of the kind `road_fence_type` picks (the type's `fence` or a named one, from `road_fences.toml` in the
settings folder, which the user edits to add fences without a rebuild; a point's `road_fence` wins), joiners on the joints between them
(a fence piece's `joiner` group, or `road_fence_joiners`; `road_fence_joiner_ends`), tilted to the ground, `road_fence_damage` of them
destroyed; a point's own `road_width` narrowing or widening the road to it from its neighbours; a road's end within 8 m of another road
is taken onto it and makes a T junction there, two roads crossing an X junction), **snapped to the tile's road links** while drawn or a
point dragged (the snap chip's *snap roads to road links*, on by default; `snap roads on|off`; `draw_point` too): within 12 m (or the
snap tolerance) a point goes onto the middle of the tile edge its entry's rules say a road set's tile (`roads`, `roads_stone`,
`roads_mountain`) must be past (`Tile::road_link_points`), so the road meets the next tile's; the links show as cyan rings while a road
is drawn or selected, fords over water less than 0.75 m deep (the road on the bed, the terrain's heights left alone, ford pieces), and
bridges over deeper water (their deck `road_bridge_clearance` over it, the road climbing to it) and over drops, generated too: a kit
bridge (`road_bridge`: wood or stone) bent along the road, widened to it, its posts down to the ground (`wce_walls::bridge`); an export
makes them as walls are made, into the same packs. Generated wall and bridge pieces carry their bases' collapse animations, warped as
their meshes are (`mesh::warp_collapse`); a wall's or a road's **Destruction (preview)** row (`destruction_preview`, 0 to 3, the
editor's only: the exports do not read it) shows its pieces at that level, raising it plays their collapses as a building's level does
(`Tile::show_generated`, collapse.rs; a wall's pieces are made with every level from the first time it is above 0, before that with
their intact meshes alone, and draw nothing while the new ones load). Each bridge and ford gets an `AIH_BRIDGE_CROSSING` hint in an
export, as vanilla's crossings have; `tile_export_text <file>` writes the scene as an export reads it. Roads and walls are made off the
editor's thread (`tile_document/jobs.rs`), put in place when they are done; `tile_wait_jobs` waits for them (scripts), and an export
waits for the roads. TEd never sees the element; an export writes the terrain it makes and its instances as the layer *WCE procedural
roads*. **Road pieces** (`wce_tile::road_pieces`, being redesigned): prefabs in the projects' `art/prefabs/roads_proc/<type>/`, keyed
`road_<type>_<piece>`; the placeholders of `roads_proc/base/` (guides only) are written when the prefab library is first scanned for a
game, where missing or an older generation nobody edited (`wce_generated`), and so are the first road types, `roads_proc/dirt` and its
one-lane `roads_proc/dirt_track` (`wce_tile::road_dirt`; the Inspector's road type row lists the library's types and puts the road at
the chosen one's width), made of the kit's road decals when its `global_dirt_road_*` prefabs have them or the game's packs do
(`road_dirt::game_has_decals`: Thrones of Britannia's kit has no prefabs, its packs have every decal). A piece marks its road with
`WceRoadGuide` lines (`guide_role` centre, edge, verge or port), shown on the Prefab tool's stage only and dropped by every save for
TEd; a part's own `road_anchor` (surface, edge, verge, fixed) overrides where it stands.

The tile generator lays roads too, routed from a road tile's links over the ground it makes ([tile_generator.md](tile_generator.md),
its `roads` stage).
