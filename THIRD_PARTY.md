# Third-party code

Permissive licences only. Ask before adding anything. Nothing is vendored but the fonts, NIS's shaders and libvpx's VP8 codec (below): the code comes from
crates.io (see the Rust dependencies below), and `third_party/` otherwise only keeps the licence of a project whose format knowledge was
ported.

## Format knowledge from other projects

| Project | Licence | Where | Used for |
|---|---|---|---|
| etwng by Tomasz Wegrzanowski (taw), `ui/` converter; research credits in its README: alpaca and Cpecific | MIT | `third_party/etwng/LICENSE`; ported to Rust in `crates/wce_ui_format` (the version-by-version layout of the UI file formats, the XML conventions and the float formatting) | UI layouts (`Version0xx`, `.cml`, `.fc`, `.twui.images`) to XML and back |
| ww2ogg by Adam Gashlin (hcs64/ww2ogg) | BSD-3-Clause | `third_party/ww2ogg/COPYING`; its Wwise Vorbis rebuild (setup, packed codebooks, packet flags) re-implemented in `crates/wce_audio` (`codebooks.rs`, `decode.rs`), docs/formats/wem.md | decoding the game's sound files |
| pywarscape-sound (PyWarscape Sound Contributors) | MIT | not vendored; the bank version 112 object layouts, re-implemented in `crates/wce_audio_format` and checked against the games' banks (docs/formats/wwise_bank.md) | reading and writing sound banks |
| CAIME / CampaignMapToolkit (Copyright (c) 2026 Campaign Map Toolkit Team; <https://github.com/TW-Campaign-Map-Modding-Team/CampaignMapToolkit>): MrJox, Maruka, Marthenil; contributors ChaosRobie, Celebdil, CharlesWoodhill, TadeoM; its readme credits Causeless, Ophis, PeteCA, OtherTomCA, Daniu, Mitch and justLeo for research and its ESF library | CampaignMapToolkit Non-Commercial Open Source License 1.0; what the editor needs is ported with the permission of its author and lead developer, MrJox (told to the project on 2026-12-27) | not vendored; nothing ported yet, to go into `crates/wce_terrain_io` (each ported file says so in its header) | the campaign map's data (`map.hex`, `map_data.esf`, `pathfinding.ppd`, `trade_routes.ptd`) made again when settlements and regions change |

## Data (vendored)

| Data | Licence | Where | Used for |
|---|---|---|---|
| Wwise's Vorbis codebook library as packed by ww2ogg, `packed_codebooks_aoTuV_603.bin` (aoTuV 6.03 codebooks, Xiph.org and Aoyumi) | BSD-3-Clause (`third_party/ww2ogg/COPYING`) | `third_party/ww2ogg`, unchanged; built into `wce_audio` (`include_bytes!`) | a WEM names its codebooks by ID: decoding needs the library (user's decision, 2026-11-19) |

## Fonts (vendored)

The one exception to "nothing is vendored": the UI's fonts are files in `crates/wce_editor/assets/fonts`, built into the binary
(`include_bytes!`), each with its licence next to it.

| Font | Version | Licence | Used for |
|---|---|---|---|
| Inter (Rasmus Andersson), `Inter-Regular.ttf` | 4.1 | SIL Open Font License 1.1 (`Inter-LICENSE.txt`) | the UI text |
| Lucide icons, `lucide.ttf` (from the `lucide-static` npm package) | 1.61.0 | ISC (`lucide-LICENSE.txt`) | the icons merged into the UI font (`wce_editor::icons`) |

## Shaders (vendored)

The second exception to "nothing is vendored", agreed for the render scale (2026-10-31): a shader library compiled at run time.

| Project | Version | Licence | Where | Used for |
|---|---|---|---|---|
| NVIDIA Image Scaling (NIS), `NIS_Scaler.h`, `NIS_Main.hlsl` | SDK v1.0.3 | MIT (`third_party/nis/LICENSE`) | `third_party/nis` (unchanged); `NIS_Config.h`'s configuration and coefficient tables ported to Rust in `crates/wce_render/src/renderer/nis.rs` and `nis_coef.rs` | the editor-only render scale: the scene drawn smaller is enlarged and sharpened to the viewport |

## Linux build dependencies (not vendored)

The Linux build keeps the D3D11 renderer and runs it on a D3D11 implementation over Vulkan. `cmake/linux_deps.cmake` fetches and builds these at
configure time into `<build>/_deps` (nothing is committed); `wce` links them dynamically. The Flatpak (below) redistributes the built
libraries.

