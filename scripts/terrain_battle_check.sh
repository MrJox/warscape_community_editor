#!/usr/bin/env bash
# A battle map edited in the Terrain tool of wce, scripted, in throw-away settings and projects folders (a few seconds): heights, a climate,
# a battle catchment area and its two deployment zones; saved and exported; then opened again from the project and exported without an edit.
# The kit's own map must be as it was, and both exports must have the same files. A dry launch must name a weather file: the game crashes
# without one, and its playable area must be within the ground the game loads (docs/re/battle_xml.md).
# The same two edits of the heights, in one session and with a save and a reopen between them, must also export the same normal chunks.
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
terrain_paint raise 40 40 240 5
terrain_cells climate brush 30 30 3 255 0 0
terrain_refill_wait 40
terrain_terry bca 0 0
terrain_terry zone -500 -500 -500 500 -100 500
terrain_terry zone 500 -500 500 500 100 500
save
terrain_export "$(mixpath "$dir/first")" --wait
terrain_paint raise 60 60 160 5
terrain_export "$(mixpath "$dir/both")" --wait
quit
S
step reopen <<S
terrain_start $MAP
terrain_wait 60
terrain_export "$(mixpath "$dir/second")" --wait
terrain_launch --dry-run
terrain_paint raise 60 60 160 5
save
terrain_export "$(mixpath "$dir/apart")" --wait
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
    grep -q '/normals/' "$OUT/first.txt" || fail "no normal chunks of the edited heights"
    if diff "$OUT/first.txt" "$OUT/second.txt" > "$OUT/diff.txt"; then
        echo "exported the same after a reopen: $(wc -l < "$OUT/first.txt") files, $(grep -c '/normals/' "$OUT/first.txt") of them normals"
    else
        fail "the export after a reopen differs"; head -20 "$OUT/diff.txt"
    fi
else
    fail "an export is missing"
fi
digest "$dir/both/terrain/battles/$MAP" > "$OUT/both.txt"; digest "$dir/apart/terrain/battles/$MAP" > "$OUT/apart.txt"
if [ -s "$OUT/both.txt" ] && diff "$OUT/both.txt" "$OUT/apart.txt" > "$OUT/diff2.txt"; then
    echo "two edits export the same with a save and a reopen between them"
else
    fail "two edits export otherwise with a save and a reopen between them"; head -20 "$OUT/diff2.txt"
fi
exit $bad
