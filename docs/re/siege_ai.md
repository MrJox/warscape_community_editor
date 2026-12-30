# Siege AI graph (ATTILA)

What the game does with a tile's siege AI graph (`ai_hint_polyline_list_marker.markers`, TEd's `SiegeAINodeInstance` /
`SiegeAIEdgeInstance`), from empire.retail.dll and TEd.AssemblyKit.exe (Ghidra), and measured over the 73 vanilla settlement and
encampment `tile.ted` files of the kit (2026-10-24). Lengths in TEd scene units (su); the markers hold su / 2.

## The records

| TEd type | Hint | Polylines | Graph |
| --- | --- | --- | --- |
| `SANT_AREA` | 21 | Bounding Box (closed, 4 points), Boundary (closed) | street |
| `SANT_INTERSECTION` | 22 | same | street |
| `SANT_ENTRY` | 30 | same | street |
| `SANT_WALL_AREA` | 26 | same | wall |
| `SAET_STREET` | 23 | Street (open), Street boundary x 2 (open) | street |
| `SAET_AREA_CONNECTION` | 27 | Street (2 points) | street |
| `SAET_WALL` | 28 | Street | wall |
| `SAET_PALISADE` | 40 | Street | wall (matched to nothing) |

No ids: an edge's nodes come from geometry. Every vanilla instance has `add_boundary="0"`, orientation 0.

## The engine (confirmed)

- **Loader** `FUN_10287560` (RVA 0x287560): records sorted per hint type into the battle's hint store; `AIH_FORT_APPROACH` and
  `AIH_DEFAULT_DEPLOYMENT_LINE` share a list, `AIH_FORT_PERIMETER` its own.
- **Ingest** (`FUN_1024e3f0` nodes, `FUN_1024e5a0` edges): polyline 0 needs 2+ points and a size >= 0.01, and passes a per-segment
  spatial test (any segment touching the playable area's box: Linux `AI_HINT_DATA_PROVIDER::load_data`'s `$_239` / `$_240`
  lambdas, `LINE_2::intersects(AABB_2)`), else the record is **dropped silently**. An edge with 3+ polylines takes 1 and 2 as its
  boundaries.
- **A record with no polyline crashes the battle load:** the ingest reads polyline 0's point count without checking that the list is
  empty (a null read at `+4`). Seen in a Rome II crash dump (2026-12-06: a `SAET_STREET` and a `SAET_WALL` exported without a
  `SIEGE_AI_POLYGON_INSTANCE`); Rome II's edge ingest (RVA 0x2674d0) is byte-identical to Attila's `FUN_1024e5a0`, and Rome II's node
  ingest (0x265340) does the same read. The tile check reports such nodes and edges (`ai_hint_checks::siege_graph_problems`).
- **Two graphs** (`FUN_10266550`): the street graph (area, intersection, entry; street, area connection) and the wall graph (wall area;
  wall, palisade). They never connect.
- **Node rectangle** (`FUN_102262a0`): the Bounding Box's first 4 points: centre their mean, axis p3 -> p0, width |p1 - p0|, height
  |p2 - p1|. So it must be a rectangle with its points in order; rotated is fine.
- **The connection rule** (`FUN_1027b320` -> `FUN_10250230`): for each street / area connection edge and each node, the node whose
  **rectangle** holds the Street's first point is its start, the one holding its last point its end; the last match wins. Wall edges are
  matched against wall area nodes only. Each street boundary is reversed if needed so its ends lie in the nodes' **Boundary** polygons.
- **Capacity** (`FUN_10537330`, tweak `settlement_ai_area_overoccupation_penalty`): a node's rectangle width x height / (units + 1). The
  Bounding Box is the occupiable area, the Boundary the walkable outline.
