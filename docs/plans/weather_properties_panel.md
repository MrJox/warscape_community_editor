# Weather tool: retiring the Properties panel

The Weather tool's Properties panel (the raw XML tree of the open file, `tool.rs` `draw_properties`) next to the Inspector, which groups
an `.environment` / `.lighting` file's settings by effect (`wce_weather::environment_sections`). The question (the user, 2026-12-19): is
the panel still needed, or is everything in the Inspector? It was not; the to-do list below added what was missing, and the panel is gone.

## Status (2026-12-20)

Branch `weather-definitions-panel`. Done (not committed yet): steps 1 to 8 below; the Properties panel is gone. Checked: the
`wce_weather` tests (`tests/environment_sections.rs`: filter, revert and Changes, adding a missing element, the cloud shape and sprite
tables with the shapes' chances, what the game ignores); scripted runs with scratch settings (`weather_inspector_filter`, shots of the
filter, a revert button, the cloud tables and sketch, Changes). Not checked by hand: the buttons and the sketch's hover by mouse, undo of
the cloud edits in the app, the weather smoke script (`scripts/weather_check.sh`). Harness: `wce --script` (`weather_inspector_filter`,
`edit_attr`, `xml_op`), the `wce_weather` tests.

## What only the Properties panel does now

Checked on the 489 `.environment` / `.lighting` files of Attila's `data.pack` `weather/` (only one `.lighting` there).

- Every attribute of `LIGHTING`, `SKYGEN`, `SUN_MESH`, `FOG`, `HDR`, `POST_PROCESSING`, `DEPTH_OF_FIELD`, `WEATHER`,
  `WEATHER_SCENE_NODE`, `CLOUD_PLANE_MESH` is in the Inspector (a section or Other attributes). `SCENE`, `SCENE_NODE_LIST`, `SKY_DOME`,
  `SCENE_ENVIRONMENT` hold only a `name`.
- Cloud templates: about 11 `CLOUD` (`probability`, `this_cloud_only`) and 62 `CLOUD_ELEMENT` (`enabled`, `scale`, `offset_x/y/z`,
  `texture_index/row/column`) per file, read by the game and drawn by the viewport (`wce_scene::clouds`); not in the Inspector.
- Structural edits: duplicate, delete, move, add child, add / remove attribute, rename (also `xml_op`). The Inspector adds only a
  missing attribute of an existing element; 51 files have no `WEATHER` element and it only says so.
- Per-attribute "Revert to original" and the Changes tab (every edited attribute, original and new).
- The attribute filter.
- Picking an element of a non-environment `.xml` (the Inspector then shows the selected element's attributes). The tool's `.xml` files are
  now only the VFX tool's (refused) and the definitions file (its panel), so this is unused.

Not needed in the Inspector (docs/re/particles.md, "Elements the engine has no class for"): `WEATHER_DEFINITION_REF`, the old embedded
`WEATHER_DEFINITION_GROUP` / `WEATHER_DEFINITION` / `WEATHER_PARTICLE_DEFINITION`, and `WEATHER_SCENE_NODE@weather_type`,
`lightning_*`, `precipitation_*_height`: the game ignores them all.

## To do (all done 2026-12-19, 7 and 8 on 2026-12-20)

1. A **filter field** in the Inspector (the user, 2026-12-19): weather Inspectors get too long. Shows only the rows whose label (or
   attribute name) contains the text, with their sections. Only the Weather tool's Inspector (the user, 2026-12-19).
2. **Cloud shapes** in each Cloud layer section: per plane, its templates (probability, this cloud only) and each template's sprites; add, duplicate and
   remove a template or a sprite.
3. **Add a missing element** (at least `WEATHER`) instead of only saying it is missing.
4. **Revert per row** (a button after an edited row) and a **Changes** section at the end of the Inspector.
5. Mark what the game ignores: the attributes above under Other attributes say "ignored by the game" (`IGNORED` in
   `environment_sections.rs`) instead of the generic note; the old elements get a note, not editors.
6. Then remove the Properties panel (the old Changes and revert features live on per 4). `.xml` stays in `opens()` with
   `opens_under` `weather/`, so that the game's definitions file still routes here and shows its panel; any other `.xml` is refused.
7. **Cloud shapes readable** (the user, 2026-12-19: the combo box and the stack of rows per sprite were hard to follow): a table of the
   shapes with each one's chance of being taken, a top-down sketch of the picked shape's sprites, and a table of its sprites (a row each,
   plain column names, the attribute names in the tooltips). Needed `Inspector::begin_table` / `table_row` / `table_cell` /
   `highlight_row` / `end_table`, `selectable` and `sketch`.
8. Rename the "Precipitation node" section to **Weather node** (it is the battle's weather and sky object, docs/re/particles.md, "Elements
   the engine has no class for"), its `Enabled` tooltip saying what is known.
