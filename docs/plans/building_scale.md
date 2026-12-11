# Plan: scaled battle buildings (editor + twdll)

**Status** (2026-12-10): branches `building-scale` here (from `master`; 6b002c1d, e1f43720, 6401bee3) and in `../twdll` (from
`tdd-runtime`, always; db381ba, 3f077f3). Done: decisions (below); E0 (debugger prototype); W1; E1 (`twdll.battle.EnableBuildingScale`,
API 11: works in game from a test `battle_scripted.lua`, no debugger); E2 (lite buildings, works in game; far buildings need
nothing); mirroring dropped (decision 5); the Save for Assembly Kit warning (decision 4, `TedReport::resized_warning`); W2's consumers
(W2 status); biome rocks' sizes (`rock_scale`, W2 status); the *Enable non-vanilla features* setting (decision 6, revised 2026-12-10;
W0 dropped); every type's scale row right under position and orientation. Next (after the user's tests): walls / towers
and projectiles on a settlement battle map (user), `tw-test` (user). Harness: E0 results; E1 test in "E1 results"; E2 in "E2
results"; Launch in game test setup in "Launch in game test".

## Goal

A `BUILDING_INSTANCE` keeps its `scale` (today honoured only when it exports as a prop) and the game draws and simulates it at that
scale: a real building (collision, destruction, platforms, capture links, effects), not a prop. Two parts: the editor writes the scale
into every building list it exports and shows it as the game will; twdll makes the game apply the scale it already reads.

## What is known

- **The data path already exists.** `building_list` / BMD `Building` records carry a vec3 scale; the game reads it into the 0x88-byte
  map record (+0x40) and never uses it (in-game test and static reading, `docs/re/buildings.md` "A building's scale"). So no side
  channel is needed: the twdll hook reads the scale from the record the building was made from. Without twdll the map still loads,
  with buildings at scale 1.
