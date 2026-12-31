# Warhammer III support

**Status** (2026-12-26, branch `feature/wh3-campaign-lighting`): step 1 done: the Weather tool opens, edits and saves Warhammer III's
`.environment` and `.lighting` files, without drawing them. Next: step 2 or 3. Harness: `cargo test -p wce_weather --test
environment_sections` (made-up files; no file of the game is in the repository). The tool is `Unfinished` for this game (2026-12-31), so
only development builds offer it (docs/editor.md).

Warhammer III is of a later engine generation than Attila, Rome 2 and Thrones: PFH5 packs, a 64-bit executable, another environment
format, other shaders. The other games' path (docs/plans/rome2.md: a `GameProfile`, tools hidden until they read the game's files)
fits, tool by tool, with one addition: `GameFeatures::rendering` is off, so no renderer is made for it and only tools that edit without
a scene are shown.

## Step 1: environments and lightings edited: done

- `GameProfile::WARHAMMER_3`: the manifest lists the release's packs (all 271 on disk, every language). `default_environment` and the
  launch keys are the game's; the map facts and the graphics catalogue are not read from it: only hidden tools use them.
- The format: [weather_files.md](../formats/weather_files.md#warhammer-iiis-environments-environment_file). The Inspector:
  [weather.md](../tools/weather.md). Three Kingdoms' files have the same root (version 12; docs/plans/three_kingdoms.md): not tried
  here, and its Weather tool stays hidden.
- Checked on the 92 files of the release: each saves byte for byte unedited; each numeric attribute set alone (25,086 edits) changes
  only its own bytes; every Inspector row has an id of its own, and an edit of a number or a colour is one undo entry.
- Checked in the game (Immortal Empires, one camera, before and after): `bretonnia.environment` with a lower sun and another
  `sun_colour`, saved by the editor on Windows and put in a mod pack, lights the campaign map accordingly.
- The Weather definitions panel reads and writes the file as it is (Attila's format); its tooltips and ranges are Attila's, not checked
  here. A rename also writes the names in the environments and the `.environment_group` files.
- The tooltips go by the settings' names and Attila's settings: assumptions. Measured in the game (campaign map): `target_exposure` 2.3
  to 1 takes about 20 % of the light away, `ambient_fudge_factor` 4 to 1 about 22 %, and the height fog is at an absolute height.

## Step 2: the campaign's lighting zones: todo

`terrain/campaigns/<map>/environment_collection.xml` places the environments on a campaign map, as Attila's does, with cylinders
besides the spheres. Editing it needs no renderer.

## Step 3: `.environment_group` files: todo

Several environments by time of day in one file: the Inspector on one of them at a time.

## Step 4: the viewport: todo, the large part

The renderer reads Attila's shaders by name; most of those names are not in Warhammer III's `shaders.pack`, and its lighting is in
other units (sun scales of tens of thousands against 1 to 5). To be planned from captures, as docs/plans/campaign_tilemap_rome2.md.
