# Tile tool: Script and test commands

Entry commands: `tiles [words]` (the browser's rows), `tile_entry` (log the entry), `assert_entry <field> <value>`, `assert_tiles <n>
[words]`; test helpers `gizmo_drag <x|y|z> <pixels>` and `cam_info`. Extra commands: `tile_mode`, `brush`, `grab_to x z`, `tile_click`,
`tile_click_ground`, `tile_drag_point`, `tile_hold_drag on|off` (a drag held open: the edits made meanwhile are a drag's, the walls'
previews drafts until it ends), `draw_polygon`, `tile_diagnostics` and the tests `assert_instances`, `assert_type_count`,
`assert_world`, `assert_world_xz`, `assert_height`, `mark_height` / `assert_height_delta`, `assert_selected_type`, `assert_at_cursor`,
`assert_mode`, `assert_grabbing`, `assert_file_exists`. `mouse move|click|drag|wheel|off x y` (pixels or `50%` of the viewport image)
drives the same ImGui events as the real mouse; in fixed-step runs the real mouse is ignored. `where [x y | on | off]` prints the
camera's, its orbit target's and the cursor's coordinates (scene and game units; in a map context also the map cell, and the cursor's
height above the sea), `x y` probing the ground under that pixel; the same readout sits in the viewport's bottom-left corner (View >
Coordinates). With a tile open the game units are the launched battle's (`coords::BattleFrame`): centred on the tile, height zero at
the map's sea level at a map placement and at the variation's `min_height` (its number, as scene units) for the tile alone, as the
cameras of in-game captures fit (western_city_rome/small: the editor's (386.3, 9.8, 333.8) is the game's (-251.5, 44.5, -356.5)).
`luma` logs the auto exposure's black and white points, `cb <buffer> [variable]` a game constant buffer's values. View > Fog turns the
distance fog off (the fog pass and the rivers' own fog), as `gfx fog off`.

Measuring a view, to set it beside a capture or heights read in the game: `cam_top [centre] <x> <z> <height> [heading | north]` looks
straight down on a point of the scene (`centre`: moved from the battle's centre), the view as many scene units high as asked for; the
seventh number of `cam_look` is a vertical field of view in radians, which stays until another is given or a map sets its own, and
`cam_info` logs it. `read_pixel x y` logs the targets `hdr_dump` writes at a pixel (or `50%`): the HDR image before the tone map and,
without MSAA (`gfx aa 0`), the depth (z / w) and the G-buffer's first three channels. `ground_pieces x z` logs the terrain pieces over
a point of the scene, each height with what it is the sum of. `ground_dump <file> <step px>` writes the drawn ground under a grid of
the viewport's pixels in the game's coordinates (x, z, height), as `where` gives them.

The tile captures of `scripts/shots.sh` are the render regression.