- **Engine, static reading of 1.6.0** (RVAs; full notes in `%TEMP%\wce_scratch\scale_re\notes.md`, to move into
  `docs/re/buildings.md` once checked in game):
  - Every full building goes through `0x632440`, which writes one world matrix (`BUILDING+0x74`, by `0x698340`, the only writer
    found) and then makes the pieces (`0x698780` -> `0x634940`). `BUILDING+0x38` points into its record, so the scale is reachable.
    Pieces have no matrix of their own (vtable slot 0x1c returns the building's).
  - **Follow that matrix** (scale for free once it is scaled before the pieces are made): near rendering (`0x4bdad0`, also places
    attached VFX, windows, doors), the pieces' world AABBs (`0x634940`, `0x6989f0`), the collapse kill zone, selection / hover / aim
    points, navigation outlines (`0x655c60`), 2D segment records, per-level point lists, platforms (`0x68cf20`; normals are not
    inverse-transposed, so a non-uniform scale tilts walkable planes).
  - **Re-derive from position + int16 heading** (stay unscaled, need their own fix-ups): wall lines (`0x653590`), the pieces' 2D
    oriented boxes (`0x634940`, `0x670180`, `0x6989f0`; sizes from the model), attached objects (`0x663f80`), the building's `+0xcc`
    helper, far buildings (`0x4bbd10`, 0x20-byte records without a scale or a link back to the record), the full/lite/outside
    classification bounds (`0x170b20`, `0x159a30`).
  - Lite buildings (`0x50bfe0`) build their own matrix at `lite+0x2c` from the record.
  - Type data (models, lite and destruction render groups) is cached per type: the scale must be per instance at the use sites.
  - **Not traced**: projectile / unit collision against the collision meshes (whether they invert the matrix by transposing, which a
    scale breaks), LOD / impostors / shadows, tower firing points, gates, ladders, docks, point lights, who fills the far list.
- **Editor** (consumers listed by file in the investigation; summary):
  - The scale is dropped on the way out: `project_files.rs` `to_ted_keeping` removes it (so `to_ted_for_compile` too),
    `compile.rs` `building_record` writes `[1, 1, 1]` and takes the quaternion from the world matrix, and `bmd_building` hard-codes
    1 again. Decompile counts a non-1 scale as a loss and drops it.
  - The height stamps (`compile::buildings` -> `rasterise_max_heights`) already multiply by the scale: they scale once it is kept.
  - Assume scale 1: the viewport gate (`index.rs` `shown_scale`), the Inspector rule `WhenExportedAsProp`, pick radii, the
    selection / gizmo frame (`WorldTransform` has no scale), siege AI input (`siege.rs` `building_siege`), radar, walls anchors and
    tower captures, building splines and road joiners, the VFX sizes of columns / collapse, biomes and shores placement, flip.
  - Already use the raw scale without the gate: brush footprint, texture rules, thumbnails.

## E0 results (2026-12-08, in game, debugger prototype)

Harness: `%TEMP%\wce_scratch\scale_proto` (`make_test.py` writes a scaled copy of a vanilla `building_list` and a battle XML,
`build.sh` packs them as `data\wce_scale_proto.pack`, `scale_bp.py` starts the game under a debugger that scales the matrix at
`+698524`; `scale_bp2.py` adds checks at the display copy and the draw calls; `count_bp.py` counts calls). Tile
`town_greek_plains/8x8/aa` (settlement tiles alone crash the battle: use a plain or town tile).

- A battle XML needs a `<weather>` with an `<environment_key>`: without one the battle crashes at load (`+1c3b50`).
- **Scaling `BUILDING+0x74` at `+698524` scales the drawn building** (every building at 2.5: bigger in game, the user's eyes). The
  first run looked unscaled only because the nearest scaled building was 250 m from the camera.
- The display copies the matrix later, in `register_near_buildings` (`+4bdad0`, ~3 s after the last building; Linux build:
  `BUILDING_DISPLAY::register_near_buildings`, piece `m_transform`), and every frame passes it to
  `BUILDING_DISPLAY::add_instance` -> `RIGID_SCENE_NODE_V2::add_instance`, which keeps the full 3 x 3: checked live (the copies of
  148 scaled buildings had the scaled column norms; scaled matrices reached the draw calls).
- **The camera collides with the scaled shapes**, so the collision the camera tests follows the matrix. Units, distance, shadows
  looked right to the user at 2.5 (uniform); projectiles not tested yet (no shot across a building could be set up).
- Round 3 (one town cluster: mirrored (-1, 1, 1), tall (1, 2, 1), wide-thin (2, 1, 0.6), 2.5; towers; walls 1.5 taller): mirrored
  buildings looked right at first sight, **stretched ones look right** (shading too), **units path around every scaled shape**. So
  the full building needs no fix-up beyond the matrix for drawing, collision and paths at a positive scale. Mirrored ones are drawn
  inside out (E1 results).
- Not covered yet: projectiles (the enemy was not in sight: the armies' placement from the battle frame formula in `make_test.py` is
  unverified), garrisonable buildings and walkable walls (none on this tile; settlement tiles crash as a lone map, so they need a
  battle map, as Launch in game does for siege maps), lite buildings (`+50bfe0`, not scaled by this hook) and far buildings
  (`+4bbd10`, records outside the playable area, not scaled).
- A breakpoint inside `+4bdad0` or on the draw calls leads to a crash a few seconds later (`+16171cd`); without them the battle
  runs (30+ min).
- Symbols: the Linux build's Ghidra database (`attila_linux_64_twdll.gzf`, user's downloads) names the engine's functions; run
  read-only with Ghidra 12.2 / JDK 27 through `D:\wce_scratch\gl.cmd <script> <args>` (temp on D:, ~20 s a run).
- Still to check in game: projectiles, distant forms, walls and towers.

## E1 results (2026-12-09, in game, twdll hook)

- `twdll.battle.EnableBuildingScale` (`../twdll` `src/attila/building_scale.cpp`): a 6-byte jump at `+698524` (signature from
  `+69851d`, one match) to a stub that multiplies the matrix's columns 0..2 by `BATTLEFIELD_BUILDING::m_scale` (the entry
  `BUILDING::m_battlefield_building_info`, `+0x38`, points into at `+0x7c`; engine header names), then runs the replaced compare.
- Test: the E0 tile, the DLL copied as `wce_twdll_test.dll` in the game folder and a `lua_scripts/battle_scripted.lua` in the test
  pack that loads it and enables the hook (`build.sh` packs it). The log shows it on before the battle ctor; the scaled buildings
  look as with the debugger (user).
