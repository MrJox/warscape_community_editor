#!/usr/bin/env bash
# Launch in game's dialog in the Terrain tool of wce, scripted, in throw-away settings and projects folders (under a minute; the game is
# never started: dry runs). At three battle areas of the kit's main battle map the dialog opens with the area's own type, its setup is
# kept for that area alone, and the battle's XML has what the dialog says: the armies, and the weather, which is the setup's file, else
# the view's, else the climate's summer day, with the season and the time of day the file is for.
#   scripts/terrain_launch_check.sh [out dir]        Environment: WCE_BIN (default target/release, or $CARGO_TARGET_DIR/release), WCE_GAME
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/scripts/lib.sh"
OUT="${1:-$ROOT/build/terrain_launch_check}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
BIN="${WCE_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release}"
MAP=main_attila_map
[ -f "$GAME/assembly_kit/raw_data/terrain/battles/$MAP/tile_map.png" ] || { echo "no kit map $MAP under '$GAME' (set WCE_GAME)"; exit 1; }
bad=0
fail() { echo "FAILED: $*"; bad=1; }

# The same folder each time: the export is written over the last one's. What an earlier run kept goes.
dir="$OUT/run"; KEPT="$dir/projects/launch/attila/battles/$MAP"; mkdir -p "$dir/settings" "$KEPT"
rm -f "$KEPT"/*.toml "$dir"/*.xml "$dir"/*.log "$dir/projects/build/dry_wce_launch.xml"
cp "$SETTINGS_SRC/settings.toml" "$dir/settings/" 2>/dev/null
no_mod_packs "$dir/settings/settings.toml"
SIEGE=14a304ff63cd275; LAND=140532c302f8fd6; RIVER=14a305002e8db53
NIGHT=weather/rome_med/default/land/night/dry/night_med_1.environment

run() { # run <name>: the script on stdin, which must end well
    cat > "$dir/$1.txt"
    WCE_SETTINGS_DIR="$(winpath "$dir/settings")" WCE_PROJECTS="$(winpath "$dir/projects")" \
        wce_timeout 100 "$BIN/wce$EXE" --tool terrain --script "$(winpath "$dir/$1.txt")" < /dev/null > "$dir/$1.log" 2>&1
    local rc=$?
    [ $rc = 0 ] || { fail "$1: exit $rc"; grep "^\[error\]" "$dir/$1.log" | tail -3; }
}
XML="$(winpath "$dir/projects")/build/dry_wce_launch.xml"

run siege <<S
terrain_start $MAP
terrain_wait 90
terrain_launch_dialog open $SIEGE
terrain_launch_dialog problems
terrain_launch_dialog army add attackers
terrain_launch_dialog launch --dry-run
quit
S
cp "$XML" "$dir/siege.xml" 2>/dev/null || fail "no battle for the siege"
run view <<S
terrain_start $MAP
terrain_wait 90
terrain_weather $NIGHT
terrain_launch_dialog open $LAND
terrain_launch_dialog show
terrain_launch_dialog launch --dry-run
quit
S
cp "$XML" "$dir/view.xml" 2>/dev/null || fail "no battle in the view's weather"
run kept <<S
terrain_start $MAP
terrain_wait 90
terrain_weather $NIGHT
terrain_launch_dialog open $RIVER
terrain_launch_dialog show
terrain_launch_dialog close
terrain_launch_dialog open $SIEGE
terrain_launch_dialog show
terrain_launch_dialog weather environment weather/rome_med/default/land/day/dry/day_med_2.environment
terrain_launch_dialog launch --dry-run
quit
S
cp "$XML" "$dir/kept.xml" 2>/dev/null || fail "no battle in the setup's weather"

# A case of the settlements' battle tiles: the groups the campaign asks for, before the escalation; its line changed and saved, the map
# is exported again though it has no edit.
run case <<S
terrain_start $MAP
terrain_wait 90
terrain_upgrades try att_reg_italia_fiorentia att_sub_cult_roman_west 4
terrain_launch_dialog launch --dry-run
terrain_upgrades change att_reg_italia_fiorentia att_sub_cult_roman_west 4 people settlement_western_cities\\western_city_a\\small
terrain_upgrades save
terrain_upgrades try att_reg_italia_fiorentia att_sub_cult_roman_west 4
terrain_launch_dialog launch --dry-run
quit
S
cp "$XML" "$dir/case.xml" 2>/dev/null || fail "no battle for a settlement's case"

has() { grep -q "$2" "$dir/$1" || fail "$1 has no $2"; }
hasnt() { grep -q "$2" "$dir/$1" && fail "$1 has $2"; }
armies() { [ "$(grep -c "<army>" "$dir/$1")" = "$2" ] || fail "$1: $(grep -c "<army>" "$dir/$1") armies, not $2"; }
has siege.log "problems -> no problems"
has siege.xml "settlement_standard"; has siege.xml "<season>Summer<"; has siege.xml "<time_of_day>day<"; armies siege.xml 3
has view.log '^battle = "land_normal"'
has view.xml "$NIGHT"; has view.xml "<time_of_day>night<"; has view.xml "land_normal"; armies view.xml 2
has kept.log '^battle = "land_bridge"'; has kept.log '^battle = "settlement_standard"'
has kept.xml "day_med_2.environment"; has kept.xml "<time_of_day>day<"; hasnt kept.xml "$NIGHT"; armies kept.xml 3
[ "$(ls "$KEPT" | wc -l)" = 3 ] || fail "the setups kept: $(ls "$KEPT" | tr '\n' ' ')"

groups="$(grep -o "<tile_upgrade>[^<]*" "$dir/case.xml" | sed 's/.*>//' | tr '\n' ' ')"
case "$groups" in
    "level2_att_sub_cult_roman_west level2_att_cult_roman att_cult_roman escalation"[0-9]" ") ;;
    *) fail "the groups of a settlement's case: $groups" ;;
esac
[ "$(grep -c "\[info\] terrain_launch_dialog launch --dry-run -> exported" "$dir/case.log")" = 2 ] \
    || fail "the map is not exported again with a changed tile_upgrades.xml"
[ -n "$(find "$dir/projects/build/terrain_export" -name tile_upgrades.xml)" ] || fail "the case's tile_upgrades.xml is not in its export"

[ $bad = 0 ] && echo "terrain_launch_check: all well"
exit $bad
