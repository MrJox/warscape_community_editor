# Ship cloth flags

The ships whose `models_naval` folder has a `flags.rigid_model_v2` fly cloth flags in battle: in TDD the Gondor eights (`gondor_eight`,
`gondor_eight_flagship`, on the `egyptian_eight` hull); TDD's `gondor_one_halfer` and `umbar_one_halfer` folders have one too, but no naval
unit uses those hulls; no vanilla ship. The editor draws them as the game does: the flag models, their textures composed and replaced as the game's,
the faction's and the unit's colours, the cloth simulated by the sails' solver with the naval flags' own wind.

**Status** (2026-12-10, branch `rpfm-materials`, a follow-up of rpfm_lib reading NonRenderable blocks): steps 1 to 6 done. Checked in
the unit tool on `gondor_eight.variantmeshdefinition` (scripted shots: three faction flags and the unit flag, waving). Not looked at yet:
a Gondor eight as a tile tool reference ship (the same code path, `ref_units.rs`). Open, for the game: whether the emblem's red and blue
are swapped and the flags keep their world orientation as the code reads; the masthead flags hang 1 to 2 m above the Gondor eight's
masts (the `egyptian_eight` markers, made for that hull's masts).

Decisions (user, 2026-12-10): simulated now, not at rest first; the unit flag's alliance colour is the player's gold (the editor has no
player); flags keep the marker's rotation, not the ship's heading, as the decompiled code reads (not confirmed in game).

## The engine (Linux build)

- `SHIP_ENTITY_DISPLAY::MANAGER::register_ship` (0x00d75430) registers `VariantMeshes/_VariantModels/ships/<models_naval key>/
  flags.rigid_model_v2`, whose blocks are NonRenderable markers (name + 3x4 matrix). Unit flags first: for `naval_group_flag_01..04_lod1`,
  then faction flags for `naval_faction_flag_01..04_lod1`, the piece's matrix (`get_piece_matrix`; the name + `lod[0]` when the first is the
  identity); a slot whose matrix stays the identity has no flag. Each flag is its own `CLOTH_FLAG` (its own simulation instance).
- Faction flag (`create_cloth_flag_for_faction` 0x00d74760, cached per faction): model `UI/3DUI/models/default/naval_faction_flag.
  rigid_model_v2`; its diffuse replaced by `UI/3DUI/textures/default/naval_flag_diffuse.png` (512 x 512) with `<factions.flags_path>/
  mon_256.png` over it at (230, 15) (`CLOTH_FLAG::create_composite_texture` 0x00bff720: straight alpha over per channel, integer / 255,
  only where the overlay's alpha is not 0, the base's alpha kept; skipped unless it fits strictly inside); colours the faction's
  `faction_uniform_colours` primary, secondary, tertiary, primary.
- Unit flag (`create_cloth_flag_for_unit` 0x00d74d60): by `naval_units.class` and `.category` a (digit, letter) pair: melee heavy 2d,
  medium 4d, light 5d; missile medium 4b, light 5b; artillery heavy 2c, medium 4c, light 5c; anything else (heavy missile, transports,
  strike and fire ships) 2b. Model `UI/3DUI/models/default/naval_flag_group_<letter>.rigid_model_v2`, its mask replaced by
  `UI/3DUI/textures/default/naval_flag_group_<letter>_0<digit>_mask.dds`; colours (alliance colour, white, white, white): player
  (1.0, 0.7255, 0), ally (0.3333, 0.6863, 0.902), enemy (0.7686, 0.0784, 0).
- The cloth: the model's one `Cloth` (60, `RS_VERTEX_CLOTH_V5`) block, particles = its first n vertices (pinned where the colour alpha is
  0), the same `CLOTH_SIMULATION` as the sails' sim meshes, no colliders or ropes. `CLOTH_FLAG::update_simulation` (0x00bff560): linear
  force (wind.x, wind.y − 9.8, wind.z), then the sails' forces (× force scale, perturbation, normal pressure) and fixed 0.05 s steps.
- The wind (docs/re/cloth.md, "Pennants"): per ship a random walk of strength and angle, wind = 10·s·(sin a, 0, cos a), stepped with a
  fixed dt of 0.01 per drawn frame (`NAVAL_FLAG_INSTANCE::draw`).
- Drawing (`NAVAL_FLAG_INSTANCE::draw` 0x00d70380, `RIGID_VERTEX_CLOTH_MESH`): translation = the ship's world × the marker's, rotation the
  marker's (the ship's heading not applied); the particles written into the vertex buffer each batch (front and back copies, w 0), normals
  and tangents at rest; `rigidstandard` (rigidcommon vs30_main), opaque, the 4-colour group on the mask.
- Shown only within `naval_flag_wind_clip_distance` (200 m) of the camera, while the ship isn't critically damaged.

## Steps

1. `cloth_sim`: a vertex cloth (`VertexClothSim`) from a model's `Cloth` block, stepped with a given wind; the naval flag wind walk.
2. `ship_flags` (wce_render): a ship's flags from its `flags.rigid_model_v2` and the catalog (`naval_units.class`), the faction flag's
   composed diffuse (PNG decoding: the `image` crate, already in the workspace).
3. `wce_scene::MeshInstance::cloth`: a vertex cloth's particle positions and its replaced textures; the scene's quiet per-frame update.
4. Renderer: per entity a copy of the flag model with a dynamic vertex buffer and its own textures, drawn through the rigid draw list.
5. The tile tool's reference ships and the unit tool's ship view place and step them.
6. Check on the three TDD ships (shots), docs (`docs/re/cloth.md`, `docs/re/units.md`).