| Component | Version | Licence | Used for |
|---|---|---|---|
| DXVK (native build) | v3.2 | zlib licence | `libdxvk_d3d11.so`, `libdxvk_dxgi.so` and the D3D/DXGI headers (from mingw-w64). Built with one local change: the presenter asks again for the surface formats and present modes when the driver answers `VK_INCOMPLETE` (seen on NVIDIA under Wayland while resizing) |
| vkd3d | vkd3d-2.1 | **LGPL-2.1-or-later** | `libvkd3d-utils.so`: `D3DCompile` (the editor's helper HLSL), `D3DReflect` (game shader bindings) and `D3DDisassemble` (`fxc_dump`). Built with one local change: `WINAPI` / COM methods use the native x86-64 ABI instead of `ms_abi`, to match DXVK's headers |
| SPIRV-Headers | vulkan-sdk-1.4.321.0 | MIT-style (Khronos) | headers needed to build vkd3d |

## Libraries (vendored source)

| Library | Version | Licence | Where | Used for |
|---|---|---|---|---|
| libvpx (The WebM Project), the VP8 encoder and decoder and what they use, plain C without assembly or SIMD | v1.16.0 | BSD-3-Clause with Google's patent grant (`third_party/libvpx/LICENSE`, `PATENTS`) | `third_party/libvpx`, cut from the release by `scripts/vendor_libvpx.py` (it writes the config and run-time dispatch headers configure would); built by `crates/wce_video/build.rs` with the cc crate, with a shim of ours (`crates/wce_video/src/shim.c`) | decoding the game's movies and encoding new ones (`.ca_vp8`; user's decision, 2026-11-20) |

## Rust dependencies

The crates.io dependencies are listed in `Cargo.lock` (MIT, Apache-2.0 or zlib licensed, except a few of the updater's, below). Notable: serde, toml and directories (MIT or
Apache-2.0) for the settings file and the system's folders; rpfm_lib and rpfm_startpos (MIT) for the packs,
game formats and campaign startposes, windows-core / windows-bindgen (MIT or Apache-2.0) for the D3D11 bindings, and libz-sys (MIT or Apache-2.0) building its bundled
classic zlib (zlib licence) statically for the kit's PNG encoder. The UI uses dear-imgui-rs / dear-imgui-sys (MIT or Apache-2.0; they build
Dear ImGui 1.93.1 docking and cimgui, MIT) and sdl3-sys (zlib licence), linked against the system SDL3 (the one DXVK-native presents through);
the SDL3 platform backend is a port of Dear ImGui's `imgui_impl_sdl3.cpp` and the D3D11 renderer one of `imgui_impl_dx11.cpp` (both MIT).
The Cinematic tool's logic graph is drawn by dear-imnodes-sys (MIT or Apache-2.0), which builds imnodes (MIT) and cimnodes (MIT) against
the same dear-imgui-sys. The gizmos come from dear-imguizmo-sys (MIT or Apache-2.0), which builds upstream ImGuizmo (MIT) without the local `SetAllowedItem`
change: the viewport clears its button from Dear ImGui's hovered and active ids around `Manipulate` instead.
The game's sounds are decoded by lewton (MIT or Apache-2.0, pure Rust Vorbis; without its Ogg feature) and encoded by aotuv_lancer_vorbis_sys
(BSD-3-Clause: libvorbis with aoTuV's encoder and the Lancer patches, built from its bundled C source) with ogg_next_sys (BSD-3-Clause, libogg).

No game assets, shaders or binaries are redistributed. The game's `.fxc` shaders are read from the user's own installation at run time.

The self-updater (`crates/wce_updater`) uses ureq (MIT or Apache-2.0) over rustls (Apache-2.0, ISC or MIT) with ring (Apache-2.0 and ISC),
rustls-webpki and untrusted (ISC), subtle (BSD-3-Clause) and webpki-roots (CDLA-Permissive-2.0: Mozilla's list of root certificates); zip
(MIT) with zlib-rs (zlib licence) to unpack a release, and semver (MIT or Apache-2.0) to compare versions.

## Programs fetched on request (not redistributed)

FFmpeg (LGPL-2.1-or-later; its GPL builds GPL-2.0-or-later with x264 and x265) makes the Cinematic tool's MP4 export. The editor neither
ships nor links it: it runs an ffmpeg the user has (the PATH, `WCE_FFMPEG`, or one picked), or, when the user presses Download in the
export window, fetches the newest static GPL build from BtbN's FFmpeg-Builds GitHub releases into the editor's data folder
(`crates/wce_updater/src/ffmpeg.rs`) and runs it as a separate process.

The Total War add-on for Blender (MrJox/blender-cs2-toolkit, GPL-3.0-or-later) is installed when the user presses Install: the user's own
Blender downloads it from the add-on's extension repository into its profile (`crates/wce_updater/src/blender.rs`). The editor neither
ships nor loads it.

## Windows release

The release zip (`.github/workflows/release.yml`) ships `wce.exe` (with README.md and this file): SDL3, which sdl3-sys builds from SDL's
source (zlib licence), is linked into it statically, so there is no `SDL3.dll` beside it.

## Linux Flatpak release

The Flatpak bundle (`packaging/flatpak`, built by the release and nightly workflows) ships `wce` with `libdxvk_d3d11.so`,
`libdxvk_dxgi.so` (zlib licence) and `libvkd3d-utils.so` with `libvkd3d-shader.so` and `libvkd3d.so` (**LGPL-2.1-or-later**: their source is
vkd3d's release tarball the manifest names, with the one change above), built in the Flatpak from the releases listed under "Linux build
dependencies". It runs on the freedesktop.org runtime (org.freedesktop.Platform, from Flathub), which provides SDL3, the Vulkan loader and
the rest of the system libraries; nothing of the runtime is in the bundle. The crates are those of `Cargo.lock`, as above.
