# `models_naval` (ship logic table)

`db/models_naval_tables/models_naval`: one row per ship model, its plain columns and its compiled ship logic. rpfm's schema doesn't
cover it; the reader is `wce_formats::models_naval` (decode and a byte-identical encode), the gate `models_naval_check` (2026-11-11).
C++ names (`NAVAL_MODEL_RECORD::...`) are the Linux x64 build's symbols (2026-12-08).

| Game | Size | Version | Rows |
|---|---|---|---|
| Attila | 7,930,625 | 11 | 35 |
| Rome II | 5,601,038 | 11 | 50 |

Both decode to the last byte with the same layout and encode back identically. The oracles are the kits' only ship logic sources,
Attila's `assembly_kit/raw_data/art/battle/naval/models/ships/attila_dromon_large/logic.xml` (rows `att_shp_dromon_large` and
`attila_dromon_large`) and Rome II's `.../ships/roman_three/logic.xml` (row `roman_three`, the only one with ropes): every bobby, deck
corner, rope point, damage panel vertex, collision vertex, EF line and custom position matches within 0.002 (the XML's 3 decimals).

## Axes

Every position is in the ship model's space, the space its `variantmeshes/_variantmodels/ships/<ship>/*.rigid_model_v2` parts are
authored in: **x right (starboard), y up, z forward (bow)**. logic.xml writes z up and y forward; the table stores the XML's
`(x, z, y)`, no sign flips. Checked against `attila_dromon_large`: the XML part `bow_02` spans x 0..4.75, y 12.94..27.98, z -2.85..4.44;
the model `bow_02_dm1` x 0..4.96, y -3.23..5.08, z 12.94..28.06. `starb_*` parts are at x > 0, `port_*` at x < 0.

## Layout

Little endian. `string` is a u16 byte length and UTF-8 (ASCII in practice), `wstring` a u16 length in characters and UTF-16 LE, `vec3`
three f32, `list<T>` a u32 count then the items.

Header (as every DB table of these games): `FD FE FC FF` and a wstring GUID; `FC FD FE FF` and u32 version (11); u8 1; u32 row count.

Row:

| Field | Type | Notes |
|---|---|---|
| key | string | `att_shp_dromon_large` |
| rigging_file | string | `VariantMeshes\_VariantModels\ships\<ship>\logic.xml.rigging` |
| destruction_file | u8 flag + string | Attila: flag 1, empty. Rome II: flag 0, or a `RigidModels\Naval\Destruction\*.rigid_model_v2` |
| display_folder | string | the folder of the ship's rigid models |
| oar_upper, oar_middle, oar_lower | 3 string | `models_oars` keys, in this order (`four_l3`, `four_l2`, `four_l1`) |
| selection_indicator_shape | string | `capsule` / `ellipse` |
| cameras | list<camera> | |
| bobbies | list<bobby> | `<buoyancy>` |
| decks | list<deck> | `<decks>` |
| pipes | list<pipe> | `<pipes>`; Attila: none |
| cannons | u32 | always 0 (`<cannons>` is empty in both kits; the reader fails on anything else) |
| damage parts | list<part> | `<damage_model>` |
| collision | list<face> | `<collision>` |
| ef lines | list<ef_line> | `<ef_lines>` |
| custom positions | list<custom_position> | `<custom_positions>` |
| emitters | list<emitter> | `<emitters>` (read for table versions > 5, `NAVAL_MODEL_RECORD::BUILDER::BUILDER`); empty in every row |

The kit's `logic_folder` column (`ships\attila_dromon\`) has no field: the logic sections are what it compiled to.

- camera: wstring name (`navalcam_01`, `navalcam_02`; from the kit's `ship_cameras.cs2`), 16 f32. Rows 0-2 are an orthonormal basis
  with w 0, row 3 a position and, in w, 0.817 in every row: **ASSUMPTION** the vertical field of view in radians (46.8 degrees). The
  game keeps the matrix whole (`CAMERA_DATA::transform`) and only tests whether a row has cameras
  (`NAVAL_PROXY::use_cameras_as_viewpoints`); no reader of that w was found.
- bobby: u32 id, f32 mass, f32 radius, vec3 position, f32 breach radius, vec3 breach offset (both 0 when the XML has no `<breach>`),
  list<u32> connections (bobby ids). The breach (`BOBBY_DESCR::BREACH_DESCR`) is a hole at the bobby's position plus the offset; water
  flows through it at `intake_rate` × π × radius² (`EMPIREBATTLE::BOBBY::BREACH::intake`, `BOBBY::check_breaches`).
- deck: wstring id (`deck01`; Rome II's raiders `deck_01_main`, `deck_02`, `deck_03`), u32 index (1, 2, 3 in order), list<piece>.
  - piece: u32 id (from 1), list<corner>, f32[4] plane: unit normal and d with `n . p + d = 0` for its corners (normal up).
  - corner: vec3, u8 type: 0 `clear`, 1 `hard`.
- pipe (a deck link: ladder, stair, rope ...): u32 point count n (2 or 4), u32 id, u32 type, i32 first point's deck piece, n-1 vec3
  (the first n-1 points), i32 last point's deck piece, vec3 last point. The XML's `<segment deck_piece="..">` carries the attribute only
  on the first and last segment; -1 is none. The id is the XML id's last two characters as a number (`mpipe_rope_131` is 31;
  `NAVAL_MODEL_RECORD::PIPE::parse`). The type (`PIPE::m_pipe_data_type`, enum `PIPE_DATA_TYPE`) is set from the id, the first
  substring that matches: `ladder` 0, `stair` 1, `rope` 2, `rigging` 3, `door` 4, `jump` 5, else 6. Rome II: 2 on the four-point
  ropes, 1 (stairs) on the two-point ones (whose ends are tied to deck pieces 11..60).
- part: wstring name (`bow_01`, `port_02`, `starb_01`, `stern_02`, `misc_12`; a ship's `<name>_dm1` / `_dm2` models), list<wstring>
  sail states (`DAMAGE_MODEL::m_sail_configurations`, enum `SAIL_CONFIGURATION_DATA_TYPE`: `stationary`, `battle_sail`, `half_sail`
  read by `FUN_10fe9620` / `NAVAL_MODEL_RECORD::BUILDER::BUILDER` as 1, 2, 3, other names dropped; empty in every row: Attila's and
  Rome 2's sails have no states, docs/re/cloth.md), list<panel>; panel: list<vec3> (3 or 4 vertices).
- face: wstring name (`logic_collision3d`, some ships `logic_collision3D`), u32 index (from 1), 3 vec3 (no count).
- ef_line: wstring name (`EFLine001`), u32 purpose, vec3 end, vec3 end, vec3 direction. The XML's direction (length about 0.38) is
  stored normalised. The purpose is the game's entity formation purpose enum, named as the XML's `action` (the names are in
  `empire.retail.dll` in this order, and the oracles confirm 4, 9, 10, 13, 22, 23, 24, 25):
  0 Low wall, 1 High wall, 2 Window, 3 Overflow, 4 Marines, 5 Seamen, 6 Gunners_overflow, 7 Captain, 8 Officer1, 9 Boarding,
  10 Naval_firing_position_stand, 11 Naval_firing_position_crouch, 12 Naval_firing_position_stand_360, 13 Naval_perimeter_position,
  14 Tree, 15 Entrance Defence, 16 Officer2, 17 Officer3, 18-21 Crenel left outer / left inner / right inner / right outer,
  22 Engine_placement, 23 Secondary_engine_placement, 24 Disembark_left, 25 Disembark_right.
  Used: Attila 4, 9, 10, 22, 23, 24, 25; Rome II also 7, 8, 13, 16, 17.
- custom_position (the game's `NAVAL_MODEL_RECORD::CUSTOM_POSITION`): wstring name, u32 kind, list<pos_and_dir>, one entry per
  `<position>` child of the XML element (one in every Attila row). A pos_and_dir is vec3 position, vec3 direction, both written x, z, y
  from the XML (Z-up to Y-up); the direction comes from the `<position>`'s `x_dir` / `y_dir` / `z_dir` attributes, written only when
  all three are present, else (0, 1, 0) (every Attila row).
- The kind is the game's `CUSTOM_PIECE` enum, set from the name by `string_to_custom_piece` (the first test that matches, in this
  order): name contains `flag` 0 (`CP_FLAG`); is `wheelsplash` 5 (`CP_PADDLE_WHEEL_SPLASH`); is `steamfunnel` 1
  (`CP_STEAM_FUNNEL_SMOKE`); contains `wheel` or `paddle` 2 (`CP_PADDLE_WHEEL`); contains `mast` 4 (`CP_MAST`); contains `propellor` 3
  (`CP_SCREW_PROPELLOR`); contains `oar_left_l1`..`l3` 6..8, `oar_right_l1`..`l3` 9..11; anything else 12 (`CP_END_OAR_INDEX`). Attila
  uses 0 and 6..11. The editor's `models_naval::custom_position_kind_of` follows these rules.
- emitter (`NAVAL_MODEL_RECORD::CUSTOM_EMITTER`, written by `CUSTOM_EMITTER::parse`): wstring name, u32 kind (`string_to_custom_piece`
  of the name), wstring effect, vec3 position, vec3 direction, both x, z, y from the XML; the direction from `x_dir` / `y_dir` /
  `z_dir` when all three are present, else (0, 1, 0).

## What the sections are for

- **Decks** are the walkable navigation mesh of the ship: convex polygons (triangles, a few quads) with a plane each. A corner's type
  is the type of the edge from it to the next corner: in both oracles every `hard` edge belongs to one piece only (the deck's border,
  rails and hull) and every `clear` edge is shared with another piece (100%, 112 + 272 edges on `attila_dromon_large`). Men walk across
  clear edges and stop at hard ones. Deck heights are inside the hull: `attila_dromon_large` decks are at y 1.838..5.158, the hull model
  y -3.61..6.06.
- **EF lines** are where the men of the ship's unit stand. **ASSUMPTION** (from the data, not the code): each line is a rank, men spread
  along it from one end to the other, facing `direction`; the purpose says who (Marines, the firing positions for missile men, Boarding
  lines along the gunwales facing outwards, Disembark lines). On `attila_dromon_large` the 47 Marines lines run port to starboard at
  y 1.854, 1.6 cm above the main deck (1.838), facing the bow; so placing a unit's men on a ship is filling its Marines lines (or the
  firing lines) in order, not sampling the deck polygons. The deck mesh is where they walk once they leave a line (boarding, fighting).
- **Engine_placement / Secondary_engine_placement** lines place the primary and secondary naval weapon: on `attila_dromon_large` one
  each, 3.63 m wide across the ship at the bow (z 20.26, y 3.215) and the stern (z -22.44, y 4.484), facing the bow. A fighting tower,
  grappling engine or fire pot goes at the line's centre (`m_centre_location`), turned to its horizontal facing
  (`SHIP_ENTITY_CREW::setup_weaponry` -> `add_special_weapon`); an autonomous engine (`att_shp_scorpio`) is made there without a
  position (where it stands was not traced).
- **Custom positions** are the oar sockets (one oar model per placement, from the row's oar columns; `_l1`, `_l2`, `_l3` take
  `oar_lower`, `oar_middle`, `oar_upper`: `SHIP_ENTITY_DISPLAY::OAR_ANIMATIONS::OAR_ANIMATIONS`) and the flag.
- **Damage parts** are the hit panels of the ship's damage models (`<part>_dm1`, `_dm2`); **collision** the triangles ships and
  projectiles hit; **bobbies** the buoyancy simulation's spheres.

## Which weapon model goes on the EF lines

The table names no weapon model. The chain (Attila kit DB): `naval_units.ship` -> `ship_dbs.key`, whose `model` is the `models_naval`
key (`att_shp_dromon_siphon` -> `att_shp_dromon_large`); `naval_units.primary_naval_weapon` / `secondary_naval_weapon` ->
`naval_weapons.key`, which has a `type` (`naval_weapons_enums`: autonomous_engine, fighting_towers, fire_pots, grappling_engine) and
either `models_entity_weaponry` -> `models_entity_weapons` (`model_file`, e.g. `fire_siphon_dromon`, and `logic_file`
`RigidModels/naval/naval_weaponry/fire_siphon_dromon/fire_siphon_dromon.meta_data`) or `autonomous_engine` ->
`battlefield_engines_autonomous` (`att_shp_scorpio`; its model through `battlefield_engines.model`). The primary weapon goes on the
`Engine_placement` line and the secondary on `Secondary_engine_placement` (`SHIP_ENTITY_CREW::setup_weaponry`).

## Men aboard

How Attila turns a ship's EF lines into places for men (Ghidra, `empire.retail.dll`, RVAs; 2026-11-11). This replaces the
**ASSUMPTION** under "What the sections are for" where the two disagree.

**The ship's formations** (`FUN_10268910`, 0x268910, run once by the ship's constructor 0x23e4f0). It walks the row's EF lines in file
order and sorts each into a template by purpose (jump table at 0x269118 / 0x269130):

| Purpose | Template | Slot spacing | Ship field |
|---|---|---|---|
| 4 Marines | `marines` | 0.7 m | +0x308 |
| 22, 23 Engine / Secondary_engine_placement | `engine_placement_template` | 10 m (one slot each, below) | +0x30c |
| 24 Disembark_left | `leftside_disembark_template` | 0.7 m | +0x310 |
| 25 Disembark_right | `rightside_disembark_template` | 0.7 m | +0x314 |
| 9 Boarding | `leftside_` / `rightside_boarding_template`, by a side test (0x284df0) | 0.7 m | +0x318 / +0x31c |

Every other purpose is dropped: Seamen (5), Overflow (3), Gunners_overflow, Captain, Officers and the Naval_firing_position /
Naval_perimeter lines (10..13) make no slots on a ship. Attila's rows do carry Naval_firing_position_stand lines (on the heavy
liburnian the same 46 lines as Boarding); the game ignores them. So the men of a ship's unit stand on its **Marines lines only**,
melee and missile marines alike. No code builds slots for the ship's own crew (`unit_stats_naval_crews`), so no seamen or rowers are
drawn. **ASSUMPTION** artillery crews too stand on the Marines lines (nothing else is built for them).

Each template line keeps its two ends and a facing: the line's `direction` with y dropped and renormalised. Before the slots are made,
the Marines lines are **sorted by the height of their midpoint, highest first** (0x22c380 -> introsort 0x222020, insertion sort
0x217e50; key `(end1.y + end2.y) / 2`, the comparator is `a > b`). It is MSVC's `std::sort`, not stable: lines of equal height can
come out in any order (with up to 32 lines it is a plain insertion sort, which keeps file order; more lines are partitioned first).

**Slots on a line** (`FUN_10650ff0`, 0x650ff0, for each template line in that order, 0x637a70 -> 0x637e10):

- `L` = the 3D distance between the ends, `u` = the unit vector from the first end (the file's first vec3) to the second.
- `n = max(1, trunc(L / s))` (the x87 rounding mode is set to truncate), with `s` the spacing above: 0.7 m (`0x3f333333`).
- Slot `k` (0..n-1) is at `end1 + u * ((L - (n - 1) * s) / 2 + k * s)`: `s` apart, centred on the line, in order from the first end.
- Purposes 22 and 23 (`FUN_10661bb0`) get a single slot at the line's midpoint instead.
- Each slot is snapped to the ship's deck mesh (0x645b60 -> 0x68b880, search radius 0.5 m); a slot with no deck piece within 0.5 m is
  dropped. The lines sit 1-2 cm above the deck, so on the kit ships none are.
- The slot faces the line's horizontal facing (the same for every slot of a line).
- Within 10 m behind a line, a line of purpose Overflow (3) of the same height and facing (within 25 degrees) would be linked as its
  overflow (0x65ee90); the Marines template holds no Overflow lines, so nothing is linked on a ship.

So the ship's Marines slots, in order, are: the highest line's slots from its first end to its second, then the next line's, and so on.
`att_shp_heavy_liburnian`: 42 Marines lines, 199 slots; the 6 stern-platform lines (y 4.48..4.53, z -11.9..-15.1) come first with 32
slots (3, 3, 3, 3, 10, 10), then 36 main-deck lines (y 1.96) with 167. `att_shp_dromon_large`: 47 lines, 212 slots.

**Which slots the men take.** The slots are registered with the battle (0x645d00, 0x6702e0); a unit holds a list of slot pointers
(unit +0xa70) and pairs its men with them (`FUN_10253740`, 0x253740): man `i` with slot `i` (pairs = max(men, slots), slot index taken
mod the slot count), then a swap pass (`FUN_1022d3f0`, 0x22d3f0) that keeps swapping men between pairs while that lowers the sum of the
squared horizontal distances from each man to his slot (an Overflow slot counts double, 0x641290). Each paired man then gets his slot's
position and facing. At deployment the units' slot lists are fed in list order to their formations (`FUN_103ad660`, 0x3ad660, slot `k`
-> position `k` with the slot's facing).
**ASSUMPTION** (the code that fills a naval unit's slot list from the ship's `marines` formation was not traced): the list is the
ship's Marines slots in the order above, and men placed at deployment start on their slots, so the swap pass changes nothing: **the
first N slots get the N men** (as `SHIP::place_marines` places the ship's own marine crew, made only under the debug flag
`g_add_crew`). That fills the highest decks first (the heavy liburnian's 148 heavy marines: the 32 stern-platform slots, then 116 of
the 167 main-deck slots), which matches the game's screenshots (rows on the raised decks and on the main deck, facing the bow). Men
beyond the slot count share slots (index mod count) in that code; **ASSUMPTION** no Attila naval unit is larger than its ship's slots.

Buildings use another selection (`FUN_10593bb0`, 0x593bb0): starting from the slot nearest the unit's position, it grows outwards by
horizontal distance and along overflow links, wall / window / crenel purposes (0, 1, 2, 18..21; `FUN_1059dd50`) first; men left without
a slot are released (0x586940). Ship purposes are none of those.

The editor's recipe for an idle unit aboard: take the row's purpose-4 lines, sort them by midpoint height, highest first (equal heights:
file order; exact only up to 32 lines, see above), make `max(1, trunc(L / 0.7))` slots per line, 0.7 m apart and centred, from the
first end, each facing the line's horizontal `direction`, and put the unit's men on the first N slots. No other purpose holds men while
idle; Disembark, Boarding and Engine lines are for those actions and the naval weapons.

## Unknown

The camera's last float. The reader keeps it raw and fails on a non-zero cannon count (no row shows the layout) or emitter count (the
layout is above; the reader does not implement it).
