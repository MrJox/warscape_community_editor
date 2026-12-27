# Units: skinning, meshes, shaders, animations and assembly (Attila, Rome 2; 2026-11-06 / 07)

What the game does to draw and animate a unit, from Attila's vanilla packs and the shaders' disassembly unless marked **ASSUMPTION**.
Formats already specified: `attila-toolkit/skills/attila-file-formats/references/{anim,bone_inv_trans_mats,rigid_model_v2}_spec.md`.
The editor's unit rendering: docs/plans/units.md; the Unit tool: docs/plans/unit_editor.md. Ships' sails, ropes and oars:
[cloth.md](cloth.md); slot names the engine looks up: [variant_mesh_slots.md](variant_mesh_slots.md). The scratch scripts and
disassembly are in `~/wce_re/scratch/units`, the screenshots in `~/wce_re/scratch/units/ref`.

## Skinning

`weightedcommon.hlsl` `vs30_main` (2 bones) and `vs30_main_4_bones`, read from the disassembly:

- Bone matrices are **not in a constant buffer**. They are in `t_animation_map` (t0, Texture2D of floats), read with `ld`. A bone takes 3
  consecutive texels, the rows of its 3x4 matrix: `texel = instance offset + 3 * bone`, wrapped at `g_animation_texture_width`
  (`variant_animation_size`, cb2), so `x = texel % width`, `y = texel / width`.
- The instance's offset is the first `TEXCOORD` after its world rows: `v9.x` in the 2-bone shader, `v10.x` in the 4-bone one, because the
  4-bone vertex has one input more (POSITION0..6 against POSITION0..5). The world matrix is the three instance rows before it.
- 2-bone vertex: bone indices in bytes 0 and 1, the first bone's weight in byte 2, the second bone's `1 - w`. rpfm_lib's second weight is
  byte 3, 0 in the games' own files (Attila's mod packs: 1.46 million vertices 255 - byte 2, 38,140 other values; 2026-12-04), which the
  shader never reads: rpfm_lib's `Vertex::skinning_weights` (since its commit 14338d24d) is the rule, and the raw bytes go to the GPU as stored. A 4-bone vertex
  has four indices and three weights in the shader, the last `1 - sum`; as stored, the four add up to 1.
  Position, normal and both tangent vectors are all skinned with the same blend.
- The palette holds skin matrices (`pose * inverse bind`). The engine's `WEIGHTED_MESH_ANIMATION_TEXTURE_CACHE` confirms it: each
  `TEXTURE_LINE_STACK` pairs a texture line and offset with a `matrix_stack` and an `inv_t_pose`, filled in parallel into a ring of
  textures, with a `dirty` flag.

So thousands of soldiers are one instanced draw per mesh, each with an offset into one texture.

## Meshes

