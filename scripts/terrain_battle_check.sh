#!/usr/bin/env bash
# A battle map edited in the Terrain tool of wce, scripted, in throw-away settings and projects folders (a few seconds): heights, a climate,
# a battle catchment area and its two deployment zones; saved and exported; then opened again from the project and exported without an edit.
# The kit's own map must be as it was, and both exports must have the same files. A dry launch must name a weather file: the game crashes
# without one, and its playable area must be within the ground the game loads (docs/re/battle_xml.md).
# KNOWN (docs/plans/terrain_battle_finish.md, Phase 3): the normal chunks of the edit are not exported after a reopen. Told of, not a
# failure, until that is fixed.
#   scripts/terrain_battle_check.sh [out dir]        Environment: WCE_BIN (default target/release, or $CARGO_TARGET_DIR/release), WCE_GAME
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/scripts/lib.sh"
OUT="${1:-$ROOT/build/terrain_battle_check}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
BIN="${WCE_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release}"
MAP=settlement_western_city_a_small
KIT=""
for k in "$GAME/assembly_kit_battle_tilemap" "$GAME/assembly_kit"; do
    [ -d "$k/raw_data/terrain/battles/$MAP" ] && { KIT="$k/raw_data/terrain/battles/$MAP"; break; }
done
[ -n "$KIT" ] || { echo "no kit map $MAP under '$GAME' (set WCE_GAME)"; exit 1; }
bad=0
fail() { echo "FAILED: $*"; bad=1; }
digest() { (cd "$1" && find . -type f -exec sha256sum {} + | sort -k2); }

dir="$OUT/run"; rm -rf "$dir"; mkdir -p "$dir/settings"
cp "$SETTINGS_SRC/settings.toml" "$dir/settings/" 2>/dev/null
no_mod_packs "$dir/settings/settings.toml"
digest "$KIT" > "$OUT/kit_before.txt"

step() { # step <name>: runs the script on stdin, which must end well
    cat > "$dir/$1.txt"
    WCE_SETTINGS_DIR="$(winpath "$dir/settings")" WCE_PROJECTS="$(winpath "$dir/projects")" \
        wce_timeout 100 "$BIN/wce$EXE" --tool terrain --script "$(winpath "$dir/$1.txt")" < /dev/null > "$dir/$1.log" 2>&1
    local rc=$?
    [ $rc = 0 ] || { fail "$1: exit $rc"; tail -5 "$dir/$1.log"; }
}

step edit <<S
terrain_start $MAP
terrain_wait 60
terrain_paint raise 40 40 60 5
terrain_cells climate brush 30 30 3 255 0 0
terrain_refill_wait 40
terrain_terry bca 0 0
terrain_terry zone -500 -500 -500 500 -100 500
terrain_terry zone 500 -500 500 500 100 500
save
terrain_export "$(mixpath "$dir/first")" --wait
quit
S
step reopen <<S
terrain_start $MAP
terrain_wait 60
terrain_export "$(mixpath "$dir/second")" --wait
terrain_launch --dry-run
quit
S

digest "$KIT" > "$OUT/kit_after.txt"
cmp -s "$OUT/kit_before.txt" "$OUT/kit_after.txt" || fail "the kit's map changed"
xml="$(find "$dir/projects" -name dry_wce_launch.xml | head -1)"
grep -q "<environment_key>..*</environment_key>" "$xml" 2>/dev/null || fail "the launch names no weather file"
area="$(grep -o 'playable_area dimension="[0-9]*' "$xml" 2>/dev/null | grep -o '[0-9]*$')"
[ "${area:-9999}" -le 2048 ] || fail "the launch's playable area (${area:-none}) is larger than the 2048 units of ground the game loads"
a="$dir/first/terrain/battles/$MAP"; b="$dir/second/terrain/battles/$MAP"
if [ -d "$a" ] && [ -d "$b" ]; then
    digest "$a" > "$OUT/first.txt"; digest "$b" > "$OUT/second.txt"
    [ -f "$a/deployment/deployment_0000.xml" ] || fail "no deployment file of the area's zones"
    if diff <(grep -v '/normals/' "$OUT/first.txt") <(grep -v '/normals/' "$OUT/second.txt") > "$OUT/diff.txt"; then
        echo "exported the same after a reopen: $(grep -vc '/normals/' "$OUT/first.txt") files"
    else
        fail "the export after a reopen differs"; head -20 "$OUT/diff.txt"
    fi
    cmp -s <(grep '/normals/' "$OUT/first.txt") <(grep '/normals/' "$OUT/second.txt") \
        || echo "known: normal chunks $(grep -c '/normals/' "$OUT/first.txt") before the reopen, $(grep -c '/normals/' "$OUT/second.txt") after"
else
    fail "an export is missing"
fi
exit $bad