- **An attacking AI needs a way in, or the game crashes as it deploys** (`0xC0000094` at `+0x502e7e`, no `crash_report`): it scores each
  of its approach lines (Linux `AI_DETACHMENT_ATTACK_SETTLEMENT::generate_assault_designations`, `update_deployment`) by the nearest
  **entry node** that is nobody's or its own, and by the nearest **intact gate piece** of the fort's walls; destroying and climbing the
  walls always score 0. No gate and no free entry: every score is 0, and it divides by how many are over 0. A gate's own entry node is
  the defender's, so doesn't count. Many walled tiles have their gates only in `bmd_data_escalation<n>`: a battle that names no
  escalation crashes on 22 of TDD's town tiles (15 `small`, 7 `medium`) and 16 of the game's; with any of the tile's own none does,
  and every `minor` has entries (2026-12-30: the hint 30 records and the buildings' names, counted in the packs' files).
- **Debug draw** (`FUN_10226910`): the settlement's ways in are labelled "Entry Node", "Wall", "Gate".
- No graph-level check, assert or log anywhere: a broken graph fails silently. TEd checks only each instance ("Siege AI Node should have
  a main box shape", "Siege AI Node has no boundary", "Siege AI Edge should have a main street shape", "Street Edge needs to have two
  boundary splines"); it has no generator. The community (tw-modding wiki, WH2 / 3K) reports a hard crash without `AIH_FORT_PERIMETER`.

## CA's layouts (measured)

- **Counts:** area 1197, intersection 220, entry 213, wall area 2 (one tile); street 1701, area connection 522, wall 172, palisade 24
  (encampments only). 5-63 nodes per tile (median 21), node centres ~75 su apart.
- **Area:** plazas, capture yards, the major victory point's square (inside an area in 89 of 99), the yard behind each gate, stretches
  of street. Box median 59 x 52 su; Boundary drawn out over the building faces (90% of its points in no-go), area ~4500 su^2.
- **Intersection:** street junctions (degree 3 in 89%), box ~22 x 22 su, joined almost only by streets, never a capture.
- **Entry:** where streets leave an unwalled settlement (minor towns ~6 each, harbours, palisade gaps), about on the fort perimeter;
  leaves (degree 1). **Never at gates:** a gate's way in is an area on the city side whose Boundary stops on the wall edge's line.
- **Street:** centre line 2-11 points, 8-470 su (median 76; 43 over 300, so no length limit); its ends ~12 su inside the nodes' boxes,
  not at their centres; never through no-go. Boundaries: the corridor's two sides along the building / no-go faces (width median 32 su),
  each ending in a ~4 su tick turned into the node, ends ~2 su inside its Boundary.
- **Area connection:** 2 points, ~19 su, across the shared border of two nodes whose Boundaries touch or overlap.
- **Wall:** one open polyline per continuous wall run, endcap to endcap or into a no-go region, through gates and towers, on the walkway
  centre (8 m walls on the piece axis, 15 m walls 5 su to the city side), ~10 su samples on curves. None over walls inside no-go. Its ends
  touch no node; the nodes along it abut it (0-5 su).
- **Obstacles:** CA's areas lie over buildings' `orange_thingies` (plazas, temple floors, roads stand on them); only hard collision
  outlines bound the graph, and it runs over the siege barricades across the streets. Buildings with no hard outline (garden walls,
  decorations) block nothing.
- **Topology:** one connected street graph (72 of 73) with cycles: a ring road inside the walls, the major capture ~4 hops from each gate.
- **Fort perimeter:** exactly one closed `AIH_FORT_PERIMETER`, ~10-14 su outside the walls, along the no-go edges where there is no wall;
  holds every node but some entries, every capture and the walls. A `PALT_FORT` separator often runs along it. 3-8 two-point
  `AIH_FORT_APPROACH` lines ~200 su outside it; ports add `AIH_DEFAULT_DEPLOYMENT_LINE` and the beach hints.

## Encampments, ports, separators (measured)

- **Encampments** (4): the palisade is `siege_barricade_wall_1_encampment` pieces, origins on the line 10 apart along their z; runs of
  them with ~40-unit steps between (openings ~30 wide; 8, 4, 6, 6). One `SAET_PALISADE` per run through the origins (within 1 unit),
  ending on the opening's node boundary. One entry per opening, outside the palisade (box 24-32 across, 14-31 deep, inner edge on the
  line). Inside: one big area (3 camps) or a ring of areas (barbarian). Perimeter 2-13 out of the palisade; no separators, no-go or
  zones; 4 approach lines 375-540 out.
