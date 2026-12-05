# Dependencies update (plan, 2026-12-05)

**Status** (2026-12-05): steps 1-4 done on branch `deps-update`; `cargo outdated --root-deps-only` lists nothing. Left for the user:
the Windows build and clippy (the `cfg(windows)` paths were not compiled here: no Windows target), `cargo test --workspace` and
`scripts/gates.sh` (not run: 7 GB of disk left), a look at the editor on a real display. Harness: `~/wce_re/scratch/imgui_shots/run.sh
<out>` takes the shots of step 3 (tile gizmos, cinematic logic canvas, weather, UI tool) with `target/debug/wce`; `before/` is
dear-imgui 0.20, `after2/` the final 0.23 look, `after3/` the same after step 4 (pixel-identical to `after2/`).

Three goals: every dependency on its latest version, dear-imgui 0.20 -> 0.23, and `wce_cinematic` off `wce_walls`.

## What is out of date

`cargo outdated --workspace --root-deps-only` and `cargo search` (2026-12-05). `cargo update --dry-run` locks nothing new: every
semver-compatible update is already in `Cargo.lock`, `rpfm_lib` included (git, `develop`). What is left are the major bumps:

| Dependency | Now | Latest | Used by | Spike result |
| --- | --- | --- | --- | --- |
| dear-imgui-rs, -sys, dear-imguizmo-sys, dear-imnodes-sys | 0.20 | 0.23 | `wce_imgui`, `wce_editor`, `wce_app`, `wce_ui_tool`, `wce_cinematic_tool` | 3 errors; clippy clean after |
| toml | 0.9 | 1.2 | `wce_foundation`, `wce_editor_core`, `wce_tile`, `wce_walls` | builds and lints clean as is |
| md-5 | 0.10 | 0.11 | `wce_tile` (`new_tile`) | builds and lints clean as is |
| windows-core, windows-link | 0.100 | 0.101 | `wce_d3d11`, `wce_imgui`, `wce_render` | bindings regenerated: 51 errors in `safe.rs` |
| windows-bindgen | 0.100 | 0.102 | `wce_d3d11` (`examples/generate_bindings.rs`) | `--flat` gone; new signatures |

All licences stay the same (MIT / Apache-2.0); nothing new comes in.

## Step 1: `wce_cinematic` off `wce_walls`

