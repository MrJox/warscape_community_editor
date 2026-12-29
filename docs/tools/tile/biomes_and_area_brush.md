# Tile tool: Biomes and the area brush

## Biomes

(`wce_tile::biomes`, `tile_document/biomes.rs`, `biomes_panel.rs` in the Inspector: the Create panel's Vegetation > Biomes entries (an
area drawn at once, its points clicked or painted with the area brush below), a selected area's *Edit its biome*; `biome_area`,
`biome_brush`, `biomes_wait`; [plans/auto_detail.md](../../plans/auto_detail.md), C): a biome is trees, undergrowth and rocks (a set or
keys each), their densities, an edge band (smaller, sparser trees and denser undergrowth towards the boundary) and texture rules. An
area of one is a vegetation exclusion polygon with `wce_biome` and `wce_biome_seed` (TEd and BOB get the plain polygon, so the game's
procedural trees give way there); a plain vegetation exclusion polygon (no biome) inside an area is a clearing: the area's contents
give way inside it too, unless its biome's `exclude_zones` is off; its contents are made live off the editor's thread, drawn locked (each area's again only when its own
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

### Painting a biome

(`wce_tile::biome_mask`, `tile_document/biome_paint.rs`; `biome_brush`, `biome_soften`, `biome_objects`;
[plans/biome_painting.md](../../plans/biome_painting.md)): a biome is painted with a soft brush, its plants and textures showing while the
stroke goes. *Radius*, *Softness* (how much of the radius is falloff; the viewport's inner ring is where it starts) and *Strength* (how
fast it paints, 0.5 at first). A left drag adds to the biome area under the mouse, whatever its biome, or makes a new one; Ctrl + drag takes away; Esc
gives the stroke up. Each stroke is one undo entry.

The brush works as a spray can (`biome_mask::Spray`, `TileTool::spray_biome`): for as long as it is held, moved or not, it adds to the
density under it, 6 times the biome's own a second at strength 1. A quick sweep leaves gaps, going over them again in the same stroke
or another fills them, up to three times the biome's density (its rocks only to their own). Ctrl + drag takes away as fast.

What stands stays: a plant comes when its own place gets dense enough, and neither goes, moves nor changes size while the brush goes
on. Everything that could ever stand there is settled first, at the most density (which trees find room among each other, which plants
gather at which rock), and the density only says which of it does (`layers::lay_painted`).

What is painted is that density, 0 to 3, on a grid of 2 m, kept on the area as `wce_biome_mask`
([tile_wce.md](../../formats/tile_wce.md)). It has no edge band: a border that moves with the brush would change the plants along it,
and the brush's falloff thins the wood there. Areas painted before 2026-12-29, and polygons softened, have a **cover** instead: 0 to 1,
up to 0.35 the biome thinning out to nothing, its trees before its bushes, from there to 1 its edge band. They stay as they were until
they are painted on: they then become a density, all of them, and their contents change once.

The area's polygon runs round all of it with a few metres to spare, so every plant is inside the exclusion the game and BOB see; what a
cut leaves in pieces becomes as many areas, with the same seed, so that nothing in them changes. The strength follows the polygon when
it is moved, turned or scaled; when its points are edited by hand the area is that polygon, with its edge band, until it is painted
again.

The textures follow a cover: a density's is full where the biome has its own density or more, past the biome's `edge` from the border
(`StrengthMask::to_cover`), so sparse woods keep some of the ground they stand on. Their edge is broken into patches by noise, reaching
into hollows and stopping short on humps (`texture_rules::PaintedMask`).

An area drawn as a polygon stays one until it is painted on, or **Soften its edge** (its middle stays as it is). **Make objects** puts an
area's trees, plants and rocks into a new layer as ordinary objects, to be edited one by one, and nothing is generated in the area any more
(`wce_biome_objects`); the area stays for its textures and its exclusion. *Generate again* undoes that but leaves the objects. A stroke
over such an area makes another area.

A painted area is made in blocks of 48 m, so a stroke remakes only those it reaches, off the editor's thread; while it goes, each job is let
finish before the next one takes the stroke as it is by then. The grass waits for the stroke's end.

An edit of the Inspector's settings goes to the tile once no field is being edited (a drag is one undo entry), when the tile keeps a
biome of that name: its areas and waters follow, and it is saved with the tile. A biome the tile does not keep stays a draft until it is
drawn, given to an area or a water, or saved as a preset. `biomes set <field> <value>` edits the draft the same way (a `<BIOME>`
attribute: `trees`, `bushes`, `undergrowth`, `rocks` as `set:<name>` or `keys:<key> <key>...`; `tree_density`, `bush_density`,
`undergrowth_density`, `rock_density`, `rock_plants`, `tree_spacing`, `bush_spacing`, `edge`, `edge_tree_scale`, `edge_tree_density`,
`edge_bushes`, `edge_undergrowth`; the size ranges `tree_scale`, `bush_scale`, `undergrowth_scale`, `rock_scale`, the shares `rock_sink` and a shore biome's `ford_stone_scale`, `rapids_scale`, `falls_rock_scale`, `end_rock_scale` as
`<smallest> <largest>`).

**What grows** is in four groups, each with its own density, sizes and share of the edge band: trees, bushes, undergrowth (the small plants
of the floor) and rocks. The trees keep `tree_spacing` from each other and the bushes `bush_spacing`; a bush stands under a tree's crown as
well, only 0.8 m off its trunk, and nothing spaces the undergrowth. The brush multiplies every group's own density alike (the rocks' up to
1). A biome made before bushes were a group (2026-12-29) has none, its bushes in its undergrowth, and lays what it did; a tile keeps its own
copy of the biomes it uses, so its areas do not follow the built-in ones.

