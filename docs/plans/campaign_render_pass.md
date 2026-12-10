# Campaign rendering: a pass against the symbolized engine

**Status (2026-12-10, branch `campaign-render-pass`):** audit done; batches 1 and 2 committed (6b7ca446, 94f2b45f). Third batch
(uncommitted at writing): large props gathered to 240 units, custom tiles in the far bake, abandoned settlements' model states. All
findings closed or kept with a reason. Checked: scripted runs on `main_attila_map` (default camera, Apulum) and
`rom_third_age_map`; not against the game (captures on the Windows drive). Harness: `~/wce_re/scratch/campaign_pass/run/`
(settings copy, `camp*.txt`, `large.txt`, `far.txt`, `apulum.txt`, `tdd.txt`).

The campaign view (docs/plans/campaign_tilemap.md, docs/plans/campaign_environment.md) was built in November 2026 from partly named
Windows decompiles and the user's RenderDoc captures. The fully symbolized Ghidra database of Attila's Linux build
(`~/wce_re/ghidra`) and rpfm_lib's full material support (docs/plans/rpfm_materials.md) now allow a check of every part against the
engine's own code. This pass does that and fixes what was wrong.

## Decisions (user, 2026-12-10)

1. **The engine code wins**: where the Linux build's code disagrees with an earlier conclusion, captured or guessed, the code is
   followed. Pure backend differences (the Linux renderer against the Windows D3D one) don't count as disagreement.
2. **Everything drawn**: the scope of docs/plans/campaign_tilemap.md: the ground, cliffs, roads, farmland, the far ground, sea, lakes,
   rivers, forests, props, settlements, walls, borders, sky, fog, shroud, effects, lighting, shadows, armies and characters.
3. **Deviations go where possible**: a recorded DEVIATION or ASSUMPTION is replaced by the game's behaviour wherever the code allows;
   changes that cost much memory or time are asked first.
4. **Attila, TDD and Thrones**: engine findings apply to Thrones' paths too, unless a Thrones capture says otherwise.

## Steps

1. Audit by area (frame, lighting, sky, shadows; the ground; water and the overlay; forests, props, effects; settlements, walls,
   armies): the engine's functions against the editor's code.
2. Fix, area by area; docs/re updated with the engine's behaviour (names of functions, constants, rules).
3. Check each fix in a scripted run on Attila and TDD.

## Findings

Each: what the engine does (Linux build's names), the fix. `[x]` fixed, `[ ]` to do, `[-]` kept, with the reason. Scratch decompiles:
`~/wce_re/scratch/campaign_pass/<area>/`.

### Frame, lighting, sky, shadows

- [x] **Sun colour blended as stored** (`SCENE_ENVIRONMENT::accumulate`; gamma only after, `SCENE::set_shared_lighting`): the editor
  blended it linear. `campaign_lighting::blend_weighted`.
- [x] **Weather: the heaviest input** (strictly greater weight replaces, so the earlier wins a tie); Thrones keeps the fold its V2
  capture shows (`MapFacts::campaign_weather_fold`).
- [x] **Sun azimuth and wind direction summed** (no wrap); the custom ambient cube and DOF on when any input has them.
- [x] **Shadow splits refreshed only on a camera move** (`SHADOW_MAP_VIEW::update_shadow_near_far_distances`,
  `SHADOW_MAP_VIEW_CAMERA_TRACKER::update`: moved more than `shadow_split_campaign_min_distance_delta` 0.01 or turned past cos
  0.999998, or forced; static splits on a teleport): the editor refits every frame. Likely T1's cascade near (3.64 against 3.13).
- [x] **Shadow quality row and count** (`attila_cascades`, `shadow_bounds`: the medium halves, the FLT_MAX ends, the fade)
  (`SHADOW_MAP_VIEW::options_setup`: ultra 4 splits 2048, high 3 2048, medium 2 1024, low none):
  the editor indexes the rows by quality with four cascades always. Same at the default.
- [x] **Lens from `campaign_variables`** (read with the camera limits; the viewport's campaign lens takes them; Attila's equal the
  constants) (`CAMPAIGN_CAMERA`: `camera_fov`, `camera_near_z`, `camera_far_z`): constants now.
- [x] **Light grid row −1** (`SCENE::update_env`): Rome 2's path.
- [x] **Snow mask stages walk down** (`TERRAIN_SCENE_NODE::set_current_season_index`: `<s><n>`, `<s><n-1>` ... `<s>`).
- [-] Coupled tilt and distance (`CAMPAIGN_CAMERA::calculate_camera_position`): capture A's eye doesn't fit it; not switched.
- [-] `g_rain_*`: not in Attila's `weather_shared`; Thrones' blood materials only. Nothing to draw.
- [-] Skybox no-cast: revisit once the splits follow the engine.

### The ground

- [x] **`ps30_blend`'s `g_normal_scales`** (`WARSCAPE::setup_terrain_shader`: the tile database's normal_lf / tile / terrain scales,
  campaign 1.3 / 1.2 / 0.8, battle 1.0 / 2.0 / 0.5) and `g_far_tile_distance` (`terrain_far_shader_distance` 1500): the editor has
  (1, 1, 1) and 1e9. Battles too.
