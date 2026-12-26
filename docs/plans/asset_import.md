# Asset import: CS2, textures and clips without BOB

**Status** (2026-12-26, branch `feature/asset-import`): native converter and buildings first agreed (decisions 1 and 2). Phase 0 done:
BOB runs as a reference and its rules for tangents, vertices and clips are known ([re/bob_assets.md](../re/bob_assets.md)). Phase 1
done: `wce_formats::cas2` reads every chunk of the kits' 701 files. Phase 2 done: `wce_formats::texture_convert` makes every texture of
the kits with an error no larger than BOB's (248 of 248); not looked at in the game yet. Phase 3 done: `wce_import` and the commands
`import`, `reimport`, `delete_import` and `imports` ([importing.md](../importing.md)) handle textures and game-ready files; a `.cs2` is
told and checked, then refused until its kind has a converter. Phase 4 done: buildings ([importing.md](../importing.md), "Buildings").
The 70 compared match BOB but for the differences listed in [re/bob_assets.md](../re/bob_assets.md), "What is not as BOB has it"; two,
launched from the editor's pack, were in a battle, burnt and collapsed. Phase 5 done: File > Import..., drag and drop, the dialog, the
Imported assets panel and the watch on changed sources ([importing.md](../importing.md), "In the editor"). Checked by script; a drag
with a real mouse from the file manager is still to be tried by a person. Next: phase 6, the project to a mod pack. Harness:
`scripts/re/bob_oracle.py`, the examples `cas2_check`, `texture_check`, `import_check` and `building_check` (gates) and
`scripts/import_check.sh`. Attila first.

Goal: drop a `.cs2` (or `.tga`, or a folder of them) on the editor and get game-ready files, with BOB, `rules.bob` and the Assembly Kit
out of the user's sight. Importing works without any document open; where the active tool can use the result, it also goes into the
scene.

## Summary

- **Feasible, on good groundwork.** The formats are known, the writers for `.rigid_model_v2`, `.cs2.parsed` and `.anim` exist, BOB runs
  headless as a test oracle, and the Blender add-on's plans hold months of measured BOB behaviour.
- **Port the conversion to Rust; don't drive BOB.** BOB needs Windows and an installed kit, takes about 20 s to start, writes into the
  kit, and crashes without a message on some bad input (a building without a collision mesh). It stays as the reference in tests.
- **Effort (Claude's working time): about 11 to 17 h for a first release** (textures, buildings, import dialog, drag and drop, pack
  export), **19 to 30.5 h for everything BOB does with assets.** Reviews and in-game checks by a person come on top.
- **`.meta` and `.snd.meta` are not BOB outputs.** BOB run with `IgnoreMetadata` off writes the same clips and no such file, and no kit
  DLL holds a `.snd.meta` string. There is nothing to convert; they need a small authoring step of their own (see "Events").
- **Sharing needs work too.** The Tile and Unit tools' pack exports would leave imported assets out; the UI tool's packs the whole
  project folder, unchecked.

## What was measured (2026-12-25)

Before phase 0, from the kits' own sources and BOB's existing outputs of them. Phase 0's results replace the last four rows where they
differ.

| Question | Result |
|---|---|
| Do the CS2 files read? | All 701 in the three kits (many are copies) walk chunk by chunk to their last byte; versions 1.15 and 1.16 only |
| Can the kind be told from the content? | Of 444 distinct files (those under 6 MB): buildings, clips, skeletons and skinned meshes separate, with 5 borderline cases; 193 are plain rigid meshes that need a hint (path, material, or a question); one, the ship cameras, the test's reader could not read |
| Clip to `.anim` | 12 mumak clips: same frame count and rate, all 102 bones found, rotations agree (mean dot product 0.995 to 0.99999). The bones that differed are explained by phase 0: helper nodes and the scene root's rotation |
| Skinned mesh to RMV2 | Positions, normals and UVs carry over (axes `-x, y, -z`); 4 of 9064 triangles dropped, triangle order changed |
| Building mesh to RMV2 | Triangle counts equal; one mesh per material; each re-centred on its bounding box, the pivot in the header |
| Tangents | A textbook tangent agrees with BOB's on 86 % of the vertices; phase 0 found why (BOB does not make it perpendicular to the normal) |

