#!/usr/bin/env bash
# Asset import in wce.exe, scripted, in throw-away settings and projects folders. The first run imports a texture (the mounted game files
# have it at once), another by the name of one of the game's (it says so), and a broken one (refused, the script goes on). Then the
# source changes, and the second run imports what changed again and deletes it. Checks that the bytes the editor reads follow, and that
# nothing is left. Then the same as with the mouse; WCE_BUILDING_CS2=<a building's .cs2> adds a drop on a tile,
# WCE_PART_CS2=<a helmet's .cs2, for the skeleton of men> one on a soldier.
# (The importer itself: `cargo test -p wce_import` and its example import_check.)
#   scripts/import_check.sh [out dir]        Environment: WCE_BIN (default target/release, or $CARGO_TARGET_DIR/release), WCE_GAME
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/scripts/lib.sh"
OUT="${1:-$ROOT/build/import_check}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
BIN="${WCE_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release}"
bad=0
fail() { echo "FAILED: $*"; bad=1; }

for d in settings projects work; do rm -rf "${OUT:?}/$d"; mkdir -p "$OUT/$d"; done
rm -f "$OUT"/*.dds "$OUT"/*.log
cp "$SETTINGS_SRC/settings.toml" "$OUT/settings/" 2>/dev/null
no_mod_packs "$OUT/settings/settings.toml"
WORK="$(mixpath "$OUT/work")"; TO="$(mixpath "$OUT")"
WALL=rigidmodels/buildings/textures/wce_wall_diffuse.dds

# tga <file> <red> <green> <blue>: 8 x 8 pixels of one colour
tga() { "$PY" -c "
import sys
r, g, b = map(int, sys.argv[2:])
open(sys.argv[1], 'wb').write(bytes([0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 8, 0, 24, 0]) + bytes([b, g, r]) * 64)" "$@"; }

# run <name>: the script on stdin
run() {
    cat > "$OUT/$1.txt"
    WCE_SETTINGS_DIR="$(winpath "$OUT/settings")" WCE_PROJECTS="$(winpath "$OUT/projects")" \
        wce_timeout 120 "$BIN/wce$EXE" --script "$(winpath "$OUT/$1.txt")" > "$OUT/$1.log" 2>&1
    rc=$?
    echo "$1: exit $rc"
    [ $rc = 0 ] || { bad=1; grep -E "error" "$OUT/$1.log" | head -5; }
}

says() { grep -qF -- "$2" "$OUT/$1.log" && echo "ok: $2" || fail "$1 does not say: $2"; }

tga "$WORK/wce_wall_diffuse.tga" 255 0 0
tga "$WORK/rubble_1_diffuse.tga" 255 0 0
head -c 60 "$OUT/work/wce_wall_diffuse.tga" > "$OUT/work/wce_broken_diffuse.tga"
run first <<S
import "$WORK/wce_wall_diffuse.tga"
game_file $WALL "$TO/first.dds"
import "$WORK/rubble_1_diffuse.tga" for=building
-import "$WORK/wce_broken_diffuse.tga"
imports
quit
S
says first "1 asset imported"
says first "wce_wall_diffuse.tga: up to date"
says first "it replaces the game's own"
says first "0 assets imported, 1 not"

tga "$WORK/wce_wall_diffuse.tga" 0 0 255
run second <<S
imports
reimport changed
game_file $WALL "$TO/second.dds"
delete_import wce_wall_diffuse.tga
delete_import rubble_1_diffuse.tga
-game_file $WALL "$TO/third.dds"
imports
quit
S
says second "source changed: wce_wall_diffuse.tga"
says second "with 1 game file(s)"
says second "nothing was imported"
[ -s "$OUT/first.dds" ] && [ -s "$OUT/second.dds" ] && ! cmp -s "$OUT/first.dds" "$OUT/second.dds" || fail "the game file does not follow its source"
[ ! -e "$OUT/third.dds" ] || fail "a deleted import is still read"
# What the mouse does: a clear file is imported at once and undone, an unclear one opens the dialog, a source that changes is offered.
tga "$WORK/wce_wall_diffuse.tga" 255 0 0
tga "$WORK/wce_odd.tga" 0 255 0
run third <<S
import_files "$WORK/wce_wall_diffuse.tga"
import_wait
import_notice
import_notice undo
imports
import_files "$WORK/wce_odd.tga"
import_wait
import_dialog
import_dialog set role=colour
import_wait
import_dialog import
import_wait
imports
import_dialog open wce_odd.tga
import_wait
import_dialog set max_size=4
import_dialog import
import_wait
import_notice
quit
S
says third "Imported wce_wall_diffuse.tga"
says third "Import undone"
says third "nothing was imported"
says third "its name doesn't say what it is"
says third "wce_odd.tga: up to date"

tga "$WORK/wce_odd.tga" 0 0 255
run fourth <<S
import_wait
import_notice
import_notice reimport
import_wait
imports
delete_import wce_odd.tga
quit
S
says fourth "wce_odd.tga changed since it was imported"
says fourth "wce_odd.tga: up to date"

left="$(find "$OUT/projects/loose" "$OUT/projects/assembly_kit" -type f 2>/dev/null)"
[ -z "$left" ] || fail "left in the project: $left"

if [ -n "${WCE_BUILDING_CS2:-}" ]; then
    cp "$WCE_BUILDING_CS2" "$OUT/work/wce_house.cs2"
    run fifth <<S
tool tile
new_tile wce_import_check 4 4
cam_look 275 18 275 256 6 256
frames 60
drop 500 350 "$WORK/wce_house.cs2"
import_wait
frames 5
assert_selected 1
import_notice undo
frames 5
assert_selected 0
imports
drop 500 350 "$WORK/wce_house.cs2"
import_wait
frames 5
assert_selected 1
undo
frames 5
assert_selected 0
imports
quit
S
    says fifth "Imported and placed wce_house.cs2"
    says fifth "nothing was imported"
    says fifth "wce_house.cs2: up to date"
    rm -rf "${OUT:?}/projects/assembly_kit" "${OUT:?}/projects/loose" "$OUT/project.pack" "$OUT/shared.zip"

    # The project as a mod pack: the tile alone ticked, its building goes along. Then its zip in an empty project, which makes the files.
    run sixth <<S
tool tile
new_tile wce_import_check 4 4
cam_look 275 18 275 256 6 256
frames 60
drop 500 350 "$WORK/wce_house.cs2"
import_wait
frames 5
save
project_pack untick all
project_pack tick wce_import_check
project_pack answer wce_import_check none
project_pack write "$TO/project.pack" overwrite
share_project "$TO/shared.zip"
quit
S
    says sixth "Wrote project.pack"
    says sixth "Taken along, as they are used: wce_house.cs2"
    grep -qa "models_building_tables" "$OUT/project.pack" || fail "the pack lacks the building's rows"
    rm -rf "${OUT:?}/projects/assembly_kit" "${OUT:?}/projects/loose"
    run seventh <<S
tool tile
import_shared "$TO/shared.zip"
frames 600
import_wait
imports
quit
S
    says seventh "Made the game files of wce_house.cs2"
    says seventh "wce_house.cs2: up to date"
    rm -rf "${OUT:?}/projects/assembly_kit" "${OUT:?}/projects/loose"
fi

if [ -n "${WCE_PART_CS2:-}" ]; then
    # Dropped on a soldier's helmet: worn at once, and taken along with the definition that has it.
    cp "$WCE_PART_CS2" "$OUT/work/wce_helm.cs2"
    LEGIO=att_rom_legio_comitatenses_west.variantmeshdefinition
    run eighth <<S
tool unit
open variantmeshes/variantmeshdefinitions/$LEGIO
frames 100
unit_ready
unit_play - 0
frames 60
drop 420 250 "$WORK/wce_helm.cs2"
import_wait
frames 30
unit_summary
import_notice undo
frames 30
unit_summary
drop 420 250 "$WORK/wce_helm.cs2"
import_wait
frames 30
save
imports
project_pack untick all
project_pack tick $LEGIO
project_pack write "$TO/unit.pack" overwrite
quit
S
    says eighth "Imported wce_helm.cs2, and the unit wears it"
    [ "$(grep unit_summary "$OUT/eighth.log" | grep -c wce_helm.rigid_model_v2)" = 1 ] || fail "worn after the drop, and not after its undo"
    says eighth "wce_helm.cs2: up to date"
    says eighth "Taken along, as they are used: wce_helm.cs2"
    rm -rf "${OUT:?}/projects/assembly_kit" "${OUT:?}/projects/loose" "$OUT/unit.pack"
fi

[ $bad = 0 ] && echo "import_check: ok" || echo "import_check: FAILED"
exit $bad
