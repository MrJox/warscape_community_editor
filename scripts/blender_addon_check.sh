#!/usr/bin/env bash
# Installs the Total War add-on into throwaway Blender profiles through `wce_updater::blender`: a fresh one, twice, one with an older copy
# from a zip, one with an old-style copy in scripts/addons, an unreachable repository, and beside an open Blender. The user's own profile is never touched.
#   scripts/blender_addon_check.sh <the add-on's zip>
# Needs a Blender (WCE_BLENDER, else the newest one found) and python. Serves the zip from 127.0.0.1.
set -uo pipefail
cd "$(dirname "$0")/.."

zip="${1:?usage: scripts/blender_addon_check.sh <the add-on zip>}"
exe=target/debug/examples/blender_addon
cargo build -q -p wce_updater --example blender_addon || exit 1
py="$(command -v python3 || command -v python)"
"$py" -c '' 2>/dev/null || py=python
out="$(mktemp -d)"
command -v cygpath >/dev/null && out="$(cygpath -m "$out")"
port="${WCE_CHECK_PORT:-8791}"
blender="${WCE_BLENDER:-$("$exe" | tr -d '\r' | awk -F'\t' '/^Blender /{print $2; exit}')}"
[ -n "$blender" ] || { echo "no Blender found"; exit 1; }
export WCE_BLENDER="$blender"

mkdir -p "$out/repo"
cp "$zip" "$out/repo/"
"$blender" --factory-startup --command extension server-generate --repo-dir "$out/repo" >/dev/null 2>&1
"$py" -m http.server "$port" --bind 127.0.0.1 --directory "$out/repo" >/dev/null 2>&1 &
server=$!
trap 'kill $server 2>/dev/null; rm -rf "$out"' EXIT
sleep 1

# The add-on as an older version: a zip for Blender's install from a file, and its folder.
"$py" - "$zip" "$out" <<'PY'
import re, sys, zipfile
src, out = sys.argv[1:]
with zipfile.ZipFile(src) as a, zipfile.ZipFile(f"{out}/older.zip", "w") as b:
    for n in a.namelist():
        data = a.read(n)
        if n.endswith("blender_manifest.toml"):
            data = re.sub(rb'(?m)^version = ".*"', b'version = "0.9.0"', data)
        b.writestr(n, data)
        if not n.endswith("/"):
            import os
            rel = n.split("total_war_cs2_addon/", 1)[-1]
            p = f"{out}/legacy/scripts/addons/total_war_cs2_addon/{rel}"
            os.makedirs(os.path.dirname(p), exist_ok=True)
            open(p, "wb").write(data)
PY

cat > "$out/show.py" <<'PY'
import bpy
p = bpy.context.preferences
print("ENABLED", sorted(a.module for a in p.addons if "total_war" in a.module))
print("REPOS", sum("127.0.0.1" in r.remote_url for r in p.extensions.repos), all(r.use_sync_on_startup for r in p.extensions.repos if r.remote_url))
print("ONLINE", p.system.use_online_access)
print("PANELS", any(getattr(c, "bl_category", "") == "Total War" for c in bpy.types.Panel.__subclasses__()))
PY
show() { "$blender" --background --python "$out/show.py" 2>&1 | tr -d '\r' | grep -E '^(ENABLED|REPOS|ONLINE|PANELS)' | tr '\n' ' '; }
install() { "$exe" "${1:-install-beside-open}" 2>&1 | tr -d '\r' | grep -E '^(installed|Error)'; }

expect() { # name, text, patterns...
    local name="$1" text="$2" p
    shift 2
    for p in "$@"; do
        [[ "$text" == *"$p"* ]] || { echo "FAIL $name: no '$p' in: $text"; return; }
    done
    echo "ok   $name"
}

export WCE_BLENDER_REPOSITORY="http://127.0.0.1:$port/index.json"
new="'bl_ext.total_war_cs2_toolkit.total_war_cs2_addon'"
good=("REPOS 1 True" "ONLINE False" "PANELS True")

# The repository in the profile stops answering, as does the one asked for.
update_offline() {
    "$blender" --background --python-expr "import bpy
for r in bpy.context.preferences.extensions.repos:
    if '127.0.0.1' in r.remote_url: r.remote_url = 'http://127.0.0.1:1/index.json'
bpy.ops.wm.save_userpref()" >/dev/null 2>&1
    WCE_BLENDER_REPOSITORY=http://127.0.0.1:1/index.json install
}

fresh() {
    export BLENDER_USER_RESOURCES="$out/fresh"; mkdir -p "$BLENDER_USER_RESOURCES"
    expect "a fresh profile" "$(install) $(show)" "installed " "ENABLED [$new]" "${good[@]}"
    expect "installed twice" "$(install) $(show)" "installed " "ENABLED [$new]" "${good[@]}"
    expect "an update that can't be downloaded is an error" "$(update_offline) $(show)" "Error: " "internet connection" "ENABLED [$new]"
}

from_zip() {
    export BLENDER_USER_RESOURCES="$out/zip"; mkdir -p "$BLENDER_USER_RESOURCES"
    "$blender" --command extension install-file -r user_default -e "$out/older.zip" >/dev/null 2>&1
    expect "no repository: an error, the old copy stays on" "$(WCE_BLENDER_REPOSITORY=http://127.0.0.1:1/index.json install) $(show)" \
        "Error: " "internet connection" "ENABLED ['bl_ext.user_default.total_war_cs2_addon']" "PANELS True"
    expect "over a copy from a zip" "$(install) $(show)" "installed " "ENABLED [$new]" "${good[@]}"
    [ -f "$out/zip/extensions/user_default/total_war_cs2_addon/__init__.py" ] && echo "ok   the zip's copy is kept" || echo "FAIL the zip's copy is gone"
}

legacy() {
    export BLENDER_USER_RESOURCES="$out/legacy"
    "$blender" --background --python-expr \
        "import addon_utils, bpy; addon_utils.enable('total_war_cs2_addon', default_set=True); bpy.ops.wm.save_userpref()" >/dev/null 2>&1
    expect "(an old-style copy is on)" "$(show)" "ENABLED ['total_war_cs2_addon']"
    expect "over an old-style copy" "$(install) $(show)" "installed " "ENABLED [$new]" "${good[@]}"
}

open_blender() {
    export BLENDER_USER_RESOURCES="$out/open"; mkdir -p "$BLENDER_USER_RESOURCES"
    "$blender" --background --python-expr "import time; time.sleep(6)" >/dev/null 2>&1 &
    sleep 1
    expect "refused while Blender is open" "$(install install)" "Blender is open"
    wait $!
}

# Each profile on its own, side by side.
jobs=()
for name in fresh from_zip legacy open_blender; do
    "$name" >"$out/$name.log" 2>&1 &
    jobs+=($!)
done
wait "${jobs[@]}"
cat "$out"/{fresh,from_zip,legacy,open_blender}.log
[ "$(cat "$out"/*.log | grep -c '^ok ')" = 9 ] && ! grep -q '^FAIL' "$out"/*.log
