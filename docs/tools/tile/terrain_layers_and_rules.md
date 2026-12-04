# Tile tool: Terrain layers and texture rules

## Terrain layers

(`wce_tile::terrain_layers`, the Tile panel's section, `terrain_layer`; [plans/procedural_roads.md](../../plans/procedural_roads.md)):
height, texture and ground type maps made by composition, as the newer Terry's. What is painted goes into the working layer, whatever
the tool, and the base stays as it was. They live in `terrain_layers.wcl` beside the tile; the tile's maps hold what they make, which
is what Save for Assembly Kit writes. A layer can export only with a scene layer ("Exports with"; the scene layer gets a
`wce_layer_id`): Save for Assembly Kit and the game export (`TileProject::export_maps`, through `save_exported_with`) leave it out
while that layer is "Don't Export". An escalation layer has no terrain of its own (its BMD holds buildings, props, effects, capture
points, no-go regions and zones), so a layer depending on one exports with the tile at every level, and the panel says so. A hidden
working layer takes the paint without showing it, and the panel warns. Everything undoes, the stack's own changes too. In a combined
project (below) a layer belongs to some variations (all by default): each layer's variations button, **New layer for...**, the dimming
and the warning follow the variations shown; a layer exporting with a scene layer belongs where that layer does. The file's format:
[formats/tile_wce.md](../../formats/tile_wce.md).

## Texture rules

(`wce_tile::texture_rules`, `tile_document/texture_rules.rs`, `texture_rules_panel.rs` in the Inspector: the Tile panel's Terrain
layers > Blend row "Texture rules" (over the base, under the user's layers; "+ Texture rules" adds the built-in Default), or Paint
mode's *Texture rules...*; `texture_rules <off | load <preset> | file <path> | window | area <rule> | wait>`;
[plans/auto_detail.md](../../plans/auto_detail.md)): textures laid by the terrain. A rule puts a texture group (several names separated
by `|`, the first the tile has) and variation where its conditions hold: height, slope, hollows and ridges, distance to water (rivers,
lakes' water planes, and the sea under 0 m on a coastal tile set's tile only, `Tile::has_sea` as the minimap and the radar: elsewhere
the game leaves that ground dry though the viewport's sea plane covers it; a tile with none of them is endlessly far from water, so a
Water range with an upper end lays nothing there, and the condition says so), procedural roads and real buildings, and where rain water
runs (*Water flow*, 0 .. 1, worked out from the heights), each a range with soft ends, edges moved by noise. Later rules go over
earlier ones, and only over the tile's **main ground** (the texture group most of its base blend map is): what the tile's own painting
holds in other textures stays (a kit tile's artist's work). They make one blend layer owned by them that lies **under** the user's
layers (hand paint goes over it; painting with no working layer goes into a `Painted` layer), made again off the editor's thread when
the terrain, the scene or the rules change. The tile keeps its rules in `texture_rules.wce` beside `tile.wce`; presets are files in the
projects' `raw_data/art/texture_rule_sets` (the built-in `Default`: mud by the water and in hollows, worn ground by roads and
buildings, silt where water runs, rock on slopes). The selected rule's area can be outlined in the viewport. The texture rules and a
biome show in the Inspector (one at a time, until something else is selected or made; a biome's own area keeps its biome), laying first
(Draw an area or the brush), then the settings. They (`styled.rs`) show **Simple** (named choices: a condition's Flat / Gentle / Steep
/ Cliffs, a strength's Faint ... Full, the edges' Clean ... Very patchy) or **Advanced** (every number), in a label column and a value
column that keep their places; a condition is a check box and a bar that draws the weight it gives (its fades as ramps; drag an end,
onto the bar's end for no limit, Shift + drag for its softness); the texture is picked from the tile's groups' and variations'
swatches. Keys a biome grows (when not a set) are picked from the game's own (`key_picker.rs`): shown as their thumbnails (a key the
game's files lack framed red), a click takes one out, the + cell opens a searchable grid of the kind's keys (buildings by category too)
where a click adds or takes out one.
