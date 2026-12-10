# Tile editor: procedural walls (2026-10-24)

A wall drawn as a spline between gates and bastions placed by hand. The editor generates buildings that follow the spline exactly: bent
along its curves, mitred at its sharp corners, stepped on slopes, their foot on the terrain. Siege battles must work on them: units on the
walls, ladders and towers, breaching. What a wall piece is (frame, platforms, levels, the `models_building` row's `EFLines` and
`DockingLines`, the families, the docking rule): [docs/re/buildings.md](../re/buildings.md), "Wall pieces". The editor side (panel,
Inspector rows, commands, Save for Assembly Kit): [docs/tools/tile/editing_and_controls.md](../tools/tile/editing_and_controls.md),
procedural walls row.

## Decisions (user, 2026-10-24 unless dated)

- **Follow the line exactly.** No snapping to the kits' fixed lengths and angles.
- **The terrain is not touched**: the wall adapts to it. The ground is the terrain at the outer face's base line.
- **Slopes are climbed by steps**, never by a ramp of the walkway. **Steps use authored rises only** (review rounds 1-2, option B):
  nothing is stretched vertically; a step uses as much of the start of its culture's stair as it rises, at its own slope; a larger rise
  chains stairs. 15 m climbs of about 10 are a whole stepped bastion, as vanilla. Runs between steps are at least `min_run` long.
  **The step's platforms replace the walkway's where it is** (user, 2026-11-03: units got stuck on 15 m steps, where the stair's
  platforms lay over the sloped walkway's): the walkway's platforms are cut around the step's cross-section; a 15 m wall keeps its
  walkway's mesh under the stair. A cut platform's pieces stay together as that platform: the firing lines name their platform by its
  place in the base's list (2026-11-04: before, every line after a cut platform went to the wrong one, units formed in blocks past a step).
  A stair brings its wood only, when its bastion has the wood in blocks of its own (2026-11-04: the gondorean bastions' stair well side,
  a one-sided stone face, stood alone beside a small step); an atlas model (one block) keeps the band around the stair's slope alone.
- **Firing lines along the wall are cut where the platforms are** (2026-11-04): the base's lines the length of a piece (the inner
  side's `LowWall` and `Overflow`) were bent only at their ends, chords of a curve that went off the walkway.
- **A piece is as long as its base** (2026-11-04): TDD's gondor pieces are 21 long (-10.5..10.5), not 20; at 20 every joint had the
  pieces a metre over each other (platforms, footprints, lines; the gondor frame: docs/re/buildings.md, "The families"). A mitre's
  copies filling the outer side bring their collision outlines and footprints too, not only their platforms and lines.
- **Check:** `wall_tech_check [gaps stacked loose]` (the selected walls' pieces in the world: stretches no footprint covers, platforms
  over one another, formation line ends on no platform; `scripts/tile_wall_tech.txt`).
- **A corner's directions are measured a unit in from it** (2026-11-04): the centre line's sample on a sharp corner is rounded, which
  turned the mitre's cut 2 degrees: Amon Calen's prow had the inner side of each arm 0.4 m into the other's.
- **A wall attaches on its building's walkway ends** (`logic::joint_extent_x`: the platforms' x extent, else the logic box when they
  differ by over 0.5 m), and an attached end goes onto the joint exactly (2026-11-04: the gondor tower's box is -10.53..10.76, its
  walkways end at +-10.5; walls left a slit of light against it). A building with a joint that does not face along its x axis (a
  corner, a corner tower, a turn) attaches on its joints instead (`kit::joints`, `scene::anchors`): each on the frame line as a
  straight's (as far across as its joint along x is from z = 0), along its own way out (2026-12-05: TDD's gondorean corner tower's
  second arm had no end to attach to; its box's x extent put both on one axis).
- **A 15 m step is one stair across the whole walkway** (`Profile::step_across`, user 2026-11-04: units walked around a stair on the
  inner half beside a ramp on the outer one): the bastion's stair spread over the base's walkway width, one platform; the base's
  platforms (every piece's, its end caps' too) and firing lines over that width give way to it.
