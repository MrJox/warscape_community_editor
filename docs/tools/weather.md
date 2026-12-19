# Weather tool (`wce_weather_tool`)

Opens `.environment`, `.lighting` and `.xml` (`vfx/` files are the [VFX tool](vfx.md)'s and are refused here; the game's
`weather/weather_definitions.xml` shows the Weather definitions panel instead) from the packs or from disk (File > Open file, `--open`, `--open-disk`, double-click in Files). Each file is an `XmlFileDocument` around the
lossless `XmlDoc`: attribute edits are `XmlAttrCommand`s (merge per drag gesture), structural edits (duplicate, delete, move, add child
or attribute, remove attribute) are snapshot commands. Save writes a file of the packs as a loose file into the project's loose folder
(`<projects>/loose/<its path in the packs>`, `Editor::loose_path`; the game's `data` folder is never touched; see [Saving and
exporting](../editor.md#saving-and-exporting)), re-reads it as the new baseline and clears the history, so the saved bytes differ from
the pack file in the edited spans only.

The **Inspector** of an `.environment` / `.lighting` file groups its settings by effect (Sun, Ambient light, Sky, Fog, Exposure and
tone mapping, Colour grading, Depth of field, Water, Wind and snow, Precipitation node, one Cloud layer per plane, then Other
attributes), each with a tooltip (`wce_weather::environment_sections`, `Tool::inspect` of the weather tool; the Properties tab keeps
the raw XML tree for everything else). A setting the file lacks shows dim at the value the viewport assumes
(`EnvironmentParams::default`) and is added to its element (`Op::AddAttr`) when edited; a number the file writes as an integer stays
one while it is whole. Attributes of these elements that no section lists, like the single `low_tones_bias` the battle game ignores,
are under Other attributes. A missing element (a `.lighting` has no `SKYGEN`) is not added.

| Old weather_editor feature (`docs/plans/weather_current_state.md`) | Where it is now |
|---|---|
| Files browser with filter and categories | **Files** panel (and the shared Assets panel, filtered to the tool's types; hidden by default, View > Assets) |
| Properties tree with typed editors, search, per-attribute revert, add / remove | **Properties** panel (tree) and the shared **Inspector** (typed editors for bool, int, float, colour, variance, euler, string) |
| Structural edits with snapshot undo | context menu in Properties; `xml_op`; Ctrl+Z / Ctrl+Y, History panel |
| Changes tab | **Changes** tab of Properties (every modified attribute of the file, revert) |
| Live preview on the sample map, orbit camera, battle lens | shared viewport; the tool's environment document lights `RenderScene::environment` every frame (while the tool has another kind of file open, the last environment it had, as saved; a default dry environment when none) |
| View modes (HDR, albedo, normal, depth, ...) | **Weather scene** bar and `view <n>` |
| Sample map seed and count, re-roll | **Weather scene** bar, `sample`, `reroll` |
| Graphics options (gamma, brightness, SSAO, DOF, shadows, vignette, flare) | Settings > Game, *Graphics* (the game's `preferences.script.txt`, or the editor's own copy) |
| Weather selection database: Pick and Edit tabs (flag bits, categories and values with the game's locked unless Expert, clone a map / climate, coverage grid, conditions grid, problems for the game, undo), Open / Save / Save As / Convert `.xml` and `.bin` (docs/re/variation_db.md). A game without the database (`GameFeatures::variation_db`; Rome 2 picks by the weather folders) has the item disabled, with why | **View > Weather picker** (`WeatherPicker`, `VariationEditor`), `picker`, `pick k=v`, `vdb-script` |
| Weather definitions file (`weather/weather_definitions.xml`) as a tree | **View > Weather definitions** panel (below) |
| CLI `--open`, `--open-disk`, `--cam`, `--frames`, `--shot`, `--capture`, `--view`, `--pick`, `--picker`, `--vdb-script`, `--no-flare` | same flags of `wce.exe`; the weather ones are commands of the tool (`--name args` runs the command `name`) |

**Weather definitions** (`definitions_panel.rs`, View > Weather definitions; docs/plans/weather_definitions_panel.md): the game's only
definitions file (the engine loads `weather/weather_definitions.xml` and no other; [re/particles.md](../re/particles.md), "Weather
definition type and ranges") as a table, a row per `WEATHER_DEFINITION` and a column per attribute the engine reads
(`wce_weather::definitions::COLUMNS`), each header with a tooltip: what it does, its range in the engine, its default. The panel holds the
file itself, the project's copy when there is one else the packs', so the tool's document stays the environment being edited: it has its
own Save (into the project), Undo, Redo and Reload. Its unsaved edits play live in the precipitation (`Editor::set_particle_override`),
the quit prompt lists them (`Tool::unsaved_work`) and autosave copies them (`Tool::autosave_work` returns every piece of a tool's work;
the panel's kind is `weather_definitions`, as the file's copies were when it was a document). Type is a combo of the engine's
`WT_NONE`, `WT_RAIN`, `WT_SNOW`, `WT_DUST`; VFX 1 and 2 are searchable combos of the `vfx/` effects (red: in no pack); numbers drag
within the engine's range, a missing attribute dim at the engine's default and added when edited. Add, Duplicate, Move up / down and
Delete are undoable. **Rename** (double-click the name, or right-click) opens a dialog that first looks for every `.environment` and
`.lighting` naming the definition (`WEATHER@definition_name`, `WEATHER_DEFINITION_REF@definition_name`, exact; on a thread; a file open
in a document is judged by its unsaved text). With none it is an undoable edit; with some, confirming saves the definitions file and
writes each file into the project with only those attribute values changed (one refresh of the mounted files,
`Editor::loose_changed_all`), or edits it in its document when it is open (unsaved). Not undoable: renaming back reverses it.
**Delete** warns with the files that use the definition. `none`, which the game takes when an environment names none, can be neither
renamed nor deleted. The Inspector's `definition_name` (Wind and snow) is a combo of the panel's definitions; a name that is not one
stays, offered last, with why (undefined, another case, or defined by the file itself in the old layout of `weather/lt_rome/`).
Commands: `weather_definitions [show|hide]`, `weather_definitions_set|unset|add|duplicate|delete|rename|users|save|undo|redo|write`,
`assert_weather_definition`.

**Visual editing** (`visual.rs`, an `.environment` / `.lighting` file open): the **sun** is a disc in the sky of the viewport where the
game draws it; dragging it puts the sun under the cursor, and **Ctrl+L** held over the viewport turns it with the mouse's motion
(sideways the azimuth, up and down the elevation, 0 to 90; Unreal's shortcut). The angles are the file's (a tile's battle frame turn
taken off), to a tenth of a degree, and one drag is one undo entry (`XmlFileDocument::edit_setting`, `join_last`). The **Weather
scene** panel has *Compare with saved* (also **C** held over the viewport, `weather_compare on|off`: the file as saved, the project's
loose copy or the packs', lights the scene instead of the edits, with a banner; exposure adapts across the flip as in the game), *Pick
focus* (`weather_pick_focus`: the next click sets DOF_focus to the view depth of the surface under it; ASSUMPTION: the shaders compare
it with view depth) and *Tone curve and histogram* (`weather_tone_panel on|off`: the per-channel S-curve of low_tones_bias /
high_tones_bias as the engine bakes it, the frame's brightness histogram with the clipped and crushed share, read back twice a second
only while open, and the adapted black and white points). The **wind** is an arrow on the ground at the camera's target, the way it
blows (grey while wind_dir_random lets each battle pick); dragging its head sets wind_dir_degrees to a degree (the scene's turn taken
off, as `Renderer::wind_direction_degrees` adds it). *Mix with another file* (`mix.rs`, `weather_mix <file> <t> | off`,
`weather_mix_save <path>`): while the section is open the viewport cross-fades the open file to another (`blend_environments`, the
game's cross-fade), and *Save the mix* writes it as a new `.environment` of the project's loose folder: the nearer file's text (its
switches, texts and cloud layers) with every number of the sections the mix's (`XmlFileDocument::write_numbers_of`); a name the packs
or the project have already is refused, and the new file is opened when the open one has no unsaved edits. The sun and wind handles are
off while comparing or mixing. *Fog distances* (`weather_fog_rings [on|off]`; no argument logs them) rings the ground around the point
below the camera where the fog over it reaches 25, 50 and 75 %, from the fog shader's formula ([re/renderer.md](../re/renderer.md),
"Battle fog"): the distance fog, the height fog at the ground's height and the clear distance's fade-in; they follow the camera as the
fog does, and show the game's fog (the camera chip's fog amount thins the drawn fog, not the rings). The sun handle: Ctrl+L held owns
the sun (a click meanwhile is swallowed), and a drag of the disc keeps it until its release. `weather_sun_disc` and `weather_wind_tip`
say where the handles are, for scripted drags. *Compare with saved* splits the viewport: the file as saved left of a line you drag,
drawn by a **preview renderer** (`preview.rs`, `Renderer::new_sharing`: the main renderer's models and textures, its own exposure,
cubes, wind and particles, so neither disturbs the other; shown without a copy, `ImageTextures::show_view`, under the compass,
`Tool::viewport_underlay`; dropped after 10 s idle); holding C flips the whole view. *Preview without* (`weather_without <part>
on|off`) takes fog, clouds, precipitation, the tone curve, colour grading or depth of field out of the viewport's light only, with a
banner. The Inspector's **Fog** section ends with the fog's opacity over flat ground by distance (`Inspector::plot`), its **Sky**
section with two **sky strips**, the game's sky looking up towards the sun and away from it through the whole pipeline (`sky_strip.rs`,
`Inspector::images`, `inspect_environment_with`; `weather_sky_png`): each by a preview renderer of its own, drawn again once the light
has been still for 0.3 s (not during a drag: each drawing makes the preview's cubes again) and shown from its target without a copy
back. The Inspector's sections fold (`Inspector::open_section`, open by default). The histogram's copy of the frame comes back without
waiting for the GPU (`image_io::Readback`). The **Weather gallery** (View > Weather gallery or the Files panel's *Gallery*,
`weather_gallery on|off|refresh [filter]`, `gallery.rs`) draws the listed .environment files (60 at most) on the scene from the camera
of when it opened, one per frame; a click opens one. A **reference screenshot** (`reference.rs`, `weather_reference <png>
[over|corner|off] [opacity]`): a PNG fitted to the viewport keeping its proportions, over it at an opacity or in its corner; *Compare a
spot* (`weather_reference_compare x y`) gives the screenshot's colour and the render's at a click, and how they differ in brightness
and warmth (a guide: the files' colours are lit and tone-mapped, so a picked colour is not written into the file; the two must be
framed alike). The keys are in Settings > Shortcuts (Weather). The ideas not done yet: [plans/weather.md](../plans/weather.md), Open 3.

The render regression is the `wce` captures (`scripts/shots.sh`); `scripts/weather_check.sh` is the tool's scripted gate.
