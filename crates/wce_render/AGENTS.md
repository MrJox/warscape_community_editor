# wce_render

The renderer: the game's own shaders (from the packs' `fxc/` folder) on D3D11, fed from a `wce_scene::RenderScene` and the
environment; battle and campaign frames, terrain, water and sea, decals, grass, units and ships, particles, post-processing, plus the
editor passes (overlays, picking, selection outline). Normal deps: `wce_d3d11`, `wce_scene`, `wce_assets`, `wce_formats`,
`wce_foundation`, `wce_vfs` (`wce_terrain_io` and `wce_weather` are dev-dependencies for examples). It must not depend on the editor,
tile, terrain or tool crates: those fill the scene, the renderer draws it. No ImGui here (`wce_imgui` shows render targets).

## Module map (src/)

- `renderer/mod.rs` — `Renderer`, `RenderSettings`, `ViewParams`; `pub fn render` is the frame: grep `self.pass_` inside it for the
  pass order (sky, shadows, G-buffer, terrain, decals, SSAO, lights, water, fog, OIT, particles, tone map, editor passes). 2.4k lines.
- `renderer/passes.rs` — geometry, shadow and lighting passes; `targets.rs` G-buffer / post chain / shadow atlas; `states.rs` samplers
  and pipeline states; `shared.rs` editor helper shaders and fixed geometry; `game.rs` per-game differences (Rome 2).
- `renderer/terrain.rs` — the game's terrain pipeline (`rigidterrain.hlsl`), 4k lines; `terrain_custom.rs`, `terrain_rome2.rs`,
  `blend_mesh.rs`.
- `renderer/water.rs`, `ocean.rs`, `reflection.rs` — rivers, lakes, sea; `sky.rs` sky / environment cube; `lights.rs` point lights;
  `decals.rs`, `grass.rs`, `skinned.rs` (units), `ropes.rs`, `banner_cloth.rs`, `campaign_overlay.rs`, `shroud.rs`.
- Three Kingdoms (`docs/re/three_kingdoms_renderer.md`): `renderer/terrain_3k.rs`, `ground_cuts_3k.rs` (the ground cut open over a
  canal), `water_3k.rs` (water models, rivers and flat waters), `xml_material.rs` (meshes drawn with their material's own
  shader), `shadow_3k.rs`, `probe_3k.rs` and `sh_3k.rs` (the environment's light), `sky_3k.rs`, `post_3k.rs`.
- `renderer/post.rs` — SSAO, tone mapping, hdr_to_screen, lens flare, debug displays; `dof.rs`, `oit.rs`, `nis.rs` (render scale).
- `renderer/painted.rs` — the overlays' surface shapes (the tile's areas) painted on what the view shows, from the depth.
- `renderer/editor.rs` — selection outline, overlay pass (scene overlays, grid), entity picking, ground tints.
- `renderer/draws.rs`, `draw_set.rs` — the scene as culling items and instanced draw sets.
- `shader_lib.rs` — game shaders by name (`ShaderLibrary::get`), bound by reflected names; `own` for the editor's own shaders; `leaf_cut.rs` takes
  a mod's cut of the leaves near the camera out of a leaf shader (`RenderSettings::near_leaves`).
- `cbuffers.rs` — the game shaders' constant buffers; `environment_apply.rs` — environment values into them.
- `model_cache.rs` — GPU resources from scene payloads (textures, rigid models, terrain meshes) by VFS path; `texture.rs` DDS upload.
- `particles.rs` — GPU particles (`particle_vfx_*.hlsl`); `vfx_rome2/` — Rome 2's CPU particles and their sort.
- Units: `unit_catalog.rs` (DB), `unit_assembly.rs` (VMD parts), `unit_animation.rs`, `unit_gore.rs` (blood, burns, cut limbs),
  `anim_pose.rs`, `skinned_geometry.rs`,
  `ship_model.rs`, `cloth_sim.rs`, `campaign_character.rs`, `animated_prop.rs`.
- `wind.rs` battle wind; `sea_surface.rs`; `render_target.rs`; `image_io.rs` readback + PNG; `gpu_timer.rs`; `gpu_adapter.rs`.

## Common tasks

- New pass: a module under `renderer/` with an `impl Renderer` block holding `fn pass_<name>`, called from `render` in `mod.rs` at the
  place the game runs it (see `docs/re/renderer.md` or a RenderDoc capture); load shaders with `ShaderLibrary::get` by the game's name.
- New scene payload: the type is in `wce_scene`; its GPU side goes in `model_cache.rs`, its draw in a pass.
- New setting: `RenderSettings` in `renderer/mod.rs`.

## Invariants

- Only the game's shaders draw the game's look. Editor-own HLSL exists only for editor passes (`renderer/editor.rs`,
  `painted.rs`, `shared.rs`), the baked terrain views (`wce_terrain_baked_*` in `terrain.rs` / `terrain_rome2.rs`), Three Kingdoms' depth copies and its plain
  ground for a terrain without a 3K material (`wce_tk_*`), and NIS (`third_party/nis`). A new own shader for anything the game draws,
  or any visual deviation, needs explicit permission.
- Pass order and shader choices follow the game; anything not confirmed against it is marked `ASSUMPTION` in a comment.
- Never commit shader binaries or game assets. Shaders are read at runtime through `files.rs` (packs or a folder).
- The same code runs on Windows D3D11 and Linux DXVK-native; `build.rs` sets the RPATH for examples and tests on Linux.

## Tests

- `cargo test -p wce_render` — unit tests and `tests/cpu.rs` (CPU side: wind, environment to constant buffers).
- `render_check` (headless D3D11: determinism, picking, overlays, capture):
  `cargo run --release -p wce_render --example render_check -- [environment path]`; also `unit_render_check`, `unit_pose_check`,
  `animated_prop_check`, `campaign_characters_check`, `custom_mesh_check`, and `env_vs_dump` (needs `WCE_CBS`). `scripts/gates.sh`
  runs the gated ones (`--render` adds reference screenshots).

## Docs

- `docs/re/renderer.md` (80 KB: grep `^## `), `docs/re/terrain.md`, `docs/re/water.md`, `docs/re/environment_to_shader.md`,
  `docs/re/particles.md`, `docs/re/units.md`, `docs/re/cloth.md`, `docs/re/rome2_renderer.md`, `docs/re/three_kingdoms_renderer.md`,
  `docs/re/graphics_options.md`.
- Shader inventory: `docs/re/shaders/index.tsv`, `docs/re/shaders/cbuffers.txt`. Performance: `docs/performance.md`.
