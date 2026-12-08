# Battle AI and the map (ATTILA)

What the battle AI reads from a map (AI hints, deployment zones, the siege AI graph, the nav graph) and what it does with it, from
empire.retail.dll (Ghidra project `attila`, RVAs), its strings and the game's `docudemon.txt` (2026-11-26). Companion notes: the siege
graph in [siege_ai.md](siege_ai.md), how units get on and off platforms and bridges in [platforms_and_bridges.md](platforms_and_bridges.md),
deployment zones (BCAs) in [terry.md](terry.md). "Confirmed" = read in the code; "inferred" = what the code suggests, not checked in game.

## The AI hint store (confirmed)

The battle world holds one hint store at world +0x2530 (0x11c bytes, made in `FUN_10136e70`, filled by `FUN_10287560`). Each list is
`{capacity, count, data}` (12 bytes); a polyline is 8-byte (x, z) points.

The `AIH_*` enum (table at RVA 0x1d32790; TEd's own names at 0x1d32700, some marked `[DEPRECATED]` there):

| # | Type | Kept? | Store | Notes |
|---|---|---|---|---|
| 0 | `AIH_DEFENSIVE_LINE` | **no** | | |
| 1 | `AIH_DEFENSIVE_HILL` | yes, 3+ points | +0x14 | all inside |
| 2-7 | `DEAD_GROUND`, `IMPASSIBLE`, `TOWN_CLUSTER`, `CHOKE_POINT`, `GOOD_CAVALRY_GROUND`, `COVER` | **no** | | |
| 8 | `AIH_AMBUSH_FOREST` | yes, 3+ points | +0xa4 | |
| 9-16 | `AMBUSH_BUILDINGS`, `REDOUBT`, `SUITABLE_GROUND_BOMBARDMENT`, the four `SUITABLE_DEPLOYABLE_*`, `FORDING_POINT` | **no** | | |
| 17 | `AIH_FORT_APPROACH` | yes | +0x08 | shares the list with 39 |
| 18 | `AIH_BRIDGE_CROSSING` (TEd: `river_limes_crossing`) | yes | +0x44 | all inside |
| 19 | `AIH_BEACH_LANDING` | yes | +0x2c | |
| 20 | `AIH_RIVER_EDGE` (`river_limes_edge`) | yes | +0x50 | |
| 21-28, 30, 40 | the siege graph (`SIEGE_*_NODE`, `SIEGE_*_EDGE`) | yes (second pass) | +0xbc..+0x110 | [siege_ai.md](siege_ai.md) |
| 24, 25 | `AIH_CAPTURE_POINT_MAJOR` / `MINOR` | **no** (as hints) | | capture points are their own entities |
| 29 | `AIH_COVER_LINE` (`river_limes_covering_fire_line`) | yes | +0x5c | all inside |
| 31-34 | `AMBUSH_MELEE_LINE`, `AMBUSH_MISSILE_LINE`, `AMBUSH_CAVALRY_LINE`, `AMBUSH_DEFENDER_INITIAL_PATH` | yes | +0x74, +0x68, +0x80, +0x8c | all inside |
| 35 | `AIH_FORT_PERIMETER` | yes | +0x20 | |
| 36 | `AIH_BEACH_LANDING_FORT_APPROACH` | yes | +0x38 | |
| 37 | `AIH_AMBUSH_ASSAULT_AREA` | yes | +0x98 | all inside |
| 38 | `AIH_AMBUSH_FIREBALL_LINE` | yes | +0xb0 | all inside |
| 39 | `AIH_DEFAULT_DEPLOYMENT_LINE` | yes | +0x08 | shares the list with 17 |

- **Types marked "no" are dropped when the battle loads**: no list, no effect (but the terrain analyser, below, reads
  `AIH_SUITABLE_GROUND_BOMBARDMENT` lines, and directed points of types 0, 5, 8, 9, 10). In Attila `AIH_IMPASSIBLE` blocks nothing
  (use no-go regions), and as lines `AIH_CHOKE_POINT`, `AIH_DEFENSIVE_LINE`, `AIH_COVER`, `AIH_GOOD_CAVALRY_GROUND`, `AIH_DEAD_GROUND`,
  `AIH_TOWN_CLUSTER` and `AIH_FORDING_POINT` do nothing. (Kit tiles' fords carry `AIH_BRIDGE_CROSSING`, not `AIH_FORDING_POINT`, which
  fits.)
- **Every kept hint** needs 2+ points and a length of at least 0.01 (`FUN_10550bb0`), else it is dropped silently.
- **The battlefield test** (`FUN_101e1e80` picks the rule, `FUN_101dfa30` walks the segments, `FUN_116a06d0` on battlefield +0x84 tests
  each; Linux `AI_HINT_DATA_PROVIDER::load_data` and `hint_type_should_be_wholly_within_playable_area`, the test
  `LINE_2::intersects(AABB_2)` against the playable area's box): the types marked "all inside" are kept only if **every** segment
  passes; the others if **any** segment does. A segment passes when any part of it is in the box, so only a segment wholly outside the
  playable area drops a bridge crossing or ambush line.

### Who reads the lists

Every read of the store, enumerated: the 14 functions that load world +0x2530 (`FindOffsets 2530`; a byte scan for every `MOV`, `LEA`,
`PUSH`, `ADD` form with that offset, SIB forms included, finds the same 14 sites plus two at set-up), and the one place that passes the
whole store on (`FUN_1052e880`, set-up at 0x137eac). No other code reaches the lists.

- **+0x08 (approach and deployment lines)**: `FUN_10674760`, the armies' approach positions (below).
- **+0x20 (fort perimeter)**:
  - `FUN_10660f40` (set-up, result at **world +0x1d4**): **the fort / settlement object** (0xa0 bytes, `FUN_10638c90`), made from the
    **first** perimeter (needs 4+ points), the buildings with the wall flag (+0xfc bit 0x4), the buildings of category 0x13 (gates,
    inferred) and the defending army. **Without an `AIH_FORT_PERIMETER` there is no fort object**: the battle deploys and plays as a field
    battle (the attacker's deployment takes the field path, below; `FUN_105f60f0` and `FUN_102d0d40` also branch on it).
  - `FUN_1053ef10` (from `FUN_1053ed80`, per unit): finds where a unit at P facing F meets the perimeter (nearest point, or a cast along F
    when F points away from it). It reads **only the first perimeter**, and dereferences its data pointer with no check: no
    `AIH_FORT_PERIMETER` on a settlement map is a null read. That fits the community's "hard crash without a fort perimeter".
  - `FUN_102ee710` (from `FUN_10320470`, in the battle tick `FUN_101a23a0`, made once, updated every 20 ticks): one object per perimeter
    (50 / 200), per river edge (200 / 200) and per building with flag +0x3d: the fauna fields (below, river edges).
- **+0x50 (river edges)**, two readers (2026-11-27):
  - **A terrain grid's water flags.** `FUN_10241140` makes a 512 x 512 grid of 8-byte cells (flags in byte +6); `FUN_10260ce0` fills it:
    every cell under water inside one of the map's large water bodies (a list from the battle map's data, world +0x642d0, kept when
    enough of its area is under water) gets **0x2**; then `FUN_1024f710` (run in parallel by `FUN_1022e400`) gives every other cell under
    water (`FUN_103e0b90`: the water's surface over the ground) **0x8 when the map has at least one `AIH_RIVER_EDGE`, 0x4 when it has
    none**. Only the count is read: not the lines' places, sides, directions or points. Reading: 0x2 lake or sea, 0x8 river, 0x4 other
    water (inferred). Who reads 0x4 / 0x8 was not found (no byte or dword test of those bits on byte +6 in the code; the cells are read
    some other way).
  - **Fauna fields.** `FUN_102ee710`, in the battle fauna's code (between `fauna_seagull` and `fauna_turtle_dove`, run from the battle
    tick), makes one field per river edge: the polyline, radii 200 / 200, strength 1 (vtable 0x11b222c4: within the inner / outer
    radius, a pull toward the nearest point with a (1 - (d / r)^3) falloff, a random point near the line). The fort perimeter gets 50 /
    200, strength 3; buildings with flag +0x3d a point field 200 / 200, strength 2. Linux: these are
    `FAUNA_MANAGER::create_static_attractors` (`FAUNA_ATTRACTOR_SPLINE` / `_CIRCLE`), read through
    `FAUNA_MANAGER::generate_attraction_vector` by `FAUNA_CONTROLLER_BIRD::add_flying_waypoint`: they draw the ambient birds' flight.
    The pull is to the nearest point: symmetric, the line's direction does not count.
  - What a river edge needs, then: the loader's rules (2+ points, 0.01 long, one segment on the battlefield). Open, its direction (CA's
    two banks run opposite ways), its spacing and its heights (the markers hold x, z only) are never read by these two. The terrain
    analyser (below) also hands every point to the AI's `RIVER_FEATURE`; what that makes of direction and spacing is not traced.
  - The editor's (`river_fords.rs`, `make_river_hint_shapes`; exported in the layer `WCE rivers`, normal export; `compile.rs` writes type
    20, open, x / 2, extent - z / 2): an open line along each bank at the ribbon's half width, a point every 20 m, for every river with its
    terrain patch on. That meets every rule. TEd's and the kit's rivers (patch off) get none: on a custom tile whose only rivers are those,
    the map has no river edge unless one is drawn by hand, and its river water would be 0x4.
