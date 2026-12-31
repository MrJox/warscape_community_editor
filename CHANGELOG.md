# Changelog

What changed in each version of Warscape Community Editor. The editor shows it in Help > Changelog, and once after an update.

## [0.2.0] - 2026-12-31

### Unit editor

- **Added**: a new editor for how soldiers, animals and ships look. Change their parts, tints and decals on the moving unit, edit the
  sounds and effects of their animations, and make unit cards and portraits.

### Tile editor

- **Added**: Tile > Generate tile (experimental, Attila only) makes variations of land, road and river tiles, with hills, cliffs,
  woods, roads and rivers. Tile > Generate variations does it for whole tile sets.
- **Added**: Stable vegetation: an edit changes only the trees near it, not the whole tile's.
- **Added**: random rotation, scale and depth for the buildings you place.
- **Added**: hold Shift and move the mouse up or down to place a building above or below the ground.
- **Added**: selecting a capture location highlights its buildings, and selecting a building highlights its location.
- **Added**: Disable leaf culling, for mods that hide the leaves of trees near the camera.
- **Changed**: the biome brush sprays plants for as long as you hold it, and shows them as you paint.
- **Changed**: biomes have bushes of their own, denser woods, rocks of varied sizes and plants gathered around them.
- **Changed**: new biomes keep out of water, buildings and exclusion areas.
- **Changed**: areas are painted on the ground and buildings instead of floating over them.
- **Changed**: painting biomes on big woods no longer freezes the editor for seconds.
- **Fixed**: Generate SiegeAI taking a small yard for the town on tiles without capture points.
- **Fixed**: a crash when undoing a paste near a capture point.
- **Fixed**: a crash when exporting an edited sea or lake tile, and these tiles losing their vegetation.
- **Fixed**: a second tile exported to a mod pack removing the first one's database entry.
- **Fixed**: Launch in game leaving walled towns of some mods without gates, which could crash the battle.
- **Fixed**: exporting an Assembly Kit tile writing a minimap into the kit's own folder.
- **Fixed**: buildings, props and trees missing from the top-down view of a whole tile.

### All editors

- **Added**: File > Import, or drag and drop, turns your own textures (TGA), buildings, unit parts, weapons and animations (CS2) into
  game files without the Assembly Kit's BOB. Attila only.
- **Added**: View > Imported assets lists what you imported, and offers to import a file again when it changes.
- **Added**: File > Export > Project to mod pack puts your tiles, imports and other files in one pack, with everything they use.
- **Added**: Generate LODs makes a model's lower levels of detail, in the Unit and Tile editors.
- **Added**: Settings > Integrations installs and updates the Total War add-on for Blender.
- **Added**: mods from the Steam Workshop, and the launcher's mod list and order.
- **Changed**: smoother editing and playback, most of all with large armies and big tiles.
- **Fixed**: work restored after a crash being lost if the editor closed again before the next autosave.
- **Fixed**: a file showing as saved when undoing past its last save, so closing didn't ask to save it.
- **Fixed**: two open editors overwriting each other's settings.
- **Fixed**: the Assembly Kit of Thrones of Britannia not being found where Steam installs it.
- **Fixed**: the ground's fine detail sliding as the camera moves.

## [0.1.8] - 2026-12-25

### Cinematic editor

- **Added**: blood and severed limbs. Soldiers' own animations spray blood, stain them and cut off limbs, as in the game.
- **Added**: Blood and Burning lanes on a unit's track, to set how bloodied its men are or set them on fire.
- **Added**: Gore and Burning switches for each clip, on the Timeline and in Render video.
- **Added**: officers, standard bearers and musicians can have their own animations and weapons. Right-click a unit's track > Split out command group.
- **Fixed**: archers, crossbowmen and slingers not holding their weapons properly when standing or walking.
- **Fixed**: melee infantry standing as if to throw javelins, and cavalry celebrating with misplaced weapons.
- **Fixed**: stiff hands, and missing raised shield, crouch and hit reactions.
- **Fixed**: many factions' clothing showing black, and shields and helmets missing their tint.
- **Fixed**: depth of field disappearing, or showing another camera's when looking through one.
- **Fixed**: weapon, mount and row keys applying in the wrong order when added out of sequence.