- **The collision hull (`collision_3d`) is bent with the piece** (2026-11-04: it was the base's as it is, straight, flat over steps and
  half a piece off its frame; the stairs showed as not walkable under the mouse, the hull over their platform): cut where the platforms
  are, cut at corners and attached ends, warped, its edges and the triangles across them made again (`logic::collision_polygons`,
  `write_collision`); the corners' copies bring theirs.
- **A stair's platforms follow its treads** (user 2026-11-04: one slope through the treads lay partly under them, units still did not
  path over it): flat on each tread (`mesh::treads`: the upward faces of its wood across at least half its width), a short slope (at most
  0.25) just before each riser on its lower side, from the walkway's height before to its height after (`pieces::stepped_platforms`);
  the base's hull goes down 0.35 under the stair, from 0.3 in from its ends, so the platforms lie above it.
- **Platforms meet edge to edge** (`logic::weld_platforms`, 2026-11-05: the game joins platforms on shared edges, docs/re/buildings.md,
  "Logic file fields to decode properly in rpfm", and docs/re/platforms_and_bridges.md, "5. Platform ↔ platform"; ours met the walkway's
  pieces partway along their edges, and units did not go from the walkway onto the stair): each level's platforms of every piece,
  corners within 1 cm made one, a corner on another platform's edge made a corner of it too (379 such meetings on Amon Calen before).
- **A corner's faces land on the bisector exactly** (`PieceWarp::s_at`, 2026-11-05): the straight shear in the base's frame left a
  curved arm's face off the bisector (a slit along Amon Calen's prow, 7 cm 3 m in); the points within 3 of a face are moved along the
  wall onto it, both pieces taking the same corner and bisector.
- **A corner on a slope joins at one height** (user, 2026-11-08). A step's ramp could lie across a corner (its runs left no room
  away from it: "no place for the step(s) away from a corner"); the bisector's points are at another distance along each arm (before
  the corner on one, after it on the other), so at their own levels the two arms' inner sides stood apart in height. Three changes:
  - a step with no room between its runs goes to the nearest free place anywhere along the wall, clear of the steps already laid
    (between steps the level is the one the step before left, so its runs need not be moved);
  - near a corner's face a point's level goes to the arms' mean level there (`PieceWarp::level_at_faces`, over `FACE_BLEND`, as `s_at`
    moves it), fading out past the wall's depth from the corner (2026-11-16: the corner's own level, pulled far back along a sharp
    corner's inner side, made spikes over it): both arms meet at one height along the bisector whatever the walkway does there;
  - steps keep from a corner as far along each arm as it takes to be the margin away from the other arm: the margin over the sine of
    the turn (at most 5 times). At an acute corner (25 degrees inside, the test tile's wall) the stepped bastions 18 m from the tip
    stood across the other arm; now 33 m.
- **A sharp turn with handles stays a corner when its curve would fold the wall** (`solver::centre_line_marked`, user 2026-11-08: a
  129 degree turn whose handles, 1.5 and 2 m, had been rotated folded over itself). Handles make a sharp turn a curve only when the
  curve's tightest radius over the point's two segments is at least the footprint's reach from the line (`Profile::fold_radius`, the
  larger of `depth`); otherwise the point is a corner and its handles are not used, as a marked corner's. The test tile's turn: radius
  0.66 with its handles; 45-unit handles give about 21, a curve.
- **Any turn whose curve would fold the platforms is a corner** (user 2026-12-06, gondorianfieldcity: a turn without handles folded the
  walkway, platforms over one another): handles or not, a point whose curve is tighter than the fold radius over the half of each of
  its segments next to it is a mitred corner. The fold radius is now the platforms' reach from the line (`reach` in the families of
  `walls.toml`: 9 for the 15 m walls, whose walkway is z 0.5..9; 11 for the 8 m ones, the walkway and its bank), else the footprint's
  (user's choice: the footprint, 16, turned 26 of the tile's rounded turns into corners; the platforms are what overlap). The lower
  inner foot may still fold out of sight on a bend between 9 and 16.
