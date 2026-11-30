# Changelog

What changed in each version of Warscape Community Editor. The editor shows this file in Help > Changelog, and on its own the first
time a newer version starts.

## [0.1.1] - 2026-11-30

### Added

- Help > Changelog: what changed in each version, also shown once after an update.
- Tile editor: **Changes since saved**. The Tile panel lists what changed since the last save (elements added, removed, moved,
  reordered, grouped or with other values, and the regions of the height, blend and ground type maps), marks them in the viewport,
  frames one on a click and reverts each one as it was saved.
- Tile editor: **sight points** (editor only) shade the ground they can see: a man there seen whole, his head only, or hidden, with
  the ground, the buildings' tops and the trees hiding. With a unit that shoots, they also show what it can hit from there.
- Tile editor: **Battle checks**. The firing positions of buildings and walls coloured by how much ground they cover; the defenders'
  dead ground and blind approaches; the firing positions the attackers can hit from their deployment zone; and the two deployment
  zones side by side (area, height, cover, what each sees of the other, distances to the capture points).
- Tile editor: AI hint checks at every save and opening, with a warning for each hint the game drops or cannot use. All problem
  checks also run when a tile opens.
- Tile editor: **contour lines** along the ground (every 5 m by default, every fifth labelled), on the minimap too.
- Tile editor: the **Terrace** and **Pinch** sculpt brushes.
- Tile editor: Shift held with a sculpt brush smooths, as in TEd (the straight stroke moved to Ctrl + Shift + click).
- Tile editor: a shortcut for each brush (Settings > Shortcuts, Tile: brushes), none set by default.
- Tile editor: the **eyedropper** (hold I and click, or right click > Pick this): an element's type and values become what is
  placed next; with a brush, it picks the ground's texture, ground type or height.
- Tile editor: each tile keeps its own viewport settings (the ground views, Areas and technology chips) and gets them back when it
  is opened again.
- A pin on every chip popup keeps it open while you work in the viewport.
- The Areas popup has a reset button on each row.
- AI hints are drawn in their type's colour; siege AI boundaries in magenta.
- Duplicate copies the selection in place into the working layer; Shift + drag of the gizmo, or of an item, drags copies (one undo
  entry).
- Scene tree: a double click makes a layer the working layer and frames anything else; Left and Right close and open layers; F
  frames an effect or a light.
- Cinematic editor: a Sequencer-style timeline, cameras by channel, animation sections and matched combat.
- Releases include the licence and this changelog.

### Changed

- Tile editor: lengths are shown and typed in the game's metres everywhere (brushes, snapping, measures, rivers, texture rules,
  biomes, the Inspector's world position and the gizmo while dragging), as TEd shows them. On a battle tile they used to read
  half.
- Pressing on an item and dragging moves it over the ground, as in TEd.
- Save as prefab puts the prefab's origin on the ground in the middle of what it holds.
- The sight areas' fill follows the Areas popup's All fills as the polygons' does.
- The Battle checks and the sight point's Inspector are restyled like the rest of the Inspector.
- The minimap's note line moved into the base chip's tooltip.
- The viewport readout's coordinates are in steady columns.

### Fixed

- Sight and battle checks worked in half-size units: shots reached twice as far and men were twice as tall.
- Reverting a changed element no longer drops its values per variation.
- AI hints drawn closed are saved closed.
- Dragging a building is no longer slower than standing still, and rivers and shores do no work on frames where nothing changed.
- A camera pan no longer rebuilds every tile marker overlay.
- A click in the Scene tree no longer gives the Inspector the keyboard.
- The Scene tree's header icons line up with the rows'.
- The Flatpak's metadata named the wrong licence (MIT); the editor is GPL-3.0.
- Fixes from feedback for the wall Inspector's speed, Wall Spline, Bake walls, Create's search by type, the prefab tool, the game
  view, draggable placements and multi-selection transforms.

## [0.1.0] - 2026-11-28

The first release.

- **Tile editor**: build battle tiles. Place and arrange buildings, props, trees, effects and lights; sculpt and paint the ground;
  draw roads, rivers, walls and fences; generate a city's siege AI; see the tile among its neighbours on the campaign map in any
  weather; open tiles from the Assembly Kit or the game, save them for the Assembly Kit or export them for the game or as a mod pack;
  launch the game straight into a battle on the tile.
- **Prefab editor**: groups of buildings and props reused in any tile.
- **Weather and lighting editor**: the game's weather and lighting with a live preview.
- **UI editor**: the game's interface layouts on a canvas or as XML, skins, export back to the game.
- **Audio editor**: browse, play and replace the game's sounds, music playlists and voice lines.
- Supports Total War: ATTILA, Thrones of Britannia and Rome II, on Windows and Linux.
- Undo and redo, autosave with recovery, mods support, self-updates, and shared art resources through git.