All 3,210 models under `variantmeshes/_variantmodels` decode with rpfm_lib, and so do the mods' (TDD): rpfm_lib reads every material
type Attila's engine loads, 80 (`WeightedSkinDecal`) and 81 (`WeightedSkinDecalDirtmap`) with the default layout (`MESH_HEADER_V5`, as
77 / 78), 26 (`NonRenderable`) as a name and a matrix with indices but no vertices, which draws nothing and which geometry readers skip.
Every editor reads models through `wce_formats::rigid_model::decode` (rpfm_lib's read).

NonRenderable blocks are named locators: the engine makes a `RIGID_NO_RENDER_MESH` (`renderable` false, `add_instance` empty) that keeps
the block's name and 3x4 matrix, so code can ask the model for a piece's matrix by name (`get_piece_matrix`). Ships use them: a ship's
`ships/<models_naval key>/flags.rigid_model_v2` (`SHIP_ENTITY_DISPLAY::MANAGER::register_ship`) holds blocks such as `naval_faction_flag_01_lod1`
and `naval_group_flag_01_lod1`; for each of its four flag names the game takes that piece's matrix and, when it is not the identity,
hangs a cloth flag (`CLOTH_FLAG`, the faction's or the unit's) there (docs/re/cloth.md, "Cloth flags").

Tally of LOD 0 blocks in the unit folders:

| Material | Vertex format | Where | Needed |
|---|---|---|---|
| Weighted, WeightedDirtmap | Weighted (2 bones) | most clothing, armour, helmets, hair, mounts | first |
| WeightedSkin, WeightedSkinDirtmap | Weighted, Cinematic | skin | first |
| Weighted*, WeightedSkin | Cinematic (4 bones) | `man/skin` cinematic heads, cloaks | first: the shader only differs by inputs |
| WeightedDecal, WeightedDecalDirtmap | Weighted | a few trousers, greaves, elephants | second |
| DefaultMaterial, Dirtmap, DecalDirtmap | Static | weapons, crests, bosses, shields | attached rigid parts |
| Cloth, CollisionShape | Static, Collision | 4 + 8 cloak blocks; the rest are ship sails | not for units at first |

Most models have 4 or 5 LODs, with distances in the file (100 / 200 / 400 / 500 on a sample).

## Pixel shaders

`weighted.hlsl` has `ps30_gbuffer`, `_noclip`, `_no_faction_colour`, `_skin` (plus `_noclip`, `_no_faction_colour`, `_slm`), `_unlit`,
`_imposter*`, `_alpha_blend`, `_alpha_overlay*`, the forward variants, and `weightedwithdirt`, `withdecal`, `withdecaldirt`, `withburn`,
`withblood` families. They write the same five targets as the rigid shaders. Skin reads `s_skin_mask_map`, and the directional and point
lights have `ps30_skinlm_*` entries next to the `slm` one the renderer uses (`DIR_LIGHT_PS`). Faction colours are `rigid_faction_colours`
(three in `faction_colours`) against `s_colour_mask_map`.

Instance inputs, from `ps30_gbuffer` and `ps30_gbuffer_skin` (2-bone numbering): `v12` is the tint, rgb with `.w` 1, 2 or 3 picking the
colour mask channel it applies to (VMD `TINT`, `mask0..2`), read by the non-skin entries only: `.w` 0 leaves the mask to the faction colours,
any other value sets the other channels white; `v9.y` is the blood amount (the blood entries only); `v9.zw` offset the dirt map's uv (below);
`v10.zw` blend the colour and gloss towards something (0 leaves them alone); `v11.y` reaches the pixel shader unused here; the pixel
selection id is `t1` at `instance id + cb1[4].w`, as the rigid shaders. Skin puts its mask in the third target, which is how the light
pass can tell it.

What the engine writes there (Linux build: `WEIGHTED_INSTANCE_DATA_VERTEX`, its `create_input_layout_desc` (TEXCOORD3..7 in field
order) and `WEIGHTED_MESH_V5::add_matrix_instance`): TEXCOORD3 (`v9`) = animation texture line, `blood_amount` (`RIGID_PARAMS`,
clamped 0..1), `uv_offset` (the part's `DECAL_DIRT_PARAMS::m_offset_uv`, each axis only when the material's `random_tile_u` /
`random_tile_v` is set, its ints 1 and 2, else 0); TEXCOORD4 (`v10`) = decal texture index, alpha, `selection_effect_amount`,
`hidden_effect_amount` (so `v10.zw` is the selection and hidden highlight, not dirt and blood); TEXCOORD5 (`v11`) = blood weight count,
`dismember_clip_threshold`, `damage_amount`, `burn_amount`; TEXCOORD6 = the tint; TEXCOORD7.xy = burn amount and burn glow.

A static part (a shield, a helmet: `RigidStandard` instances, `STANDARD_RIGID_INSTANCE_DATA_VERTEX`) takes the same two: the tint in
POSITION7 (`m_tint`, same `.w`), the dirt map's offset in POSITION5.yz.

The dirt offset is rolled per part of each soldier (`VARIANT_MESH_INSTANCE::INSTANCE_VARIATION_ENTRY::m_uv_offset`, from
`m_instance_rand`), so men with the same shield are dirty in different places. **ASSUMPTION**: uniform over one repeat of the map (the
draw isn't traced). In vanilla about 1,254 of 1,418 dirt meshes ask for it, 164 on neither axis. A decal without a normal map (36 of
vanilla's definitions) lies flat (**ASSUMPTION**). Blood, burns and
cut limbs: the section below.

Skin lighting (2026-11-07). The engine registers a lighting pass per model with a number: default 0, `slm` 1, `ulm` 2, `skinlm` 3
(fn 0x116e4b60, and 0x116d4720 the same for the sun) and its lights compare the stencil with mask 3 (capture), so skin pixels are stencil 3:
the `_skin` G-buffer techniques write stencil ref 3, `_skin_slm` ref 1 (Linux `WEIGHTED_SKIN_BASE_SHADER` constructor).
`ps30_gbuffer_skin` writes the colour unsquared and the skin mask in channel 3, for `skinlm`; `ps30_gbuffer_skin_slm` writes what `slm`
reads, and the engine takes it only when the device database turns stencil writes off (`ENABLE_STENCIL_WRITE`,
`WS_ENGINE_IMP::get_stencil_write`): normally `_skin`.

The engine's choice of entry (Linux `WEIGHTED_MESH_V5::technique_type`): material to family by mesh class (`WEIGHTED_MESH_V5`,
`WEIGHTED_MESH_WITH_DIRTMAP_V5`, `_WITH_DECAL_V5`, `_WITH_DECAL_DIRTMAP_V5`, the `WEIGHTED_SKIN_MESH*` ones for skin); `_noclip` when
the alpha mode isn't `IP_ALPHA_MODE_TEST` (only 1 is alpha-tested); `_no_faction_colour` when the mesh has no colour mask (texture
slot 3, which `set_fx_mesh_parameters` binds as `m_colour_mask_map_texture`) or only the default one; blood and fire variations switch
to the `withblood` / `withburn` shaders (`get_technique_pass`). The editor follows it, taking a mask that
doesn't load or is the engine's stand-in (`commontextures/default_*`) as the default one. Screenshots haven't checked it yet.

