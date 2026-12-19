# Tile tool: Checks (Problems)

## Problems

(the check pass: `tile_document/checks.rs`; the Tile panel's section `problems_panel.rs`): every check of what the export or the game
will not take runs in one pass, when the tile opens (its problems shown at once: logged, their count in the status line), at every save
and when the Problems section's *Check* button (or `tile_check [n]`; `tile_check status` says whether the last pass is current) asks;
never while editing. A map context loaded after the opening adds the rivers' seams to the opening's report while the tile is unchanged.
A save always goes ahead: each problem is a warning in the log (50 per check, the rest counted), their count by check at the front of
the save's message, and the list in the Problems section, kept with the tile until the next pass (after an edit it says it is out of
date; it is not made again until Check or a save). The checks, grouped in that order: the terrain maps (the height map's size against
the tile's entry, `TileProject::height_map_size_problem`: `(cells + 2) * raw_data_tri_density` a side, as every kit tile has it (stage
B refuses another, so Launch in game and the exports stop on it instead of shipping a tile without terrain: from the menus a dialog says
why and offers *Set the density to N and launch / export* or the density only, `terrain_prompt.rs`; from the commands an error with the
reason; the Tile panel shows it under the variations with **Set the density to N** when the map fits a density BOB builds,
`tile_fix_density`: the entry's `raw_data_tri_density` set to it in the entry file, the old one kept as `.bak`,
`TileProject::fix_map_density`; any compile whose stage B made nothing is refused too, `no_terrain`); the editor places the map by its
own size, BOB and the compiler by the density, so a map made at another density opens right and builds another size: the compiler
refuses it too), TEd's scene integrity errors (`Tile::integrity_errors`) with the capture locations' links
(`Tile::capture_reference_errors`: a building whose `capture_location` names no exported capture location, which CA's tiles have 5
times in 37 and the game takes; a `capture_point_tower_only` or `_gate_only` capture location no exported building names, written with
no building to hold it, which CA's never have), the tile's links
(`link_problems`), the rivers against their link targets and their water (with each problem's fix, and in a map context the neighbours'
rivers at the seams: the tool keeps their ends with the document for a save's pass), the manual trees BOB leaves out, the bridges and
wall walks (*Check platforms* below, its edges in the viewport), and the AI hints (below). A row's click selects what it is about and
frames it (a link's: picks it in Tile links). The notes (the AI hints with no effect, the bridges without a logic file) are info lines.
The `check_tiles` example runs the pass over tile folders (`cargo run --release -p wce_tile_editor --example check_tiles -- <tile
folder>... [--quiet]`: each tile's problems, then a count of each kind and of the AI hints with no effect; without the kit's building
tables, so the bridges are not checked). Off-terrain instances and the walls' tech checks stay debug tools (the Debug section's report,
`wall_tech_check`).

## Trees outside the exclusions

(`wce_tile::vegetation::trees_outside_exclusions`): BOB keeps a manual `VEGETATION_INSTANCE` only when it stands inside a
`VegetationExclusionPolygonInstance` (none when the tile has no such polygon), so the others never reach the game.

## AI hint checks

(`tile_document/ai_hint_checks.rs`, part of the check pass; what the game does with each hint:
[re/battle_ai.md](../../re/battle_ai.md)): a problem per AI hint the game will not use as drawn: a hint with fewer points than its type
needs (2; 3 for `AIH_DEFENSIVE_HILL` and `AIH_AMBUSH_FOREST`) or shorter than the game's minimum, one off the tile (all of it must be
on the battlefield for the bridge crossing, cover, ambush and defensive hill types, a part for the others; taken as the tile's bounds,
not checked for a tile without a database entry), a type the game does not know or a siege graph type on a plain hint polygon, an
`AIH_FORT_APPROACH` or `AIH_DEFAULT_DEPLOYMENT_LINE` whose midpoint is in none of the tile's deployment zones (additive and not
subtractive; no army deploys from it; not checked on a tile without zones), a siege graph without an `AIH_FORT_PERIMETER` or a first
perimeter of fewer than 4 points (no fort: the siege plays as a field battle), a second perimeter (only the first counts), and a siege
map (one with a siege AI graph) without an exported major capture location (`CLT_MAJOR`), and each pair of exported battlefield zones
(`ZONE_POLYGON_INSTANCE`) that share ground (a building in both can crash the battle after a gate opens or closes:
[re/siege_ai.md](../../re/siege_ai.md), "Overlapping battlefield zones"; zones that only touch are fine). The
hints with no effect in Attila (dropped on load, or never read) are one note, counted by type: CA's tiles have many. The exported hints
only; those an export adds (rivers', roads') are made to the rules. On Attila's kit (the `check_tiles` example, 2026-11-27): of the
vanilla tiles only the Olbia prologue's approach lines, two of the Nile's deployment lines and one two-point ambush forest).

## Check platforms

(part of the check pass, the Problems section; `check_platforms` alone with each bridge's summary; `tile_document/bridges.rs`, the
edges' overlay in `problems_panel.rs`): the bridges and the wall walks. **Wall walks**: the platforms of the fort's buildings
(categories with "fort", "wall", "gate" or "tower") and of the procedural walls; two buildings whose platform edges face each other
(anti-parallel within 25 degrees, along each other 0.5 m or more, 3 cm to 0.75 m across, within 1 m in height) but which join nowhere
(no edge with the same two corners, run the other way, within 1.4 cm and 10 cm) are a break in the wall walk, listed and drawn in
orange (joints in cyan). Calibrated on the vanilla Roman forts (western_port_a/medium, western_city_c/medium, western_city_b/small,
western_city_rome/medium: 0 breaks; Rome has two pairs 1 to 2 cm off, under the 3 cm floor). The palisades' walks are ground platforms
(`is_ground`, green): they are checked the same way (ASSUMPTION: the joint rule holds for them; a break there leaves units stuck on a
piece and siege towers short of the walk, user 2026-11-12). Vanilla palisades (western_city_a/b/c/small, western_port_b/small:
`western_fort_small_wall_*`, 1460 to 2092 joints each): 0 breaks; TDD's middle_men_city_b/medium: 8. Buildings in two different
escalation layers ("Escalation 1".."3": one stands at a time) do not meet. Diagnostics: `wall_pairs <x> <z> <radius> [detail]` (each
pair of fort buildings near a point, its joints or how far it is off; `detail`: each walk platform against the terrain), `on_walks <x>
<z> <radius>` (the buildings that are not the fort's standing on its walks, with their category and layer), `siege_check`
(`wce_siege::check` on the tile's siege AI layout). **Bridges**: the tile's bridges (`bridge` buildings and the roads' generated
bridges) as the game's nav graph links them (docs/re/platforms_and_bridges.md, "The editor's check"): lists the ones units cannot get
onto and the ones that reach one bank only (a click selects the bridge's pieces and frames them), and draws their edges in the viewport
(*show edges*): green ground links, cyan joints, blue ways onto other buildings, red ramp feet the ground does not link to. It runs on
the click; after an edit it says so and waits for another.
