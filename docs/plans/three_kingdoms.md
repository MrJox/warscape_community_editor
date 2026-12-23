# Three Kingdoms support

**Status** (2026-12-31): development builds list the game; its packs, loose folders and preferences are read. The tools that don't read
its files yet are hidden, and the others (Tile, UI, Audio, VFX) are `Unfinished` (`GameProfile::THREE_KINGDOMS`, `tools`), so releases and
nightlies don't offer the game until one is `Finished` (docs/editor.md). The table below has the state of each. Next: a pull request per
area.

Total War: THREE KINGDOMS in the editor, alongside Attila: its packs and game profile, then each tool on 3K's own formats, checked
against the game's files (byte-identical round trips, BOB's output, the game's rendering in RenderDoc captures).

## Switching the editor to Three Kingdoms

- In the editor: the game list at the toolbar's right, or Settings > Game, then the installation folder (the one with `data`).
- In a script of the editor: `game three_kingdoms`, then `setup <installation folder>`.
- Examples and gates: `WCE_GAME_KEY=three_kingdoms` and `WCE_GAME=<installation folder>`.

## What works

Each area is a pull request of its own, which shows its tool and fills in its row.

| Area | On Three Kingdoms |
|---|---|
| Packs, loose folders, preferences | read; the texts in the game's language |
| Mods | the data folder's and the Steam Workshop's, as for every game ([vfs.md](../vfs.md), "Where the mods are") |
| Drawing (models, terrain, sky, light) | [Battle renderer](../re/three_kingdoms_renderer.md) for ground, models, decals, trees, water, sky and lighting. The VFX sample scene uses it. Missing units, particles, ambient occlusion, fog of war, campaign terrain and some material shaders. |
| Unit tool | hidden until units can be drawn; reads the animations ([anim_three_kingdoms.md](../formats/anim_three_kingdoms.md)) |
| Terrain and Prefab tools | hidden |
| VFX tool | all 665 effects open, are edited (curves with their interpolations) and saved; the particles are not drawn, the handles and tooltips know Attila's names |
| Tile tool | Opens existing battle tiles from the packs. Edits and exports heights, ground paint, rivers, buildings, props, decals and the tile entry. New tiles, variations, the generator, launching and automatic placement are unavailable. Edits to trees, prefabs, gameplay objects and campaign rivers are omitted. |
| UI tool | opens, draws and edits the 611 `.twui.xml` layouts ([twui_xml.md](../formats/twui_xml.md)) and the 7 binary ones ([ui_three_kingdoms.md](../formats/ui_three_kingdoms.md)); not yet for `.twui.xml`: the export of one layout, UI XML and UI Fields |
| Weather tool | hidden |
| Audio tool | shown: all 86 banks (version 129) and the music read and edited, in the game's language or another it has; every sound played and exported; what uses an event. Not yet: animation sounds, voice actors, new events in `event_data.dat` (the game does not play them) |
| Cinematic tool | hidden |

## What differs from Attila

- Packs: PFH5; the manifest leaves out the 12 other languages' (`local_*.pack`, all of them installed). The game's files name others
  with both separators in a row (`RigidModels\buildings\/3k_...`; the paths of the packs never do): `wce_vfs::normalize` makes a run of
  them one `/`.
- Assembly Kit: BOB and TWeak (Terry), no TEd, and no sources of the battle tiles: tiles come from the packs and go into mod packs, as
  Rome 2's.
- Battle maps: `tile_map.index` version 11 (three layers of cells), `tile_list.bin` (FASTBIN0), `battle_locations_map.bin` in place of
  `locations.blm`, the tile database in binary files ([three_kingdoms_tile_database.md](../formats/three_kingdoms_tile_database.md)).
- Formats rpfm reads since its pull requests 383 to 387 (the commit in `Cargo.lock` has them): BMD versions 29 to 35 and this game's
  layout of version 27, FXC containers version 5, the asset variation database version 3, the tiles' terrain and river meshes, grass
  lists version 2 and tree lists version 3, XML element text.
