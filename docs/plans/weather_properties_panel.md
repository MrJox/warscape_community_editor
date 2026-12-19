# Weather tool: retiring the Properties panel

The Weather tool's Properties panel (the raw XML tree of the open file, `tool.rs` `draw_properties`) next to the Inspector, which groups
an `.environment` / `.lighting` file's settings by effect (`wce_weather::environment_sections`). The question (the user, 2026-12-19): is
the panel still needed, or is everything in the Inspector? Not yet: the to-do list below is what the Inspector needs first.

## Status (2026-12-19)

Branch `weather-definitions-panel`. Analysis done (below); nothing built. Next: the user picks the order of the to-do list. Harness:
`wce --script` (the tool's `inspect`-driven commands and `xml_op`), the `wce_weather` tests (`tests/environment_sections.rs`'s Script
inspector).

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

## To do

1. A **filter field** in the Inspector (the user, 2026-12-19): weather Inspectors get too long. Shows only the rows whose label (or
   attribute name) contains the text, with their sections; for every tool's Inspector or the Weather tool's first (to decide).
2. A **Clouds** section: per plane, its templates (probability, this cloud only) and each template's sprites; add, duplicate and
   remove a template or a sprite.
3. **Add a missing element** (at least `WEATHER`) instead of only saying it is missing.
4. **Revert per row** (right-click) and a **Changes** view (in the Inspector or the History panel).
5. Mark what the game ignores: the attributes above under Other attributes say "ignored by the game" (`IGNORED` in
   `environment_sections.rs`) instead of the generic note; the old elements get a note, not editors.
6. Then remove the Properties panel and `.xml` from the tool's `opens()` (the old Changes and revert features live on per 4).
