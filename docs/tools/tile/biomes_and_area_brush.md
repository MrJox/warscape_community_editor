# Tile tool: Biomes and the area brush

## Biomes

(`wce_tile::biomes`, `tile_document/biomes.rs`, `biomes_panel.rs` in the Inspector: the Create panel's Vegetation > Biomes entries (an
area drawn at once, its points clicked or painted with the area brush below), a selected area's *Edit its biome*; `biome_area`,
`biome_brush`, `biomes_wait`; [plans/auto_detail.md](../../plans/auto_detail.md), C): a biome is trees, undergrowth and rocks (a set or
keys each), their densities, an edge band (smaller, sparser trees and denser undergrowth towards the boundary) and texture rules. An
area of one is a vegetation exclusion polygon with `wce_biome` and `wce_biome_seed` (TEd and BOB get the plain polygon, so the game's
procedural trees give way there); a plain vegetation exclusion polygon (no biome) inside an area is a clearing: the area's contents
give way inside it too; its contents are made live off the editor's thread, drawn locked (each area's again only when its own
inputs change: its points, biome and seed, the heights under it, the buildings near it, the roads, the sets; an edit elsewhere leaves
its contents and entities as they are), and written by the exports in a layer `WCE biomes`; its texture rules go into the texture
rules' layer, inside the area only. The tile keeps the biomes its areas use in `biomes.wce` beside `tile.wce`; presets are files in the
projects' `raw_data/art/biomes`. A biome's contents are laid by `wce_tile::layers` (its trees, undergrowth and rocks are its three
standard layers); shore biomes have layers of their own (the water's section below, *Shore biomes*).

An area made again swaps in the scene only what differs (`tile_document/generated.rs`, `Tile::show_parts`): an item with the same text
and place on the same slope keeps its entities, the others go in one pass, so a stroke on a large wood costs what it adds and takes
away ([performance.md](../../performance.md)). What an edit puts where nothing stood pops in (`tile_document/pop_in.rs`): it grows from
almost nothing to a tenth over its size and settles at it, in about 0.4 s, each plant a moment after another. Plants that only follow
the ground, and those of a tile just opened, do not.

An edit of the Inspector's settings goes to the tile once no field is being edited (a drag is one undo entry), when the tile keeps a
biome of that name: its areas and waters follow, and it is saved with the tile. A biome the tile does not keep stays a draft until it is
drawn, given to an area or a water, or saved as a preset. `biomes set <field> <value>` edits the draft the same way (a `<BIOME>`
attribute: `trees`, `undergrowth`, `rocks` as `set:<name>` or `keys:<key> <key>...`; `tree_density`, `undergrowth_density`,
`rock_density`, `tree_spacing`, `edge`, `edge_tree_scale`, `edge_tree_density`, `edge_undergrowth`; the size ranges `tree_scale`,
`undergrowth_scale`, `rock_scale` and a shore biome's `ford_stone_scale`, `rapids_scale`, `falls_rock_scale`, `end_rock_scale` as
`<smallest> <largest>`).

The rocks' sizes (the advanced view's *Rock sizes*, `rock_scale`, 1 by default and then not written) are written as each rock's
building scale, and only when it is not 1; the game draws it with twdll's building scale (`twdll.battle.EnableBuildingScale`,
[plans/building_scale.md](../../plans/building_scale.md)). They need the game's *Enable non-vanilla features* setting
([editor.md](../../editor.md)): without it the row is hidden and the rocks are generated at scale 1, the biome keeping its sizes. A size
changes only the rocks' sizes, not where they stand. Shore biomes' buildings take their sizes the same way
([shores.md](shores.md)).

## Area brush

(`tile_document/area_brush.rs`, `area_brush.rs`; `area_brush <paint|points>`, `area_brush reshape <on|off>`, `area_brush <add|erase>
<radius> <x z>...`): every closed polygon (the filled types: AI hints, capture location boundaries of a free shape, civilian deployment
zones, deployment regions, EF polygons, go and no-go regions, lite building zones, siege AI Boundaries, vegetation exclusion polygons,
zones, biome areas; not a siege AI node's Bounding Box, a rectangle, nor a capture location's circle or square) can be painted instead
of clicked. While one is drawn, the Inspector's *Draw by* says *Click points* or *Paint* (kept for every type) and the radius;
painting, a left drag grows the area of that type under the mouse (a biome's: only biome areas; a holder's shape: only in that holder),
or makes a new one with the draft's values (its seeds rolled again for the next), and Ctrl + drag takes away; Esc or Enter stops. A
selected closed polygon's **Paint its shape** (the Inspector's Shape section; Esc turns it off) grows or cuts that one. While a stroke
goes, the area as it will be is shown filled and outlined on the ground. Each stroke is one undo entry; what a cut leaves in pieces
becomes as many polygons, copies of the first (the same type, values and holder; a value whose name ends in `seed` told apart), and an
area cut away entirely goes. The outline is made on a grid of a quarter of the radius (0.5 to 4 m) and simplified.
