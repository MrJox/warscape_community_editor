# Generate SiegeAI (one click)

The Tile menu's **Generate SiegeAI** (`crates/wce_tile_tool/src/tool.rs`, command `tile_generate_siege_ai`) writes a settlement's whole siege AI layout: the street graph, the wall edges, the fort perimeter, separators,
the approach lines and the deployment zones. What the game needs and CA's layouts (incl. encampments, ports, separators):
[docs/re/siege_ai.md](../re/siege_ai.md). Scene units (su) throughout. The minimap's siege AI view and logging siege problems on save are
in [editor_todo.md](editor_todo.md).

## Decisions (user, 2026-10-24)

- **Streets from the free space's skeleton.** Free space: inside the perimeter, minus no-go regions, buildings' hard collision outlines
  (not `orange_thingies`; siege barricades left out) and walls. Its medial axis gives the streets; junctions become intersections, plazas,
  captures and gates areas. Streets over about 300 su get areas along them.
- **Everything in one click**, one undo entry. Output in a new layer `(AUTOGEN) SiegeAI Layout` (Normal export), replaced when generated
  again; the old layout goes out of the export (a layer holding only siege AI content set Don't Export, mixed content moved into an
  `(OLD) SiegeAI Layout` layer set Off). Summary and warnings in the status and the log.
- **Perimeter found automatically:** walls, no-go and buildings as a barrier, the outside flood-filled from the map's edge; the settlement
  holds the main capture and every capture within 1000 units; outline about 12 su out. Inner walls stay inside; an open ring is closed
  (morphological closing) only to tell what is outside.
- **Without capture points** (2026-12-31; a decompiled tile may have none): the settlement is the enclosed ground every gate opens on and
  that runs along half or more of its densest quarter's blocks (no-go regions, houses, fort pieces), a warning asking for the captures.
  With or without them, ground under 2000 su² is no settlement, and a layout without nodes is refused: the tile's own stays.
- **Deployment zones** as CA's (defender ~7 su in, attacker ~190 su out, guerrilla exclusions 150 / 70), 8 tangential approach lines on
  the attacker zone's inner edge. **Ports** (perimeter within 40 su of sea: ground under -0.5 m joined to the map's edge): the defender
  takes the sea within 400 su, the attacker land and sea polygons, deployment lines, beach landings, quay entries.
- **Encampments:** palisade runs of `siege_barricade_wall_1_encampment`, a `SAET_PALISADE` per run, an entry outside each opening, the
  inside as a normal street graph (the user's choice; 3 of CA's 4 camps have one big area).
- **Separators** (`PALT_FORT`) along the perimeter where no wall runs, in towns whose walls cover 30 % of it or more; a check warns when
  the ring stays open. Wall edges run 8 su past each gate.
- **Entry nodes** where a street crosses the perimeter with no wall.

## Decisions (user, 2026-11-02, after Amon Calen crashed the game)

- **Steep ground is no-go, automatically** (what the game does on it: docs/re/siege_ai.md, "In game"). Generate SiegeAI works the
  automatic no-go areas out first and blocks them as it blocks no-go regions; the check lists streets, area connections and nodes on
  them.