- **The centre line is sampled by length** (`solver::centre_line_marked`, 2026-12-06): every eighth of a unit along each segment's
  curve, at least 16 a segment. At 16 a segment, gondorianfieldcity's 70-unit segments were polylines of 4-unit chords: resampled every
  half unit, the line turned up to 10 degrees within a unit at each chord's corner, a radius of about 6, and the walkway folded there
  (a platform over its neighbours at a joint).
- **Merged platforms go round once** (`logic::merged_outline`, 2026-12-06): an outline that turns back on itself (a hairpin, its sine
  as a straight corner's) or turns round more than once is not convex and the two stay apart. A merge had folded a platform along a
  corner's face over two others.
- **The curve from a straight joint back into the spline is a cubic Hermite** (`solver::straighten`, user 2026-12-06: gondorianfieldcity's
  wall 15 left its tower 44 degrees off the tower's axis; the old blend, the straight line's continuation weighted by a smoothstep over
  a piece, bent with a radius of 5 and folded the walkway at the top of a stair): from the stretch's end, in place and direction, to the
  spline's point and direction a piece further on, longer by quarters while it bends tighter than the fold radius, up to half the way to
  the next straight stretch (whose curve has the other half) or the section's end (two samples short of a corner, whose own sample has
  the direction across it). At each length its two tangents' lengths (0.3 to 1.5 times the chord) are the ones that make its tightest
  bend the widest (both the chord's: wall_id 24's start, 46 degrees in the 26 units before a corner, had a radius of 8, the walkway
  reaching 9), and its samples are spread along it by length (by its parameter they bunched up where it ran slower, their distances
  along the wall no longer where they were: new overlaps on walls 4 and 15).
- **A curve out of room before a corner ends on the corner** (2026-12-07, gondorianfieldcity's wall_id 16: 40 degrees off its building's
  axis, 12 units to a corner): it may meet the corner along any direction, the mitre turning the rest, from the spline's to the one a
  circular arc from the joint would arrive along, whichever bends the widest. It ends on the corner's point as the other arm's line
  reaches it (the mitre's face goes through the arms' lines met halfway) with a straight run of 2 units (`INTO_CORNER`), so the mitre
  measures its direction (`pieces::end_spans`, a unit or two in); still curving there, the two arms' lines crossed the face 0.18 apart.
- **Where a wall attaches on a fort piece** (`logic::joint_extent_x`, 2026-12-07): a side with a joint facing along x is that joint.
  TDD's gondorean tower ends end their walkway at 10 and their box at 10.53, just over the half metre the platforms' extent is trusted
  within, so a wall on them (the caps of free ends included) was measured 0.53 off.
- **`wall_joint_check`** (2026-12-07) reads the wall tables with the mods it is given (TDD's bases were built as the default one), and
  takes two generated pieces of one wall meeting at an angle as a mitre: both ends on the corner's face (within 1 mm across it and in
  height, 0.1 along it: each arm's centre line crosses the face at its own point).
- **TDD's gondor stair has its own z range** (`slab_zy` 3.74..8.09, user 2026-11-08: the stairs looked misaligned; the step pieces'
  z ranges: docs/re/buildings.md, "The families"). Spread over the gondor walkway from the game's 5.1..8.9, the treads stuck a metre
  out of the parapet's outer face (0.74) and stopped short of the inner side; now the beams lie on the walkway's two edges.