- **+0x2c (beach landings)**: `FUN_1052e880` -> `FUN_10510e60`: one object per landing (0x34 bytes, `FUN_10510f80`), the list at
  **world +0x2578**, read by the alliance AI (`FUN_1060ae90`), the ambush / battle set-up (`FUN_10400eb0` from `FUN_102d0d40`), ship
  movement (`FUN_10402b30`: a landing within 16 of a point), the siege graph build (`FUN_1027bfc0`), and others (`FUN_101a4a00`,
  `FUN_10df0a60`, `FUN_10df3860`). Where ships put troops ashore; not decoded further.
- **+0x8c (ambush defender path)**: `FUN_1017de70` is "this is an ambush battle": the battle type at set-up +0x98 is 1 (or the tweak
  `FORCE_AMBUSH_BATTLE`, `FUN_100c0130`; Linux `MANAGER::is_ambush_battle`) **and** the map has an
  `AIH_AMBUSH_DEFENDER_INITIAL_PATH`. `FUN_102d0d40` (battle set-up) builds the ambush from it. An ambush map without that path is not
  an ambush.
- **+0xa4 (ambush forest)**: `FUN_105f60f0` (the polygons' centroids; branches on the fort object).
- **+0xbc..+0x110 (siege graph)**: `FUN_10266550` makes the settlement AI's **street graph only if there are area, intersection or entry
  nodes**, and the **wall graph only if there are wall area nodes, wall edges or palisades**. A settlement map with no siege AI layout gets
  no settlement AI at all (inferred: the defender then behaves as in a field battle).
- **The debug draw** `FUN_105efdf0` ("Display Hint Lines", compiled out of the retail menus) draws +0x08, +0x14, +0x20, +0x38, +0x44,
  +0x50, +0x5c, +0x68, +0x74, +0x80, +0x8c, +0x98, +0xa4, +0xb0.
- **Read from the store by nothing but the debug draw**: `AIH_DEFENSIVE_HILL` (+0x14), `AIH_BEACH_LANDING_FORT_APPROACH` (+0x38),
  `AIH_BRIDGE_CROSSING` (+0x44), `AIH_COVER_LINE` (+0x5c), `AIH_AMBUSH_MISSILE_LINE` (+0x68), `AIH_AMBUSH_MELEE_LINE` (+0x74),
  `AIH_AMBUSH_CAVALRY_LINE` (+0x80), `AIH_AMBUSH_ASSAULT_AREA` (+0x98), `AIH_AMBUSH_FIREBALL_LINE` (+0xb0). They are loaded (and
  checked against the battlefield) and drawn, then never used from the store. **But the battle AI's terrain analyser reads them**
  (Linux build, below): "no effect" holds for the store only.

### The terrain analyser (Linux build, 2026-12-08)

`AI_TERRAIN_ANALYSER` registers `TA_ANALYSER_AI_HINTS` as a land analyser; `land_battle_analyse` runs it from
`MANAGER::default_deployment`. `TA_ANALYSER_AI_HINTS::analyse` walks the battle map's hint markers itself (not the store), with the
same playable-area rule, and makes the AI's terrain features:

- polylines: `AIH_DEFENSIVE_HILL` (2+ points) a `TA_FEATURE_HILL`; `AIH_SUITABLE_GROUND_BOMBARDMENT` (2 points) a
  `TA_FEATURE_SUITABLE_ARTILLERY_LOCATION`; `AIH_FORT_APPROACH` a `TA_FEATURE_FORT_APPROACH`; `AIH_BRIDGE_CROSSING` a
  `TA_FEATURE_RIVER_CROSSING`; `AIH_BEACH_LANDING` a `TA_FEATURE_LANDING_POINT`; `AIH_RIVER_EDGE` a spline of the battle's
  `RIVER_FEATURE` (`add_river_edge_spline`, every point); `AIH_COVER_LINE` its first segment to `RIVER_FEATURE::add_cover_line`; the
  ambush melee, missile, cavalry and fireball lines (first to last point) and the assault area to `AI_AMBUSH_LAYOUT`;
- directed points of types 0, 5, 8, 9, 10: a `TA_FEATURE_DEFENSIVE_POINT`.

Users seen: the battle plan `GBP_RIVER_DEFENCE` / `GBP_RIVER_ASSAULT` (`AI_BATTLE_GTA::set_objectives` ->
`set_river_crossing_*_objectives` -> `determine_river_crossing_locations`, which takes the `AIH_BRIDGE_CROSSING` features and has
`RIVER_FEATURE::generate_crossing_layout` build crossings from them) and
`GBP_AMBUSH` (the ambush layout). The other features' users are
not traced. So bridge crossings, cover lines, river edges' geometry and the ambush lines do reach the battle AI.

## Approach positions: where an army deploys from (confirmed)

At battle set-up (`FUN_10176fa0` -> `FUN_10177ad0` -> `FUN_10177a50`, every army of every alliance), `FUN_10674760` builds the army's
approach positions (in the army object, list at +0x50; an entry: x, z, a 16-bit heading, a land / sea flag):

1. For **each `AIH_FORT_APPROACH` and `AIH_DEFAULT_DEPLOYMENT_LINE`** (one shared list, both types alike), take the midpoint of its
   first and last points.
2. Keep it only if the midpoint is **inside that army's deployment zone** (`FUN_10679640` -> `FUN_10dc3b60`: +1 per additive region
   holding it, -1 per subtractive; > 0 needed) **and** inside the battle's bounds.
