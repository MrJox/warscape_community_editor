# Ship sails and ropes: cloth and rope simulation (spike, 2026-11-11)

The editor's port: `wce_render`'s `cloth_sim.rs` (the solver, the wind, the bone palette), `renderer/ropes.rs` (the ropes) and
`ship_model.rs` (the oars).

Attila's sails are a verlet particle cloth (a `Cloth` sim mesh) that skins a `WeightedCloth` display mesh, with verlet `Rope`s hanging from
the cloth or from the model and `CollisionShape` spheres keeping the cloth off the masts. Method: the sail models' numbers first
(`rmv2_mats` and a scratch v6 dump of one sail model per ship class, 11 models, 2026-11-11), then Attila's `empire.retail.dll` in Ghidra
(project `attila`). Addresses are RVAs (image base 0x10000000; `FUN_1xxxxxxx` = RVA `0xxxxxxx`). Everything here was read in the decompiled
code or checked on the data unless marked **ASSUMPTION**. Source files named by the strings: `Warscape\Source\systems\rigid\RigidMesh_v2.cpp`
(the tweakers), `EmpireBattle\Source\view\Naval\Rigging\*.cpp`. C++ names (`WARSCAPE::...`, `EMPIREBATTLE::...`)
are the Linux x64 build's symbols (2026-12-08).

Units: model units are metres, time in seconds. All the simulation runs in the **sail model's own space** (the ship's model space): pinned
particles stay where the file puts them and the ship's motion reaches the cloth only through the wind vector, which is given in model space.

## The data

### A sail model's blocks (LOD 0)
- `sim_<x>_LOD1`: `Cloth` (material 60), `Static` vertices, grey test textures, never drawn. The simulation mesh.
- `display_<x>`: `WeightedCloth` (58), `Cinematic` vertices (4 bone indices and weights). The drawn mesh; the factory (`FUN_1185b0c0`, case 0x3a)
  pairs it with the `Cloth` block named `sim_` + the display name without `display_` + `_LOD1`.
- `rope_mesh_NN_LOD1`: `Rope` (93), no vertices.
- `sphere_collider_NN_LOD1`: `CollisionShape` (62).
- Two kinds of cloth: sails (`sim_dm1_misc_*`, tens to 170 particles) and **rigid blocks** (`sim_dm1_rigid_*`, one triangle, 3 particles, one
  of them pinned: pulley blocks and the like hanging on ropes).

### Cloth material (rpfm `cloth_links`, `cloth_triangle_counts`, `cloth_triangles`; called `uk_7`, `uk_8`, `uk_9` below)
The sim mesh is two-sided: vertices `0..n-1` are the particles, `n..2n-1` repeat them for the back faces (checked: identical positions in every
model). `n` = the length of `uk_8`. The index buffer's first half uses only the particles.
- **Particle state** comes from the vertex: position = the `Static` position's xyz (w is 1.0 in every sim vertex), weight `w` = colour alpha / 255;
  **pinned when `w < 0.5`** (`FUN_1184df00`). Data: alpha is 0 (pinned, the yard and mast corners) or 255.
- `uk_7` = **distance constraints** `(a, b, rest length)` over particle indices. Rest length = |p_a − p_b| at rest (max error 0.016 over all
  models). They are every triangle edge plus one **bend link** per pair of adjacent triangles, between the two opposite vertices (checked: all of
  them, exactly; e.g. 170 particles, 288 triangles: 457 edges + 407 bend links = 864). Solved in file order.
