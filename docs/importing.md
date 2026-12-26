# Importing assets

An artist's files become the files the game reads, without BOB (`wce_import`, headless; the commands are in `wce_editor/src/imports.rs`).
What is planned beyond this, a dialog and drag and drop among it: [plans/asset_import.md](plans/asset_import.md). What BOB does with the
same files: [re/bob_assets.md](re/bob_assets.md).

## What can be imported

| File | Becomes |
|---|---|
| `.tga` | `.dds`. The end of the name says what it is (`_diffuse`, `_normal`, `_gloss`, ...); `_gloss` and `_level`, and `_mask1` to `_mask3`, become one texture, and one of them brings the others from its folder or the project |
| `.dds`, `.rigid_model_v2`, `.anim`, `.cs2.parsed` | the same file, checked |
| `.cs2` | nothing yet: its kind (building, unit part, clip, ...) is told and its meshes are checked, then it is refused, as no kind has a converter |
| anything else | refused, with what to do instead ("Export it as CS2 first.") |

A `.cs2`'s kind comes from its contents where they tell (pieces with destruction states, bones, no mesh), else from its folder
(`wce_import::scene`). All 701 in the kits are told, but for one with cameras only.

## Commands

| Command | Does |
|---|---|
| `import <file or folder>... [choices]` | imports; a folder with everything in it |
| `reimport <asset>...\|changed\|all [choices]` | imports again with the settings of the last time; `changed`: what `imports` doesn't call up to date or edited |
| `delete_import <asset> [overwrite]` | deletes the game files, the project's copies of the sources and the settings file |
| `imports` | lists what was imported and how it stands: up to date, source changed, game file missing or edited |

`<asset>` is a name `imports` lists or the end of one, a game file it made, or its source's path. The work goes on a thread; a script
waits at its line, and the line fails when something was not imported (what could be, was). Quitting waits for it. The choices:

- `for=building|unit|ship|decal|campaign`: what a texture is for, which is where it goes. Remembered for the next one on this machine.
- `to=<folder>`: the game's folder, over `for`.
- `role=colour|normal|...`, `max_size=<pixels>` (0: as large as the source): for textures.
- `kind=<kind>`: for a `.cs2` that nothing tells the kind of.
- `overwrite`: files that were edited, or that no import made, are written over.
- `from=original|project` (reimport): which copy of the source, when both changed.

## Where the files are

| | Folder of the project |
|---|---|
| Sources | `assembly_kit/raw_data/...`: the same folder as in the kit they are from, else one for what they are for. Those of files that are only copied: `assembly_kit/working_data/...` |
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

A hash is the length and FNV-1a of the contents. Keys an editor doesn't know are kept; a file with a higher `version` is not touched.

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

Models already on screen keep the texture they loaded: the new one is read when the document is opened again.

## Checks

- `cargo test -p wce_import`.
- `import_check` (an example, a gate on part of the campaign kit): imports a kit's textures into a throw-away project, compares where
  they go with BOB's own files, reimports and deletes them, and tells the kind of every `.cs2`. Over the kits, all 247 textures that BOB
  also made are where BOB put them.
- `scripts/import_check.sh` (a render gate, `import_tool_check`): the commands in `wce`.