- [x] **The far bake** (`TERRAIN_SCENE_NODE::render_far_terrain_worker` / `_area`): cleared to 0 where no blend tile draws (the
  olive / pink far ground); tiles by `TRM_BLEND` (flags 0x200) and not sea, custom tiles too: a cliff's blend (kit tiles only: the
  packs ship none) colours the texels no other tile paints, its heights (0 over the LF) left alone.
- [-] Far bake 4096: the game's GL build bakes 4096 too (`create_terrain_view_textures`; D3D 8192). DEVIATION reworded.
- [x] **The tiles' blend square around the eye** (`begin_calculate_visible_tiles`: AABB against eye.xz ± `terrain_far_blend_end` 37):
  the editor's ring is round the target.
- [x] **Custom-tile textures** (`RIGID_TERRAIN_CUSTOM_TILE_MESH`): `<stem>_<climate>_diffuse.dds` if it exists, else
  `<stem>_diffuse.dds`; no climate: `<stem>default_diffuse.dds`. The editor's fallback is `_default_diffuse` (battles' cliffs).
- [x] **No `lf_normal.dds`: `terrain/textures/common/flat_normal.dds`** (`register_needed`); the editor makes height normals.
- [-] Edited LF normals from the heights: the shipped file is authored, no engine rule rebuilds it (Terry's live rule is 7x flatter).
- [-] Farmland, sprawl and land-slot turns: the new campaign's seed is the wall clock (`EMPIREUTILITY::random_seed`); not
  reproducible.

### Water and the overlay

- [x] **The campaign sea's own surfaces** (`register_needed`: `sea/campaign_sea` + `wind_level_4_swell`, any weather; `SEA_DISPLAY`
  not battle: `sea/campaign_water_detail_normal.dds`; `g_ps_sea_info.zw` the surfaces' extents): the editor takes the battle sea
  state's and `water_detail_normal`. Lakes the same.
- [x] **Border width at close zoom** (`BORDERS_RENDER_DATA::draw`: external chains × clamp((W − 22) / 22, 0.75, 1), W the ground's
  width across the screen at mid-height).
- [x] **Placed effects' rule** (xz distance and the flags; the shroud test only with the fog of war; the node cull still the point
  within 1.15 of the screen) (`CAMPAIGN_TERRAIN_VFX::update_visible_vfx`): seen by the shroud, xz distance < 80, snow zone the
  mask at exactly 0xC4 or 0xFF at the hex, destruction flags (not destroyed: outside). Explains Rauros' lake fog.
- [x] **Model water planes' normal** (`RIGID_WATER_MESH_V5`): the model's slot 1, else `battleterrain/river/river_normal.dds`.
- [x] **Sea and lake constants from the tile database** (`set_shader_constants`: campaign sea / lake transparency, sea uv scale, with
  the tweak overrides). Same values in Attila and TDD.