- **The walls get battlefield zones** (user, 2026-11-03: units could not be put on the walls; CA's zones: docs/re/siege_ai.md,
  "In game"): a strip 15 su either side of every wall run's walkway, cut at sharp corners and every 250 su, into the layer `Wall_Zones`
  (TEd's zone defaults).
- **No two battlefield zones overlap** (user, 2026-12-19, after barbarian_city_d crashed Rome 2 minutes into a siege:
  docs/re/siege_ai.md, "Overlapping battlefield zones"). The wall zones are cut apart where they overlap: at a joint of two runs (ends
  within 5 su) along the bisector of their directions, else along the perpendicular bisector of their closest points, each 0.5 su
  back from the cut; a zone under 100 su² after the cut, or still overlapping, goes (a warning). The tile's exported zones that overlap
  the generated ones move into `(OLD) SiegeAI Layout` (Off); in a combined project's variation they stay and a warning says so. The check
  pass reports every overlapping pair of exported zones (AI hints), and `wce_siege::check` the layout's.
- **Inner gates are ways through.** A gate with the settlement on both sides (a citadel's, a second circle's) gets its passage opened,
  so a street runs through it. Map authors should still prefer an open passage to an inner gate: the game's AI handles inner gates
  badly.

## Decisions (user, 2026-12-07: the refactor, branch `siege-ai-refactor`)

- **Fort approaches in front of the gates:** one `AIH_FORT_APPROACH` in front of each outer gate (inner gates skipped); under 3, more
  in front of the wall stretches farthest from those; no walls, in front of the streets leaving the town (entries); last, the old
  ring of directions. Their middles in the attacker's zone, all at one distance from the perimeter; across the way in; at most 8.
- **Nodes:** areas behind the gates, at the foot of the city-side ladder and stair pipes of 15 m walls (walkway 11 units up or more;
  pipes close together give one), at the captures and at big intersections (3+ real streets meet: branches ~30 long and ~8 wide,
  not spurs off a building's corner; junctions near another node merge). Entries, quays, palisade openings and dead ends stay.
  Plazas and the areas every 300 units along long streets go (the larger nodes cover them).
- **Boundaries stop at the walls** as at the no-go regions: on the fort pieces' city-side faces, never grown onto them.
- **Boundaries capped at the street mouths:** where a Boundary runs into a street (a run of its points off every face between two
  points touching blocked ground: no-go, building, wall, steep ground, sea), it is cut by the shortest face-to-face chord nearest the
  node that misses its Bounding Box, stays on free ground and crosses no other node. The ground beyond stays the street's.
- **Nodes as big as possible:** the Bounding Box grows without a cap or a blocked share, all of them together, until it meets blocked
  ground, its capped Boundary or another box.
- **Captures:** a capture point inside the perimeter and not on a fort piece lies in a node's Bounding Box (its own area node, grown
  from the point); the check reports one that does not.
- **The hand tools** (*Adjust the Boundary*, *Fit the street boundaries*) share the wall stop and the cap.
- **Test tiles:** `gondorianfieldcity/gondorianfieldcitymedium` and `tdd_settlement_middle_men_ports/middle_men_port_a` (the user's
  projects), then in game.

## Design

- **`wce_siege`** (pure geometry): a 2 su raster (distance transform, flood fill, closing, thinning, contours); the generator from an input
  (bounds, no-go, steep ground, footprints, wall pieces with walkways and gate flags, captures, a sea mask) to a layout; a checker
  (`check`, `check_captures`, `check_steep`); SVG output.
- **Steep ground:** `Input::steep`, the automatic no-go outlines (some hold others as holes: a ring of cliffs around a plateau), filled
  even-odd into the no-go mask. The tool works them out with stage B (`water_view.rs` `refresh_auto_nogos`, the view's own when they are
  current) before generating; without them the generator runs and warns.
- **Inner gates:** gates with the map's edge reachable from neither side (walls, no-go and sea as the barrier); their cells within a
  third of their length of the line across their middle are taken out of the walls.
- **Fort pieces:** buildings with wall firing lines (`Crenel*`, `HighWall`, `LowWall`) or gates, plus raised buildings touching them; wall
  edges along the middle of their platforms. Procedural walls give their layout's walkway (`wce_walls::scene::walls`).
- **Nodes:** boxes along the street that fit the free space and never overlap; Boundary a geodesic split of the free space, grown a few su
  into the obstacles. **Edges:** streets along the skeleton, ends ~10 su inside the boxes, sides on the corridor's faces with 4 su ticks;
  area connections between touching Boundaries.
- **Document side:** `wce_tile_editor` `tile_document/siege.rs`.

## Status (2026-12-31, branch `feature/fixes-and-tweaks`)

A user's Rome 2 barbarian_port_b/medium (decompiled, no capture points) got a perimeter around one block of houses and no nodes: the
settlement was looked for at the middle of the walls, and any closed pocket there was taken. Now found by its gates and blocks
(`TownMarks`). Measured with `$SIEGE_NO_CAPTURES` on the kit's 71 settlements, their captures taken away, as the ground the perimeter
shares with the normal one: 23 tiles under 0.3 before, none now (lowest 0.53, Olbia's prologue; 58 the same). With captures only TDD's
cair_andros/minor changes (it had a perimeter around a yard). Rome 2's packs were not at hand: the port was checked with Attila's
buildings (91 of its 98 fort pieces are in them). **Next:** the user's test in Rome 2.

## Status (2026-12-07, branch `siege-ai-refactor`, not committed)

The refactor (decisions of 2026-12-07) is in: approaches in front of the gates, ladder and big-intersection nodes, Boundaries stopping
on the walls and capped at the street mouths, the largest boxes, captures held by boxes (`check_captures`: a capture inside the
perimeter and not on a fort piece, `generate::on_fort_piece`, in a node's Bounding Box). Also fixed: a street that could not be made
no longer counts its two nodes as joined (graphs in parts). After the user's look in the editor (street sides far past their street):
the streets and area connections are worked out from the capped Boundaries (the street ground is what no Boundary holds), the
generator fits street sides with *Fit the street boundaries*' `street_sides` (stopping at every node's Boundary), Boundaries are made
in turn and kept off each other's ground and off inner gates' passages, an area connection's line crosses only its two nodes' ground;
`check` notes overlapping Boundaries and edges through a third node (none left on the test tiles). Second look (Boundaries beside the
no-go regions and walls, not on them): Boundaries are laid on the no-go, fort and steep outlines (`follow_faces`; on Gondorian 946 of
the points near a no-go region and 2074 near a fort piece now on it). Open: a 15 m wall's collision outline (what the Boundaries now
follow) reaches ~3 units past its walkway into the town. Third look (walls still not followed): procedural walls were a band of the
profile's depth (16 units), never their pieces; now each generated piece's logic outlines are bent along the wall (`PieceWarp`), and a
fort piece's body is its footprint, collision outlines and walkway-level platforms (`LogicSummary::walk`): an 8 m barbarian wall's
footprint is only a strip on its outer face, its earth bank (platforms to z 11) is walked on and no longer blocks. `siege_check` lays
kit walls as the editor does (`ensure_kit_layouts`). Stage B's steep ground on gondorianfieldcity: none near the walls. In-game crash
(2026-12-07 17:01, `+0x1663393`, a null read in a sweep over polygon points): our outlines had spikes and self-crossings (CA's have
none); every outline and line is now made clean (`raster::clean`), `check` reports bad outlines. Export (133 s for the user, 98 s here)
was the walls' export: `db::copy_rows` scanned every DB table 144 times; now ~11 s, the pack byte-identical (`wce_walls::export`).
Fourth look (user): streets without edges (Boundaries of 150 units swallowed open streets, made long area connections), a node over a
small no-go region (filled as a small hole), thin and tiny nodes. Now: a Boundary reaches its first rectangle's half diagonal + 30
(`BOUNDARY_MARGIN`); small holes are never no-go, wall or sea; boxes at most 3:1 (`MAX_ASPECT`); shapes in rounds (`MAX_ROUNDS`): open
ground no node or street holds (8 wide, 600 square units) gets an area, nodes under 200 square units (`MIN_NODE_AREA`) go but a capture's,
a gate's, a way up's and entries. `check::uncovered` and `siege_check`'s `$SIEGE_SHAPES` (an `_uncovered.svg`) measure it. The in-game
crash came back (no new crash report): the faulting code is the ground triangulation of the nav graph (docs/re/platforms_and_bridges.md,
"How units get on and off"), fed by building collision outlines (our generated wall pieces among them), not by the siege graph per the
notes; an A/B in game (the layout's export off) is asked of the user. Fifth look (small nodes left): a tower's capture
(`capture_point_tower_only`, the walls' towers') is the walls' (`Capture::tower`): no node holds it; a gate's or a way up's node too
small moves once to the widest street ground within 40 units (`KEPT_MOVE`), a way up's is dropped without one. No box under 200
square units or over 3:1 left on the test tiles. Crash suspect (user): capture locations. `capture_reference_errors` (scene
integrity): gondorianfieldcity has two `capture_point_tower_only` locations no building names (`plaza_a`, the capture in the round
building at (999, 979), and `Tower_9`), exported with `building_list=''`; CA's 37 settlements have none such (but 5 buildings naming a
missing location). Not the crash (user). Against the working copy of 2026-12-05 (`D:/Descargas/gondorianfieldcity.zip`; scripts in
`%TEMP%/wce_scratch/oldmap_tools`): new are 13 capture locations, 6 civilian deployment zones, a `SIMPLE_MESH_INSTANCE`, 24 walls (one
moved and flipped), 74 no-go regions (38), and 186 `gondor_joiner_arc_*` buildings (8) at the scene root, 31 pairs of them within 0.4
units of another (exact copies, a triple, a pair 0.005 apart); the old copy has 4 exact copies of one building and one pair 0.0055
apart, and loads. Not the joiner arcs, the civilian zones or the simple mesh (user, 2026-12-08). The walls: 3 of the old copy's gone,
4 new (25-28), all procedural `gondorean_fort_straight`, and the walls' bending code changed 2026-12-06 .. 07; the export's generated
pieces had degenerate collision outlines and footprints (now made clean, docs/plans/procedural_walls.md, Status 2026-12-08). Nodes under
400 square units (`MIN_NODE_AREA`, 100 m^2) go or move. **Next:** the user's game test. Unit tests in `wce_siege` and the editor's siege tests pass. On the test
tiles (`siege_check`): one street graph each, approaches in front of every gate; left: three captures that stand on blocked ground (in a
building, in a no-go region) are in no box. **Next:** the user's call on those, then in game on the two test tiles.

## Status (2026-11-22)

Done: `wce_siege` (`generate()` in its seven steps, unit tests from synthetic data), the document side, the menu item and command, the
Export type menu (Separate, Don't Export), encampments, ports, separators, steep ground and inner gates (2026-11-02), the walls' battlefield
zones (2026-11-03). Procedural walls' towers, bastions and caps and kit walls' pieces ([kit_walls.md](kit_walls.md), phase 5) block in the
input. Hand tools for a node (docs/tools/tile/holders.md): a drawn Bounding Box is a true rectangle, *Adjust the Boundary to what is
around it*, *Fit the street boundaries* of a street edge; `siege_check` checks a tile's layout. On the kit's 73 settlements and camps
(`cargo run --release -p wce_tile_editor --example siege_check -- <game> <out> <kit tiles>/settlement_* <...>/encampments`, SVGs of ours
and CA's, about 3 s a tile, 2026-10-24) every tile gets a layout that exports and reads back; counts of entries, palisades, deployment
lines, beaches and separators mostly match CA's.

## Open

- [ ] In game (user): Edoras, a port, an encampment.
- [ ] Rivers below 0 m joined to the map's edge are taken for sea on 6 tiles (among them Ctesiphon, Constantinople, Ravenna small,
  western_city_a minor, western_port_a medium): ports zones and lines where CA has none.
- [ ] The ring stays open on nordic_city_c medium (separators).
- [ ] 9 tiles get the street graph in parts (pockets with no gate found between them).
- Wall area nodes are not generated: their purpose is an RE question (docs/re/siege_ai.md, Open).
