---
name: build
description: Build, test, format and commit in this workspace without flooding the context or the disk. Use before running cargo build/test/clippy, before committing, and when building in a worktree or another checkout.
---

# Building and testing

## Build

- `cargo build -p wce_app` (Linux: the README's CMake configure step must have run once, for DXVK-native and vkd3d-utils).
- Use `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=line-tables-only` (environment only). Full debug info for the app, several test
  binaries and clippy has filled ~20 GB before. Check `df -h ~` before a big build.
- **Filter the output**: `cargo build -p wce_app 2>&1 | grep -E '^(error|warning)' -A 6 | head -80`. On success, report only the last line.
- A worktree or another checkout can't find DXVK-native: set `WCE_DEPS_PREFIX=<main checkout>/build/_deps/prefix`.
- `rpfm_lib` is a git dependency on rpfm's `develop` branch; pick up new commits with `cargo update -p rpfm_lib`. Bugs found in rpfm_lib
  go on PLAN.md's "Fixes to port to rpfm_lib" list and get a workaround here; they aren't fixed on the spot.

## Tests

- Don't run tests after every change. Run only the changed crates' tests (`cargo test -p <crate>`), one `cargo test` at a time, and only
  after major changes or when asked. `cargo test --workspace` is for the user or for the end of a plan.
- Show failures only: `cargo test -p <crate> 2>&1 | grep -E '^(test .* FAILED|failures:|---- |thread .* panicked)' -A 4 | head -80`.
- Gates are Cargo examples, run by `scripts/gates.sh`. Corpus-wide checks only when a plan is done; mid-plan, use a few tiles (`--filter`).
## Commit (mandatory steps; CI fails without 2 and 3)

Steps 2 and 3 belong here only: never run `cargo fmt` or clippy after a change, while iterating, testing or reporting; only just before a
commit (user, 2026-12-05: it wastes a lot of time).

1. `git branch --show-current`: never commit on `master`. Use one branch per feature; a follow-up of the current task stays on its branch.
2. `cargo fmt --all`.
3. Clippy with CI's exact command, keeping the disk-safe environment and showing only the findings:
   `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo clippy --workspace --all-features --locked -- -D warnings 2>&1 | grep -E '^(error|warning)' -A 8 | head -120`
   Fix every finding in the code (no blanket `#[allow]`; an item-level allow needs a comment saying why), then rerun until clean, and
   run `cargo fmt --all` again if the fixes changed code.
4. Commit the formatted, clippy-clean result. Commits are GPG-signed. If signing fails, see the user's memory on the signing fallback;
   don't commit unsigned.