## Blood, burns and cut limbs

Movies only (`wce_render::unit_gore`, `Harm`; the Cinematic tool's Blood & gore and Burning): an exported battle has the game's own.
The Unit and Tile tools show none, nor the stumps a clip carries. Read from the shaders and empire.retail.dll (2026-12-25); not
compared with the game yet.

**Shaders** (`renderer/skinned.rs`, `Look`). An instance takes one variation, burning before blood as in the engine:
- Blood: `weightedwith[decal][dirt]blood` with the `vs30_main[_4_bones]_dismember` vertex shaders; `s_decal_blood_map` is
  `commontextures/bloodmap.dds` (linear), sampled at 0.75 of the uv plus the part's dirt offset. TEXCOORD3.y is the amount, a threshold
  on its alpha: 0 draws none, 1 covers nearly all. Static parts: `rigidwith[decal][dirt]bloodmesh`, POSITION6.w; a material with neither
  has no blood shader and stays clean.
- Burning: `weightedwith[decal][dirt]burn`, TEXCOORD7.x the amount and .y the glow (0.5), `s_fire_map` =
  `commontextures/vfx_fire_diffuse.dds` (linear), as the buildings' (docs/re/buildings.md). Static parts: `rigidstandardfire` and the
  `burnmesh` ones, POSITION6.x. The families with a decal have no skin entry: burning skin goes without its decal (**ASSUMPTION**).
- Damage: `damage_amount` (TEXCOORD5.z) is read by `weightedcloth` only (`s_diffuse_damage_map`: holes in sails and cloth). Soldiers have
  no damaged look, so the editor has none.

**How bloody**: each hit adds 0.25, coming out over 1.5 s, at most 0.8 in all for a man (`BLOOD_INTENSITY_INCREMENT`,
`BLOOD_INTENSITY_RAMP_IN_TIME`, `ENTITY_TRACKER_BLOOD_INTENSITY_CLAMP_MAN`). **ASSUMPTION**: a clip's `BLOOD` entries are its hits. A
keyed amount is the least he has, up to 1. The sprays are the `BLOOD` entries' effects on their bones, started ones (their emitters end).

**The cut** (`DISMEMBER`, 18 vanilla clips: bone, threshold, direction x y z, rotation x y z). A weight per bone follows the palette in the
animation texture, four a texel from texel `3 * bones`, each texel wrapped at the texture's width; TEXCOORD5.x is the bone count (0: whole)
and .y the threshold. The body has 100 on every bone but 0 on the cut one and those below it; the limb, drawn a second time in the pose of
the cut with blood 1, the opposite. The vertex shader blends them by skin weight, saturates them, and the pixel shader drops what is under
the threshold. A static part goes with its bone (a helmet with the head). The burn shaders don't cut: a burning man stays whole. The
stumps are the clips' `PROP`s (`man/bloodpack/*_stump_*`), skinned to the man's own skeleton: they take his pose, whatever bone the entry
names. The game's `_dismember` shadow shaders don't cut either, so the body's shadow is whole and the limb casts none.

**The limb's flight** (fn 0x10467620): it turns about the cut bone; velocity = direction * 2 * (1 to 1.1), gravity 9.8, steps of 10 ms.
With the bone under the ground and falling: at more than 0.25 m/s, and for at most 4 bounces, the vertical speed turns to -0.3 of itself;
else it lies. Spin: from the launch direction back to upright, then to the entry's rotation (zero in every vanilla clip), * 2 * (1 to 1.1)
a second; its sense is an **ASSUMPTION**. The engine's ground is the terrain's under the limb, the editor's the man's own height. The
engine can also give a limb a blood trail (behind a tweak); not drawn.

**Fire**: the burning clips' `EFFECT` entries (`action_vfx_fire_man_loop` on `bn_spine1` in 32 of them, `action_vfx_fire_entity_loop` on the
limbs); a man burning by key has the former, placed as those clips place it.