### Weather editor

- **Added**: a Weather definitions panel to edit rain, snow and dust definitions as a table. Renaming one updates every weather that uses it.
- **Changed**: the file list, gallery and picker are now one Weather files panel, with search, thumbnails and a filter by battle conditions.
- **Changed**: the Inspector replaces the Properties panel, with a filter, a revert button per setting and a list of your changes.
- **Changed**: cloud shapes are edited in a table with a sketch of their sprites, showing how likely each shape is.
- **Fixed**: weathers whose sun texture the game can't find now show no sun disc, as in the game, and the Inspector warns.

### Tile editor

- **Fixed**: Generate SiegeAI making overlapping zones, which could crash battles. The checks now warn about them.
- **Fixed**: buildings showing pieces that the game doesn't draw.
- **Fixed**: building collapses with effects that never ended, and holes while the debris loads.
- **Fixed**: Launch in game for Rome 2 loading the game's own tile instead of yours.
- **Fixed**: units placed as references showing the wrong faction colours.

### UI editor

- **Added**: a UI Files panel to find and open layouts.

### All editors

- **Changed**: open and save dialogs are now the system's own and no longer freeze the editor.
- **Fixed**: shadows of tall mountains being cut off in a straight line.

## [0.1.7] - 2026-12-12

### Added

- **Battle setup**: Tile > Launch in game... picks the battle type, armies, experience, siege equipment, weather and your side.
- **Quick launch**: F5 plays the last battle setup again; Ctrl+F5 opens the setup.
- **Army presets**: save an army and load it into any battle setup.
- **Non-vanilla features**: a Settings > Game option for mods with twdll: resized buildings and rocks.
- **Ship flags**: ships fly their cloth flags, as in the game.
- **Export sounds**: the Audio tool saves sounds, containers, events or whole banks as Ogg Vorbis or WAV.
- **Cinematic depth of field**: keyed on the camera, with its own lane.
- **Opening tile**: a progress window while a tile loads.

### Changed

- **New look**: the Tile, Prefab and Weather tools match the rest of the editor's style.
- **Siege AI**: Generate SiegeAI lays out better nodes around gates, ladders, stairs and capture points.
- **Capture points**: pick capture types and a building's capture point from lists in the Inspector.
- **Map type**: To mod pack and Launch in game no longer guess the map type; you choose it.
- **Faster walls**: walls preview while you drag their points.
- **Faster editing**: placing trees, buildings and props is much quicker on big tiles.
- **Kit walls**: follow slopes more closely, with steps where the ground needs them.

### Fixed

- **Shadows**: fixed near shadows lost while zooming, tree shadows turning with the camera, and shadows vanishing when looking up.
- **Wall corners**: fixed small gaps where wall pieces meet.
- **Kit walls**: fixed stretches facing backwards, missing earth banks behind them and notches at attached ends.
- **Tree brush**: fixed planting nothing near water planes and other flat models.
- **Scene panel**: fixed "New layer inside" renaming the parent layer.
- **Large polygons**: fixed the editor slowing down while one is selected.
- **Siege AI checks**: now warn about nodes and edges that would crash the battle.
- **Models**: fixed some models failing to load.
- **Cinematic camera**: fixed flicker at cuts.
- **Rome 2**: fixed tiles reporting a missing shader.

## [0.1.6] - 2026-12-06

### Added

- **Cinematic editor**: now included in releases.
- **Thrones of Britannia audio**: the Audio tool reads, plays and searches Thrones of Britannia's sounds, voices included.

### Fixed

- **Sound playback**: fixed sounds losing their first or last moments, most of all on Bluetooth, USB and HDMI outputs.
- **Rounded walls**: fixed notches along the inner side of tight wall bends.
- **15 m walls**: fixed pieces looking stretched near the ground and not meeting the game's own towers.