- **Mirrored buildings show reversed faces** (user): a negative determinant reverses the triangles' winding and the game draws
  rigid models with back faces culled (shadow casters: none culled). The engine has no mirrored-instance path (no such names in the
  Linux build). A fix would send mirrored instances to a front-culled batch or a mesh copy with reversed indices: not researched.

## E2 results (2026-12-09, in game)

- **Lite buildings** (`BUILDING_LITE`, made for buildings outside the playable area or marked lite): the constructor (`+50bfe0`)
  builds `m_world_matrix` at `lite+0x2c` (engine header name) from the record, translation in column 3 as for `BUILDING`. Debugger
  prototype at `+50c259` (`movss xmm2, [eax+0x4c]`, EDI the lite, EAX its `BATTLEFIELD_BUILDING`): 9218 lites, the 49 scaled ones
  correct in game (user), stable. Test: `make_test.py` with `WCE_LITE=1` (playable area 1352, armies moved inside), `scale_lite.py`.
- twdll: a second signature (from `+50c24c`, one match) and a 5-byte jump to a stub that saves the flags and all SSE registers;
  `EnableBuildingScale` installs both hooks or neither. Without the debugger: both resolve, the lites are scaled and the battle is
  stable (user).
- **Far buildings need nothing**: the game makes them only from the tile's outfield list (`far_building_list`: key, position,
  type, angle, visible; no scale), which the editor never writes; `MANAGER::add_building` skips main-list buildings outside the
  height grid, so a scaled building never becomes a far one.

## Launch in game test (2026-12-09)

Launch in game uses the selected mod packs: the battle loads twdll through the user's `twdll_loader_attila.pack`
(`lua_scripts/battle_scripted.lua` loads `twdll.dll` from the game folder and calls `EnableSiegeApproachSplit`), not through the
prototype pack. Set up for the user's tests: `twdll.dll` is a scratch build of `wce-battle-fixes` plus both building-scale hooks
(worktree `D:\wce_scratch\twdll_test`, API 11; no branch changed), and the loader also calls `EnableBuildingScale(true)` (guarded).
Checked with the loader pack and the test map: the log shows API 11, both hooks found and `EnableBuildingScale: on` before the battle
ctor. Originals in `D:\wce_scratch\backup_twdll_test` (`twdll.dll.api9`, the loader pack); the prototype pack is
`data\wce_scale_proto.pack.off`. Put back when the tests are done.

## Steps

**E0. Prototype in the game (no code).** A tile with a few buildings at scale 2 and (1, 2, 1) in `building_list`; a debugger
breakpoint after `0x698340` multiplies the matrix columns by the record's scale. Check in a battle, one by one: size, shadow, LOD
switch at distance, units walking around and on it (walls, a tower), projectiles hitting it, destruction and debris, collapse kill zone,
capture of a linked tower, fire and torches, the far / lite forms. This settles most of the untraced list black box first; trace
statically only what misbehaves.

**E1. twdll: full buildings.** A hook on the piece creation call in `0x698340` (or a mid-hook after the matrix write) that scales
columns 0..2 by the record's scale when it is not 1; fix-ups for the oriented-box sizes and the wall lines; then whatever E0 showed.
Signatures checked unique; inert at scale 1.

**E2. twdll: lite and far buildings.** Done (E2 results): lite buildings hooked, far buildings need nothing.

**E3. twdll: install timing and delivery.** Buildings are made when the battle loads; a hook installed by `battle_scripted.lua` may be
too late (and whether `package.loadlib` works in the battle state is still open). Options: install from the campaign / frontend
state and leave it installed (it does nothing at scale 1), as the frontend patches do. API version bump, docs, and the marker W0
settles. Loading from `battle_scripted.lua` turned out early enough (E1 results).

**W1. Editor: write the scale.** `building_record` and `bmd_building` take the node's scale and the quaternion from the unscaled
rotation (a mirrored building: rotation with determinant +1, the sign in the scale); `to_ted_for_compile` keeps it; `to_ted` for
the kit keeps dropping it and Save for Assembly Kit warns with the list (decision 4); decompile keeps a non-1 scale as an attribute
(round trips stay byte-identical). Gates: compile of a scaled tile, BMD equivalence unchanged at scale 1.