**Keep out of** water, buildings and exclusion areas (`exclude_water`, `exclude_buildings`, `exclude_zones`; all on for a new biome, the
water off for *Reeds and marsh*).
Water: where the ground is over 5 cm under a river's, a lake's or the sea's surface (`Tile::water_map`, as the roads find it). Buildings:
inside or within 2 m of the box of a building's model as it stands turned, the building splines' too; what counts as one is
`placing::AVOIDED_CATEGORIES` (not rocks and props). Moving a building or the water lays the areas by it again. A biome from before
2026-12-29 (no attribute) grows in the water and keeps off the buildings and the exclusion areas. The roads are kept off always. Exclusion areas: inside the tile's
plain vegetation exclusion polygons. Many kit farms and towns lie whole inside one, where a biome paints nothing until this is off (a
stroke all inside one says so in the status bar).

**Plants around rocks** (`rock_plants`, 0 to 1; `wce_tile::rock_plants`): that share of the undergrowth's plants within 5 m of a rock moves
to its base, fewer the farther they were and fewer on one side of each rock, and another plant grows where it stood
(in a polygon always; under the brush as the place gets denser, all of them at the most); trees, bushes and plants that would stand inside a rock go. The base is
the cut of the rock's model at the ground, as deep as the rock is sunk (`Tile::rock_bases`, its convex hull). Every plant decides from its own place, so an edit moves only
those by it. 0 (a biome without the attribute, and any made before 2026-12-29): everything stands where it falls. The built-in *Broadleaf
wood* and *Pine forest* have 0.75; a tile keeps its own copy of the biomes it uses, so its areas stay as they were until it is raised there.

**Rock depths** (`rock_sink`, two shares of the rock's height over the ground, 0 to 0.8; `0 0`, not varied, by default and then not
written): each rock is sunk by a share of its own between them. It is only a lower position, so the game needs nothing for it.

The rocks' sizes (*Rock sizes*, `rock_scale`, 1, not varied, by default and then not written) are written as each rock's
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
painting (a biome: with its soft brush, above), a left drag grows the area of that type under the mouse (a holder's shape: only in that
holder),
or makes a new one with the draft's values (its seeds rolled again for the next), and Ctrl + drag takes away; Esc or Enter stops. A
selected closed polygon's **Paint its shape** (the Inspector's Shape section; Esc turns it off) grows or cuts that one. While a stroke
goes, the area as it will be is shown filled and outlined on the ground. Each stroke is one undo entry; what a cut leaves in pieces
becomes as many polygons, copies of the first (the same type, values and holder; a value whose name ends in `seed` told apart), and an
area cut away entirely goes. The outline is made on a grid of a quarter of the radius (0.5 to 4 m) and simplified.