## [0.1.5] - 2026-12-06

### Added

- **Render video**: File > Export > Render video saves a cinematic as an MP4 or as a game movie, with sound and subtitles.
- **Units on the move**: in cinematics, units start, stop, turn and change pace with the game's own animations.
- **Paired fights**: cinematics offer all the game's paired fight animations, riders and war dogs included.
- **Dismounting**: riders can get off their horses in a cinematic.
- **Command group**: show or hide each man of a unit's command group in a cinematic.
- **Timeline zoom**: zoom buttons beside Fit, and the ruler stays in sight while you scroll the tracks.
- **15 m walls**: Export To Mod Pack can mark a siege map's walls as 15 m, so the game brings the tall ladders and towers.

### Changed

- **Faster editing**: brushes, moving, grouping, deleting and undoing are much quicker on big tiles.
- **Shadows**: now laid out the way the game does it, so they may look slightly different.
- **Movie pack export**: replaced by Render video; the PNG sequence and ProRes options are gone.

### Fixed

- **Biome settings**: fixed changes in the Inspector not reaching the tile until you drew or painted.
- **Ground behind walls**: fixed gaps and holes in the ground behind walls with an earth bank.
- **Corner towers**: fixed walls not joining the second side of some corner towers.
- **Wall lighting**: fixed walls and banners lit the wrong way in places.
- **Pause after brushing**: fixed a short freeze a second or two after each brush stroke.
- **Cinematic camera**: fixed the focal length not showing while you edit it.
- **Cinematic men**: fixed men sliding back after stopping, and jumping between paired fight moves.
- **Video flicker**: fixed flickering in videos rendered from the editor.

## [0.1.4] - 2026-12-05

### Added

- **Custom battle maps**: File > Export > To mod pack is now configurable, so you can export packs that will display the custom battle maps you've created in the correct game category.
- **Export progress**: "Export To Mod Pack" runs in the background behind a progress window that shows each step, and the result appears in the
  status line.
- **Has sea**: a checkbox in the Tile panel's database entry section to give any tile the sea around it. The minimap, the radar, the
  coast, the water level and the custom battle map follow it. Tiles from coastal tile sets have the sea as before.

### Fixed

- **Crash on undo**: fixed a crash when undoing while an item was selected.
- **Tiles without terrain**: fixed Launch in game and the exports sending a tile to the game with flat, empty ground when its terrain
  could not be built. They now stop and tell you why. When the cause is a height map made at a different density than the tile's
  entry, a dialog offers to set the right density and carry on, keeping the old entry as a backup.
- **Ground from the game's packs**: fixed the ground of tiles opened from the game's packs being slightly off from where the game
  draws it, by up to several metres on large tiles.

## [0.1.3] - 2026-12-03

### Added

- **Shore biomes**: presets for the shores of rivers and lakes, picked in the Inspector, with their own texture rules along the water.
- **Lake shores**: lakes get banks, rocks and decals like rivers, and cliff banks painted with a brush.
- **Sea coasts**: a sea tile's coast gets a shore of its own, set in the Tile panel.
- **Waterfalls**: a drop on a river point makes a waterfall, with a pool, splashes and rocks.
- **Height map size check**: a height map of the wrong size for the tile is listed in Problems.

### Fixed

- **Gizmo clicks**: fixed clicks on the rotate and scale gizmos of a battle tile, like the rings and the axis tips, moving or unselecting the item under the gizmo instead, including items below the ground.
- **Rome II buildings**: fixed buildings added in the editor showing burnt in the game.
- **Model errors**: fixed errors in the log about some models of Rome II and Attila.

## [0.1.2] - 2026-12-02

### Changed

- **Cameras per tool**: each tool keeps its own camera mode and options; the campaign map's ground clearance no longer carries into the other tools.
- **Assets panel**: starts hidden; View > Assets shows it.
- **Import height map**: the Gaea / World Machine option is a checkbox of its own, on by default.