`wce_cinematic` uses `wce_walls` for one call: `wce_walls::pack::write_pack` in `battle_tables::write_battle_pack`
(`crates/wce_cinematic/src/battle_tables.rs:178`). That function, `write_pack_as` and `read_pack_files` only use `rpfm_lib`, but the
dependency brings `wce_tile`, `wce_tile_io`, `wce_tile_model`, nalgebra and toml into the cinematic crate's build (`cargo tree -p
wce_cinematic`). The dependency is not needed.

Decision (user, 2026-12-05): move the three generic functions into `wce_vfs::mod_pack`, which already writes packs and which both
crates depend on. `wce_walls::pack` keeps `PROC_PACK`, `is_tiles_file`, `replace_in_proc_pack` and the rest, calling the moved
functions.

- Pure move: keep the signatures (`game: &str`, rpfm's key) and the `nullify_dates` extra data, so the packs stay byte-identical. Not
  `mod_pack::write_new`: it doesn't nullify dates, so a battle pack's bytes would change.
- Callers to repoint: `wce_cinematic::battle_tables`, `wce_tile_editor::building_effects` (`write_pack_as`),
  `wce_tile_tool::launch_prompt` (`read_pack_files`), `wce_walls::pack` itself.
- Drop `wce_walls` from `crates/wce_cinematic/Cargo.toml`; check with `cargo tree -p wce_cinematic -e normal` that no `wce_tile*` is
  left.
- Check: the cinematic crate's tests, and one battle pack written before and after compared byte for byte.

## Step 2: toml 1 and md-5 0.11

Version bumps only; the spike built and linted them clean with no code change.

- toml is used for the settings file and the autosave metadata (`wce_foundation::settings`, `wce_editor_core::autosave`), not for game
  or kit data, so a change in its output formatting is acceptable. Check that an existing settings file loads with every field, and
  that the 3-way merge on save (`settings::merge3`) still keeps another instance's changes.
- md-5 hashes a tile's path into its new id (`wce_tile::new_tile`). Same algorithm; check that `new_tile`'s tests give the same ids.

## Step 3: dear-imgui 0.23

All five `dear-im*` crates move together (they share `dear-imgui-sys`). Dear ImGui goes from 1.92.9b to 1.93.1 (docking branch, marked
WIP by upstream; it is what 0.23 ships). Compile fixes, all measured:

- `wce_imgui/src/renderer.rs`: `DrawCmd::SetSamplerFromTexture` is new. Dear ImGui sends it only to backends that keep a sampler per
  texture (OpenGL, SDLRenderer3); ours doesn't, so bind the linear sampler, as at the start of the frame.
- `wce_editor/src/gui.rs`: `ImDrawList_AddEllipse` and `ImDrawList_AddLine` take a trailing `ImDrawFlags`: pass 0.

Then the behaviour changes. Dear ImGui 1.93.0 rewrote ImDrawList's strokes (imgui.cpp "API BREAKING CHANGES", 2026/10/07; issue
ocornut/imgui#9504):

- `AddLine` no longer adds (+0.5, +0.5) to its points; a 1 px line must be given pixel centres.
- Closed shapes (`AddRect`, `AddCircle`, `AddNgon`, `AddEllipse`, `AddTriangle`, `AddQuad`) stroke inside the shape; `AddCircle` and
  `AddNgon` no longer add 0.5 to the radius.
- `AddRectFilled` with fractional corners has anti-aliased edges.
- `AddRect` / `AddRectFilled` with inverted corners (max < min) draw nothing.
- `ImDrawFlags_RoundCorners*` renamed `ImDrawFlags_Round*` (old names kept for now); `style.CurveTessellationTol` replaced by
  `CurveTessellationMaxError`.

Decision (user, 2026-12-05): take the new rendering and fix what regresses, no legacy mode. All our custom drawing goes through the
`DrawList` wrapper in `wce_editor/src/gui.rs` (`ellipse`, `circle_filled`, `line`, `polyline`, `rect`, `rect_filled`, ...), so:

1. Before bumping, take `--shot` screenshots of the views that draw with it: the tile tool's viewport overlays and gizmos, the map
   view, the weather tool, the UI tool, the cinematic tool's node canvas (imnodes) and timeline.
2. Bump, then audit the wrapper's callers for inverted rectangles (normalise min/max in `rect`/`rect_filled`, once, in the wrapper) and
   for 1 px lines placed on pixel edges that relied on the offset.
3. Shoot the same views again and compare. ImGuizmo and imnodes draw through ImDrawList too and get the new strokes; report anything
   that looks broken there rather than patching those libraries.

Done: the shots showed our 1 px lines (the compass ruler, the outliner's row lines) spread over two pixels and the marker ellipses
(the outliner's eye) thinner. `DrawList::line` adds the half pixel AddLine used to add (upstream's suggested fix, positions only: the
new anti-aliasing stays), `ellipse` passes `ImDrawFlags_StrokeCenter`, `rect`/`rect_filled` order their corners. After that only Dear
ImGui's own widgets differ (tab and separator edges, a pixel's anti-aliasing) and imnodes' grid: its 1 px lines on whole pixels now
spread over two, softer. imnodes draws the grid inside `BeginNodeEditor`, in its own child window, so no draw flag can be scoped
around it from here.

Also check, as upstream changed it since 1.92.9: `io.ClipboardUserData` became `platform_io.Platform_ClipboardUserData` (our
`ClipboardBackend` goes through dear-imgui-rs, compile is clean; check copy and paste works), and the font atlas still uploads
(line rendering now always uses the atlas texture).

Docs to update: THIRD_PARTY.md (Dear ImGui 1.93.1, the crate versions), docs/rust_port_app_and_gates.md (UI line),
docs/plans/cinematic.md (the imnodes version).

## Step 4: windows-core / windows-link 0.101, windows-bindgen 0.102

Its own commit, last (user, 2026-12-05). windows-bindgen 0.102 pairs with windows-core 0.101.

1. **Regenerate the bindings.** `examples/generate_bindings.rs` lives in `wce_d3d11`, so it can't build while the old `bindings.rs`
   doesn't compile against windows-core 0.101 (`imp::Type` became a trait). Bootstrap from a scratch crate depending only on
   windows-bindgen 0.102 (as the spike did), or move the generator out of `wce_d3d11` (a `tools/` binary or its own small crate) so
   this doesn't happen again. Arguments: `--flat` no longer exists (flat is the default); the default is now minimal bindings, `--full`
   gives the full ones. Both gave the same 51 errors; pick the one whose output is closest to what `safe.rs` needs and record why.
2. **Port `wce_d3d11/src/safe.rs`** (1,196 lines; every other crate uses D3D11 through it, plus a few that name `bindings` types:
   `wce_render::gpu_timer`, `wce_imgui::renderer`, `wce_app`). The generated methods no longer turn arrays into slices nor out-params
   into return values: `XSSetShaderResources(slot, &[..])` becomes `(slot, count, ptr)`, `GetResource()` takes an out-param,
   `VSSetShader(shader, None)` takes the class-instance count, `OMSetRenderTargetsAndUnorderedAccessViews` and the
   `ClearRenderTargetView`/`ClearUnorderedAccessView*` colour arrays become pointers, `D3D11_PRIMITIVE_TOPOLOGY` is no longer a tuple
   struct. Keep the wrapper's own API unchanged so no caller changes. Each count/pointer pair is checked against the D3D11 docs; each
   `unsafe` keeps its SAFETY comment.
3. Check: the gates, a scripted run of each tool with a shot (DXVK-native on Linux runs the same D3D11 path), and CI's Windows clippy.

Done: the generator is `crates/wce_d3d11_bindgen` (`--full`, no `--flat`). Besides `safe.rs`, the old newtype structs
(`D3D11_PRIMITIVE_TOPOLOGY`, `D3D11_SRV_DIMENSION`, `DXGI_USAGE`, `HWND`) are plain aliases now, `D3D11CreateDevice*` take the feature
levels as pointer and count, and `wce_app`, the imgui demo and the render examples called some methods directly: they go through
`ContextExt`/`DeviceExt`/`ViewExt` now. The shots are pixel-identical before and after.

## Order and checks

One branch, one commit per step, in the order above (1 and 2 are independent and small; 3 needs before/after shots; 4 is the biggest).
Per commit: `cargo fmt --all` and CI's clippy. At the end: `cargo test --workspace`, `scripts/gates.sh`, a cold `cargo build -p
wce_app` on Linux, and the user's check on Windows (DXGI/D3D11 natively and the imgui strokes on a real display).
