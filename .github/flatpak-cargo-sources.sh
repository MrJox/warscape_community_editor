#!/usr/bin/env bash
# CI: makes packaging/flatpak/cargo-sources.json from Cargo.lock with flatpak-builder-tools' generator (a pinned commit), in a venv.
set -euo pipefail

TOOLS_COMMIT=9d86d336a39b9af38b86f114b6ce5820fe260f91
venv="${RUNNER_TEMP:-/tmp}/flatpak-cargo-generator"
python3 -m venv "$venv"
"$venv/bin/pip" install --quiet aiohttp tomlkit
curl -sSfL -o "$venv/flatpak-cargo-generator.py" \
    "https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/${TOOLS_COMMIT}/cargo/flatpak-cargo-generator.py"
"$venv/bin/python" "$venv/flatpak-cargo-generator.py" Cargo.lock -o packaging/flatpak/cargo-sources.json

# The git crates without their submodules: flatpak-builder clones a git source's submodules, ignoring `update = "none"`, and rpfm's
# (schemas, old AK files) have SSH URLs that the build machine cannot reach. Cargo builds offline from the checkout and needs none of them.
"$venv/bin/python" - packaging/flatpak/cargo-sources.json <<'PY'
import json, sys
path = sys.argv[1]
with open(path) as f:
    sources = json.load(f)
for source in sources:
    if source.get("type") == "git":
        source["disable-submodules"] = True
with open(path, "w") as f:
    json.dump(sources, f, indent=4)
PY
