# Importing assets

An artist's files become the files the game reads, without BOB (`wce_import`, headless; the dialog, the panel, drag and drop and the
commands are in `wce_editor/src/imports/`). Total War: Attila only. What is planned beyond this:
[plans/asset_import.md](plans/asset_import.md). What BOB does with the same files: [re/bob_assets.md](re/bob_assets.md).

## What can be imported

| File | Becomes |
|---|---|
| `.tga` | `.dds`. The end of the name says what it is (`_diffuse`, `_normal`, `_gloss`, ...); `_gloss` and `_level`, and `_mask1` to `_mask3`, become one texture, and one of them brings the others from its folder or the project |
| `.dds`, `.rigid_model_v2`, `.anim`, `.cs2.parsed` | the same file, checked |
| `.cs2` of a building | its models, collapses, logic file, defence zones and database rows ([below](#buildings)) |
| `.cs2` of a unit part (skinned: a body, a helmet, clothes) or of a weapon, shield or crest (rigid) | its model ([below](#unit-parts-and-weapons)) |
| `.cs2` of an animation or a skeleton (a skeleton with its `.bone_table` beside it) | its `.anim`, a skeleton's `.bone_inv_trans_mats` too ([below](#animations-and-skeletons)) |
| `.meta`, `.snd.meta` beside an animation's `.cs2` or `.anim` | the animation's events and sounds, kept as they are ([below](#events-of-an-animation)) |
| any other `.cs2` | nothing yet: its kind (a ship, vegetation, ...) is told and its meshes are checked, then it is refused, as it has no converter |
| anything else | refused, with what to do instead ("Export it as CS2 first.") |

A `.cs2`'s kind comes from its contents where they tell (pieces with destruction states, bones, no mesh), else from its folder
(`wce_import::scene`). All 701 in the kits are told, but for one with cameras only.

## In the editor

**File > Import...** (several files at once), or files and folders dropped on the window, in any tool. When nothing about them is
unclear or wrong they are imported at once. A notice at the bottom right says what became of them, with **Settings...**, **Undo** and,
when the open tool can use the asset, **Place**. Undo puts the project's files back as they were, unless one was edited since.

**The textures of a building or a unit part** come by themselves (`wce_import::wanted`): a CS2 has the path of each on the artist's
machine. One that neither the project nor the game nor a mod has is imported from there, into the folder the model looks in; with no
file at that path, the model is imported all the same and a warning names the texture and the path. It is there (and placed) first; its
textures follow in the background, and each is drawn as soon as it is made. The card at the bottom right shows how far it is, with
**Cancel**; then one notice tells of all of it, and its Undo takes all of it back.

Where the game has a texture of that name, it is used, and nothing is converted. When the file the CS2 names is on this machine too,
the notice says so and offers **Use my textures**, which replaces the game's. A path to another computer (`\\server\...`) is never
opened, as a CS2 may be a stranger's; a `.psd` or `.png` there is named, to be saved as TGA. The files of a gloss map or a mask are
taken from one folder. The game files made of a teammate's import bring no textures from paths: those are of another machine.

**The dialog** (`dialog.rs`) opens when something needs an answer or is wrong, for **Settings...**, and for every import when **Always
show the import dialog** is on (Settings > General). Left: the assets, what needs an answer first; Ctrl and Shift select several, which
are then changed together. Right: what is wrong with it, and its settings; the rare ones are under Advanced. **Import** takes those
that are ready; the others stay in the dialog.

**A drop** (`drop.rs`) says while the files hover what happens with them. One building dropped on the 3D view of the Tile or Prefab
tool stands on the ground there, selected, as one undo step; undoing the import takes it away too, as long as the document was not
edited since. Several buildings are only imported. In the Unit tool one part dropped on the soldier is worn by it
([below](#unit-parts-and-weapons)), and one animation is played by it ([below](#animations-and-skeletons)). A sound replaces the one selected in the Audio tool; elsewhere the notice leads
there. A `.blend` is refused ("Export it as CS2 first."); when a Blender is there without the Total War add-on, the notice offers to
install it ([editor.md](editor.md#the-blender-add-on)), as the empty Imported assets panel does.

**View > Imported assets** (`panel.rs`) lists what the project has, with pictures and whether it is up to date. A double click or
**Place** has the tool place a building with the next clicks; the right-click menu has Reimport, Settings..., Show the source and
Delete (with an Undo in its notice). **Used by** names the project's tiles, prefabs and files that use it (`users.rs`,
`wce_import::pack::used_by`; the tools say what theirs use, `Tool::project_uses`), and Delete asks first when something does.

**Changes on disk** (`watch.rs`): the sources, where they were copied from, and the game files are looked at every 2 seconds on a
thread. A change is taken up when the file is the same at two looks, so that one still being written isn't read. The editor then offers
**Reimport**, once for each change; Settings > General > **Reimport changed files without asking** does it at once.

A tool takes part through `Tool::import_use`, `use_import`, `drop_hint` and `take_dropped`; `Tool::game_files_changed` tells every tool
which loose files are new, and an open tile reads its buildings again.

**The project of somebody else** (`watch.rs`, `wce_import::rebuild`): the sources and settings files are shared, the game files are
not. When the project gets an import this machine has not made (an update of the art repository, a shared zip, a copied folder), or a
newer one, its game files are made at once, with a notice. Only files the editor made here itself are replaced (`imports.toml` has
their hashes); one that was edited by hand stays, and the notice names it. When an import is gone but its game files are still here, a
notice offers to delete them. An address that Git LFS left in place of a source is refused as such.

## The project as a mod pack

**File > Export > Project to mod pack...** (`wce_editor/src/project_pack.rs` over `wce_import::pack`), in every tool: the project's
imports, its other files in `loose/`, and its tiles, each with a tick. New things are in; the tiles are not until they are ticked. The
ticks and the pack's path are remembered per game.

- What is used goes along, ticked or not: references are followed from tiles to buildings to models to textures (`wce_vfs::uses`), and
  a building's table rows go with it.
- What only another mod pack has is not copied: the window names the pack, as players need it too. What nothing has is named; the pack
  is written all the same.
- The window also names imports that are not up to date (with **Reimport**), files that take the place of the game's own, empty files
  (left out: one would remove the game's file), and effects and shaders, which the game doesn't read from a mod pack
  ([re/game_command_line.md](re/game_command_line.md)).
- A tile is compiled as its own To mod pack does it. One that is in no tile map is asked what kind of battle its custom map is for, or
  none.
- The pack is written new and read back, only once everything is compiled. The game's own packs are refused; another pack that was not
  written from here is replaced only when the user ticks that.

The Tile and the Unit tools' own To mod pack add what theirs use of the project in the same way (`Editor::pack_along`). **Share
project...** and **Share prefab...** put the sources and settings files of the imports they use into the zip; the one who gets it has
the game files made.

## Commands

| Command | Does |
|---|---|
| `import <file or folder>... [choices]` | imports; a folder with everything in it; a building with the textures it needs |
| `reimport <asset>...\|changed\|all [choices]` | imports again with the settings of the last time; `changed`: what `imports` doesn't call up to date or edited |
| `delete_import <asset> [overwrite]` | deletes the game files, the project's copies of the sources and the settings file |
| `imports` | lists what was imported and how it stands: up to date, source changed, game file missing or edited |

| `project_pack list` | what the project has for a mod pack, `[x]` when ticked |
| `project_pack tick\|untick <name>\|all`, `project_pack answer <tile> land\|siege\|naval\|none` | the ticks; the kind of a tile's custom map |
| `project_pack check` | what the pack would have, take along and lack; the tiles, which are not compiled for it, are left out |
| `project_pack write <pack> [overwrite]` | writes it; `open` and `close` show and hide the window |

`<asset>` is a name `imports` lists or the end of one, a game file it made, or its source's path. The work goes on a thread; a script
waits at its line, and the line fails when something was not imported (what could be, was). Quitting waits for it. The choices:

- `for=building|unit|ship|decal|campaign`: what a texture is for, which is where it goes. Remembered for the next one on this machine.
  Without it the folder tells, when the file is in a copy of the kit's `raw_data`.
- `to=<folder>`: the game's folder, over `for`.
- `role=colour|normal|...`, `max_size=<pixels>` (0: as large as the source): for textures.
- `kind=<kind>`: for a `.cs2` that nothing tells the kind of.
- `skeleton=<name>`: for a unit part or an animation.
- For animations: `fps=<number>`, `body=turn|move`, `face=still|turn|move`, `hands=still|turn|move`.
- `overwrite`: files that were edited, or that no import made, are written over.
- `from=original|project` (reimport): which copy of the source, when both changed.
- For buildings: `category`, `sound`, `hit_points`, `burns=yes|no`, `collision_3d=yes|no`, `joiner=yes|no`, `auxiliary=yes|no`,
  `gun=<type>|none`, `fire_spacing=<metres>`, `fps=<number>`.

For scripts that check the interface: `import_files <files>` (as the menu), `drop <x> <y> <files>`, `drop hover <x> <y>`, `drop off`,
`import_wait`, `import_place [name]` (a slot of the list that a notice's Wear opened; without a name, the list), `import_dialog [open
<asset>|import|cancel|select <name>|set <choices>]` and `import_notice [use|settings|undo|reimport|close]`; without a word the last two
say what is shown.

## Where the files are

| | Folder of the project |
|---|---|
| Sources | `assembly_kit/raw_data/art/...`, which the art repository shares: the same folder as in the kit they are from (`art/imported/...` for one outside `art`), else one for what they are for. Those of files that are only copied: `art/ready/...` |
| Settings | `<asset>.wce_import` beside the source |
| Game files | `loose/...`, which is read before every pack. Names are made lower case, with `_` for a space |

A source is copied into the project unless it is there already; deleting the import then leaves it. Where it was copied from is
remembered per machine (`imports.toml` in the settings folder), so that a change there is noticed.

## Settings

The first of these that has them (`wce_import::settings`): the choices of the command; the last import; a `rules.bob` that covers the
source (`TargetPath`, `CompressionFormat`, `Compressor`, `NeedGammaCorrection`, `PremultipliedAlpha`, `MaxSize`, up to the folder called
`raw_data`); the last choice of `for`; BOB's default. They are all written to the settings file, so that the kit isn't needed again and
everybody with the project gets the same files:

```toml
version = 1
kind = "texture"
target = "rigidmodels/buildings/textures"

[texture]
role = "colour"
compression = "dxt1_with_holes"
power = 0.4545454680919647
premultiply = false
short_chain = false

[[source]]
file = "wall_diffuse.tga"
hash = "c412-38c5ae1b2ff0f325"

[[output]]
file = "rigidmodels/buildings/textures/wall_diffuse.dds"
hash = "b8-90a1d2a2f8f5b1c3"
```

A building's file has a `[building]` table instead, a unit part's or a weapon's a `[part]` table, an animation's a `[clip]` table, with
the settings below.

A hash is the length and FNV-1a of the contents. Keys an editor doesn't know are kept; a file with a higher `version` is not touched.

## Buildings

`import wall.cs2` is enough (its textures come from where it says they are, or import them with it): the building can be placed, launched
in a battle and packed at once. Its key is the file's name. The objects of the scene are told by their names, those the 3ds Max scripts
and the Blender add-on give them:

| Name | What it is |
|---|---|
| `piece01_destruct01_lod01` | what is drawn: piece 1, intact (`destruct02` and on: damaged), nearest level of detail. `gate_closed_lod01`, `gate_open_lod01`: a gate's |
| `piece01_destruct01_collision3d` | what can be hit, climbed and burnt; `collision3d_gate_closed`, `collision3d_gate_ajar`: a gate's |
| `piece01_destruct01_hard`, `..._outline01_hard`, `..._gate_closed_hard` | lines around what soldiers can't walk through |
| `piece01_destruct01_platform01`, `..._pipe_ladder01`, `..._soft_collision01` and the like | where they walk, what they climb, posts they walk around |
| `EFline_piece01_destruct01_line01`, `DockingLine_...` | where they stand to shoot and where siege equipment docks, from the object's properties |
| `building_piece01_destruct01_anim` | a part of a collapse or of a moving gate |
| `region_zone01`, `flag` | a defence zone, the capture flag's place |

The files, all in `loose/`: `rigidmodels/buildings/<key>/` with a model a piece and level (and one a clip, with its `.anim`),
`<key>_tech.cs2.parsed` and, with zones, `<key>_zone_tech.xml`; `db/battlefield_buildings_tables/wce_building_<key>` and
`db/models_building_tables/wce_building_<key>`, a row each. When the game has a building of that key, its `battlefield_buildings` row
is kept (a note says so). A building below `architecture/global/` has its textures in `rigidmodels/buildings/textures/global/`.

| Setting | `rules.bob`, `[Building]` | Usual |
|---|---|---|
| `category`: one of the game's `battlefield_building_categories` | `Category` | `generic` |
| `sound`: what it sounds like when hit | `AudioMaterial` | `wood` |
| `hit_points` | `HitPoints` | 500 |
| `textures`: the game's folder | `TexturePath` | `rigidmodels/buildings/textures` |
| `can_burn` | `CanBurn` | yes |
| `fire_spacing`: metres between places that can burn | `IncendiaryRadius` | 9 |
| `fps` of the collapses | `AnimationFPS` | 20 |
| `collision_3d` | `Collision3D` | yes |
| `joiner`, `auxiliary` | `Joiner`, `Auxiliary` | no |
| `gun_type` | `GunType` | none |
| `lod_distances` | `LODDistance1` to `5` | 100, 200, 400, 500, 1000 |

**Errors**: a material without a diffuse texture, or none of the game's; no object that is a building's. **Warnings**: a texture
neither the project nor the game has; a collision mesh turned inside out; platforms that look down (turned over); an outline that is
open or has fewer than three points; more than one `hard` line; hard, outline and gate lines mixed in one piece (it gets no footprint,
so soldiers walk through it); firing and docking lines without their properties; names that say nothing.

Launch in game takes the imported buildings of the tile along: their files, the textures these name, and their rows.

## Unit parts and weapons

One `.rigid_model_v2` (`wce_import::part`). A CS2 with skinned meshes is a **unit part**, one with rigid meshes only that nothing else
claims a **prop** (a weapon, a shield, a crest). The objects of the scene:

| Name | What it is |
|---|---|
| `helmet_lod1` to `helmet_lod5` | what is drawn, nearest level of detail first; several meshes may have the same number |
| `AP_crest` | a place where other models are put, called `crest`; it belongs to the bone it is below |
| anything without a material | a helper, left out |

A part of the skeleton of men also gets the places `weapon_01` to `weapon_05` for its weapon bones, as the game's own models have.

**The folder** ("Part of" in the dialog) is what tells a helmet from a cloak: `variantmeshes/_variantmodels/...`. The first of these
that says: the choice; the last import; a `rules.bob`'s `TargetPath`; the source's own folder below `VariantModels` of a kit's
`raw_data` (also a copy of it); the folder of what the soldier wears where it was dropped. Else it is asked, from a list of the game's
folders.

**The skeleton** (`wce_import::skeleton`): one of the game's or the project's `animations/skeletons` that has every bone the vertices
move with; best first by the bones the scene has, how near they are, and battle skeletons (two bones a vertex) before cinematic ones.
It is asked only when the best is a guess. The bones' numbers in the model are the skeleton's own order.

| Setting | `rules.bob`, `[RigidModelV2]` | Usual |
|---|---|---|
| the folder | `TargetPath` | as above |
| `skeleton` | `AnimationType` | the best match |
| `textures`: the folder below its own | `TextureSubFolder` | `tex` |
| `lod_distances` | none (BOB ignores `LODDistance1` to `4`) | 100, 200, 400, 500, 1000 |

**Errors**: a bone the skeleton doesn't have; vertices without a weight; a drawn mesh without a level's number beside others that have
one; a rigid mesh in a skinned part, or the reverse. **Warnings**: bones more than 5 cm from the skeleton's; one level of detail only;
more than 10,000 triangles; a texture nobody has. A note says when vertices move with more bones than the skeleton's models have: the
strongest are kept and make up the whole.

**In the Unit tool** (`wce_unit_tool/src/wear.rs`): a part dropped on the soldier joins the choices of the slot of the part under the
cursor, or of the selected slot; the soldier wears it at once, as one undo step that the import's Undo takes away too. When the game
keeps models of that folder in other slots (a shield dropped on a helmet), or nothing is under the cursor, it is imported and the
notice's **Wear** lists the slots, the likeliest first. The definition is saved by the user. Nothing in a slot is replaced: to have
every man wear it, delete the slot's other models.

## Animations and skeletons

**An animation** (`wce_import::clip`) is a `.cs2` without a mesh in which something moves. It becomes one `.anim`; its folder is the
choice, that of the last import, its place in a kit (`rules.bob`'s `TargetPath`, else the source's own folder below `animations`), else
`animations/imported`.

**Its skeleton** is the game's or the project's with the bones the scene has, told apart by how long the bones are. It is asked only when
bones are missing, or several are as near. Skeletons that come in the same import are made first and count too.

What it has of each bone depends on what the bone is for, which the skeleton's `.bone_table` says (the project's or the kit's); without
one, what most of the game's own clips on that skeleton have:

| Setting | `rules.bob`, `[Animation]` | Usual |
|---|---|---|
| `skeleton` | `AnimationType` | the best match |
| `fps` | `FPS` | 20 |
| `body`: bones of the body turn, or turn and move | `CoreTranslations` | turn |
| `face`, `hands`: left to the game, turn, or turn and move | `FaceTranslations`, `FaceRotations`, `LeftHand...`, `RightHand...` | left to the game |

The root and places for weapons always turn and move.

**A skeleton** (`wce_import::rig`) is told by its folder (`animations/skeletons`) or a `.bone_table` of its name beside it, and goes to
`animations/skeletons`. The bone table is kept with the source; given by itself, it brings its skeleton. Without one, every node is a
bone, with a warning.

**Questions**: a skeleton nobody has. **Errors**: half of the skeleton's bones missing; more than 20,000 frames (a time range
left at the scene's); a bone table that names what the scene lacks. **Warnings**: some bones missing; bones of the body more than
3 cm from where the skeleton has them, which the clip leaves out (`body=move` keeps it); scaled bones; nothing that moves. A note says
when faces or hands are animated but left out.

**In the Unit tool** (`wce_unit_tool/src/clips.rs`): an animation dropped on the soldier plays at once, if it is for the soldier's
skeleton; one for the mount's or another is imported only, and the notice says why. The notice's **Use for...** lists the unit's
actions, the likeliest first by the names, with a filter. The action then plays this clip only, for this unit only (and those with
the same `land_units` row, which it names):

- The unit gets a table of its own, `animations/animation_tables/wce_<unit>_animation_tables.txt`, a copy of the one it had, and copies
  of the fragments that have the action, `animations/animation_fragments/wce_<unit>_<fragment>.txt`; every other line stays as it was.
- Its `land_units` row, in the project's `db/land_units_tables/!wce_unit_tool`, names that table.
- The clip has the old one's sounds and events, fitted to it, unless it has its own ([below](#events-of-an-animation)).
- One of the game's clips can be given too (**Use for...** on the timeline and in the viewport's *Animation* chip).
- **Put back the game's** (the viewport's *Animation* chip) removes the unit's table, fragments and row; the clip stays imported.

A mod pack of the unit takes all of it along, and so does the project as a mod pack: a unit's row, its table, the fragments and the
clips bring each other.

## Events of an animation

What happens during a clip is in two files beside it, which the line of a fragment names: `<clip>.meta` (how the hands are held, when a
blow lands, effects, props, animations laid over it) and `<clip>.snd.meta` (its sounds). BOB makes neither. `wce_import::events` does:

- **An artist's own**: files of the scene's name beside the `.cs2` (`walk.cs2`, `walk.meta`, `walk.snd.meta`) come along with it, byte
  for byte, and are watched as it is. A damaged one is an error.
- **Fitted**: a clip given to an action in the Unit tool, without any of its own, gets those of the clip it replaces. All move to the
  same share of the new clip. The footsteps go where its feet land (`steps`: a foot or a toe that comes to rest near the ground), with
  the game's walking or running sounds, whichever the old clip had. When no foot lands, the old footsteps stay at their share.
- **Edited**: on the timeline of the Unit tool ([tools/unit.md](tools/unit.md), "Animation events"). `events::keep` writes the game's
  files and the ones beside the source, so a team gets them, and importing the `.cs2` again leaves them as they are. Those of the
  game's clips are kept for one unit only, in `animations/units/wce_<unit>/`, or for all that use them, as copies in the game's places.

Against the game's own clips (`events_check`: each fitted to itself): of the footsteps of walks and runs 80 % are found, of the others
73 %; four in five of those found are the game's, 94 to 95 % of them the right foot. The other events are not changed in any of the
3,414 clips. Clips of creatures without the feet of a man or a horse keep the old footsteps.

## What is checked

A problem is a note (decided or put right), a warning (imported all the same), a question (not imported until a choice answers it) or an
error (not imported). Questions: a name that doesn't say what the texture is; a ready file without a folder; a game file or a copy of a
source that was edited by hand or that no import made; a source edited in both places. Errors: damaged files, sides that are not
multiples of 4, a gloss map or level map of another size, a level map alone, two imports for one game file, a mesh with a material but no
UVs. Warnings: one or two of the three masks, an empty alpha channel, a game file over 16 MB, and a name that replaces a file of the
game's packs.

What was converted is read back with the editor's readers before anything is written. Then all of an asset's files are written or none:
they are staged beside their places and renamed; when a rename fails, those before it are put back (`publish.rs`). The settings file is
the last, so an import cut off by a crash shows as edited or changed and can be run again. A game file that an import no longer makes is
deleted, unless it was edited.

The renderer reads the new files at once: what draws with a texture, or lacked it, gets the new one in place, and an open tile shows an
imported building's new model. A procedural wall built from an imported building keeps the old one until the tile is opened again.

## Checks

- `cargo test -p wce_import`.
- `import_check` (an example, a gate on part of the campaign kit): imports a kit's textures into a throw-away project, compares where
  they go with BOB's own files, reimports and deletes them, and tells the kind of every `.cs2`. Over the kits, all 247 textures that BOB
  also made are where BOB put them.
- `building_check` (an example, a gate when `WCE_BOB_BUILDINGS` names BOB's output): converts the kit's buildings and compares every
  property with BOB's files; what differs and why: [re/bob_assets.md](re/bob_assets.md), "What is not as BOB has it".
- `part_check` (an example, a gate when `WCE_BOB_PARTS` names BOB's `working_data`): the same for unit parts, weapons and shields; what
  differs and why: [re/bob_assets.md](re/bob_assets.md), "Unit parts".
- `clip_check` (an example, a gate when `WCE_BOB_CLIPS` names BOB's `working_data` and `WCE_BOB_CLIPS_RAW` what it was made of): the same
  for animations and skeletons, byte for byte: [re/bob_assets.md](re/bob_assets.md), "Clips".
- `events_check` (an example, a gate): the events of each of the game's clips fitted to the clip itself: how many of its footsteps are
  found, how many of those found it has, and that nothing else changes.
- `scripts/import_check.sh` (a render gate, `import_tool_check`): the commands in `wce`, then the menu, the dialog, the notices and the
  offer to reimport; with `WCE_BUILDING_CS2` (a building's `.cs2`) also a drop on a tile, the project as a mod pack, and a shared zip whose
  game files are made; with `WCE_PART_CS2` (a helmet's) a drop on a soldier, its undo, and the unit's definition as a mod pack.