- **Audit of a step against the stepped bastion** (user 2026-11-05: units still did not climb the stairs; every part of the logic file
  checked on Amon Calen, `~/wce_re/scratch/audit`; the game's side: docs/re/buildings.md, "Logic file fields to decode properly in rpfm"
  and "The families"):
  - `bin_data` (the hull's triangle groups): the remade hull kept the base's groups (440 of 544 triangles in none); each new triangle
    now goes into its source triangle's groups.
  - Each level's box holds its hull and platforms, the building's all its levels, as the game's (a corner's copies were up to a piece
    outside).
  - The zone regions: ours straddled the two halves where the bastion has its stair in one. The regions of the straight bases are
    reshaped around each stair (`zones::reshape_for_steps`).
  - The stair's platforms: slopes no steeper than 39 degrees measured on the wall (the bastion's own is 40; ours were 68), its ends
    at the walkway's heights exactly, treads only within 0.4 of its slope (another face 0.6 under it sent it past the walkway).
  - Slivers the weld folds are taken out and the firing lines renumbered; the base's platforms are cut to the frame (a piece's walkway
    ends on its joint: some bases' ran 1.5 cm past it).
  - The walkway's level between steps is the one the last step left (`solver::level_at`): a step placed off its runs' boundary put
    the walkway back up right after it and down again at the boundary, two cliffs (wall 5: 0.67 each).
  - A short attached-end run within the tolerance of the run before makes it take its level: no step squeezed against the building
    (wall 1); a step finds room anywhere on the run before when the usual window has none.
  - No joint between pieces falls inside a step (the end caps under it went with the stair).
  - Result: every piece's platforms one connected group by shared edges, no T-junctions, every line on its platform, hull triangles
    grouped once, boxes holding everything, every joint between pieces sharing edges (the sharp corner's
    too, below).
- **A sharp corner's two pieces share edges across it** (2026-11-05: the base's slanted platform edges crossed each face at points of
  their own; units could not go round Amon Calen's upper prow): the platforms' points on a corner's face are put on one grid along
  the bisector, every 0.5 from the corner (`logic::on_face_grid`, after the warp: a grid of depths across each arm drifted apart, 4 cm
  5.5 m from the tip, where the arms meet the bisector at different angles). The prow's two pieces share 24 edges.
- **Firing lines are cut to the piece's faces** (2026-11-05: at the prow units crossing near the corner's inner side got stuck; the
  inner side's LowWall and Overflow lines, kept by their middle, reached up to 0.64 past the bisector over the other side's walkway,
  5 of them on Amon Calen's prow). Each part is cut to the mitre (and an attached end's face), a part under 5 cm left out.
- **A hull cut by a face is closed again** (`logic::hull_caps`, 2026-11-05: soldiers fell through at the prow, on the curved arm's side;
  its walkway has no crack, platforms at one height, hull under every point and none over it, but both pieces' hulls lay open along the
  seam): the open edges on a cut plane are chained into loops and filled, facing out, in the group of the hull they close; hull points
  within 6 mm are one. The game's own hulls are not all closed (docs/re/buildings.md, "Logic file fields to decode properly in rpfm"),
  so this is not known to be the cause: to confirm in game.