### Fixed

- **AI hint lines**: fixed line hints, like fort approaches and deployment lines, being saved as closed areas.
- **Biome lag**: fixed lag caused by biomes after an edit anywhere on the tile.
- **Rome II exports**: fixed edited tiles showing no ground in the game.
- **Imported height maps**: fixed height maps from Gaea and World Machine coming in upside down.
- **Texture rules**: fixed water rules laying no texture, or texture everywhere, on tiles without water.
- **Rome II warnings**: fixed warnings in the log about missing files.

## [0.1.1] - 2026-11-30

### Added

- **Changelog**: Help > Changelog and the Update Manager show what changed; shown once after an update.
- **Changes since saved**: the Tile panel lists, marks and reverts what changed since the last save.
- **Sight points**: shade the ground a spot can see, and what a unit can hit from there.
- **Battle checks**: firing positions' coverage, dead ground, and the two deployment zones compared.
- **AI hint checks**: a warning for each hint the game drops or cannot use, at every save and opening.
- **Contour lines**: along the ground every 5 m, labelled, on the minimap too.
- **Terrace and Pinch brushes**: two new sculpt brushes.
- **Shift to smooth**: Shift held with a sculpt brush smooths, as in TEd.
- **Brush shortcuts**: a key for each brush in Settings > Shortcuts.
- **Eyedropper**: hold I and click to pick an element's type and values, or the ground's texture or height.
- **Viewport settings per tile**: each tile keeps its own ground views and overlays.
- **Pinned chip popups**: a pin keeps a chip's popup open while you work in the viewport.
- **Area resets**: a reset button on each row of the Areas popup.
- **AI hint colours**: each hint type has its own colour; siege AI boundaries are magenta.
- **Drag copies**: Shift + drag of the gizmo or an item drags copies.
- **Scene tree keys**: double click sets the working layer, Left / Right close and open layers, F frames.
- **Cinematic timeline**: a Sequencer-style timeline with camera channels and animation sections.
- **Licence in releases**: the downloads include the licence and this changelog.

### Changed

- **Game metres**: every length in the Tile editor is shown and typed in the game's metres, as in TEd.
- **Drag to move**: pressing on an item and dragging moves it over the ground, as in TEd.
- **Duplicate**: copies in place, into the working layer.
- **Save as prefab**: the prefab's origin goes on the ground in the middle of its contents.
- **Restyled panels**: Battle checks and the sight point's Inspector match the rest of the Inspector.
- **Minimap**: its note line moved into the base chip's tooltip.
- **Viewport readout**: coordinates in steady columns.

### Fixed

- **Sight ranges**: shots reached twice as far and men were twice as tall.
- **Revert**: reverting a changed element no longer drops its values per variation.
- **Closed AI hints**: hints drawn closed are saved closed.
- **Dragging speed**: dragging a building is no longer slower than standing still.
- **Idle frames**: rivers, shores and tile markers no longer rebuild when nothing changed.
- **Scene tree**: a click no longer moves the keyboard to the Inspector; the header icons line up.
- **Flatpak licence**: its metadata said MIT; the editor is GPL-3.0.
- **Feedback fixes**: wall Inspector speed, Wall Spline, Bake walls, Create search, prefab tool, multi-selection.

## [0.1.0] - 2026-11-28

The first release.

- **Tile editor**: build battle tiles, from placing buildings to sculpting, roads, rivers, walls and siege AI.
- **Prefab editor**: groups of buildings and props reused in any tile.
- **Weather and lighting editor**: the game's weather and lighting with a live preview.
- **UI editor**: the game's interface layouts on a canvas or as XML.
- **Audio editor**: browse, play and replace the game's sounds, music and voice lines.
- **Games**: ATTILA, Thrones of Britannia and Rome II, on Windows and Linux.
- **For every editor**: undo, autosave, mods, self-updates and shared art resources.