- **Ports** (29): 4 `AIH_DEFAULT_DEPLOYMENT_LINE` (2 points, ~250 long) in deep water inside the defender's sea lobe (~280 offshore),
  across the direction to the town, cross(end - start, town - start) < 0 in (x, z) (the approach lines the other
  way). 3-5 `AIH_BEACH_LANDING` along the 0 m line either side of the town; beside each an `AIH_BEACH_LANDING_FORT_APPROACH` (2 points,
  ~100 long, ~40 inland). The defender's zone takes a sea lobe off the town (200-500 out) and the harbour; the attacker gets a sea
  polygon (~150 offshore, ~200 from the lobe) and land polygons (~20 short of the coast, ~200 from the perimeter), no subtractive one.
  Entries on the quays (~16 from the water) in walled ports.
- **Separators** (`AISeparatorInstance`, `type` `PALT_FORT`, open polylines; 26 of 28 walled cities, 20 of 21 walled ports, no minor
  town or camp): they run where the ring has no wall (25 % of the perimeter's length; walls 55 %, no-go only 13 %), from a wall run's
  end (on its line within ~3 units) along the perimeter, through the no-go just outside the streets, over the harbour water in ports.
  Walls + separators + no-go regions close the ring in 47 of 48 walled tiles (not Olbia). Their direction is mixed.

## In game (2026-11-02 / 03)

- **Steep ground:** the game will not walk ground steeper than 30 degrees (BOB's automatic no-go areas, `terrain_outlines.xml`). A graph
  across it sends units through nodes they cannot reach: Amon Calen (2026-11-02), a hill city with no no-go regions, had streets up 14 m
  escarpments and areas spanning two circles, and the game crashed in the battle advice (a unit without soldiers).
- **Units on the walls need battlefield zones** (2026-11-03): without them units could not be put on the walls. CA's settlements have
  `EFP_LOW_WALL` `ZONE_POLYGON_INSTANCE`s in 70 of 71 tiles, TDD's along its gatehouses.

## Overlapping battlefield zones (Rome 2, 2026-12-15 / 19)

A project's barbarian_city_d/medium crashed Rome 2 (build 2026-04-02) 3 to 10 minutes into a siege: an access violation calling a null
vtable slot while building the move-order preview over a zone under the cursor. Its zones.xml had 18 zones with 29 overlapping pairs
(the generator's wall strips overlapped where runs met, and a ring zone round the town overlapped them); CA's tile has 5, none
overlapping.

- **Proven (from the dump and the DLL):** each zone object holds a list of pointers into the position vectors of the buildings it
  covers (`FUN_102ed4e0`), rebuilt only by `FUN_102ef5c0` (from the constructor and `FUN_1030b080`). A building piece's state change
  (`FUN_105f2f90`: `_gate_open`, `_gate_closed`, `boiling_oil`) frees and rebuilds the building's positions and refreshes one zone only,
  the one in the piece's back-pointer (+0x140), which `FUN_102ef190` writes for each zone containing the building, the last one winning.
  In the dump, entries 112 to 974 of the zone's 975 pointed into freed dlmalloc chunks.
- **Inferred:** a building in two zones leaves the other one with dangling pointers after a gate opens or closes; the next hover or order
  over it crashes. Not confirmed in game (the dump's battle frame could not be matched to the tile's). Two other paths also free or
  rebuild the positions without a refresh (`FUN_105d3f90`, and `FUN_105d6250` for buildings reaching past the playable area).
- **Rule kept by the editor:** no two exported zones overlap (Generate SiegeAI, the check pass:
  [plans/siege_ai.md](../plans/siege_ai.md)).

## Open

The hint types the game keeps and drops, the approach positions and the AI's debug tweaks: [battle_ai.md](battle_ai.md).

- The ingest's spatial test (`FUN_116a06d0`); what an edge missing a node does at runtime; how the attack and defence tactics use the
  graphs; what wall area nodes and palisade edges are for (the community could not make them work).