## Animations

- 6,225 `.anim` (226 MB): 6,194 version 5, all of which match the layout to the byte. 3,880 use `rome_man_game`.
- 31 are version 4 (siege towers, archers firing from walls): UTF-16 strings and no track tables. After the bones, two bit sets of the
  moving bones, the frame count, then per frame every bone's translation and rotation in f32, so they need no skeleton.
- **Bones without a track keep the skeleton's pose**, not the identity the format spec says. A normal clip has 6 translation tracks
  (`bn_hips`, `bn_weapon_01..05`) and 32 rotation tracks of 50 bones. The other translations, and the fingers, eyelids, eyes and jaw, come
  from the skeleton (`animations/skeletons/<name>.anim`, frame 0): `Animation::on_skeleton`. Checked by `unit_pose_check`: bone lengths stay
  exact with it and change by 0.44 without it.
- Convention checked: `world = parent world * local` over frame 0 of `rome_man_game.anim`, times its `.bone_inv_trans_mats`, gives the
  identity for all 50 bones within 1.4e-4. So `anim_pose::inverse_binds` and the bind pose are right.
- `rome_man` (105 bones, with the face) shares its first 50 bones and their order with `rome_man_game`, so a battle clip drives a cinematic
  head; `animations_cinematic/.../faces` adds the facial clips.
- Clips run at 10, 15 or 20 fps; `end = (frames - 1) / fps`.
- Fragments (`animations/animation_fragments/*.txt`, plain text, 126) map 71 slots (`STAND`, `WALK_1`, `FIRE`...) to clips, with several
  clips per slot, `.meta` and `.snd.meta` paths and flags (`blend_in_time`, `weapon_bone_N = on`).
  `animations/animation_tables/animation_tables.txt` groups fragments by name with their `skeleton_type`.
