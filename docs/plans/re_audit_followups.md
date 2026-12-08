# RE assumption audit: the follow-ups

The docs' assumptions were checked against the symbolized Linux build of Attila (Ghidra; `~/wce_re/ghidra/README.md` on the user's
machine) on 2026-12-08. The docs now say what was confirmed or disproved, with the Linux symbols. Contained fixes went in with the audit;
this plan holds the code changes that need a visual comparison with the game or are features in their own right.

**Status** (2026-12-08, branch `re-assumptions-audit`): audit done; follow-ups done for units, skinned shaders, particle colours, decal
maps, tiles (fire, context lift, columns confirmed in game) and campaign (ppd roads, seeded farmland, capitals walled); rpfm renames in
(rpfm_lib is a path dependency until rpfm's develop is pushed). Next: the renderer items under "Open", each against a game capture.
Harness: the Ghidra query server (`gq.sh --serve`), RenderDoc captures under `~/wce_re/`, the gates (`scripts/gates.sh`).

## Fixed with the audit

- Ships: custom positions as the game's list of placements and `CUSTOM_PIECE` kinds; the trailing list is `<emitters>` (decoded, written
  back, checked by the naval gate); `Pipe::data_type`; ropes relaxed last to first when the last end is tied.
- Units: unit sizes 0.35 / 0.5 / 0.75 / 1.0; tint variation a brightness percentage; a slot picks among its first 5 children, meshes
  before references; `TINT` and `probability` defaults as the game reads them.
- Tiles: AI hints the terrain analyser reads (cover, crossings, hills, ambush lines, ground bombardment) no longer reported as having no
  effect, the battlefield test per segment as the game's; gravity 9.8; disabled platforms (`flag_3`) no longer shown as siege ramps.
- Campaign: a hex cell's region is 9 bits of its first u16, not its first byte.

## Done in the follow-ups

- Units: weapon slots show by name (`weapon_1`, `weapon_2`, `shield`, `weapon_3`, `weapon_4` on weapon bones 1 to 5), not by their
  attachment bone; a bone is displayed as `display_weapon_bone` has it (`WEAPON_ON` windows, then props, then the fragment line's
  `weapon_bone_N` flags; no bone 5 rule; `bn_weapon_0N` is index N in the humanoid skeletons). Colour masks `mask0..3`, values below 4.
- Skinned meshes: `_no_faction_colour` G-buffer shaders for a mesh without a colour mask of its own (`technique_type`).
- Particles: the colour curve baked as `evaluate_colour_curve` (one `lerp_time` range, the mid held, t = x / 256, spans + 1e-4).
- Decals: `_parallax.dds` looked for before `_normal.dds`, which matches the header's type on all 209 vanilla decal models.
- rpfm's v13 `docking_points` (a bare count where the game reads name + matrix entries): every `.cs2.parsed` of the packs and the
  enabled mods (1,100: v11 177, v13 607) decodes, none with docking points or docking lines, so none is misread; left as it is.

## Open

**Renderer** (docs/re/renderer.md, particles.md; each changes what is drawn: compare with the game first)

- Projected decals (`renderer/decals.rs`): seasonal textures tried first (none in vanilla); model decals (ProjectedDecalV2/V3) drawn with
  `main`, not `main_bugged`, their box from the header (changes turned non-square rubble boxes: compare first).
- Fog (`renderer/passes.rs`): the game's fog technique has no stencil or depth test, so the sky is fogged too; check the sky's draw order
  in a capture first.
- Environment cube range (`ENV_CUBE_RANGE`): the game's camera reaches 972 800, no 2 km cut; whether the scene is in the cube is open.
- Sky cube: the game fills it on the CPU (`SKYBOX_GENERATOR::FillFace`) and sets the bottom face from the top's luma; compare with
  `ps30_skygen` before changing anything.
- SSR jitter: the game's `commontextures/jitter3.dds`, not generated noise. Sun occlusion: one query over the sun quad's analytic area.

**Units** (docs/re/units.md)

- Not modelled from `display_weapon_bone`: the battle state checked first, torch bearers (bones 1 and 2 hidden), standard bearers (bone 1
  shown); a table's `default_equipment_display` (unused in vanilla; the table parser would reject it).

**Tiles** (docs/re/buildings.md, battle_maps.md)

- Wall columns (`columns.rs`): traced 2026-12-08: nothing sets `BUILDING::m_next` / `m_previous` in Attila (no data field, null in the
  constructor, `create_walls_and_fields` empty). The game test (the user, 2026-12-08): the column between two destroyed neighbouring
  walls breaks, so the pairing runs and its writer is elsewhere, not traced. The 0.5 m rule stays; done unless that writer turns up.
- Fire preview (`fire.rs`): done 2026-12-08: per piece, stage two from the piece's destruction (its last level), a standing piece at
  0.3; the 0.7 floor is the game's (both builds) and is followed. To compare with the game: the collapse effects' start.
- Map context lift: done 2026-12-08 for the neighbours (`MapObject::lift`; same output on all data the editor reads, all `lf_relative`).
  Open: the open tile's own objects keep its heights where the game lifts each by the LF at its x, z (`view.rs`: lift each published
  object by `context_lf` at its position, and picking with it); only shows where the LF varies under the tile.

**Campaign** (docs/re/terry.md)

- Roads: done 2026-12-08. `attila::pathfinding` reads `pathfinding.ppd` to its end (layout in its module notes and docs/re/terry.md;
  `main_attila_map`: roads at byte 6 756 531, 521 roads, written back byte for byte); `roads.rs` levels each road as the game (the
  highest pair mean of the `BASIC_ROADS` bonus, the 0-based index of the last merged threshold) and replays `update_road_levels` on
  the tiles (`road<old>_to_road<new>` per changed cell, ppd and edge order). `main_attila`: roads a level 208 / 272 / 41, 2 869 road
  tiles upgraded (was 5 656 by the per-region level capped at 1). A map without a ppd, or one that doesn't read (Rome 2 and Thrones
  not checked: no packs on this machine), keeps the per-region rule. Open: compare with a capture of the game's first turn.
- Farmland: done 2026-12-08, the game's seeding (`seed_farmland`: one random list per resource, 4 or 8 cells, one growth step, the
  tweakers' defaults) on a fixed seed, as one possible start; the settlements' zone of exclusion approximated by the zones of the slots
  linked at the start and the footprints. `main_attila`: 19 resources, 110 cells, 73 tiles (was every cell of 17 areas: 731 cells, 483
  tiles). Open: the growth step's neighbour search is simplified; the Terrain panel's label and tooltip should say "one possible
  start" (`wce_terrain_tool`, not changed here).
- Walled settlements: done 2026-12-08, the province capitals from the startpos (`PROVINCES_DATA`'s `PROVINCE_DATA`: the province, then
  its capital region), else the db's `region_to_province_junctions.is_capital`, else the `_major_` names. `main_attila`: 62 capitals,
  the same 62 cities as the `_major_` rule.
