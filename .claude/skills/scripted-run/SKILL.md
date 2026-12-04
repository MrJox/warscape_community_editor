---
name: scripted-run
description: Run the editor unattended (`wce --script`, `--shot`, `--capture`) to check a change, take screenshots or reproduce a bug. Use before launching wce for any check, writing a `.txt` command script, or when a scripted run hangs or a shot looks wrong.
---

# Scripted editor runs

Command language and flags: `docs/editor.md`, "Command line" (`--tool`, `--open`, `--cmd`, `--script`, `--frames`, `--shot`,
`--capture`). Existing scripts to copy from: `scripts/*.txt` (`tile_*.txt`, `weather_smoke.txt`, ...), runners `scripts/*_check.sh` and
`scripts/lib.sh`.

## Rules

- **Never steal focus.** The user may be playing. Scripted runs are non-activating; never pass `--foreground` (or set
  `WCE_FOREGROUND=1`) unless the user asked in this session. Capture only the editor's window.
- **End every script with `quit`.**
- **Wrap the run in `timeout -s KILL <seconds>`**: a hung run ignores SIGTERM. Kill only your own runs, by PID, never the user's `wce`.
- **Isolate state:** point `WCE_SETTINGS_DIR` and `WCE_PROJECTS` at scratch copies; never open or save the user's own tiles or settings.
- **Filter the log** so it doesn't flood the context: `2>&1 | grep -v '^info: \|^warn: ' | grep -v '^\s*$'`, or grep for what you're
  checking.
- **Build once** (`cargo build -p wce_app`) and run `target/debug/wce` directly; don't `cargo run` once per script.

## Gotchas

- `shot <png>` captures at the end of the frame, **after the next command has already run**. Put `frames 5` (or more) after every `shot`
  before changing state, or the shot shows the next state.
- If a run freezes after the tile opens (every thread on a futex, `frames N` / `quit` never reached): the swapchain presents with FIFO and
  stalls while the display is blanked or locked. Check with master's binary on a trivial open-and-quit script; if it hangs too, stop app
  checks until the user is back.
- Look at the shot before concluding anything: open the PNG with the Read tool and compare it with a reference shot from the same camera.

## Minimal runner

```bash
OUT=<scratch>/out; mkdir -p "$OUT"
WCE_SETTINGS_DIR=<scratch>/settings WCE_PROJECTS=<scratch>/projects timeout -s KILL 300 \
  target/debug/wce --tool tile --script <scratch>/check.txt </dev/null 2>&1 | grep -v '^info: \|^warn: '
```