- [x] **River `g_vertical_offset` by material** (Attila's river blocks are type 90, `RS_RIVER_V2`: 0, as before; Rome 2's 48: 1)
  (`RS_RIVER` 1, `RS_RIVER_V2` 0).
- [x] Plan text: `mesh_heights` takes the highest triangle, not the lowest; the overlay's height 8 is the engine's.

### Settlements, walls, armies

- [x] **Walls ring every built secondary slot** (`setup_new_campaign`, `expand_into_active_secondary_slots`: one step per secondary
  slot with a building, in slot order, no stop at an empty one, capped by the infos): `cities.rs` `walled_steps` stops at the first
  empty slot.
- [x] **The wall is one outer contour trace** (`SETTLEMENT_EXPANSION_INFO::setup_wall`: the union of the active slots' SLOT_WALL hexes,
  start at the first hex of the greatest column, Moore trace from S with the start's outside 4; neighbour not wall: outside |= d, d
  clockwise; wall: next search after the back direction; only sprawl-map neighbours recorded; ends at d 4 on the start; last entry
  joined to the first; `set_wall_info` per entry, the last for a hex wins). `draw_walls`: one piece a hex; none on sea, level 0, no
  wall-edge neighbours, or all of them next to sea. The editor walks each slot's array and can put two pieces on a cell.
- [x] **Settlement colours (Attila)** (`CAMPAIGN_SETTLEMENT_DISPLAY`, `CAMPAIGN_BUILDING_RENDER_OBJECT::set_colour`): the owner's
  banner primary in every channel, sRGB, on every settlement model, not just flags. Thrones keeps P, S, T, black.
- [x] **Army banner at the `weapon_1` bone** (`bn_weapon_01`, Attila's land armies; navies and Rome 2's standards as before)
  (`CHARACTER_RENDER_DETAILS::render_character`: the posed skeleton's weapon node, on land
  only) + `ARMY_FLAG_Y_OFFSET` 0.2, scale 0.65; none in SETTLE stance. The editor: a fixed (-0.40, -0.11). Explains Thrones'.