- `uk_8` = per particle, the **number of triangles touching it**; `uk_9` = those triangles `(i0, i1, i2)`, listed particle after particle
  (`uk_9[start_k .. start_k + uk_8[k]]`, `start` = prefix sum; each triangle appears three times, once per corner; the set equals the index
  buffer's front triangles). Used for the particle normals and frames (below), not for the dynamics.
- Material params: f32 2 = **mass multiplier** (mesh +0x110; 1.0 on every sail); f32 0 and 1 (4.0, 4.0) and i32 0 (−1) are not read by the
  simulation (`FUN_1186c880` stores f32 param k at mesh +0x108 + 4k).
- The cloth mesh object (`FUN_117cab20`): +0x56c vertex count, +0x584 the raw 32-byte vertices, +0x570 particle count, +0x588/+0x58c the
  `uk_7` links, +0x59c `uk_8`, +0x5a8 its prefix sums, +0x5b4 `uk_9`, +0x5c0 per-particle inverse rest frames, +0x5c4 per-particle normals.

### WeightedCloth material (`ClothBone`)
One bone per particle (bone count = particle count; the `vertex_index`es are a permutation of `0..n-1`). The 124-byte bone is copied whole
(`FUN_117d2d00`); the runtime reads only:
- `vertex_index` (+0x78): the sim particle the bone follows.
- `matrix` (+0x44): the bone's **inverse bind** (model → bone): rotation R and translation −R·p0, with p0 the particle's rest position
  (R·p0 + t = 0 within 0.01 for every bone of every model). Its inverse is kept at mesh +0x55c, the matrix itself at +0x578. R is the
  exporter's own frame and **cancels out** of the skinning (below).
- `parent_index` (+0x74): a skeleton bone the pinned particle follows (`FUN_11896c60`); −1 on every ship bone, so nothing is driven.

Not read by the simulation: `name` ("b": `BONE_DATA::m_name`, 32 UTF-16 characters; the second half of the field holds exporter leftovers,
the same bytes in every bone of a mesh, kept by rpfm as `name_padding`) and `weight` (`m_weight`: 1.0 free / 0.0 pinned, a copy of the sim
vertex's pin state, checked against the alpha on every bone). The material's u32 after the bone count (`main_bone_count`,
`m_num_main_bones`) is 0 everywhere. Display f32 params 0/1 are 16.0.

### Rope material
- Nodes `(position, weight, texture_v)`, links `(i, i+1, length)` in order, length = |node_i − node_i+1| exactly.
- `weight`: 0 = pinned in model space, 1 = free. Interior nodes are always 1.
- `first_connection`, `first_mesh_index`, `last_connection`, `last_mesh_index` (`ROPE_HEADER_V6::m_first_connection` and the rest; `v0, b0,
  v1, b1` below): node 0 is tied to particle `v0` of mesh block `b0` (the block's index in the LOD, NonRenderable blocks included), the
  last node to particle `v1` of block `b1`; −1 = not attached. An attached end has weight 1 and sits on that particle (within 0.008). In the data one end at
  most is attached, the other is pinned; 31 of the 341 ropes have both ends pinned. Attached ends sit on rigid blocks or on sail particles
  (sail corners and edges).
- `radius` ≈ 0.031 (0.037 on the thick stays): the drawn ribbon's **half width** in model units (`ROPE_HEADER_V6::m_radius`; see "Rope
  drawing"); the simulation does not read it.
- `low_point_index` (0, 3, 8, 16, 32, 64): `ROPE_HEADER_V6::m_low_point_index`, the node released when the rope breaks under ship damage
  (`FUN_11801e60` / `WARSCAPE::RIGID_ROPE_INSTANCE::break_rope` frees it: weight 1, unpinned, and detaches the cloth connection on that
  node); irrelevant without damage.
- Node `texture_v` (`ROPE_POINT::m_texture_coord`): decreasing along the rope through ~0.5 at the middle; **the texture's v** (see "Rope drawing"), not read by the simulation.
  The loader (`FUN_117c8f90`) also makes a per-node arc length 0..1 (mesh +0x584) that the vertex builder is passed but does not read.
- Material params: f32 2 = mass multiplier (1.0 or 1.7), f32 3 = **rest-length multiplier** (mesh +0x114: 0.8 on the long sagging stays, 1.0 on
  the others; scales every link's rest length, so 0.8 pulls the stays taut).

### CollisionShape
Sphere centre and radius are explicit in the material (`collision_shape` 0 = SPHERE everywhere; radius 1.106 on the liburnian's mast spheres). For ships they are
static in model space (`FUN_11894710` copies the centre; the bone-driven path `FUN_11894740`, which adds `rigid_collision_z_offset` to the
centre's z, needs a skeleton). They sit along the masts, so the sails cannot fold through them.

## The solver

### Particle (0x48 bytes)
`+0x00` pinned flag, `+0x04` weight w, `+0x0c` position x, `+0x18` previous position, `+0x24` acceleration a (set once per frame),
`+0x30` rest position r, `+0x3c` one-shot displacement d (projectile hits; zero otherwise). Initial state (`FUN_1184df00`): x = previous = r =
the file position, a = 0, d = 0: **at rest, zero velocity**.

### Per frame (`FUN_118996e0`, the rigid-sim manager's update; runs only while `rigid_simulation_auto_run`)
1. Colliders take their positions (`FUN_118994e0`).
2. Each cloth (`FUN_11899620`): pinned particles follow their parent bones (none on ships); forces (`FUN_117fef10`) with W = ctx wind ×
   `rigid_simulation_force_scale`; stepping (`FUN_1188d310`); bone palette (`FUN_11890e10`).
3. Each rope not attached to a cloth (`FUN_11899590`): rope forces with the rope wind (below), stepping with the rope stiffness.
4. Each rope: break test (`FUN_11801e40`, `WARSCAPE::SIMULATION_INSTANCE::update_simulation`: breaks when the context's
   `m_ropes_break_damage` (ctx +0x14) > the rope's `m_break_threshold` (+0x70), set per rope to 0.7 + u, u uniform in 0..1 from a shared
   MSVC LCG (`RIGID_ROPE_MESH::create_simulation_instance`); with the default tweakers only ropes under 1.0 ever break).

### Stepping (`FUN_1188d310`)
Fixed step **h = `rigid_simulation_interval` = 0.05 s** (20 Hz) with an accumulator: `dt = min(frame dt, 0.1)`, `acc += dt`, then
`while acc >= h { step; acc -= h }`. No interpolation between steps (the bones show the last step). One step:
1. **Integrate** every free particle (`FUN_1188d5a0`): `x' = x + (x − x_prev)·D + a·h² + d`, `x_prev = x`, `d = 0`, with
   **D = `rigid_simulation_damping` = 0.999** per step. Pinned particles never move.
2. Integrate every rope attached to this cloth the same way (`FUN_1188da60`), skipping the attached node, then copy the cloth particle (all
   0x48 bytes) into that node.
3. **N = `rigid_num_simulation_steps` = 10 iterations**, i = 0..9, with `s_i = (1 − i/N)²`:
   1. If `rigid_collision_test` (true) and `i % rigid_collision_test_interval == 0` (3: i = 0, 3, 6, 9): sphere collisions (`FUN_1186c1f0`).
   2. Relax the `uk_7` links in file order (`FUN_117ff750` → `FUN_118157f0`), rest = length × 1.0.
   3. Rigid blocks only (handle flag, below), while `s_i > 0.5` (i = 0, 1, 2): handle tension (`FUN_118159d0`).
   4. Each attached rope: relax its links in order with the cloth particle standing in for the attached node (`FUN_1188d8e0`/`FUN_1188da00`),
      rest = length × rope stiffness; then copy the moved cloth particle back into the node. On rigid blocks the cloth particle's weight is
      `s_i` during this (the rope's pull fades over the iterations); on sails it keeps its weight 1.

**Distance constraint** (`FUN_118157f0`), particles 1 and 2, `δ = x1 − x2`, `L = |δ|`, `k = (L − rest) / max(L, 1e-4)`: both free:
`x1 −= w1·0.5·k·δ`, `x2 += w2·0.5·k·δ`; particle 2 pinned: `x1 −= w1·k·δ`; particle 1 pinned: `x2 += w2·k·δ`. Pinned particles have w = 0.

**Sphere collisions** (`FUN_1186c1f0`), radius `ρ = r × rigid_collision_sphere_scale` (1.0), against every sphere:
- each free particle with `|x − c| < ρ`: `x_prev = x`, then `x += (ρ − |x − c|)·(x − c)/|x − c| × rigid_collision_scale` (1.1). Setting `x_prev`
  first turns the push into the next step's velocity.
- each link with both ends free: the same test on the link's midpoint, and the same push (from the midpoint) added to both ends, both
  `x_prev` reset first.
- `|x − c|` here is the bit-trick square root (below), not the exact one.

**Handle tension** (rigid blocks; `FUN_1184e060` sets it up when a rope is attached to a 3-particle cloth): the handle link is the cloth link
between the rope's particle and a pinned particle; the handle vertex is the third particle, with its rest position. Each time: the link's free
end is put at exactly its rest length from the other end along their current direction; then, if `rigid_simulation_handle_tension` (0.95) ≠ 0,
a distance constraint between the handle vertex and a pinned copy of it at its rest position with rest = 0.95 × the current distance, i.e. the
handle vertex moves 5 % of the way back to rest. Rigid blocks also skip the side-force perturbation.

### Forces (`FUN_117fef10`, once per frame, before stepping)
W = the frame's wind (model space, includes gravity; below) × force_scale. Let `n̂ = (W.x, W.z)/|(W.x, W.z)|` (zero if W has no horizontal
part), side `S = (n̂.z, 0, −n̂.x)`, along `A = (n̂.x, 0, n̂.z)`.
- **Side-force perturbation** (sails): `k = 2π / max(spacing, 0.01)` with spacing = `rigid_simulation_side_force_perturbation_spacing` (3.5 m),
  `τ = speed × t` with speed = `..._perturbation_speed` (1.0) and t the clock (the sim's time source, vtable +0x104: `SCENE::get_elapsed_time`,
  the scene's `m_update_data.m_elapsed_time`, kept apart from its real time; **ASSUMPTION** the battle time in seconds, its writer not
  traced), `q = x + φ` with φ a per-sail random offset (three LCG values in 0..1000, `FUN_117f94c0`):
  `m = 1 + scale·(sin(k·(S·q + τ)) + sin(k·(q.y + τ)) + sin(k·(A·q + τ)))/3` with scale = `..._perturbation_scale` (1.0).
  The particle's wind is `Wp = (W.x·m, 0, W.z·m)`. Rigid blocks: `Wp = (W.x, 0, W.z)`.
- **Pressure**: with N the particle's normal (+0x5c4, from the last skinning pass; the rest normals before the first):
  `F = N·(Wp·N) + (0, W.y, 0) + restore·|r − x_prev|²·(r − x_prev)/max(|r − x_prev|, 1e-6)`; restore = `rigid_simulation_restore` (0: off).
  Only the normal component of the horizontal wind pushes; W.y (gravity) is added whole.
- `a = F / (rigid_cloth_particle_mass (1.0) × mesh mass multiplier)`.
- Ropes attached to this cloth (`FUN_1188d890` → `FUN_117fedb0`): their attached node takes the cloth particle, every other free node
  `a = (W + restore term) / (rigid_rope_particle_mass (5.0) × the rope's mass multiplier)` with this W (not scaled by the rope wind scalar).
- **Free ropes** (`FUN_117fed50`): the same with `W_rope = (W.x·0.01, W.y, W.z·0.01)`, 0.01 = `rigid_rope_wind_pressure_scalar`.
- **Projectile gusts**: the frame context carries model-space segments `(p0, p1, strength)` of projectiles that crossed the ship
  (`FUN_102589b0`; strength = `SHIP_DISPLAY_SAILS_PROJECTILE_EFFECT_MULTIPLIER` 0.1 × a projectile value). For each, `G = (p1 − p0)/|p1 − p0| × strength`,
  and for every `uk_7` link `(a, b, len)` and each free end within `0.55·len` of the segment's line: `d = G` (a one-step displacement). None
  in the editor.

Rope stiffness (`FUN_1188d530`/`FUN_1188d9b0`): `rigid_rope_flex` (1.0) × the rope's f32 param 3, or 1.0 once the rope is broken. It multiplies
the rest lengths. Free ropes step exactly like a cloth (same h, D, N, sphere collisions every 3rd iteration) with no attached ropes.
A rope's links are relaxed first to last, but **last to first when its last end is tied** (`last_connection` ≠ −1:
`ROPE_HEADER_V6::m_last_connection` clears `RIGID_ROPE_MESH::m_traverse_points_first_to_last`; read by
`CLOTH_SIMULATION::apply_seperation_constraint` and `slave_apply_seperation_constraint`), attached or free. Rope nodes are pinned when
`w < 0.5`, as cloth particles (`RIGID_ROPE_INSTANCE::init_particles`).

### Skinning: bones from particles
Per particle k (`FUN_11814990` at runtime, `FUN_11814c00` for the rest pose from the raw vertex positions, `FUN_118141a0` inverts it):
- For each triangle `(i0, i1, i2)` in k's `uk_9` fan, in the stored vertex order (not rotated to k): `t = norm(x1 − x0)`, `e = norm(x2 − x0)`,
  `n = norm(t × e)`, `b = norm(n × t)`. The particle normal `N_k` = norm(Σ n) is stored (+0x5c4).
- Frame `F_k` (3×3, columns): one triangle: `(t, b, n)` of it; more: from `N_k` alone (`FUN_1181ce30`, exact square roots):
  reference `r = (0, 1, 0)`, or `r = (0.0995037, 0.9950373, 0)` when `|N_k.y| > 0.95`; `u = norm(N_k × r)`, `v = norm(N_k × u)`, columns `(u, v, N_k)`.
- Rest: `F0_k` from the file positions, inverted once (3×3 adjugate / determinant; kept as is when the determinant is tiny).
- Each frame `X_k = F_k · F0_k⁻¹` (`FUN_11890e10`), and the bone's palette is `[X_k · R_iᵀ | x_k]` (R_i the bone's file rotation), applied
  after the bone's inverse bind `[R_i | −R_i p0]`. Effective transform of a display vertex bound to bone i (particle k):
  **`v' = X_k (v − p0_k) + x_k`**, blended over the 4 weights. At rest it is the identity. The CPU multiplies the inverse bind in:
  `WEIGHTED_CLOTH_MESH::transfer_simulation_positions` writes the posed bones, `WEIGHTED_CLOTH_MESH::add_instance` applies
  `m_inverse_tpose_matrix_stack` to a copy (`ANIMATION_MATRIX_STACK::apply_tpose_inv_matrix_stack`) and passes no inverse to the shader.
- Rigid blocks have one triangle, so all three bones get the same rotation: the block moves rigidly.
- Normalisation in the triangle frames, the normal sum and the collision distance uses the **bit-trick square root**
  `sqrt(x) ≈ f32::from_bits(((x.to_bits() as i32 − 0x3F80_0000) >> 1) + 0x3F80_0000)` (then `1/that`); vectors come out slightly off unit length.
  The constraint lengths, wind normalisation and the normal-based frame use the exact square root.

## The wind (confirmed 2026-11-11)
Built per ship per frame by `FUN_102ba0f0` (the sail item's update, dispatched by `FUN_1022d9f0`, multi-threaded), then passed as the
context of the manager's update.

**The sail item** (0xa0 bytes, `FUN_1023e160`, made by `FUN_102570e0`): one per ship part whose model has a simulation (`FUN_1023dec0`
keeps it at part +0x30). `+0x00` the part model's rigid-sim manager, `+0x04` the ship display, `+0x08` a 4×4 matrix M (row-major, rows of
4, translation in column 3: `p' = M·(p, 1)`), `+0x48` its inverse, `+0x90` flag, `+0x94/+0x98/+0x9c` the projectile segments (capacity,
count, data). Both matrices start as the identity.

**What M is**: every frame the ship display update (`FUN_10273420`) builds the ship's display transform from its position and orientation
quaternion (the two latest simulation states, or the interpolated one from `FUN_1025b730`), and the part update (`FUN_102aa7e0`, through
`FUN_102aa700`/`FUN_102aa730`) uses that same matrix to place every part of the ship (its world bounds for culling), copies it whole into
the sail item's +0x08 and writes its full 4×4 inverse (cofactors / determinant) into +0x48. So **M is the ship's model → world matrix**,
the one its hull is drawn with; nothing else (weather, battle setup, ship speed, sail order) touches it. Row i of its 3×3 part is world
axis i in model coordinates.

With R = M's 3×3 rows:
- `(a, b, c) = SHIP_DISPLAY_WIND_SCALE (30) × (R[2][0], R[2][1], R[2][2])`: world +Z expressed in model space, × 30.
- `f = max(SHIP_DISPLAY_MIN_FORWARD_WIND (1.0), c)`, `L = SHIP_DISPLAY_MAX_LATERAL_WIND_FORWARD_SCALE (5) × f`.
- `W = −9.8·(R[1][0], R[1][1], R[1][2]) + (clamp(a, −L, L), clamp(b, −L, L), f)`: gravity (0, −9.8, 0) (a constant vector at
  RVA 0x1d24368) in model space plus the clamped wind.
- Context: `[W, 0, 0, rope break value, projectile segments, count]`; rope break value = max(`SHIP_DISPLAY_SAIL_ROPES_BREAK_VALUE` (0),
  `..._ROPES_BREAK_DAMAGE_MULTIPLIER` (1) × the ship display's sail damage d (+0x688)); the segment list is cleared after the call.
- Sail damage d (`FUN_10273420`): each frame `d = min(d + SHIP_DISPLAY_SAILS_DAMAGE_SPEED (1.0 /s) × dt, target)`, target (+0x68c) =
  `1 − min(1, ship[+0x710] / ship[+0x70c])`, the ship's hit points (an integer) over its full hit points (set in `FUN_102904e0`, the
  ship display proxy's `model_updated`; left as it was when the full hit points are 0). The burn value
  (+0x690) follows its target (+0x694, a 0..1 burn fraction that only grows) the same way at `SHIP_DISPLAY_SAILS_BURN_SPEED` (0.03 /s). A
  ship at full health: d = 0, no rope breaks.

**Conclusion**: in a battle the sails' wind always blows toward **world +Z** (from −Z), strength 30, for every ship and every battle; it
never varies. Ships differ only by heading (and pitch/roll, through M): heading +Z gets the full 30 forward, heading −Z gets (0, −9.8, 1)
and the sails hang, broadside gets the lateral part clamped to 5 (with f = 1). f is clamped from below at 1, so a ship always feels at
least 1 forward and its sails never blow backwards.

There is no battle wind direction on this path. What exists elsewhere, none of it reaching the sails:
- `EmpireBattle\Source\model\wind\Wind.cpp` tweakers `wind_maximum` (200), `wp_damp` (0.1), `wp_gain` (0.1): no code reads their values
  (byte scan of the DLL for their value addresses, 2026-11-11). Empire's wind model, dead in Attila.
- The battle setup field names `prevailing_wind`, `wind_strength` (a name table at RVA 0x1d229c4, next to `attacker_direction`,
  `battle_size`): not traced; not on the sail path.
- `BattleShipSailingIntoWind` / `BATTLE_SHIP_SAILING_INTO_WIND` (script event, registered at RVA 0x41f40), `g_wind_dir_offset`
  (`WindGaugeDisplay.cpp`, 0), the weather's `wind_dir_degrees` / `g_wind_direction` (shaders, vegetation): not traced; not on the sail path.
- The `*_SAIL_WIND_GUST` and `SHIP_GUST_HEIGHT_OFFSET` tweakers drive sound events (`FUN_104e7340`, `FUN_104341a0`), not the cloth.

**For the editor** (done, `cloth_sim::ship_wind`): the game's battle world +Z, i.e. W from the ship's model → world rotation exactly as
above; no wind setting.

## Sail states (furling)
**Attila's sails have no states: they are always fully set.** The ship's speed, its sail order, anchoring and deployment do not change the
sail model, its simulation or its wind. A stationary ship shows the same set sails as a moving one, billowing by its heading alone (above).

What was checked (2026-11-11):
- **No furled data.** One sail model per variant (`variantmeshes/_variantmodels/ships/<ship>/sails_*.rigid_model_v2`), no `*_furled*`
  model anywhere in the packs, no `.anim` for sails (the only ship animations are `animations/rome2/ships/campaign_trireme_*` for the
  campaign map and two rope destruction anims). The `Cloth` / `WeightedCloth` materials and the solver have no furl input: the pinned
  particles never move, rest lengths are only scaled by the rope flex, and the wind has no speed or order term.
- **Empire's rigging system, unused.** `logic.xml.rigging` (the `models_naval` row's rigging file) is parsed by `FUN_105c98f0`, whose
  keywords include `sail` blocks with `yard`, `surface_area`, `drag_coefficient`, `gravity_coefficient`, and a `size` of `battle_sail` or
  `half_sail` (the strings at RVA 0x1b49ffc..0x1b4a034); `FUN_10412bd0` loads such sails' `RigidModels/naval/Variant/<name>.rigid_model_v2`
  and `<name>_furled.rigid_model_v2`. None of Attila's 24 rigging files has a `sail`: they hold `lanterns` (empty, or 4 `lantern x y z`
  on the heavy liburnians), an empty `sub_systems` and at most `version 1.0`, `rope_width 0.05`; and `RigidModels/naval/Variant/` holds only oars: the path never runs.
- **`models_naval` part sail states, empty.** The damage part's u32 after its name (docs/formats/models_naval.md, "u32 unknown (0)") is
  the count of a list of wstrings read by `FUN_10fe9620` and mapped `stationary` → 1, `battle_sail` → 2, `half_sail` → 3 (other names
  dropped; `DAMAGE_MODEL::m_sail_configurations`, enum `SAIL_CONFIGURATION_DATA_TYPE`, whose `SCDT_FULL_SAIL` 4 no name gives):
  **ASSUMPTION** the sail states in which that part is shown (Empire's furled / half / battle sail meshes; no reader found). 0 in every
  Attila and Rome II row.
- **The sail order is movement only.** `BCQ_SHIP_ORDER_SET_SAIL` (a battle command, handler `FUN_10452230`) sets the ship's speed
  setting (`FUN_1037fbf0`, ship +0x1078: 1, 2, 4, 8, 16) and its speed fraction (`FUN_1037c940`: 0, 0.25, 0.5, 1.0, 0.5). No display code
  reads +0x1078 (every reader is in battle logic).
- **`FUN_102bb100` is not a sail state machine.** It is the oars' (see "Oars": "slot 6" is oar kind 6, `oar_left_l1`); it never touches
  the sails.

So the editor's always-set sails are what the game shows. Nothing to add to `cloth_sim` for states.

## Rope drawing (2026-11-11)
A simulated rope (the `Rope` mesh object of a sail model, vtable RVA 0x1cbe330, loader `FUN_117c8f90`) is drawn as a **camera-facing
ribbon**: two vertices per node, rebuilt from the rope's particles every frame, offset sideways in the vertex shader. Not a tube.

**Rope mesh fields** (loader): +0x574 node count, +0x578 the nodes (20 bytes: position, weight, `texture_v`), +0x57c/+0x580 the links, +0x584 the
per-node arc length 0..1 (unused by the drawing), +0x588 the vertices (2 × nodes, 0x30 bytes each), +0x58c..+0x598 its fallback textures
(below), +0x59c.. the material header as stored (+0x5b0 = the material's `radius`, +0x5b4 = `low_point_index`).

**Vertices** (`FUN_1189a3e0`, called each frame by vtable slot 25 `FUN_1188a180` with the rope's sim object; the sim particle positions are
in the sail model's space). Node i (of n) gives vertex 2i (A) then 2i+1 (B), 12 floats each:

| attribute | A (2i) | B (2i+1) |
|---|---|---|
| POSITION0 (xyz) | particle i's position | the same |
| NORMAL0 (xyz) | tangent t_i | the same |
| TEXCOORD0 (u, v) | (0, node i's `texture_v`) | (1, node i's `texture_v`) |
| TEXCOORD1 (x, y) | (+r, 1.0) | (−r, 1.0) |
| TEXCOORD2 (x, y) | (1, 1) for even i, (1, 0) for odd i | (0, 1) for even i, (0, 0) for odd i |

- **r = the material's `radius`** (mesh +0x5b0) exactly, B its sign-flipped copy (xor 0x80000000). No constant, no tweaker, no taper: the width
  is the same along the whole rope, and node `texture_v` never scales it.
- **v = node `texture_v` as stored**, not computed. It is the exporter's texture coordinate along the rope: it runs from about 0.5 + L·k/2 down to
  0.5 − L·k/2 over the rope's length L, k = 3.1..5.0 texture repeats per metre (the 44 ropes of the spike's dumped sail model; e.g. 59.7 →
  −58.8 over 23.6 m). The 0..1 arc length at +0x584 is passed to the builder but not read.
- Tangent: `d_i = normalize(p_i+1 − p_i)`, or (1, 0, 0) when |p_i+1 − p_i|² ≤ 0.001. Node 0 takes d_0, the last node d_n−2, every other node
  `(d_i−1 + d_i) × 0.5` (not renormalised; the shaders normalise it).
- TEXCOORD1.y and TEXCOORD2 are not read by the rigid techniques (below). The (0, 0) for odd B comes from a zero-filled static (RVA
  0x2a62fe4): `RIGID_ROPE_INSTANCE::update_verts`' local `tl_uv` (0, 0), with `tr_uv` (1, 0), `bl_uv` (0, 1), `br_uv` (1, 1) (vertex
  fields `RIGID_ROPE_VERTEX`: `position`, `tangent`, `texture_uv`, `width`, `alpha`, `orig_uv`).
- Draw: vertex count = 2n (vtable +0x44 `FUN_11863bd0`); the index-count slots (+0x3c, +0x40 → +0x48) return the same 2n, one part (+0x4c
  returns 1), and the frame update uploads vertices only. A **triangle strip** A0 B0 A1 B1 … (`RIGID_ROPE_MESH::RIGID_ROPE_MESH` sets
  `m_primitive_type = PT_TRIANGLESTRIP`; `fill_indices` writes 0..2n − 1), 2n − 2 triangles; with A on the +side every triangle has the
  same screen winding. Cull state not traced.

**Technique: rigid.** Vtable +0x58 (`FUN_11890500`) returns 0x3b (`ROPE_SHADER` "gbuffer_rigid": `vs30_main_rigid` /
`ps30_main_gbuffer_rigid`) or, for the shadow pass, 1 ("shadowmap_rigid": `vs30_depth_rigid` / `ps30_depth`). The world techniques
("gbuffer" 0x3a, "shadowmap" 0; `ROPE_SHADER` built by `FUN_116edf60`) belong to another class, `DYNAMIC_ROPE_MESH` (vtable 0x1ccebd0, ctor
`FUN_118c34b0`, made by the "Dynamic Node" `FUN_118c3090`): 0x30-byte vertices drawn as quads (index count = vertices / 4 × 6), not the
ship ropes. The draw call (vtable slot 67 `FUN_117f5f70`) copies the instance's 3×4 model → world matrix into the render item (the rigid
technique's POSITION1..3 rows) and queues it only while the render context's +0xb8 (`RIGID_PARAMS::m_distance_sort`, also its depth sort
key, rounded and clamped to 0xffff; `RIGID_ROPE_MESH::add_instance`) is below `rigid_rope_culling_threshold` (4000). POSITION4.w is
`RIGID_PARAMS::m_burn_amount` (the instance's fourth row is (0, 0, 0, burn)): max(`SHIP_DISPLAY_SAILS_BURN_VALUE` (0), the ship's burn value
× `_BURN_MULTIPLIER` (1)), set for every mesh of the ship variant by `SHIP_DAMAGE_VARIANT_INSTANCE::render_ship_variant`.

What `vs30_main_rigid` does with them: side = the view-space tangent's perpendicular `normalize(t_view.y, −t_view.x, 0)`, and the view-space
position moves by **side × TEXCOORD1.x × |(row0.x, row1.x, row2.x)|** (the instance matrix's x-axis length). So the ribbon is 2r wide in
model units, in the screen plane. The world technique's offset, `TEXCOORD1.x × normalize(cross(camera − P, t))`, is the same direction.
The pixel shader's profile `s = (u − 0.5) × 2` gives the normal `sqrt(1 − s²) · o1 + s · side`: u = 0 (the +r vertex) gets −side, so the
game's cylinder shading is mirrored left to right against the geometry.

**Textures** (vtable slot 26 `FUN_118870c0`, bound as `t_diffuse_map`, `t_normal_map`, `t_dissolve_map`, `t_fire_map`): the mesh's own texture
slots +0x160, +0x164, +0x184, +0x1d4 when set, else `RigidModels/naval/Textures/rope_unwrapped_diffuse.dds`, `..._normal.dds`,
`CommonTextures/dissolve.dds`, `CommonTextures/vfx_fire_diffuse`. +0x160/+0x164 are the material's diffuse and normal
(`RIGID_ROPE_MESH::set_fx_mesh_parameters` binds `m_textures` slots 0, 1 and 9 (dissolve), else the defaults, and `m_fire_map_texture`): the
ship rope materials list `attila_repeating_rope_diffuse.dds` / `_normal.dds` (128×256, DXT1 and DXT5), so those are drawn. The gbuffer pixel
shader samples only the diffuse (alpha test at 84/255), the normal (x = R, y = A, z = B) and `s_fire_map`; its only constant buffer is
`camera_VS_PS` (`time_in_sec` scrolls the fire). No rope tint or colour constant. It writes albedo `sqrt(diffuse)` (fire blended in by
POSITION4.w), RT2 = (1, 1, 1, 0).

**For the editor** (its two vertices per node then had u 0 at −r, v = distance / (2r)): put **+r on u = 0 and −r on u = 1**, take **v from
each node's `texture_v`** instead of the distance, and use the averaged tangent above. With v = distance / 2r the texture repeats every
2r ≈ 0.06 m instead of every 1/k ≈ 0.2..0.3 m: 3..5× too many twists, so the strands look 3× finer (a thinner-looking rope), the twist
drops into the smaller mips and, the DXT1 diffuse's cut-out texels being black, the albedo darkens. **ASSUMPTION** that this, not the
width, is the "3× thinner, darker" difference: the game's width is the same ±r. Done (`cloth_sim.rs` keeps the material's `radius` and the nodes'
`texture_v`); the editor draws the strips through the world technique (`renderer/ropes.rs`).

## Oars (2026-11-11)
Not cloth: rigid models posed by a one-bone clip, driven by a per-ship state machine. Source: `EmpireBattle\...\view\Naval\ShipEntity\
ShipEntityDisplay.cpp` (the tweaker), the ship display (`FUN_10273420`) and its oar object.

**Data.**
- `models_oars` rows, file column order: `left_row` (anim), key, `rigid_model`, `left_end` (anim), `right_row`, `right_end`. One model for
  both sides. The vanilla rows use `RigidModels/naval/variant/Oars/{roman_four,roman_six,egyptian_eight}/` (the `*_l1` keys use the `_l2`
  files). The folder's root `oar_left_l1.anim` etc. (4 s) and the 0-bone `oar_{l,r}_{loop,raise,lower}_anim.anim` are named by no row
  and by no string in the DLL: unused.
- The oar model (e.g. `roman_six/oar_left_l2`): one `Static` block, x −1.90..1.90, the blade at **−x** (y ±0.10), the handle at +x
  (z ±0.06): the origin is mid-shaft, the oarlock. The right model is the same geometry; **the side is in the clip**: the right row clips
  start with a 180° turn about ≈ y (frame 0 of `roman_six/oar_right_l2`: 180° about (−0.11, −0.99, 0)), the left ones near identity. In
  ship model space port is −x (docs/formats/models_naval.md), so a left blade at −x is outboard.
- Clips: 20 fps, one track (rotation; `_end` also translation). Rows 2.0 s, looping (first frame = last). Ends 3.3 s (roman_six,
  egyptian_eight; 2.0 s roman_four): the oar slides +x (inboard) to 6.385 m and rolls ≈83° about −x, final from ≈2.6 s: oars shipped,
  horizontal. Some end clips name another bone (`roman_six/oar_left_l2_end.anim`: `bone_oar_left_l3_lod01`); the game takes the clip's
  first matrix whatever its name (`SHIP_ENTITY_DISPLAY::OAR_ANIMATIONS::rowing_animation_matrix`).
- Sockets: the `models_naval` custom positions, kind by name (`FUN_11009ff0`, substring match): `flag` 0, `oar_left_l1..l3` 6..8,
  `oar_right_l1..l3` 9..11. `FUN_102407e0` makes one oar per position of kind 6..11 from its xyz only (the u32 and the (0, 1, 0) are not
  read; `SHIP_ENTITY_DISPLAY::SHIP_TYPE::SHIP_TYPE` makes one per placement); kind 0's first point is kept (+0x38 of that object:
  `SHIP_TYPE::m_flag_position`, the last `flag` position's, copied to `PROXY::m_flag_position`; its reader not found).
- Level → row: the row's `oar_upper`, `oar_middle`, `oar_lower` (ship row +0xfc, +0x100, +0x104) feed `_l3`, `_l2`, `_l1`. The loader
  (`FUN_10239b80`) loads lower, middle, upper × (model + left row clip, looping; model + left end clip, once), then the same with the right
  clips: row-clip instances at index kind − 6 (resource +0xc, 0xc8 bytes each), end-clip instances likewise (+0x18).

**Placement** (`FUN_10273120`, every frame): the oar model's transform is the **ship's model → world matrix × translate(socket)**: no
rotation of its own, no scale, no side flip; the clip's bone transform is applied about the model origin.

**Time per oar.** The oar object (ship display +0x5f8, built by `FUN_10239a00`) keeps a state (+0x14), the last clock (+0x18), the oar
time T (+0x1c, starts at 0), a target (+0x20) and an "end clip" flag (+0x30). Each socket i gets a fixed offset
**o_i = `MAX_OAR_ANIM_OFFSET` (0.25 s) × u**, u = (rand >> 16) / 65535 from the MSVC LCG (`x·0x343FD + 0x269EC3`) on a battle seed: phases
differ by up to 5 frames. Drawn time:
- end flag clear: the row clip at `fmod(T, L) (+ L if T < 0) + o_i`, L = the row clip length of kind 6 (`oar_left_l1`'s row, 2.0 s), the
  clip looping (`FUN_10280eb0`, `FUN_10256d30`);
- end flag set: the end clip at `T + o_i` (`FUN_102562a0`), clamped to its last frame: the end clips are registered without `AF_LOOP`
  (`OAR_ANIMATIONS::OAR_ANIMATIONS`; the row clips with it), and `UTILITYLIB::ANIMATION::create_matrix_stack` clamps a non-looping clip's
  key frame to the last.

**States** (`FUN_102bb100`, each frame; clock = battle time, ms × 0.001 at battle +0x643bc; dt = clock − last clock):

| state | T | end flag |
|---|---|---|
| 0 idle | frozen | clear |
| 1 rowing | T += dt | clear |
| 2 backing water | T −= dt | clear |
| 3 → 4 stopping | target = T + L − fmod(clock, L) (the clock's, not T's: `OARS::update_animation_times`), then T += dt until T ≥ target, T = target, → 5 | clear |
| 5 → 6 | T = 0, then T += dt | set |
| 7 → 8 → 2 | T = min(T, end clip length), then T −= dt until ≤ 0, T = 0, → 2 | set |

Transitions (`FUN_10290450`, from the ship display update `FUN_102904e0`): in 0, 1 or 2: if the ship's "oars in" flag (+0xb15) is set
→ 3; else if it is moving (`FUN_105fb3d0`: its movement controller +0x718's vtable +0x24, else ship +0x194 ∈ {1, 2}) and ship +0xb1c ≠ 1
→ 1 when ship +0x4de is set, 2 when not; else → 0. In 6: flag cleared → 7. +0x4de is 1 by default and 0 while the ship backs away
(`FUN_103ebff0`, `FUN_10238900`), so forward rowing plays the row clip forward. +0xb15 is set by `FUN_106027a0` (from `FUN_1025be40`, a
position test) and cleared by `FUN_10602a00` (from `FUN_10238900`, which also sets the ship backing): it is `SHIP_ENTITY::m_is_beached`
(`SHIP_ENTITY_DISPLAY::OARS::model_updated` tests `is_beached`, `is_rowing`, `is_sinking` and `m_move_forward`). +0xb1c = 1 is
`SHIP_ENTITY::is_sinking` (`m_float_state == FS_SINKING`): a sinking ship's oars go idle.

**Speed does not change the rate**: T runs 1:1 with battle time while moving. `SHIP_OAR_*` are all sound (`NavalSoundTracker.cpp`,
`FUN_104e3df0`, which reads the same oar time): `SHIP_OAR_DRUM_MIN_SPEED` 0.5, `_DRUM_TIME` 1.0, `_EFFORT_TIME` 0.15, `_IMPACT_TIME` 1.85,
`_POSITION_SIDE/FRONT/BACK_OFFSET` 5.0 / 7.5 / 6.0, `SHIP_OAR_SOUND_COUNT_CLOSE` 3, `SHIP_OAR_SOUND_DISTANCE_FAR` 40.0,
`SHIP_SPEED_IS_MOVING` 3.0.

**A stationary ship** is in state 0: each oar holds its row clip at `fmod(T, L) + o_i`. Never moved (T = 0): frames 0..5, no bind pose
anywhere. Blade below horizontal at frame 0 (the −x end through the clip's rotation): roman_six and egyptian_eight left l2 9.4°, l3 11.2°,
right l2 13.0°, l3 16.0°; roman_four left l2 3.2°, l3 7.3°, right l2 1.8°, l3 7.3°. A ship that rowed and stopped keeps the stroke phase it
stopped at (mid-stroke the blades go 29..47° down and sweep ±20..50°), each oar o_i apart. Only "oars in" brings out the end clip.

**Splash and foam**: while rowing, each oar's blade tip (a per-level point from the model's bounds, +0x24) is posed at the oar's time
(`FUN_10296c00`); crossing below the water height (`FUN_1169c1a0`) spawns a splash (`FUN_1051a5e0`, `vfx\naval_vfx_oar_splashes.xml`),
not on the first frame (+0x31). `FUN_10534bc0` runs per-oar foam (`FUN_10568f90`, the `oar_sea_foam_*` tweakers) from the ship's speed
(+0x34, ship +0x1e0 while moving): not traced further.

**For the editor** (done, `ship_model.rs`): per socket of kind 6..11, model = the level's `models_oars.rigid_model`, clip = its `left_row`
/ `right_row`;
transform = ship model → world × translate(socket) × the clip's bone at t_i; t_i = (offset o_i, uniform 0..0.25 s, per oar) + T, T = 0
for an idle ship (frozen), T += dt rowing (wrap by 2.0 s). The bind pose is never shown (and would put the right blades inboard).

## Pennants (2026-11-11)
The masthead pennants are cloth blocks of the sail model (`display_dm1_misc_10/11` + `sim_dm1_misc_10/11_LOD1` on the heavy
liburnian): **the same path as the sails**: same manager update, same context wind W ("The wind"), same solver and tweakers. Nothing in
the solver tells them apart (only 3-particle cloths with a rope get the rigid-block treatment).

**Their data** (heavy liburnian, checked against the recipe): 50 particles (100 sim vertices), in the plane x ≈ −0.00114 (x varies by
2e-6), 7.85 m long along z and 0.83 m high (y 27.5..28.4), mass multiplier 1.0. **Pinned: 3 particles** (alpha 0), a vertical column at the
mast end (misc_10 at z 8.62, the foremast; misc_11 at z −6.54, the mainmast); the free end trails aft (−z). 54 triangles, 162 links = the
103 edges + 59 bend links (one per interior edge), rest = distance at rest within 0.013, 0.11..1.17 m; `uk_8` sums to 162. The display
mesh: 310 vertices, 50 bones. No rope is tied to them; the mast spheres stop at y 20.

**Offline check** of this file's recipe on misc_10 (a Python run of the forces and steps above, exact square roots, no colliders): the
pennant does not stay horizontal at any heading. Heading +Z (W = (0, −9.8, 30)): within 2 s it swings off its aft-trailing pose (upwind:
pressure is normal-only, so that pose is unstable) to stream forward, the tip 6.8..7.8 m from the pins, drooping 5..63° and waving.
Heading −Z (W = (0, −9.8, 1)) and broadside (W = (−5, −9.8, 1)): it hangs and swings, droop 38..77°. Even an exactly planar copy at
W.x = 0 hangs (65..85°): the 10 Gauss-Seidel iterations let gravity bend the strip in its own plane. So a short, stiff, horizontal pennant
is not this recipe's result: in the editor the cause is the inputs or the plumbing (the cloth not stepping, the wind, the palette slots of
those meshes), not a different model.

The ships' cloth flags are another system: "Cloth flags" below.

**For the editor**: nothing to add for pennants: the sails' recipe with the ship's wind.

## Cloth flags (2026-12-10)

A separate system from the sails (Linux build; `docs/plans/ship_flags.md`). It runs only for ships whose folder has a
`flags.rigid_model_v2`: none in vanilla Attila; in TDD `egyptian_eight` (used by the Gondor eights, `gondor_eight` and
`gondor_eight_flagship`), `gondor_one_halfer` and `umbar_one_halfer` (no naval unit uses these two hulls).

- **Where**: `SHIP_ENTITY_DISPLAY::MANAGER::register_ship` (0x00d75430) registers `VariantMeshes/_VariantModels/ships/<models_naval key>/
  flags.rigid_model_v2` (the naval record's model, `ship_dbs.model`, not the ship's definition). Its blocks are NonRenderable markers
  (`RIGID_NO_RENDER_MESH`: a name and a 3x4 matrix, never drawn). Unit flags first, for `naval_group_flag_01..04_lod1`, then faction flags
  for `naval_faction_flag_01..04_lod1`: the piece's matrix (`get_piece_matrix`; again with `lod[0]` after the name when the first is the
  identity), no flag while it stays the identity. Each flag is its own `CLOTH_FLAG`, with its own simulation instance and wind.
- **Faction flag** (`create_cloth_flag_for_faction` 0x00d74760, one per faction): `UI/3DUI/models/default/naval_faction_flag.
  rigid_model_v2` with its diffuse replaced by a picture made once: `UI/3DUI/textures/default/naval_flag_diffuse.png` (512 x 512) with
  `<factions.flags_path>/mon_256.png` over it at (230, 15) (`CLOTH_FLAG::create_composite_texture` 0x00bff720: per channel
  `over·a/255 + base·(255 − a)/255`, each term truncated, only where the emblem's alpha is not 0; the base's alpha kept; nothing when the
  emblem doesn't fit strictly inside). The function reads the emblem's bytes 2, 1, 0 for the base's 0, 1, 2 though both pictures come from
  `IMAGE_LOADER::create_image8888_from_file`: the emblem's red and blue are swapped (not checked in game). Colour group: the faction's
  `faction_uniform_colours` primary, secondary, tertiary, primary.
- **Unit flag** (`create_cloth_flag_for_unit` 0x00d74d60): by `naval_units.class` (`UNIT_CLASS` 14..17: `shp_mel`, `shp_mis`,
  `shp_art`, `shp_trn`) and `.category` (`UCA_NAVAL_HEAVY` 6, `_MEDIUM` 7, `_LIGHT` 8) a (digit, letter) pair from
  `"2b4b5b2c4c5c2d4d5d1a1a1b1c1d"`: melee heavy 2d, medium 4d, light 5d; missile medium 4b, light 5b; artillery heavy 2c, medium 4c, light
  5c; anything else 2b (transports index a table by land categories only, so a ship's naval category falls to 2b). Model
  `UI/3DUI/models/default/naval_flag_group_<letter>.rigid_model_v2`, mask replaced by `UI/3DUI/textures/default/naval_flag_group_<letter>_
  0<digit>_mask.dds`. Colours (alliance colour, white, white, white), the alliance against the local player's army: player
  (1.0, 0.7255, 0), ally (0.3333, 0.6863, 0.902), enemy (0.7686, 0.0784, 0).
- **The cloth**: each model is one `Cloth` block (60, `RS_VERTEX_CLOTH_V5`, static vertices, opaque): a flat sheet in the model's x-y
  plane, hoist at x = 0, top at y = 0, 1.067 high, 1.12..1.77 long; its first n vertices the particles (the rest their back faces),
  pinned where the colour alpha is 0 (the hoist column; two columns on the unit flags). `CLOTH_FLAG` (0x00bff460) makes a
  `RIGID_VERTEX_CLOTH_INSTANCE`: the sails' `CLOTH_SIMULATION`, no display mesh, ropes or colliders. `CLOTH_FLAG::update_simulation`
  (0x00bff560): linear force (wind.x, wind.y − 9.8, wind.z); then as the sails' (× force scale, perturbation, normal pressure; "Forces")
  and fixed 0.05 s steps.
- **The wind** (`CLOTH_FLAG_WIND`, 0x00bff2e0 / 0x00bff310; one per flag): strength 0.5 and angle 0 at first. Each update draws two
  values from the battle's MSVC LCG (×0x343FD + 0x269EC3; u = (x >> 16) / 65535): strength += (u − 0.5) / `naval_flag_wind_strength_change`
  (1.0), clamped to [`_min` 1, `_max` 10]; angle (65536 a turn) += round((u − 0.5) / `naval_flag_wind_direction_change` (10) × 10430.378),
  clamped to ±0x71C (10°); wind = 10 · s · (sin a, 0, cos a). `NAVAL_FLAG_INSTANCE::draw` (0x00d70380) updates it and steps the cloth with
  dt 0.01 once per drawn frame (frame-rate dependent: at 60 fps a cloth step every 5 frames).
- **Drawing**: the flag's matrix is the marker's rotation with the marker's translation taken through the ship's world: the ship's
  heading is not applied, the wind always blows along world +z (not checked in game). `RIGID_VERTEX_CLOTH_MESH` writes the particles
  into the vertex buffer every batch (`update_verts` 0x03413a00: vertex i and its back copy i + n, half floats, w 0), normals and tangents
  at rest, and draws through `rigidstandard` (rigidcommon `vs30_main` reads only the position's xyz) with the 4-colour group.
- **When**: only while the ship's proxy is visible, the ship is not critically damaged, `naval_flag_wind_display_enabled` (true), and the
  camera within `naval_flag_wind_clip_distance` (200) of the ship's origin (`PROXY::draw` 0x00d71660).
- **The editor** (`wce_render::ship_flags`, `cloth_sim::VertexClothSim` / `FlagWind`, `renderer/cloth_flags.rs`): as above, each flag's
  wind from its own generator; the unit flag always the player's colour (no player in the editor). Each flag entity draws its own copy of
  its model with a dynamic vertex buffer.

## Tweakers (defaults)
`RigidMesh_v2.cpp` (registrations at RVA 0xb6910..0xb7210; float value at object +0x48):

| Tweaker | Default | Use |
|---|---|---|
| `rigid_simulation_interval` | 0.05 | fixed step h (s) |
| `rigid_num_simulation_steps` | 10 | relaxation iterations per step |
| `rigid_simulation_damping` | 0.999 | verlet velocity factor per step (cloth and ropes) |
| `rigid_simulation_force_scale` | 1.0 | × the context wind |
| `rigid_simulation_auto_run` | true | gates the manager update |
| `rigid_simulation_handle_tension` | 0.95 | rigid-block handle pull (5 % per application) |
| `rigid_simulation_restore` | 0.0 | quadratic spring to the rest position (off) |
| `rigid_simulation_side_force_perturbation_scale` | 1.0 | amplitude of the wind modulation |
| `rigid_simulation_side_force_perturbation_spacing` | 3.5 | wavelength (m) |
| `rigid_simulation_side_force_perturbation_speed` | 1.0 | phase speed (m/s) |
| `rigid_cloth_particle_mass` | 1.0 | cloth mass |
| `rigid_rope_particle_mass` | 5.0 | rope mass |
| `rigid_rope_wind_pressure_scalar` | 0.01 | free ropes' horizontal wind |
| `rigid_rope_flex` | 1.0 | × rope rest lengths |
| `rigid_collision_test` | true | sphere collisions on |
| `rigid_collision_test_interval` | 3 | every 3rd iteration |
| `rigid_collision_scale` | 1.1 | push-out factor |
| `rigid_collision_sphere_scale` | 1.0 | × sphere radius |
| `rigid_collision_z_offset` | 0.0 | bone-driven colliders only |
| `rigid_cloth_y_axis_rotation_constraint` | 360 | **unused** (no reader besides its registration) |
| `rigid_rope_culling_threshold` | 4000 | rope draw distance ("Rope drawing") |
| `rigid_show_weighted_cloth_sim_mesh`, `_unsimulated`, `rigid_show_weighted_mesh` (true), `rigid_show_colliders` | false | debug draw |

Ship side (`EmpireBattle`): `SHIP_DISPLAY_WIND_SCALE` 30, `SHIP_DISPLAY_MIN_FORWARD_WIND` 1, `SHIP_DISPLAY_MAX_LATERAL_WIND_FORWARD_SCALE` 5,
`SHIP_DISPLAY_SAILS_PROJECTILE_EFFECT_MULTIPLIER` 0.1, `SHIP_DISPLAY_SAIL_ROPES_BREAK_VALUE` 0, `..._ROPES_BREAK_DAMAGE_MULTIPLIER` 1,
`SHIP_DISPLAY_SAILS_DAMAGE_SPEED` 1.0 /s and `SHIP_DISPLAY_SAILS_BURN_SPEED` 0.03 /s (the sail damage and burn values' rates, under "The wind"),
`ship_display_max_sail_simulations_per_frame` 8, `ship_display_num_sail_simulations_per_thread` 2, `ship_display_multi_thread_sail_simulation`
true, `ship_display_update_all_sail_simulations` false (the sail budget, below), `RIGGING_UPDATE_ALL_SAILS` false and
`render_disable_ship_verlet` false (read by `FUN_10473c10`; Linux: `RIGGING::MANAGER::update` and `NAVAL_OBJECT_DISPLAY::draw_rigging`,
Empire's unused rigging, not the cloth). `MAX_OAR_ANIM_OFFSET` 0.25 ("Oars"); the `naval_flag_wind_*` set ("Pennants": `_clip_distance`
200, `_display_enabled` true, `_show_strength` false, `_strength_min` 1, `_strength_max` 10, `_strength_change` 1, `_direction_change` 10;
registrations at RVA 0x3d440..0x3d650).

**The sail budget** (`SHIP_ENTITY_DISPLAY::MANAGER::draw`, each frame): the visible sail simulations (one per ship part with one) are sorted,
those never updated first, then by squared distance from the camera to their part's origin, nearest first; the first N are updated with the
frame's game update time, N = min(count, max(never-updated count, min(`_max_sail_simulations_per_frame`, threads × `_per_thread`))), threads
= 1 when not multi-threaded; all of them when `_update_all_sail_simulations`. The others are not stepped that frame and do not catch up
(the time is not accumulated for them).

## Not traced
- What the variant's render parameters do in its shaders: `RIGID_PARAMS::m_damage_amount` = max(`SHIP_DISPLAY_SAILS_DAMAGE_VALUE` (0), sail
  damage d × `_DAMAGE_MULTIPLIER` (1)) and `m_burn_amount` (the burn value (+0x690), as "Rope drawing"), both set for every mesh of the
  ship variant by `SHIP_DAMAGE_VARIANT_INSTANCE::render_ship_variant`; not the simulation. Zero for a ship at full health, unburnt.

## Key RVAs
| RVA | What |
|---|---|
| 0x18996e0 | rigid-sim manager update (vtable 0x1cbc89c slot 1; ctor 0x17cb680) |
| 0x1899620 / 0x1899590 | per-cloth / per-free-rope frame update |
| 0x17fef10 | cloth forces (wind, perturbation, pressure, ropes, projectile gusts) |
| 0x17fedb0, 0x17fed50 | rope forces; free-rope wind scaling |
| 0x188d310 | fixed-step loop and iteration order |
| 0x188d5a0, 0x188da60 | verlet integration (cloth; rope with its attached node) |
| 0x17ff750, 0x18157b0, 0x18157f0 | link relaxation, distance constraint |
| 0x188d8e0, 0x188da00, 0x188d9b0, 0x188d530 | attached-rope relaxation, rope stiffness |
| 0x186c1f0 | sphere collisions |
| 0x18159d0, 0x184e060 | handle tension, its setup on rigid blocks |
| 0x1815340 | attaching a rope to a cloth |
| 0x184df00, 0x184cf40, 0x17f94c0 | particles from vertices, solver setup, sim object (random phase) |
| 0x17cab20, 0x17d2d00, 0x17c8f90 | Cloth / WeightedCloth / Rope mesh loaders |
| 0x1186c880 | material params → mesh (+0x108 + 4k) |
| 0x1814990, 0x1814c00, 0x18141a0, 0x1813ee0, 0x181ce30 | particle frames, rest frames and their inverses |
| 0x1890e10, 0x1896c60 | bone palette from particles; pinned particles following bones |
| 0x1801e40, 0x1801e60 | rope break |
| 0x102ba0f0 | ship sail wind context |
| 0x23e160, 0x2570e0, 0x23dec0 | sail item constructor (identity matrices), its creation, the ship part keeping it at +0x30 |
| 0x273420, 0x2aa7e0 | ship display update (ship transform, sail damage / burn rates); part update writing the sail item's matrix and inverse |
| 0x5c98f0, 0x412bd0 | Empire's `.rigging` parser (`battle_sail`, `half_sail`), its `_furled` sail loader: unused in Attila |
| 0xfe9620 | `models_naval` row reader (damage part sail states `stationary` / `battle_sail` / `half_sail`) |
| 0x452230, 0x37fbf0, 0x37c940 | `BCQ_SHIP_ORDER_SET_SAIL` handler, ship speed setting (+0x1078), its speed fraction |
| 0x2bb100, 0x290450 | oar state machine and its transitions ("Oars") |
| 0x239a00, 0x273120, 0x280eb0 | oar object (per-oar offsets), oar posing per frame, the row-clip time |
| 0x2407e0, 0x239b80, 0x1009ff0 | oar sockets from the custom positions, oar models and clips, custom position kinds |
| 0x256d30, 0x2562a0, 0x296c00 | pose a row clip / an end clip, blade tip for splashes |
| 0x5fa2a0, 0x5fb3d0, 0x5fb7f0, 0x6027a0, 0x602a00 | ship: "oars in" (+0xb15), moving, +0xb1c == 1, set / clear "oars in" |
| 0x4e3df0 | naval sound tracker (`SHIP_OAR_*`) |
| 0x2a4f20, 0x272dd0, 0x272e30, 0x619800, 0x622040 | `flags.rigid_model_v2` flags (unused in Attila): build, per-frame update, wind walk, sim update |
| 0x102589b0 | projectile segments into the sail context |
| 0x189a3e0, 0x188a180 | rope vertices from the particles; its per-frame caller (rope vtable 0x1cbe330 slot 25) |
| 0x17f5f70, 0x1890500, 0x18870c0 | rope draw and culling, technique (gbuffer_rigid / shadowmap_rigid), texture binding |
| 0x16edf60 | `ROPE_SHADER` techniques and samplers |
| 0x18c34b0, 0x18c3090 | `DYNAMIC_ROPE_MESH` (world technique, not ships) and its dynamic node |

## Drawing the sails (2026-11-12)
`weightedcloth.hlsl` ps30_gbuffer samples, beyond the weighted family's textures: `s_decal_dirt_map` / `s_decal_dirt_mask` (the material's),
`s_diffuse_damage_map` (t9: its alpha against the damage discards), `s_fire_map` (t10) and two scrolled wind-ripple normal maps,
`normal0_sampler` (t7) and `normal1_sampler` (t8), which the WeightedCloth mesh loader (`FUN_117d2d00`) takes from
`/CommonTextures/flag_normal_1.dds` and `flag_normal_2.dds` (strings next to the rope fallbacks, RVA 0x1cc07ec). Unbound, they hold an earlier
draw's textures: sails showed other sails' patterns sliding over them, and their emblems broke up with the view angle. The editor binds the
material's dirt maps (black without), a white damage map, a black fire map and the two flag normals.