## What BOB does, and what this covers

| Input | Output | State in the editor | Work |
|---|---|---|---|
| Building `.cs2` | RMV2 per piece, damage level and gate state; collapse `.anim`; `_tech.cs2.parsed`; `battlefield_buildings` and `models_building` rows | writers and row handling exist (`wce_walls`) | **large** |
| Unit part, weapon, shield `.cs2` | RMV2 with bone weights, LODs, attachment points | RMV2 writer exists | medium |
| Skeleton `.cs2` + `.bone_table` | `.anim`, `.bone_inv_trans_mats` | `.anim` writer exists | small |
| Clip `.cs2` | `.anim` | `.anim` writer exists | small |
| `.tga` textures | `.dds`: DXT1/3/5, swizzled normals, gloss + level and mask 1-3 combined | done: `texture_convert`, `dxt_encode` | medium |
| Siege vehicles, deployables | as buildings, plus wheel, ramp and lever clips and their own tables | known from compiled files; hardly any source samples | medium |
| Ships | RMV2 with cloth, ropes, lights, bow wave; `models_naval` rows | `models_naval` reader and writer exist | medium |
| Vegetation, campaign models, a tile's `custom_mesh.cs2` | RMV2, description file | partly read | small to medium |
| Cinematic scenes (`[ComplexAnimation]`) | several `.anim` and an XML | nothing; no sample in the kits | last, on demand |