- [x] **Building sets** (the creator read from `BUILDING_BASE`'s fifth field: not checked against startpos bytes)
  (`find_building_set`): one set (faction's if it has rows, else subculture's, culture's, default); a missing
  lookup falls back to the default set only; rows with a building level keyed by the level alone; a slot's set by the building's
  `faction_creator` (rebel or none: the owner). The editor cascades per piece and keys `sprawl_by_building`.
- [x] **Figure colours without both rows white** (`FACTION_COLOUR_GROUP_MANAGER`: uniform and banner rows both needed, else white);
  rebels take the rebel setup's shadowed faction. The editor falls back to `factions`.
- [x] **Walls' details** (towers' links, turns, `end_tower`, `_inverse`, + 0.01 on the ground; the variation stays the first:
  `m_variation_id` is a time-seeded draw) (`draw_walls`): towers on N, NE, SE connections only, at the two centres' midpoint, height
  their mean + 0.01,
  turn edge·60° (+π when the outside bit (idx+5)%6 is clear); `end_tower` where some, not all, connections lead next to sea; wall y
  elevation + 0.01; variation `m_variation_id % count`.
- [-] **Navy docks** (`set_contained_navy_display_hex`: the first sea hex of slot 1's footprint, fixed at a new campaign, no fleet):
  neither Attila's nor TDD's tables have a `sea_sprawl_navy_dock` row, so the game draws the ordinary sea piece there, as the editor
  does. Not modelled until a game has the rows.
- [x] **Abandoned settlements** (`REGION_BUILDING_MANAGER::m_is_abandoned`, `m_has_ever_changed_building`; `abandoned_state_changed`,
  `get_model`, `get_wall_model`, `get_tower_model`): their hexes `sprawl_abandoned_hex`, their slots `abandoned_slot`, walls and
  towers in the abandoned states, `abandoned_since_start` first (Attila's ruined regions: wilderness, ruined walls). The display
  rows' `state` now kept apart (normal, abandoned, since start): the editor took an id's first row of any state.
- [-] Land-slot turns, linking order, sprawl variations: time-seeded per new campaign (comment corrected; DEVIATION stays).
- [-] Settlement path cells (`create_valid_zoe`, `hexes_can_be_made_part_of_settlement`): not decoded (a 1229-line function).
- [x] Figures' colour permutation: already the engine's (variant mesh `mask0..3`). Open item closed.

### Forests, props, effects

- [x] **Tree LODs** (`RIGID_NODE_ENTRY_V2::adjust_for_quality`, RC_CAMPAIGN_TREE: `campaign_tree_lod0..3_distance` 30, 60, 90, 120
  × the trees quality (0.25 .. 1), the last LOD 10000 with `campaign_tree_always_draw_last_lod`; RC_CAMPAIGN_GRASS (path has
  "grass"): one LOD to 60). Distance: depth along the view, `max(0, dot(p − eye, dir))` × (1 − 1.35)·q·0.25 + 1.35 (1.0875 at
  ultra) (`RIGID_SCENE_NODE_V2::add_campaign_vegetation_instance`). The editor: the files' LODs over the item scale, Euclidean.
- [x] **The far cut: a plane 120 ahead** (`CAMPAIGN_DISPLAY_QUADTREE::update_cache`, `CAMPAIGN_VIEW::distance_clipping_plane`:
  quadtree nodes (depth 7) wholly behind eye + 120·dir dropped, plus the frustum) for trees, props, buildings and effects; the
  editor's `TREE_REACH` 240 round the target.
- [x] **Trees in deep snow take `_sn`** (`CAMPAIGN_TREE_DISPLAY::season_change`: snow mask at the display position 0xC4 or 0xFF;
  `RIGID_MESH_CAMPAIGN_VEGETATION_V5::set_instance_batch_changes`: SNOW texture, else the season's, else the base).
- [x] **Snow zone: 0xC4 or 0xFF exactly** (props, effects at the hex; trees at the display position), not ≥ 128.
- [x] **Placed effects** (`CAMPAIGN_TERRAIN_VFX::update_visible_vfx`): see Water. XZ distance, frustum, shroud seen; stopped only when
  the display cache rebuilds.
- [x] **Destruction flags**: shown outside a destruction zone only with `visible_outside_destruction_zone` (props and effects).
- [x] **Props' reach** (the props on `CAMPAIGN_PROP_LAYER`, culled by `CampaignTrees::prop_drawn`; gathered within 64 world units
  of the target, the large ones (their models' file bounds, read on a thread) within 240)
  (`CAMPAIGN_PROP_DISPLAY::update_props_from_list`): 3D distance to the eye ≤
  `campaign_props_max_distance` 60
  × building quality; large props (half-diagonal × scale > 1) always; shroud-seen unless a water plane. The editor: 96 cells round
  the target.
- [x] **Removable trees under farmland hidden** (with the start's farmland drawn: the removable trees on its cells) (the tree list's
  first byte `m_can_be_removed`;
  `CAMPAIGN_TREE_DISPLAY::update_all_trees_hidden_state`: on explored farmland cells). The second byte the rotation k·60° (V).
- [x] **VFX wind (2, 0, 0)** on the campaign (`VFX_SCENE_NODE::get_wind`: no weather node, 0.1 × `VFX_WIND_SCALE_FACTOR` 20), the
  variance's magnitude 2: the editor's variance keeps the weather's (`renderer/mod.rs` wind update before the override).
- [-] Started effects (only `library_parts_fire_1` on the campaign, its rigid still: nothing moves): action 1 tracks its rigid /
  particle (`SpawnTrackedVFX`); the editor fixes it in place. Removal when
  finished (V).