- Clip `.meta` entries (27 kinds, `anim_meta::Meta`), by count: sounds, `RHAND_POSE` / `LHAND_POSE`, `WEAPON_RHAND` / `LHAND` / `HIP` /
  `ON`, `SPLICE` (another clip over part of this one), `BLOOD`, `PROP`, `ANIMATED_PROP`. Bows are `ANIMATED_PROP`s: the bow's model
  with its own clip, on a bone. Where one stands (every entry of Attila's and TDD's compared with its clips, 2026-12-27; the engine's
  code not read): the clip of a bow, crossbow or sling has the weapon in the figure's space, on the figure's bone 4; a flag's, a
  wheel's and that of the men on a Mûmakil (bone 12, `howdah_0`; the only ones with 1 in the field after the bone) start at their own
  origin, and the entry's offset and turn are from the bone. An end after the start is when it goes: the crew of one clip are several
  entries in turn. Finger poses come from the hand entries, which is why clips have no finger tracks. A pose number N is the fragment's
  `HAND_POSE_*` slot N (0 `RELAX`, 1 `FLAX`, 2 `FLAT`, 3 `SHIELD`, 4 `SPEAR_CLENCH`, 5 `SWORD_ANGLED`, 6 `SWORD_STAND`, 7
  `SWORD_STRAIGHT`, 8 `POINT`; Linux `EMPIREUTILITY::s_hand_pose_mapping`, `battle_entity_hand_pose`); a clip with no entry for a hand
  takes `HAND_POSE_RELAX` (`ENTITY_MAN_TRACKER::mp_apply_face_hand_poses_metadata_impl`). The editor does so too, also over the finger
  tracks some clips have of their own (251 of the clips vanilla units use). The campaign's `hand_poses` folders hold its own.
- Some `.meta` paths start with a slash (`/animations/rome2/human/battle/...`: the splices of the raised shield, the crouch and the hit
  reactions): the file is the one without it (`unit_animation::file_path`).
- How a soldier's weapon slots show (Linux `ENTITY_MAN_TRACKER::display_weapon_bone`, per frame): a clip with a `WEAPON_ON` entry for
  the bone shows it only between the entry's start and end (both 0: always); otherwise a `PROP` / `ANIMATED_PROP` entry active on that
  bone hides it (the prop takes its place); otherwise the fragment's `weapon_bone_N` flags decide. Torch bearers hide bones 1 and 2,
  standard bearers always show bone 1. The slots it switches are named, not attached: [variant_mesh_slots.md](variant_mesh_slots.md).
- How a weapon stays in the hand (`WEAPON_RHAND`, `WEAPON_LHAND`, `WEAPON_HIP`: a weapon bone 1 to 5; Windows `empire.retail.dll`
  `4d1140`, `4ccd20`): the bone is put where it is, relative to that hand (or the hips), in a **source pose**, on the final pose's hand,
  blended by the entry's weight. The source pose is the clip's own at that time; when a `SPLICE` of the clip is marked as its weapon
  pose (`is_weapon_pose`), the first such splice's clip at time 0. It runs after the layers and splices, the right hand first, then the
  left, then the hip. Many clips need it: the bows' and crossbows' `SHOOT_STAND`, `SHOOT_WALK` and `SHOOT_RUN` are unarmed clips with
  the bow on the back, a splice of `arc_ready.anim` and `WEAPON_LHAND` 4; slings, javelins on the march and swords have the same. The
  same pass with the `STAND` and torch clips' entries, and the docking slots (`DOCK_EQPT_*`), aren't done here.
- An entry's weight (`168f000`): start and end both 0, always 1; else 1 from start to end, rising over `blend_in` before the start and
  falling over `blend_out` after the end.
- `SPLICE` (`4a0ca0`, read by `16a92a0`): clip, reference (version 3 on), the weights of the torso, left arm, right arm and legs, blend in
  and out, `additive` and `is_weapon_pose` (up to version 2 the last field is `is_weapon_pose`), `stretch` (version 4 on). The clip plays at
  the same part of its length as the clip it is over; with `stretch`, over the entry's window. An additive one without a reference
  takes its own first frame. The regions go by depth in the skeleton, applied in this order, a later one winning: the **torso** the bones
  from `bn_spine`'s depth to above `bn_head`'s (the shoulders too); an **arm** from the shoulder to the hand, without the fingers; the
  **legs** the hips alone, the five weapon bones and everything under the upper legs.
- The weapon a unit holds unless told (**ASSUMPTION**: the engine's choice isn't traced): `AnimationSet::default_weapon`. A fragment
  with `RIDER_` slots and no `STAND` is a rider's, one with `FIRE` or `RIDER_FIRE_*` shoots. A unit without a projectile doesn't
  start with one that shoots (melee units share tables with javelins), nor does its command group, whose tables often list javelins.

