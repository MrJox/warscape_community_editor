# Weather definitions panel: plan

`weather/weather_definitions.xml` edited in its own Weather tool panel, as a table, instead of as a document of the Files list.

## Status (2026-12-19)

Branch `weather-definitions-panel` (committed 4b441a94; the RE follow-up of the same day, docs/re/particles.md "Who reads a
definition" and "Elements the engine has no class for", is not committed yet). Next work: docs/plans/weather_properties_panel.md.
Steps 1 to 6 done. Checked: the
`wce_weather` tests (new `definitions` unit tests, the `definition_name` combo test); a scripted run with scratch settings and projects
(edits, undo, `none` refused, add, duplicate, delete, rename of `rain heavy`: 21 files written, each differing from the copy that wins
in the mounts by the name only; the untouched file and the file after undoing every edit byte-identical to `data.pack`'s); a shot of the
panel. Not checked by hand: the dialogs, the vfx combo's search and the Inspector combo in the app (clicks), autosave and restore, the
quit prompt. Next: the user tries it; fmt and clippy before the commit. Harness: `wce --script` with the panel's commands.

## Decisions (2026-12-19, the user)

- One file only: the engine loads the fixed path `Weather\weather_definitions.xml` (Attila, Rome II and Thrones' `empire.retail.dll`);
  a mod's copy replaces the game's. The Files list's "Weather definitions" category goes; the panel always edits that path (the
  project's copy when there is one, else the packs').
- Its own dockable "Weather definitions" panel; a table, one row per `WEATHER_DEFINITION`, a tooltip on every column header.
- An environment's `WEATHER@definition_name` is a combo box of the definitions (the panel's, unsaved edits included).
- Rename: a dialog with the new name and the files that name the old one; confirming saves the definitions file and every
  `.environment` / `.lighting` naming it (`WEATHER@definition_name`, `WEATHER_DEFINITION_REF@definition_name`) into the project at
  once, not undoable (renaming back undoes it). A file open in a document is edited in its document instead (left unsaved).
- Delete: allowed with a warning listing the files that use it. `none` can be neither renamed nor deleted.
- `type`: every value the engine accepts (`WT_NONE`, `WT_RAIN`, `WT_SNOW`, `WT_DUST`), with what each does.
- `vfx1` / `vfx2`: combo boxes of the `vfx/*.xml` effects, with a search field.
- Autosave: `Tool::autosave_work` returns a list, so the panel and the weather database both have copies.

## Findings (2026-12-19)

- `type` is the engine enum `WEATHER_TYPE_NEW` (`WT_NONE` 0, `WT_RAIN` 1, `WT_SNOW` 2, `WT_DUST` 3; also accepted: `None`, `Rain`,
  `Snow`, `Dust`); the seven `WT_DRY_BREEZE` ... `WT_SNOW_STORMY` are the older `WEATHER_TYPE`, used by `WEATHER_SCENE_NODE@weather_type`.
  Same enum in Rome II and Thrones. Every game shader that reads `g_weather_type` (1002 of Attila's: buildings, terrain, trees) only
  tests `== 1`; details in docs/re/particles.md.
- The engine names no definition; no DB table names one. The kit's 935 environment and lighting files name 20 values; `dry breezy`
  277 times. Some name undefined ones (`battle_falling_ash`; `Dry breezy`, `Dry gusty`, `Snow gusty` capitalised): the combo box keeps
  and flags them. Whether the game's lookup ignores case is not known.

## Steps

1. RE notes: docs/re/particles.md (type enum, ranges), docs/formats/weather_files.md (one file, its elements).
2. `wce_weather::definitions`: the columns (attribute, tooltip, kind, range), the names of a file, references of a name in an
   environment file and renaming them losslessly. Unit tests.
3. `wce_editor` autosave: tool work as a list, keyed by tool and kind.
4. `wce_weather_tool::definitions_panel`: the panel (file bar, table, add / duplicate / delete, rename and delete dialogs, the reference
   scan on a thread), live precipitation (particle override), unsaved work for the quit prompt, autosave and restore.
5. The Weather tool: the panel drawn and in View, the Files category gone, `open` of the file shows the panel, the Inspector's
   `definition_name` combo box.
6. Script commands for the panel; docs/tools/weather.md.
