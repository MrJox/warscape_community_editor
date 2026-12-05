# Project guidance

Warscape Community Editor is an all-in-one Total War editor for weather, battle and campaign tiles and terrain tilemaps, units, cinematics, and related content. Use Rust (a Cargo workspace, one crate per layer under `crates/`) with VS Code; the editor must run natively on Windows, macOS, and Linux. It is currently developed for Total War ATTILA but the architecture must be designed in a way that would allow to easily support other Total War games (starting from Rome 2 and ending with Pharaoh Dynasties).

Use RPFM to read game and mod data from packs. Use only the game's shaders. Keep visuals accurate and faithful to the game's rendering; deviations require explicit human permission.

For Total War development and modding, the project enables the `total-war-modding` Claude Code plugin from the
[total-war-modding marketplace](https://github.com/MrJox/total-war-modding) (`.claude/settings.json`); on each machine, run
`/total-war-modding:setup` once so it finds the game and RPFM.

Build with `cargo build -p wce_app` (on Linux, run the CMake configure step from the README once first: it builds DXVK-native and vkd3d-utils). Run tests on demand with `cargo test --workspace`; do not run tests after every change. Leave routine test runs to a human, or run them occasionally after major changes. The gates are Cargo examples (`scripts/gates.sh` runs them). Launch with `cargo run -p wce_app`, or use VS Code's WCE launch configuration. Claude Code skills: `build` (build/test/commit with filtered output) and `scripted-run` (unattended `wce --script` runs). The project enables Claude Code's `rust-analyzer-lsp` plugin (`.claude/settings.json`) for go-to-definition, references and call hierarchy; it needs the binary on each machine: `rustup component add rust-analyzer`.

Use "grill me" technique when a feature implementation request is submitted.

## Working rules

- **Formatting and lints (CI requires both):** only just before committing (never after each change, never while iterating or testing),
  run `cargo fmt --all` and `cargo clippy --workspace --all-features --locked -- -D warnings` (CI's exact command), fix every issue
  clippy reports, and commit the formatted, warning-free result. Fix the code rather than adding `#[allow(...)]`, unless the lint is wrong for the case; then allow it on
  the item, with a comment saying why. CI also lints on Windows, so keep `cfg(windows)` code clippy-clean even though it isn't linted here.

- **Byte-identical round trips are absolute**, unless the user explicitly says otherwise for a case (for example float precision in
  TEd files): a round trip and a minimal edit (only the edited spans change) never regress, BOB equivalence never regresses, unknown
  bytes are preserved, and no parser drops data to pass a gate.
- **Focus:** the user plays games on this machine. Unattended runs (`--script`, `--shot`, `--capture`) are non-activating: keep them
  so, never pass `--foreground` unless the user asks in that session, and end every scripted run with `quit`. Never bring TEd or any
  window in front of a running game on your own; ask. Capture only the editor's own window, never the full screen.
- **TEd:** `assembly_kit/binaries/TEd.AssemblyKit.exe`, run from `assembly_kit/binaries`. Work on scratch copies of kit tiles (the
  tile folder and, if TEd needs it, its `TILES/*.xml` entry in a scratch kit), never on the user's files. Ask the user to run TEd when
  you need clicks or pixels you cannot get safely. Close a TEd you started when done (about 800 MB); never close one the user opened.
- **Do not kill the user's running `wce.exe`** (a link error LNK1168 means one is running): ask them to close it.
- **Where data is read from:** kit-layout data (tiles, the tile database, battle maps, prefabs, vegetation parameters) comes from the first
  source that has it: the projects' kit layout, then the Assembly Kits in the settings' order, then the game's packs as the fallback
  (`wce_tile::sources`). Models and textures keep the game's order (loose folders, then packs). New loaders follow this order.
- **Third-party code:** nothing new (a crate included) without asking; permissive licences only; keep `THIRD_PARTY.md` current.
- **Game content:** never commit game assets or shader binaries. Reverse-engineering notes record formats, behaviour and constants
  (in `docs/re/` and `docs/formats/`), never copied code. Reverse engineering is targeted: black box first (the tools on scratch
  copies, diffs, their outputs as oracles), short spikes only where that does not settle a question.
- **No machine paths in code:** defaults come from the settings and the first-run dialog; test scripts may default to this machine but
  accept environment-variable overrides.
- **UI style:** new UI matches the styled parts of the app, not the older unstyled ones. Before adding a panel, menu, chip or dialog, look
  at how its neighbours (and the recently restyled parts) do the same thing, and reuse their helpers: the shared `gui` wrappers, the
  theme's named colours (`theme::palette()`, `theme::error()` and the rest, never fixed colours), Lucide icons from `icons` in labels, and
  the existing patterns for tooltips, chips and right-click menus. When unsure which part is the reference, ask.
- **Shell:** Bash heredocs mangle backslash escapes, so write code and scripts containing `\n` or `\\` with the file tools.
- **TEd-incompatible tile data:** tiles are saved as `tile.wce` (an XML superset of TEd's format) in the projects folder, never into the
  Assembly Kit. New data TEd doesn't know goes in `wce_*` attributes or `Wce*` elements, with a polyfill in `project_files::to_ted` (Save
  for Assembly Kit).

## Finding things and keeping context small

- **Start from the map:** [docs/README.md](docs/README.md) lists every crate and doc and says which to read for a task. Read the one
  section you need, not whole files.
- **Big files:** don't read a doc or source file over ~40 KB whole. `grep -n` for the symbol or heading, then read that range by offset.
- **Broad searches** ("where is X handled", "which crates touch Y") go to an Explore agent, which returns the answer without the file dumps.
- **Command output:** filter builds, tests and scripted runs (errors only, `head`); never paste whole logs. The `build` and
  `scripted-run` skills have the filters.
- **Docs layout:** a doc describes what the code does *now*. History, investigations and dead ends go in `docs/plans/` or
  `docs/investigations/`. Hard-wrap prose at 135 columns; one topic per `##` section.
- **Progress:** each plan in `docs/plans/` starts with a short **Status** block (date, branch, steps done, next step, harness). Update it at
  the end of a session; that, not agent memory, is where the state of a feature lives.