## Assembly

- `variantmeshdefinition` is XML: `VARIANT_MESH` (`model`, `decal_diffuse`, `decal_normal`, `imposter_model`, `mask0..3`),
  `VARIANT_MESH_REFERENCE` (`definition`), `SLOT` (`name`, `attach_point`, `probability`: 0 to 1, how often it is filled; absent 1,
  unparsable 0), `TINT` (`red`, `green`, `blue`, `random_range`; each absent 1.0, unparsable 0), `META_DATA` (text: `female`). TDD
  ships 11 definitions that aren't well-formed XML (doubled quotes, stray end tags): the loader skips them with a warning. The engine
  reads `mask0..3` (values 0 to 3; others ignored, the channel keeps its own colour), as the editor does; one file has a `mask3`. A slot's children are its `VARIANT_MESH`es, then its
  `VARIANT_MESH_REFERENCE`s; a variant nests its own slots. (Linux `VARIANT_MESH_PART_SLOT::load_from_definition`,
  `VARIANT_MESH_PART::load_from_definition`.)
- The roll (Linux `VARIANT_MESH_PART_SLOT::generate_variation`, the game's `CA::Rand`, an LCG): a slot is empty when `probability` < 1
  and a draw in 0..1 exceeds it; then one child, uniform over the **first** min(children, cap) of them, the cap by the unit quality
  setting: 1 on low, 4 on medium and high, `variant_max_variations` (5) on ultra. Then a `TINT` of the mesh, uniform (unless forced),
  its rgb times `1 + random_range / 100 * (2u - 1)`, u uniform in 0..1: `random_range` is a percentage of brightness, no hue change. A
  decal is picked uniformly from the mesh's decal array.
- `attach_point`: `weapon_01..05` (the root bones `bn_weapon_NN`, which clips animate) and `crest_centre`: a comma-separated list of
  attachment points of the nearest enclosing `VARIANT_MESH` with a model (its RMV2's LOD 0 `attachment_points`, names compared exactly;
  Linux `VARIANT_MESH_PART_SLOT::parse_attach_points`, `RIGID_SCENE_NODE_V2::get_attach_point`). With several points and
  `use_different_attach_point_parts`, at the high variation quality each point gets its own random child; otherwise one pick
  serves them all. Static weapons and shields follow the bone's world matrix: checked, shield on
  the forearm and sword in the hand in the stand and walk clips.
- Mounts: a rider's table names its mount's (`mount_table rome_mount_horse_sword_shield`), as it names `skeleton_type_cinematic rome_man`.
  Rider and horse clips (`RIDER_STAND` with the horse's `STAND`) are in one frame with one origin and the same length: both figures at the same
  world matrix fit, feet by the flanks, hands at the neck, no offset. Checked with `horse_rider_stand` and `horse_stand`.
- DB: `land_units` (`man_animation`, `man_entity`...) -> `battle_animations_table` -> animation table; `unit_variants` (`unit`,
  `faction`, `variant`, `height_scale`, `height_variation`) -> `variants` -> VMD file; `mounts` (`animation`, `entity`, `variant`).
- Definitions: 8,507 files under `variantmeshes/` (slot names: [variant_mesh_slots.md](variant_mesh_slots.md)), only 4,894 of them under
  `variantmeshdefinitions/`; most are a part's file (a helmet's, a shield's), where references point.
- `.texture_array` is a text list of texture paths (decals).

## The looks tables (DB, 2026-11-14, Attila)

Checked with the `wce_render` example `unit_tables_check`, vanilla and with TDD:

- `variants` has only `variant_name` (the schema's `variant_filename`, `scale`, `mount_scale` columns are other games' versions), so a
  unit's `variant` is its VMD's file name: 1440 of 1445 vanilla rows find their file (the 5 others are transport crews with none), 2087
  of 2112 with TDD (25 of TDD's Arnor and Gondor units name files it doesn't ship).
- `unit_variants_colours`: a unit's own colours by faction and soldier type (soldier, officer, standard bearer, musician), 2 rows in
  vanilla, 57 (28 units) in TDD.
- A battle's men take their colours in this order (`empire.retail.dll` fn 0x10422cb0, by unit name, faction and soldier type): the
  unit's `unit_variants_colours` row for the faction, its row with no faction, the faction's `faction_uniform_colours` row, else
  magenta (1, 0, 1). The group has four colours: primary, secondary, tertiary and the primary again. `factions`' own colours aren't
  used (black secondary in 236 of vanilla's 251, black uniform in 250). A faction without a uniform row, in vanilla and TDD alike:
  `att_fact_rebel_slavs`, `att_fact_rebel_white_huns`, `att_fact_separatist_suebi`. The function's kind 5 skips the unit's rows
  and loads one definition of its own: read as the mount (**ASSUMPTION**), so a mount takes the faction's colours, not the unit's own.
  A battle's setup can replace them all with its own (a flag at the faction's setup + 0x10; which battles set it isn't traced, and the
  editor doesn't).
- A `unit_variants` row is told apart by its unit and faction (the schema's key columns), not its `name`, which repeats per faction.

## Other games

Rome 2 has the same picture: 5,925 anims (5,894 v5, 31 v4), `weightedcommon` with the same entries, 145 skeleton files, fragments as text.
Later games differ (`.anim` v6+, binary fragments, `wsmodel`): the seams go behind the game profile, nothing more for now.

## Comparison with the game (2026-11-07)

The user's screenshots (`~/wce_re/scratch/units/ref`): vanilla, spring, day, dry, Terra Incognita land map, north-west of Scotland. The database
gives 7 files for that (`default_map`, Atlantic or Continental): `day_north_1`, `morn_north_1`, `morn_north_2`, `evening_north_1..3`, `morn_6`, and
each battle picks one at random. By their skies (by eye, not from the game) shots 1 to 5 are `morn_north_2`, shots 6 to 13 `morn_north_1`.

`unit_render_check` in `morn_north_1`, 48 soldiers, the sun behind them (`WCE_UNIT_COUNT`, `WCE_UNIT_CAM`), against shot 11: shields, mail, tunics and
faces agree by eye. Nothing was tuned for it. Sampled, editor against game (regions picked by hand, different soldiers): white shield (109, 118, 130) /
(108, 120, 134), blue (26, 43, 61) / (25, 42, 62), mail (23, 25, 29) / (25, 26, 28); wine (42, 28, 29) / (33, 22, 21) and a face (71, 62, 69) / (76, 63, 57)
are further off, and the face's blue is the one to watch.
- The tone mapper's black point adapts from the frame's darkest luma, by the time between frames, and the first frame snaps to it. A check that
  renders at one `time_s` has dt 0: the point stays as the first frame left it, with nothing loaded yet (0.58 here, 0.004 with the clock running),
  and every dark colour sits on the floor. `frames_running` is for pictures; this cost a long detour through materials and lighting.
- Decal diffuse is sRGB: the game's sampler table says so, and linear overshoots ((48, 63, 77) against the game's (25, 42, 62)). Faction colours
  aren't what makes the wine shields wine: it is their decal.
- With a bright flat test ground the reflections warm a white shield (138, 109, 87); the game's dark grass doesn't. Not a bug of the units.
- Shots 14 to 17 (2026-11-07, Rome medium settlement, the Sagittarii and comitatenses up close, graphics maxed) are Mediterranean: `weather/rome_med`, nine files,
  not the seven above. `evening_med_2` fits: pink horizon, violet sky. There, soldiers facing the sun (`WCE_UNIT_TURN`), the tunics' yellow, green and red, the shading
  and the skin agree by eye and the face's blue cast is gone: olive cloth reads yellow in sun and green in shade, so the tint and mask assumptions hold. The game
  looks brighter and more saturated, by a factor not measured: the regions sampled were different soldiers, and a stone city and a flat field meter differently.
  The small black mark on the game's tunics, from their dirt map, hasn't been seen in the editor.
- With TDD enabled every one of these weathers is one file: `tdd_pack1` overrides them all with the same blue sky (sun at 24 degrees). Compare with
  the mods off.
