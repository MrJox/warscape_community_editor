# Tile editor tools

Branch `tile-editor-tools` (from master `04e85095`, 2026-11-29). One item per commit, in this order: the small UI changes first,
then the tools, the pinch brush last. Each item: code, its tests where it has logic, a check in the app on a kit tile, a line in
docs/tools/tile/, clippy as CI runs it.

## Status (2026-11-29)

Done: 1 (minimap note), 2 (Areas resets), 3 (hint and boundary colours), 4 (chip pins), 5 (eyedropper), 6 (terrace), 8 (contour
lines), 13 (pinch). Along the way: Shift held smooths (Ctrl + Shift + click the straight stroke), the scene tree header and the
coordinates readout aligned, the sight and battle checks in the game's metres, and the Tile tool's lengths shown in the game's metres
(docs/tools/tile/view_ground_and_minimap.md, *Units*). Left: 7 (decal brush), 9 (command palette), 10 (x-ray), 11 (cutaway), 12
(settle).

Dropped: a **soften brush** for ground paint exists already (the *Blur* paint mode, TEd's 5 x 5 Gaussian, and the *Smooth
textures* tool, `PaintMode::Blur` / `PaintMode::Smooth` in `wce_tile/src/blend_field.rs`).

## 1. Minimap: no text line at the top

`minimap_panel.rs` `draw()` draws `self.note` as a disabled text line over the image, taking height from the map. Remove the line;
keep `note` for the `minimap` command's status (and as the base chip's tooltip, so "baking...", "no height map" and the like are
still found). "Open a tile first." stays.

## 2. Areas popup: the reset button

`areas_chip.rs` `draw_areas_popup` has one text `small_button("Reset##areas")`. Make it the editor's reset style: the `UNDO_2` icon
small button with a tooltip ("Default: ..."), as the shortcuts' and the Changes' reverts are; and one per row (Outlines, All
fills, each type, Sight areas), each disabled while its row is at the default, plus the whole-popup reset kept as an icon button
by the title. A shared `wce_editor` helper `reset_button(id, at_default, tip) -> bool` so the next ones look the same.

## 3. Colours: AI hints per type, boundaries unlike their holders

`tile_document/index.rs` `polygon_colour` colours by element type: every `AI_HINT_POLYGON_INSTANCE` is the same yellow.
- **AI hints:** a colour per `hint_type` (the `AIH_*` list of `ai_hint_checks.rs`), grouped by what they do: deployment and
  approach lines, cover and ambush, defensive hill, bridge / river, siege graph, the types with no effect in Attila greyed. The
  polygon slot table (`SLOT_TYPES` / `polygon_slots`) gets a slot per hint type, as deployment zones have one per alliance x type;
  `view.rs` `polygon_paint` reads `hint_type`; the Create panel's drawing preview (`drawing_look`) and the Areas popup's
  per-type rows follow; a legend in the hint type's tooltip.
- **Boundaries** (shapes owned by a holder: a siege node's / edge's *Boundary*, *Bounding Box* and *Street* polygons, a capture
  location's `CaptureLocationPolygonInstance`): today the siege node / edge markers are red and their boundaries orange, a capture
  marker blue and its boundary cyan, too close to tell apart. Give each boundary role its own colour, clearly unlike its holder's
  (checked in the app on a siege tile before choosing).

## 4. Chips: a pin to keep a popup open

`wce_editor/src/chips.rs`: popups are ImGui popups (closed by any outside click, and they block the viewport while open). A pin
icon in the popup's corner keeps it open: a pinned chip draws its contents in a plain undecorated window at the popup's place
instead of `begin_popup`, so the viewport takes clicks and strokes while it stays; the chip, or the pin again, closes it.
`begin_chip_popup` returns open for both; the pinned set is kept per chip id (and in the settings, so a pinned sculpt menu stays
pinned). First the Sculpt and Paint mode chips (`actions.rs` `draw_mode_chips`, which place their popup by hand: moved onto
`begin_chip_popup`), then every chip that uses `begin_chip_popup`.

## 5. Eyedropper, for anything

Hold the eyedropper key (a shortcut, default `I`, configurable; Alt is taken by rotate, point edit and the image brush) and click,
or right click > *Pick this*:
- on an element: its kind and key (model, tree, prop, decal, VFX `vfx`, building) become the item to place, as the Create panel
  arms it (`start_making`; a placed prefab's group, found up the parents by `wce_prefab`, arms the prefab), with its scale and the
  draft's attributes (destruction level, dirt...) taken from it; a tree arms the vegetation brush when it is on;
- on the ground in a paint mode: the strongest texture under the cursor (`blend_pixel_at`) becomes `paint_channel`; in the ground
  type mode, the type (`ground_rgb_at` -> `GROUND_TYPES`); in a sculpt mode, the height becomes Flatten's height;
- the status line says what was picked; a command `tile_pick <x> <z>` for scripts.

## 6. Terrace brush

`BrushKind::Terrace`: each sample goes toward its height rounded down to a step (`step_m`, `sharpness`: 1 a hard riser, 0 a smooth
one), blended by the brush's weight as Flatten does (`HeightField::terrace` on `apply`, from the dab's starting samples); in the
Sculpt chip, its rows in the Inspector, kept in the settings and the brush slots, the `paint` command's name; a test (a slope
becomes steps of the height asked).

