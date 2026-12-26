# LODs of models (Unit and Tile tools)

Makes the lower levels of detail of a `.rigid_model_v2`. `wce_lod` does the work (no UI), `wce_editor::lods_window` is the window both
tools open. How the method was chosen and measured: [plans/lod_generation.md](../plans/lod_generation.md).

## The window

Right-click a mesh in the Unit tool's Structure panel, or a selected building or prop in the Tile tool, > *Generate LODs...*. The Unit
tool pins the mesh so that the previewed soldier wears it; the Tile tool offers every piece of the selection.

- **The table**: per LOD what the file has now (triangles, a copy of the LOD before, or none), a tick to make it, the triangles aimed
  at and the distance up to which it shows. Missing LODs and copies are ticked. LOD 0 never changes, nor do the LODs that are not
  ticked.
- **Type** (from the path): how far each LOD goes down, as the game's own models of the type (`Kind::shares`).
- **Detail** scales every target. **Silhouette** (Strict, Normal, Off): how much outline change and holes are allowed.
- **Inner faces** (Keep, Drop linings, Linings and caps): what the far LODs do without. Advanced: from which LOD.
- **Advanced**: each LOD's share and distance; per mesh Simplify, Keep as it is, or Gone from LOD n.
- **Show** draws the model at one LOD in the viewport whatever the distance (`RenderSettings::shown_lod`).
- **Build** writes the model into the project's loose folder and the viewport shows it at once (`ModelCache::replace_file`). **Revert**
  puts back what was there before the first build of the session: the older loose copy, or none.

After a build a check mark means the limits are met; a warning sign that they are not, with the outline change and holes in its
tooltip.

Command: `lods open|model|tick|set|lod|mesh|show|build|wait|revert|info|close` (`help lods`); `tile_lods` opens it on the Tile tool's
selection.

## The generator

- All drawn meshes of LOD 0 are joined, then edges collapse **onto existing vertices**, so every vertex kept is one of LOD 0's: normal,
  tangent, UVs, bones and weights to the bit (`simplify.rs`). Seams, hard edges and open borders move only along themselves.
- Each LOD is made from LOD 0. It is drawn in 14 directions with back faces culled and compared with LOD 0 (`view.rs`); past the limits
  (2 / 4 / 8 / 12 % at LOD 1 to 4, half with Strict) it gets more triangles, up to three times the target and never more than the LOD
  before.
- **Inner faces** (`inner.rs`): the mesh is split into smooth patches; a patch is inner when few rays from its front leave the model.
  The cutoffs are the game's own (`Kind::inner_cutoff`). A side view must not miss it: clothes, armour and cloaks may lose what the
  wearer fills, helmets less; buildings, ships and siege gear only what is seen from nowhere. Units from LOD 2, all else from LOD 3.
- **Caps** are patches that face up or down (a trouser waist). The game's LODs drop only about a third of them, so they stay by
  default.

## Refused

Trees, grass and campaign vegetation (their leaves are cards the shader expands), and models with simulated cloth or ropes: none of the
game's 193 has LODs either.

## Checks

`cargo test -p wce_lod` (made-up meshes). `cargo run --release -p wce_lod --example lod_check -- <game folder> [every nth] [path
filter]` makes the game's own models' LODs again: the file round-trips byte for byte, LOD 0 is unchanged, every vertex is LOD 0's, no
LOD has more triangles than the one before, a second run gives the same bytes.