3. Heading: perpendicular to the line (`FUN_116a1990`, `atan2`). So the line's direction decides which way the army faces: CA's
   convention ([siege_ai.md](siege_ai.md), ports) is cross(end - start, town - start) < 0 for deployment lines, the other way for
   approach lines.
4. Snap: a spiral search from the midpoint (`FUN_10561ff0`: radius 5 x angle, steps of pi/8, up to 40 pi, so about 630 units out) for
   the first point with a nav region (`FUN_10642510`); **region type 0 marks the position land, type 1 sea**.
5. Fallback (`FUN_106645b0`): if the army has land units (`FUN_1017f270` false for one of them) but got no land position, or ships but
   no sea position, it generates **one** position of that kind: it samples its zone's polygons along the zone's facing, scores each
   sample by how far the zone's edges are ahead and to both sides (tapered near the ends), keeps land or sea samples by the water test
   `FUN_103e0b90` (water surface over the ground), sorts, and takes **the single best**.

So **a map with no approach lines in the attacker's zone gives each attacking army one approach point**, its zone's deepest spot.
A ring-shaped siege zone around a town has its deepest spot on one side: the whole army starts from there. Lines whose midpoint is
outside the zone (the zone redrawn or turned after the lines were placed, a midpoint in a subtractive region, off the map) are dropped
the same way and the army falls back. Port maps' `AIH_DEFAULT_DEPLOYMENT_LINE`s sit in the defender's sea lobe, so they are the
defender's fleet positions.