- **Platforms merged where they can be** (`logic::merge_platforms`, 2026-11-05: at the prow soldiers spun on the spot near the inner
  side and kept falling on the curved arm, where the platforms were thinnest; user's idea: fewer moves from platform to platform; the
  game's platform shapes: docs/re/buildings.md, "Logic file fields to decode properly in rpfm"). Ours were 3961 on Amon Calen: 406 under
  0.2, median 3.6. After the weld, neighbours in one plane with the same flags that share edges and stay convex become one, the thinnest
  first, firing lines renumbered: 2094 platforms, 135 under 0.2 (mostly the stairs' treads and risers), median 6.0; the prow's two
  pieces 68 to 23. Corners other platforms share stay on the outlines, so some have up to 12 (the game's 6).
- **Corners a platform only passes straight through go** (`logic::simplify_platforms`, user 2026-12-06, gondorianfieldcity: units stuck on
  a curved gondorean walkway). Merged strips kept the old bands' corners: 807 of the tile's 2808 platforms had 8 corners, 4 of them in
  a straight line, and two neighbours shared a chain of 3 edges where the game links one shared edge per pair of platforms
  (docs/re/platforms_and_bridges.md, "5. Platform ↔ platform"). After the merge, over every piece of a level: a corner goes when every
  platform that has it (at least two) passes straight through it, within 5 mm, between the same two neighbours. A corner one platform
  has alone stays (joints, and edges the ground links to corner for corner), and so does one a third platform has as a real corner.
  The tile: 16 platforms with 8 corners, 74 over 6, none at the stuck spot over 5. To confirm in game.
- **A stair was one platform for a test** (user 2026-11-05: units did not even step onto the stairs): one slope across the walkway, as
  the stepped bastion's own stair. The switch (`pieces::STEPPED_STAIRS`) is back to the stepped profile since the winding was found
  (next item).
- **Platforms go round as the game's** (2026-11-05, comparing the stepped bastion with ours; the game's winding: docs/re/buildings.md,
  "Logic file fields to decode properly in rpfm"; ours were clockwise too but for all 20 stairs, built the other way round). Every
  generated platform is turned to it after the weld (`logic::wind_as_the_game`). Slivers are taken out in door sections too (pipes name
  no platforms).
- **The walkway keeps the base's height over the ground** within a tolerance (default 0.5 m, per wall). To revisit after gameplay tests.
- **Gates and bastions are placed by hand**; a wall runs between them. **Towers and bastions along a wall** come from `wall_defence_every`
  (default 0 = none): the game's pieces as they are, on straight stretches with no step, away from corners (`pieces::defence_slots`),
  tower and bastion in turn (`profile.defences`); each tower gets a capture location (user 2026-11-13, `wce_walls::towers`,
  [kit_walls.md](kit_walls.md) follow-up 8).
- **Access on 15 m walls:** a door section every `wall_access_every` (default 200 units), only where the 20 x 20 landing inside is free of
  no-go and buildings; else skipped with a note. 8 m walls need none (the bank).
- **A free end gets the culture's cap** (8 m endcaps, 15 m tower ends), the game's piece as it is, joined at the wall's end.
- **Vertices are smooth or sharp**; an internal angle of 90 degrees or less is always sharp.
- **Pieces have variable lengths** (about the base's, one base each).
- **Destruction levels are generated, and their collapse animations** (2026-11-15, docs/plans/procedural_roads.md V8): each piece carries
  its base's collapses, warped as its meshes are (`mesh::warp_collapse`).
- **The spline is a custom element (`WceWallSpline`) of the tile model**, not editable piece by piece; its pieces are regenerated.
- **TEd sees the pieces** (2026-10-25, option A of three): Save for Assembly Kit lowers the walls into a top layer *WCE procedural walls*,
  their files and rows into the movie pack `@wce_proc_data.pack`; File > Revert > *To the Assembly Kit's version* drops that layer and
  restores the walls.
- **Live preview while editing; generated files only on export**, one pack per tile (configurable later).
- **Families:** 8 m and 15 m now; TDD's Rohan and cliff walls later.
- **Not in this iteration:** terrain shaping (kit walls have their own height layer, [kit_walls.md](kit_walls.md); procedural walls
  still adapt to the ground).
- **Procedural off** (2026-11-12): a `WceWallSpline` with *Procedural* off is laid with the game's own fort pieces: [kit_walls.md](kit_walls.md).

## Design (as built)

- **Model:** `WceWallSpline`, stored like a polygon (`<points>`, `polygon_closed="0"`) with `wall_base`, `wall_tolerance`, `wall_flip`,
  `wall_access_every`, `wall_defence_every`, `wall_side` and per point `sharp`. `wall_flip` is of the kit walls' side since 2026-12-10
  (`wall_side="kit"`): an unflipped wall's outer face is on the kit pieces' outer side (`kit::outer_of`, +z of its way), the solver flipped
  for it (`scene::layout`); a wall saved before (no `wall_side`) has its `wall_flip` turned as it opens if procedural
  (`project_files::migrate_walls`), so that it faces as it did. Ends are not stored as attached: an end on a fort building's end (within
  0.5 units; snapped within 8) is attached, at that building's level and along its axis.
- **Kit table** (`wce_walls::profile::bases()`, from the app's `tables/<game>/walls.toml` and the mods' and the user's `walls_*.toml` over it (TDD's bases: `walls_tdd.toml`, `mod_key` `tdd_pack1_main_`), one per game since 2026-11-16: the user adds or changes a base there without a rebuild, read on each tile opening; families as templates of the numbers, each base's pieces and its own numbers over them): per base straight its family profile, step pieces and stair range, door section, caps and
  defences.
- **Solver** (`wce_walls::solver`): corners at the ends, marked points and turns under 25 degrees; centripetal Catmull-Rom between them;
  the centre line straightened under defences and at attached ends so every joint is exact (`straighten`); runs held to the ground,
  steps placed inside their runs away from corners and attached ends, straightest place first.
- **Pieces and warp** (`wce_walls::pieces`, `warp`, `mesh`, `logic`): each stretch cut into `round(length / base length)` pieces, the
  base warped along the centre line (x by arc length, z across, y over the level), triangles and platforms cut as the curve needs; the foot
  stretched to stay buried; mitres stretch the outer side onto the bisector and clip the inner side (shear limit 10 per unit, internal
  angles down to about 12 degrees), with overhang copies filling 8 m outer corners; stair sections spliced only into the levels their
  step piece has. Every level's meshes, the logic and zone files (`make_piece`).
- **Shared scene code** (`wce_walls::scene`): walls, anchors, layouts, doors and lowering over a `TedScene`, for the editor and exporters.
- **Preview** (`wce_tile_editor` `tile_document/walls.rs`): intact meshes and the logic file (the technology overlay draws it) made 300 ms
  after the last change, served from `wce_vfs::generated`; kept by what they were made from (the layout, the doors, the ground across the
  wall: `wall_signature`), so an edit elsewhere or a republish of the tile takes them again instead of making them
  (`scripts/tile_wall_preview_cache.txt`). **Made off the editor's thread** (user, 2026-11-08: the editor stopped for a second each time;
  `tile_document/jobs.rs`): the pieces are warped on a thread of their own from what they need (the layout, the bases, a copy of the
  heights), each piece on rayon's pool (2026-12-07), and put on the scene when they are done; the old ones stay until then, and a newer
  request lets an older one go (it stops between pieces). Scripts wait for them with `tile_wait_jobs`.
  - **While dragging** (user, 2026-12-07; `Tile::drag_open`): drafts, each piece's nearest level of detail alone and no logic file (no
    technology overlay until the drag ends; the models drawn without picking a level), made without the 300 ms wait as soon as the one
    before is done; the full pieces when the drag ends (`scripts/tile_wall_drag.txt`, `tile_hold_drag on|off` for scripts).
    Only a wall that changed is a draft (`Tile::draft_mark`): the walls laid again with an edit (near its ground, a polygons' refresh)
    keep their pieces when their signature is the one they show.
  - **Walls laid again near a ground change** (`cover.rs` `walls_near_changed`: within 30 m of the rectangle that changed): a kit wall's
    height layer reports the samples that moved (`terrain_layers::Stack::apply_changed`), not its 64-sample blocks; with those, a kit
    wall dragged laid every wall about 250 m around it again at each step (user, 2026-12-07), now only itself.
  - **Pieces taken again** (`pieces::piece_probe`): each piece is probed in its own frame (what it is made from, where it is cut, its
    ends' faces as far as they reach it, the steps over it, the warp on a grid over the base's frame, the ground under it); a wall made
    again takes a kept piece whose probe matches within 2 mm (`PROBE_TOLERANCE`: the centre line is sampled from the wall's start, so a
    stretch left as it was is sampled elsewhere along it) and makes only the rest; a straight wall on flat ground is one piece repeated.
    It helps where the layout really is unchanged: the stretches before the moved point and its corner (a point dragged inside a stretch
    rescales all of that stretch's pieces), and not past a moved point when towers or doors are spaced along the wall (they move with it).
  - **Cost** (`scratch_wall_timing`, 2026-12-07, a 281 m S curve over a slope, 13-14 pieces, one thread): preview 0.75-1.2 s before,
    0.36-0.57 s after the warp's speed-ups (no allocation per point in `solver::level_at`, the turn only where the Jacobian fails,
    `mesh::compact` keyed once per vertex with a multiply hash: the same bytes); a draft 0.1-0.17 s; in the editor on the pool, a 258 m
    wall of 26 pieces: a draft 20-30 ms, the full pieces 50 ms (the slowest piece bounds it).
- **Lowering happens at export, not in the compile:** `workflow::save_exported_prepared` compiles with the walls lowered in memory
  (`lower_walls`) into `BUILDING_INSTANCE`s keyed `wce_<tile>_<variation>_<wall>_<piece>`; rows copied from the bases (`db::copy_rows`),
  `EFLines` rebuilt from the piece, `DockingLines` warped and cut to 5 units, none over steps. `wce_walls::pack` writes
  `wce_<tile folder>.pack`; `export::walls_for_kit` and `pack::replace_in_proc_pack` the TEd polyfill (a tile replaces only its own keys
  and table files in `@wce_proc_data.pack`).
- **Siege AI:** Generate SiegeAI reads the walls' layouts (`tile_document/siege.rs` via `wce_walls::scene::walls`), so the AI layout
  follows any wall when regenerated (docs/plans/siege_ai.md).
- **Mod packs and other games** (2026-10-26): Save to mod pack of a tile with walls (`export::save_walls_to_pack`) lowers the walls,
  compiles the project as the mod pack save does (`workflow::exported_pack_files`) and puts the tile's files, its tile database files, the
  pieces and their rows (`db/<table>/<key prefix>`) into the user's pack in place of what it had of the tile (`pack::replace_in_pack`).
  The packs are written for the game of the files (its rpfm key). The Inspector lists the bases the mounted packs have whole
  (`profile::available_bases`): Rome 2 has five (barbarian, roman, greek, egyptian and persian forts); a Rome 2 tile with a roman and a
  greek wall passes `wall_pack_check <pack> schema_rom2.ron rome_2`.

## Status (2026-12-08, later)

Branch `siege-ai-refactor`. Every kind of the generated pieces' logic, placed in the world as exported, measured against its
neighbours (scratch audit, not in the repo): on gondorianfieldcity, no points of two pieces nearer than 0.1 without being one, none within
0.1 of another's side, none inside another's ring, for hard outlines, footprints, platforms, firing lines and pipes (from 93 / 94 / 43 /
45 near points). How: a point within 0.1 of a mitre face is put on it from the corner (`PieceWarp::face_point`); an outline's or
footprint's edge along a joint (a mitre face or a plain joint, `Warp::joint_lines`) gets the same points from both pieces; a firing
line's end at a face is on a 0.01 depth grid; the centre line's bends are measured on the line as drawn (`solver::centre_line_marked`:
the estimate missed handle curves and centripetal ones; five of the tile's walls got a corner where they folded); and after all pieces
are made, `logic::weld` welds their logic in the world (points within 0.1 one, a point near a side put on it, a ring's thin loops
taken out). Left as they are: pairs of door pipes 0.13 apart in one piece (the door section's own), and two platforms of one piece over
each other at wall 21's 59 degree corner (a piece squashed to a third, before these changes too). The meshes are not compared: the
pieces' meshes share no vertices at their joints in any version. Next: the user's game test.

## Status (2026-12-08)

Branch `siege-ai-refactor` (not committed), a battle crash on gondorianfieldcity in the ground triangulation (docs/re/
platforms_and_bridges.md, "How units get on and off"), fed by the buildings' collision outlines: the export's 141 generated pieces had
hard outlines with 171 spikes, 42 crossings, 20 sides under 0.1, and footprints / outlines along a mitre's line (a corner copy cut away
whole left the cut's line, written as a ring: 279); the base piece has none. Now a bent outline or footprint is made clean seen from
above (`logic::platforms::clean_xz`: repeats, sides under 0.1, spikes, crossings; a ring with no area is none) and one a corner cuts away
whole is none; none left in the export, `wall_generate_check` passes, the export's pack otherwise the same pieces. Next: the user's game
test.

## Status (2026-12-07)

Branch `walls-platform-simplify` (not committed): the gondorianfieldcity platform round of 2026-12-06 .. 07 (decisions above: straight-
through corners dropped, merges that go round once, the centre line sampled by length, folding turns made corners at the platforms'
reach, the Hermite curve back from straight joints and its end on a corner, attaching on x-facing joints, the joint check's mitres).
On that tile: no platforms over one another (wall_id 15 at any tolerance too), `wall_joint_check` passes, `wall_generate_check` and
`tables_check` (TDD) pass. Next: the user's game test.

Preview speed (same branch, 2026-12-07, not committed): drafts while dragging, pieces on rayon's pool, superseded jobs cancelled, pieces
taken again by probe, the warp's hot spots, and only the walls near what moved laid again (Design, "Preview"). `scratch_wall_timing`
gives the same bytes before and after for the preview and the export; `tile_walls.txt`, `tile_wall_drag.txt`,
`tile_wall_preview_cache.txt` and `tile_wall_tech.txt` pass. Next: the user drags walls in the editor.

Phases 0-5 done and four review rounds (commits 5082a93..a93070a, e77b7d1, 2026-10-26): the in-game spike (bent copies load, units cross
joints, breach), model and editing, generator, bends and mitres, steps, export, caps, spacings, the docking fix, destroyed stairs, the TEd
polyfill. Then the platform rounds on Amon Calen (2026-11-03 .. 05, the decisions above), corners on slopes and folding handles
(2026-11-08), the preview off the editor's thread (2026-11-08), towers and their captures (2026-11-13), collapses (2026-11-15), the bases
in `walls.toml` (2026-11-16). Checks:

- `cargo run --release -p wce_walls --example wall_generate_check -- <game> --mods <...>`: S curves with a corner over slope and dip, a
  flat 15 m wall with doors; deterministic, firing lines on platforms, door feet on the ground, stairless levels unchanged.
- `wall_pack_check <pack> <schema>`: every generated key has its files, rows and one instance. `wall_joint_check`: every piece end
  against its neighbour. `wall_spike`, `wall_test_maps`, `wall_edoras_test` (one Edoras wall rebuilt; `--variant terrain-only|wall-only`;
  its own moving of CA's AI polygons is superseded by Generate SiegeAI).
- Unit tests in `wce_walls` (mitres, joints exact, levels beside bastions, troughs, defence slots); `scripts/tile_walls.txt` in
  `tile_check.sh`.

## Open

- [ ] **In game (user):** the 2026-12-06 platform round (fewer corners, no overlaps) on gondorianfieldcity: units on the curved walls.

- [ ] **Phase 6, kits:** the table covers every 8 m and 15 m culture (incl. TDD khazad, mordor, easterling, gondorean, gondor), but
  `wall_generate_check` only generates `barbarian_fort_straight` and `roman_fort_straight`: make it a gate that every base in
  `profile::bases()` generates (pieces, steps, doors, caps, defences).
- [ ] **TDD Rohan and cliff families** in `profile.rs` (ladder pipes as access, `_step_up`; the cliff wall's way up unknown).
- [ ] **In game (user):** record the docking fix (`solver::straighten`, eb1fc15): units cross from docked ladders and towers onto
  generated walls; one Edoras wall pack checked in game end to end.
- [ ] **TEd (user):** TEd lists and draws the pieces from `@wce_proc_data.pack`, and its export of the tile works with them.
- [ ] **In game (user), Rome 2:** the pieces' frames and walkways are Attila's measures of the same models; a Rome 2 wall checked in game.
- [ ] A thin dark sliver at the bottom edge of one 8 m stair (desert hills render).
- [ ] A cache sharing pieces between walls that fit, for pack size (a bent piece is 1.6-3.7 times its base).
- Deferred by decision: terrain shaping.
