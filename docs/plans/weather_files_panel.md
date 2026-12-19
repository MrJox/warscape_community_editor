# Weather tool: one Weather files panel

## Status (2026-12-20)

Branch `weather-definitions-panel`. Done (not committed yet): the Files panel, the Weather gallery and the Weather picker's Pick tab
are one **Weather files** panel; the picker's Edit tab is the **Weather database** window. Checked: scripted runs with scratch
settings (shots of the list, the battle conditions, the thumbnails, the database window; the weather smoke script's conditions with
`assert_candidates 2`, run inside the memory cap). Not checked: clicks by mouse (opening from the list and the thumbnails, the size
slider), *When the game picks the open file* unfolded, the whole `scripts/weather_check.sh` (it runs the editor outside the memory cap).
Harness: `wce --script` (`picker pick|edit`, `pick k=v`, `assert_candidates`, `weather_gallery on|off|refresh`).

Also in this batch: `sun_texture` resolved as Attila's engine does (`attila_sun_texture`, docs/re/environment_to_shader.md, "Sun
texture"): the 27 files with `sundisk1` no longer log "not found in any pack"; their sun gets no disc and the Inspector warns. Not
checked: what the game draws for them (a custom battle with one of them).

## Why

The three panels served one goal, choosing and opening a weather (the user, 2026-12-20): Files listed the files, the gallery drew the
same listing as thumbnails in a window of its own, and the picker's Pick tab listed the files the game picks for battle conditions.

## Decisions (the user, 2026-12-20)

- The database editor (the Edit tab) is not about opening a weather: it stays a window of its own, **Weather database**.
- The battle conditions are a **filter** of the list (a switch; off: every file), not a mode of their own.
- Thumbnails are a **List / Thumbnails** switch of the same list, with a size slider; the 60-file cap stays.
- **One click** opens a file, in the list and the thumbnails alike.

Also decided while building: the panel's window id stays `Files` (`Weather files###Files`), so saved layouts keep it docked; *When the
game picks the open file* (the Pick tab's reverse lookup) is a foldable section at the panel's bottom; the commands keep their names
(`picker pick` and `pick` turn the conditions on, `picker edit` opens the database window, `weather_gallery on|off` switches the view).
