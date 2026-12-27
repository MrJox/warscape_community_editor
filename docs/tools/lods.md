# LODs of models (Unit and Tile tools)

Makes the lower levels of detail of a `.rigid_model_v2`. `wce_lod` does the work (no UI), `wce_editor::lods_window` is the window both
tools open. How the method was chosen and measured: [plans/lod_generation.md](../plans/lod_generation.md).

## The window

Right-click > *Generate LODs...*:

- **Unit tool** (`wce_unit_tool/src/lods.rs`): the part under the cursor in the viewport (the parts worn with it are in the window's
  list too); a row of the Structure panel; a picture of a slot's alternatives, of its wardrobe or of a model or definition field in the
  Inspector; a unit or a definition in Units, which also opens it. A mesh's Inspector has a button as well. Of a
  definition, a slot or a reference the window lists every model below it. The soldiers always wear the model the window is on: its
  slots are pinned, and where a referenced file has several alternatives the seed moves on to one that picks it.
- **Tile tool**: the selected buildings and props, piece by piece.

While it is open it goes on to whatever part, building or prop is selected next (`Editor::follow_lods`), and to a definition that is
opened; with nothing selected it stays where it is.

- **The table**: per LOD what the file has now (triangles, a copy of the LOD before, or none), a tick to make it, the triangles aimed
  at and the distance up to which it shows. Missing LODs and copies are ticked. LOD 0 never changes, nor do the LODs that are not
  ticked.
- **Type** (from the path): how far each LOD goes down, as the game's own models of the type (`Kind::shares`).
- **Detail** scales every target. **Silhouette** (Strict, Normal, Off): how much change of the outline and the look is
  allowed.
- **Inner faces** (Keep, Drop linings, Linings and caps): what the far LODs do without. Advanced: from which LOD.
- **Advanced**: each LOD's share and distance; per mesh Simplify, Keep as it is, or Gone from LOD n.
- **Show** draws the model at one LOD in the viewport whatever the distance (`RenderSettings::lods`, its `one`).
- **Build** writes the model into the project's loose folder and the viewport shows it at once (`ModelCache::replace_file`). **Revert**
  puts back what was there before the first build of the session: the older loose copy, or none.

After a build a check mark means the limits are met; a warning sign that they are not, with the outline change, the holes and how far
off it looks in its tooltip.

Command: `lods open|model|tick|set|lod|mesh|show|build|wait|revert|info|close` (`help lods`); `tile_lods` opens it on the Tile tool's
selection, `unit_lods <path>` on a node's models.

## The generator

- All drawn meshes of LOD 0 are joined, then edges collapse **onto existing vertices**, so every vertex kept is one of LOD 0's: normal,
  tangent, UVs, bones and weights to the bit (`simplify.rs`). Seams, hard edges and open borders move only along themselves; seams may
  be crossed once every other step has become dear.
- Each LOD is made from LOD 0. It is drawn in 14 directions with back faces culled and compared with LOD 0 (`view.rs`); past the limits
  (2 / 4 / 8 / 12 % at LOD 1 to 4, half with Strict) it gets more triangles, up to three times the target and never more than the LOD
  before.
- **Far LODs of what is rigid go by their pictures** (`simplify/far.rs`, `pictures.rs`), unless Inner faces is Keep: buildings, props
  and ship parts from LOD 2; what has bones, siege gear, artillery, weapons, shields and accessories from LOD 3. The first stage stops
  at twice the triangles needed (400 at least); then each step is the one that changes 17 to 34 pictures of 96 by 96 pixels least per
  triangle saved: a collapse, a face or a whole part. The model fills each picture whatever its shape, so a tower's columns count. A
  pixel is wrong by its depth, its shading and its place on the texture; hidden faces cost nothing and go first.
- What stands still may look 1 / 2 / 3 % wrong at LOD 2 / 3 / 4 (half with Strict); past that it gets more triangles, as for the
  outline.
- What stands still is seen and judged from level upwards only, all else from all round; a model that
  breaks into pieces also with the pieces apart, so that the faces between them stay. What bends (skin, animals) and what is worn never
  goes by pictures.
- At the target the first stage alone is tried too, and the better of the two is taken. A building or prop may always have 400
  triangles, if its limits ask for them.
- **Inner faces** (`inner.rs`): the mesh is split into smooth patches; a patch is inner when few rays from its front leave the model.
  The cutoffs are the game's own (`Kind::inner_cutoff`). A side view must not miss it: clothes, armour and cloaks may lose what the
  wearer fills, helmets less, all else only what is seen from nowhere. From LOD 2 on. Not used for LODs that go by their pictures,
  but for caps.
- **Caps** are patches that face up or down (a trouser waist). The game's LODs drop only about a third of them, so they stay by
  default.

## Refused

Trees, grass and campaign vegetation (their leaves are cards the shader expands), and models with simulated cloth or ropes: none of the
game's 193 has LODs either.

## Checks

`cargo test -p wce_lod` (made-up meshes). `cargo run --release -p wce_lod --example lod_check -- <game folder> [every nth] [path
filter]` makes the game's own models' LODs again: the file round-trips byte for byte, LOD 0 is unchanged, every vertex is LOD 0's, no
LOD has more triangles than the one before, a second run gives the same bytes.