**W2. Editor: the capability and the UI.** The W0 check gives a per-game "engine building scale" capability from the selected mod
packs (decision 6). With it: the viewport and Inspector stop gating the scale on export as prop; pick radii, selection frame
(`WorldTransform` gains a scale, or the building callers apply it), siege AI input, radar, walls anchors, tower captures, building
splines, roads and VFX sizes take the scale; building scales stay positive and flip keeps a building's handedness (decision 5).
Without it: today's behaviour, and a notice on tiles that carry scaled buildings. Tests that assert scale-1 behaviour become
capability-dependent (`a_buildings_scale_is_for_props`; `a_buildings_scale_works_only_as_a_prop` is now
`a_buildings_scale_is_drawn_and_never_mirrored`, the capability's on state; the off state gets its test with W0;
`a_buildings_scale_does_not_reach_ted` stays and checks the warning).

**W2 status** (2026-12-09). The building's drawn scale (`Tile::shown_scale`) reaches: the viewport and everything placed from
`Tile::world_matrix` (columns, collapse, tech overlays, wall walks and the bridge / wall checks, shores' placement test); picking
(`marker_radius`, every scaled type); the siege AI input (`building_siege`: footprints, platforms, ends and access points along x / z,
the height by y); the radar's houses; the fort buildings' wall anchors (`wce_walls::scene::anchors` takes the scale: the editor's
shown one, the exports' `own_scale`; joints scale with the axes, ways out and sides stay normalised). Left as they are: the gizmo
pivot (no scale for any type, by design), building splines (rotation only), road pieces (their own scale). Biome rocks take the
biome's `rock_scale` (1 by default, so existing biomes regenerate as they were); shore biomes' buildings take their layers' sizes (the
built-in presets' not 1; all 1 without the setting: `shores::at_model_size`) and the biome's `FeatureSizes` (fords, rapids, falls, end
rocks; 1 by default), cliff bank pieces staying at 1 (2026-12-12, docs/tools/tile/shores.md). Open: the VFX of columns and collapse
keep their effect size (whether the game scales a scaled building's attached VFX is not known).

## Decisions (user, 2026-12-08)

1. **Scope**: battle buildings only (tiles, and so prefabs and escalation BMDs). No campaign-map buildings for now.
2. **Non-uniform scale** is supported. So E1 must renormalise platform normals (inverse transpose) and scale the oriented boxes per
   axis; E0 checks walkable buildings (walls, towers) at a non-uniform scale on purpose.
3. **Delivery** (clarified 2026-12-09): the mod that uses the maps ships twdll and loads it, calling
   `twdll.battle.EnableBuildingScale(true)` in the battle; until TDD does, tests use our own pack. W3 (Launch in game packing the
   loader) is dropped: Launch in game relies on the selected mod packs carrying it.
4. **Assembly Kit / TEd**: Save for Assembly Kit keeps dropping the scale and **warns** that resized buildings are not supported in
   TEd (listing them), instead of the quiet report line.
5. **Mirroring**: dropped for the first version (2026-12-09; was "flip mirrors buildings with a negative scale"). The game draws a
   mirrored building inside out (E1 results); flip keeps a building's handedness, and the editor drops the sign of a negative
   building scale (Inspector, Scale gizmo, multi-edit). A later version may add it with a draw-path fix.
6. **No twdll, no scaling** (revised 2026-12-10): a per-game setting, *Enable non-vanilla features* (Settings > Game,
   `GameSettings::non_vanilla_features`, off by default), stands for "the mod packs bring twdll's hooks" and will cover the later
   twdll features too; no detection of the packs (W0 dropped). With it: the scale is drawn, edited (Inspector row, Scale gizmo),
   generated (biome rocks) and exported. Without it: kept in the file but unused: buildings drawn at 1, no row, the exports leave it
   out (`to_ted_for_compile(.., building_scale)`), biome rocks generated at 1 with their Rock sizes row hidden. A building exported as
   a prop keeps its scale either way.
7. **Games**: Attila only. The capability check is per game, so other games simply never report it.

## Open

- **W0** (dropped 2026-12-10): recognising the pack that carries twdll; replaced by the setting (decision 6).