Already in the editor, so not part of this: BOB's Tile, Vegetation and Terrain processors, and packing. Left out: database export,
localisation, campaign start positions, BOB's own by-products (`.agf`, `.model_statistics`: never packed), tree billboards (`Tree =
true` crashes BOB itself).

**What "same as BOB" means.** Byte-identical where BOB is deterministic and the data is simple (`.anim`, `.bone_inv_trans_mats`, DB
rows, `.cs2.parsed`). For RMV2: the same materials, LODs, bounds, weights and triangles, each vertex within the format's precision; the
order of the triangles only if it proves cheap. For DDS: the same size, format, mips and channel layout, with an error no worse than
BOB's: its compressors (`nvtt.dll`, ATI's) are closed and cannot be shipped.

## For the user

### Three ways in, one path

**File > Import...**, drag and drop (files or folders), and the script command `import
<path>...`. All three make one batch:

1. **Look**: read the files, tell what each is, find its companions (textures beside it, `rules.bob` above it, a `.bone_table`).
2. **Decide**: when nothing is ambiguous or wrong, import without a dialog and say so in a toast with **Settings...** and **Undo**.
   Else the dialog opens, on the first file that needs an answer.
3. **Convert** on worker threads, with a progress window and Cancel.
4. **Check**, then **publish** every file of an asset together or none of them.
5. **Use** in the active tool.

### The dialog

Left: the batch, one row per asset with its kind, a state (ready, needs an answer, error) and a picture. Right: the selected asset's
few settings, its problems and a preview (not done: the model is only made on import). **Advanced** is closed. Several rows selected
are edited together. **Import** stays off only for assets with errors; the others can go ahead.

| Kind | Asked, prefilled | Advanced |
|---|---|---|
| Building | Category (dropdown, 9 values), Material sound (dropdown: `wood` and `stone`, all the game's buildings use; the Assembly Kit's table of 28 has swords and water too, and is in no pack), Hit points, Capacity | Can burn, Auxiliary, Joiner, 3D collision, Gun type, fire spacing, animation FPS |
| Unit part | **Skeleton** (dropdown with pictures: the game's 77 and the project's, best bone match first), Part of (helmet, shield, ...) | LOD distances, single LOD, bones per vertex, alpha test |
| Weapon, shield, prop | Kind only | LOD distances |
| Clip | Skeleton; **Replaces** a game clip or New | FPS, which hand, face and core channels to keep, cinematic variants |
| Skeleton | Name | bone types and order |
| Texture | Nothing: the role comes from the name's suffix (`_diffuse`, `_normal`, `_gloss`, `_mask1`); a dropdown when it has none | format, maximum size, mips, 1-bit alpha quality |

Defaults come from the first of: this asset's last import; a `rules.bob` that covers the source; the last choices for the kind in this
project; a similar game asset (to do, with the first kind that needs it: buildings); BOB's documented default. Values with an enum in
the game's tables are dropdowns; so is the gun type, from the values the game's buildings use.

**Handled without asking:** output paths and folder rules (`TargetPath`, `TextureFolder`, `TextureSubFolder`), table row names,
`UpdateDatabase`, `RigidCategory`, `ExportAsReferencePose`, the reference pose, texture combining. **Ignored:** `SaveAGF`,
`TargetExtension`, `Tree`, `NamedRigidVariant`.

### Drag and drop, by tool

A drop never fails because of the tool: what the tool cannot use is imported and kept in **Imported assets** (sounds aside, see below).

| Tool | Goes straight into the scene | Else |
|---|---|---|
| Tile, Prefab | Building: placed under the cursor, selected. Prop, decal, tree: the same | kept; the toast offers **Open in Unit tool** and so on |
| Unit | Part: added to the slot under the cursor or the selected one. Clip: played in the preview. Mask or texture: on the selected part | kept |
| Audio | Sound (`.wav`, `.ogg`, `.wem`): replaces the selected sound, as its own command does | models and textures: kept |
| Terrain, Weather, VFX, UI, Cinematic | nothing in the first release | kept |

- While files hover, the window says what a drop will do there. SDL gives the files' names only with the drop, so the text is general.
- Several files on a scene are all imported; only a single placeable asset is placed, so 40 pieces don't land in one heap.
- Game-ready files (`.rigid_model_v2`, `.anim`, `.dds`, `.cs2.parsed`) are checked and copied.
- A sound belongs in a bank, so it is the one thing not kept: on the Tile tool the answer is "The Tile tool can't use sounds. Open the
  Audio tool?". `.max`, `.fbx` and `.blend` get "Export it as CS2 first".
- The Unit tool is not in the `release` feature set, so in releases a unit part can only be kept and exported.

### Imported assets

A panel available from every tool: pictures, filter by kind, state (up to date, source changed, broken), and per asset **Place / Use**,
**Reimport**, **Settings...**, **Show source**, **Used by** (to do, with phase 6's following of references), **Delete**. When a source
changes on disk (a new export from Blender) the editor offers to reimport; an option does it at once, which gives a live Blender to
editor loop.

## Where the files live

| | Folder (under `<projects>`) | Shared with |
|---|---|---|
| **Raw**: the CS2 and TGA, copied in | `assembly_kit/raw_data/...`, the kit's layout | the team |
| **Import settings**: `<file>.wce_import` beside its source | same place | the team |
| **Intermediate**: previews | `build/import/`, throw-away (conversion is in memory, and files are staged beside their places) | nobody |
| **Game-ready**: models, textures, clips, DB rows | `loose/...`, the path the game reads | players, in a pack |

- The source is **copied** by default, so a project never depends on somebody's `D:\Work`. The original's path is remembered per
  machine, not in the shared settings file; it only serves "source changed". Nothing is written into the Assembly Kit; **File > Export
  > For Assembly Kit** can write the raw files with a generated `rules.bob` for people who still use BOB.
- `loose/` is mounted before every pack, so every tool, the preview and Launch in game see an import at once, with no remount.
- The settings file lists each output with its hash. That gives safe reimports (a piece that is gone is deleted), a clean Delete, and a
  warning before a file edited by hand is overwritten.
- DB rows go into the importer's own table files (`loose/db/<table>_tables/!wce_import`), as the Unit tool does with its rows.

### Sharing

- **With players**: **File > Export > Project to mod pack...** in every tool, for the whole project or ticked assets, that follows
  references (tile to building to model to texture; unit to definition to part to skeleton) and lists what is missing. Today the UI
  tool's *Project as a mod pack...* writes every file of `loose/` into a pack, imports included, but without a choice or a check, and
  without compiled tiles; it is the starting point. The Tile tool's *To mod pack* writes the tile and its generated walls only, and the
  Unit tool's the definitions and its rows: both must follow references into `loose/`, or a shared tile arrives without its imported
  buildings. **This is required for the feature to be useful, not an extra.**
- **With the team**: the art repository covers `raw_data/art` only. Unit parts (`raw_data/VariantMeshes`) and clips
  (`raw_data/animations`) are outside it, so either the repository's root moves up or imports go below `art/`. After an update,
  **Rebuild changed imports** makes the game-ready files again; they need no sharing.
- **Share project...** (the zip) names lacking assets today; it can carry imported ones.

## Wrong input

Everything is checked before a file is published; a failed import leaves the earlier version in place.

| Level | Examples |
|---|---|
| **Fixed, and noted** | triangles without area; weights that don't add up to 1 or name more bones than the format holds (the smallest dropped); names with capitals or spaces; missing LODs; a skin part without masks (the kit's black mask, as CA does); no level map |
| **Warning** | gap in the LOD chain; one or two of three tint masks (BOB drops the colouring silently); texture not found; very heavy model or texture; clip with movement in channels that will be dropped; **the name replaces a game file** |
| **Error, asset not published** | truncated CS2; no UVs or no material; a building level without a collision mesh (crashes BOB); a platform that is too steep, an outline that isn't closed; a bone missing or more than 2 cm from the skeleton (BOB's own rule); no skeleton chosen; more than 65,535 vertices in a model made from a mesh (16-bit indices; the CS2 itself has three for each triangle, and CA's go over it); texture sides not a multiple of 4; a rope without its spline, an uneven cloth grid; a DB key already used |

- Messages name the object as the artist knows it, say what to do, and select it in the preview: "`piece02_destruct01` has no collision
  mesh. Add one in Blender, or import without damage level 2."
- After writing, the importer reads its own output back with the editor's normal readers and draws it once: what the editor can't show
  is never published.
- Every reader takes damaged input without a panic (`wce_formats/tests/malformed.rs` has the pattern).

**Imported is not yet used in game.** A building works once its rows exist and a tile places it. A unit part needs a variant mesh
definition. A new clip needs an entry in an animation fragment, and the editor only reads those today; replacing a game clip works
without one. The result says which step is open, with a button where the editor can do it.

## Events (`.meta`, `.snd.meta`)

These say when a clip plays a sound, bends a hand or hits. The editor reads and writes `.meta` already, and the Audio tool edits
animation sounds on a timeline. On a clip's import: replacing a game clip keeps its events, scaled to the new length; a new clip offers
**Copy events from...**, with clips of the same skeleton and a similar name first; then the timeline for changes. Nothing
comes from the CS2: BOB's `IgnoreMetadata` rule changes nothing in its output.

## How to build it

- **`wce_import`** (headless; done for textures and ready files, a kind's converter goes in `import.rs`'s `convert`): CS2 to game
  files, per kind; classification; settings; checks; staging and publishing. No UI, no GPU: usable from tests, a command line and the
  editor.
- **`wce_formats`**: the complete CS2 reader (`cas2.rs`, done). Lights, helpers and instances of a mesh are in no kit file, so their
  layout is unproven: they come through unread in `Cas2File::other`, and the importer has to report them ("collapse the instance in 3ds
  Max"), never drop them. Textures too (`texture_convert.rs`, `dxt_encode.rs`, done): roles and settings by a
  file's name; what a folder's `rules.bob` changes (format, largest size, target path) is for the import core to pass in.
- **`wce_editor`** (`src/imports/`, done): dialog, panel, notices, watch and drop handling; a tool says what it does with an asset.
- **Building files**: the RMV2, `.cs2.parsed` and row code of `wce_walls` moves down to a shared place rather than being written twice.
- **Tests**: a gate that runs BOB on a scratch kit over the corpus once, keeps the outputs outside the repository, and compares. A
  person checks one asset per kind in the game.
- **Licences**: the Blender add-on is GPLv3, as this repository is, and its two committers are MrJox and victimized_pc: its code can be
  ported if both agree. The DXT encoder is our own: no new crate.

## Effort

Claude's working time: writing, building, BOB runs and scripted checks. About 5 h of the upper total is writing; the rest is machine
time and finding out what BOB does. The ranges are estimates, widest where source samples are few.

| # | Phase | Hours | Done when |
|---|---|---|---|
| 0 | BOB as oracle on a scratch kit; tangents, triangle order, `IgnoreMetadata` | **done** | each question answered from a run |
| 1 | Complete CS2 reader | **done** | all kit files read to the last byte |
| 2 | Textures | **done** | error no worse than BOB's on the kit's pairs |
| 3 | Import core: classification, settings, checks, staging, publishing | **done** | import, reimport and delete by script |
| 4 | Buildings | **done** | the kit's buildings match BOB; one plays in game |
| 5 | Dialog, Imported assets, drag and drop | **done** | a dropped building stands in the tile |
| 6 | Project to mod pack, references followed, team rebuild | 1 to 1.5 | the pack works on a clean install |
| | **First release** | **11 to 17** | |
| 7 | Unit parts, weapons | 2 to 3 | worn by a unit in game |
| 8 | Skeletons and clips, fragment entries | 1 to 1.5 | `.anim` files match BOB's |
| 9 | Events | 1 to 2 | a new clip has its sounds |
| 10 | Vehicles, ships, vegetation, campaign and tile meshes | 4 to 7 | per kind, as phase 4 |
| | **Everything** | **19 to 30.5** | |

Driving BOB instead of phases 1, 2, 4, 7, 8 and 10 would save roughly half, but only for Windows users with the kit.

### Risks

1. **The building logic file** (`_tech.cs2.parsed`): dozens of node types, some seen in one or two files. Mitigation: the corpus, the
   add-on's notes, an error naming any node the importer doesn't know (never silently dropped).
2. **Few samples** for vehicles, artillery and ships (one ship). They come last, and stay marked experimental until seen in game.
3. **Bone order**: BOB numbers bones by sort order, depth and name, the game by the skeleton's own order; a mismatch shreds the mesh in
   game while looking fine in a file check. The importer uses the game skeleton's order and checks it.
4. **"100 %" has no finish line without a list.** The table under "What BOB does" is the proposed one.

## Decisions needed

| # | Question | Recommendation |
|---|---|---|
| 1 | Native port, or drive BOB? | Native; BOB only in tests |
| 2 | Buildings or units first? | Buildings: the Tile tool is in releases and can place them at once; the Unit tool isn't |
| 3 | Copy sources into the project, or leave them where they are? | Copy, and watch the original |
| 4 | Import without a dialog when all is clear? | Settled: yes, with a notice; a setting for "always ask" |
| 5 | Team sharing outside `raw_data/art` | Move the repository's root up to `raw_data`, with a migration |
| 6 | DXT encoder | Settled: our own, no worse than BOB's on every kit texture |
| 7 | FBX and glTF | Later: the importer's core takes a neutral scene, so they can be added in front |