## 7. Decal brush

The vegetation brush's scatter (`veg_brush.rs`: spacing, fill, clearance, random turn and scale) for `ProjectedDecalInstance`
drafts: a decal set (several keys, as vegetation sets), the scale a vector from the kit size (`decal_size`) times the random
factor (`-z` as decals keep it), freeform placement, decals not counting as blockers; Ctrl erases decals only. One undo entry a
stroke (`add_painted`).

## 8. Contour lines

Height lines every N m (default 5; every fifth thicker and labelled with its height) from marching squares over the height field,
as an overlay on the ground (the automatic no-go outlines' pattern, `rebuild_auto_nogos`: segments every 4 m a little over the
ground, rebuilt after a height edit settles) and on the minimap (an overlay checkbox drawn as the no-go areas are). A ground
views' switch, its interval row; a test of the lines' heights on a cone.

## 9. Command palette

Ctrl+Shift+P: a search box over every shortcut action (`shortcuts::actions()`, with its keys) and every console command
(`CommandRegistry::entries()`, with usage and help), fuzzy matched, the recent ones first. An action runs by a one-frame trigger
that `shortcuts::pressed` also returns true for; a command with no arguments runs, one with arguments fills the Log panel's
command line. Menu items without a shortcut or a command get one, as they are found missing.

## 10. X-ray buildings

A view chip switch (and `tile_xray on|off`): building pieces drawn at a low opacity (the per-instance opacity of
`MeshInstance.p4`, the faded pass), not pickable while on, so clicks, strokes and drawing go to the ground and polygons under them;
the ground, polygons, AI hints and decals drawn as usual. The payloads are rebuilt when it changes (the opacity is in the batch
key).

## 11. Cutaway

Hide what is above a height: a switch and a height row (a ruler by the viewport, or Ctrl+wheel), building pieces, props and trees
whose bottom is above the cut hidden and not pickable (per piece entity, by its bounds, as `hidden_types` hides them). Roofs alone
can't be told from walls (piece names say nothing); *roofs only* as "the pieces whose bottom is over the highest walkable platform
of their building" (the cs2 platforms) is tried, and dropped if it misses on the kit's buildings.

## 12. Settle by physics

No physics engine in the workspace. First without one: *Settle* on the selection drops each item onto what is under it, the
ground or another model's top (`surfaces_below`, skipping itself, its footprint's highest hit), tilted to the surface it rests on,
the lowest first so stacks build up; one undo entry. A rigid-body settle (tumbling, resting against each other) would need a
physics crate (`rapier3d`) and collision shapes from the models: decided after the simple one is tried.

## 13. Pinch / crease brush

`BrushKind::Pinch`: the stroke's direction passed with each dab (the tool knows the last point); samples pulled toward the stroke's
line (a resample from nearer the line, from the dab's starting samples), with an optional raise or lower along it, so ridges and
gullies sharpen; Ctrl the opposite (spreads); its rows, settings, slots and name; a test (a rounded ridge gets narrower).

## Not in this plan

One check run over every tile of a project with a single report (talked about, not asked for here).