The list's owner is the army's deployment object at army +0x1e8 (`FUN_10177a50` passes `LEA ECX,[EBP+0x1e8]`), so the positions are
army +0x238 / +0x23c / +0x240 (capacity, count, data).

### How the AI deploys on them: one position per army (confirmed)

At battle set-up `FUN_1016f720` calls `FUN_106643c0`, which places every army of every alliance:

- **World +0x1d4 null** (no fort object, i.e. no `AIH_FORT_PERIMETER`): `FUN_10665d00` for each army (`FUN_106668d0` for one special battle type,
  set-up +0x98 == 1, for the armies of the other alliance). It takes the army's **first land position** and its first sea position.
- **World +0x1d4 set** (the fort object; its defender's alliance at +0x10): the owner's armies get `FUN_10667040` (the garrison's own
  placement over the settlement, not decoded); **every other army gets `FUN_10666e60(army, k)`, k = the army's index in its alliance**:
  `FUN_10664520(1, k)` gives the **k-th land position** (the last one when k is past the end, the first when there is none), and
  `FUN_10664520(2, k)` the k-th sea position for its ships.
- The getters: `FUN_106644c0(kind)` is the first entry of a kind (0 any, 1 land, 2 sea: the entry's byte +10, `FUN_1047d0a0`);
  `FUN_10664520(kind, n)` the n-th.
- `FUN_10667cc0(units, position, heading, ...)` lays **all the army's land units out round that one position**: it splits them in two
  groups (a unit virtual, slot 0x14), picks a group formation for each (`FUN_10670a00`) and puts the second group a fixed distance ahead
  along the heading. Ships the same round the sea position.
- Units with set positions (every unit flagged, `FUN_106838f0` -> `FUN_10665f10`) keep them, relative to the first position.

So **an army never splits its deployment over several approach positions**. In a siege, several attacking armies (the main army and
allies or reinforcements present at the start) take the first, second, third ... land position in turn; a lone attacker always takes
the **first** one, every battle. Which line is "first" is the order of the approach list: the loader's walk over the map's hint lines,
minus the lines that fail the zone test. Linux `AI_HINT_DATA_PROVIDER::load_data` walks the marker table by key
(`CONST_FLAT_MARKER_ITERATOR`: one leaf per hint type, in the leaves' hash-map order, then each leaf's index buffer), so the
`AIH_FORT_APPROACH` and `AIH_DEFAULT_DEPLOYMENT_LINE` lines come as two blocks, not mixed; within a type, file order (inferred, the
index buffer's order isn't traced). Spreading out later is the battle AI's business (the siege assault and its tactics, not traced).

For the editor: Generate SiegeAI writes its eight approach lines by angle from +x (`approaches`, i = 0..7), so a lone AI attacker on a
generated layout deploys at the first one that fit, the east one when it fits (inferred from the order above).

Generate SiegeAI's lines (`wce_siege::generate::approaches`) put the midpoint at least 10 su inside the attacker's zone and off no-go:
they pass step 2.

## The AI's tick (confirmed, partly)

`FUN_1060bea0` is an alliance AI's update. `FUN_10621080` runs its army controllers: during deployment (`allow_ai_deployment`, default
true), every controller does its deployment step. Otherwise **one controller a tick gets the full update** (`FUN_1061f7e0`, round robin
by a counter), the others the light one (`FUN_1061f830`). With several AI armies, each one re-plans only every n-th tick.

## Terrain, platforms and paths (from the other notes)

- Ground steeper than about 30 degrees is no-go (BOB's automatic no-go areas); a siege graph across it sends units where they cannot go
  ([siege_ai.md](siege_ai.md), "In game").
- Platforms join the ground only along collision outline edges, corner for corner, within 0.1 in height (1.0 for walls and bridges);
  platforms join each other along one shared reversed edge ([platforms_and_bridges.md](platforms_and_bridges.md)). A broken join is
  a wall the AI cannot reach, a siege tower that cannot dock, units "stuck".
- Path costs: bridges cost at most 0.4 x (`PATH_SEARCH_BRIDGE_MAX_COST_MULTIPLIER`); `PATH_SEARCH_BUILDING_REFERENCE_COST` 1,
  `PATH_SEARCH_VEHICLE_REFERENCE_COST` 1, `PATH_SEARCH_MAX_HEURISTIC_COST_TO_BE_MULTIPLIED` 10.
- The settlement AI's capacity per node is its Bounding Box's area / (units + 1), with
  `settlement_ai_area_overoccupation_penalty` (default 1) ([siege_ai.md](siege_ai.md)).

## Tweaks to see it in game

Tweaks are set on the game's command line as `<name> <value>;` ([game_command_line.md](game_command_line.md)), so a Launch in game can
pass them. The settlement AI's debug draw is mostly compiled out of the retail game (user, 2026-11-26): the draw tweaks exist but show
little or nothing. From `docudemon.txt` (source files in brackets):

| Tweak | Default | Use |
|---|---|---|
| `enable_settlement_ai_debugging` (AIBattleGTA.cpp) | 0 | turns the settlement AI's debug draw on |
| `settlement_ai_debugging_draw_graphs`, `_draw_graph_optimisations` | 0 | the street and wall graphs as the AI built them |
| `settlement_ai_debugging_draw_HLS`, `_draw_HLS_influence_map_id` | 0 | the high-level strategy (AISettlementHighLevelStrategy.cpp) and one of its influence maps |
| `settlement_ai_debugging_draw_influence_maps`, `_draw_analysis`, `_draw_orders`, `_draw_resource_allocator` | 0 | where it sees threat, what it orders, how it shares units over the nodes |
| `settlement_ai_debugging_disallow_use_of_walls` | 0 | the defender ignores the walls |
| `enable_debug_defend_walls`, `debug_defend_walls_position_x/_y`, `debug_defend_walls_width` (AITacticDefendSettlementWalls.cpp) | 0, 0, 0, 100 | the defend-walls tactic at a set place |
| `AI_FORCE_ATTACK_PLAN`, `AI_FORCE_DEFENCE_PLAN`, `AI_FORCE_WITHDRAW_PLAN` (AIBattleAnalyser.cpp) | 0 | skip the AI's own analysis |
| `SALLYOUT_ALLOW_RETURN_TO_DEFENCE` | 0 | a defender that sallied out may go back in |
| `BATTLE_AI_EXCLUSIVE`, `BATTLE_AI_INVERT` | 0 | AI against AI; the AI takes the other side |
| `allow_ai_deployment` (AIBattleObjective.cpp) | 1 | the AI's own deployment step |
| `SHOW_DEPLOYMENT_CALCULATION` (DeploymentArea.cpp), `DEPLOYMENT_AREA_DRAW_FLAGS` | 0 | the deployment areas' calculation; flags along their borders |
| `GUERRILLA_MIN_DIST_FROM_KEY_BUILDING` | 100 | guerrilla deployment's distance from key buildings |

The "Battle AI Debug Display/..." switches (hint lines, default deployment, tactic and planner visualisers; `FUN_105be570`) are debug
menu entries with spaces in their names; whether the command line can set them was not tried.

## Open

- In game: that reordering the approach lines moves a lone attacker's deployment (the list order is inferred, the "first one" is not);
  the settlement AI's debug draw is mostly compiled out of the retail game (user, 2026-11-26), so the tweaks above show little.
- The defender's side choice (the HLS influence maps, the defend-walls tactic): in game, same.
- `FUN_116a06d0` (the battlefield test), who reads the terrain grid's 0x4 / 0x8 water flags, what the beach landing objects do.
- The wall graph (wall area nodes, wall and palisade edges) is built; whether anything uses it is still open ([siege_ai.md](siege_ai.md)).

## In the editor

The check pass (every save, and the Problems section's Check) reports what of the above a tile's AI hints break
(docs/tools/tile/checks.md, "AI hint checks"; `tile_document/ai_hint_checks.rs`).
