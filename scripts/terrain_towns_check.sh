#!/usr/bin/env bash
# The campaign's settlements on its battle map in the Terrain tool of wce, scripted, in throw-away settings and projects folders (under
# two minutes, most of it the campaign map's first fill): on the campaign map a town is moved, one deleted and one made, and saved; the
# battle map opened after tells them from the game's, says which has no tile, and its checks find what each lacks; then their tiles are
# put, moved and taken away, with their battle areas, and nothing is left to find; undone, all is found again. Without a project they
# are the game's, each with its tile.
#   scripts/terrain_towns_check.sh [out dir]        Environment: WCE_BIN (default target/release, or $CARGO_TARGET_DIR/release), WCE_GAME
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/scripts/lib.sh"
OUT="${1:-$ROOT/build/terrain_towns_check}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
BIN="${WCE_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release}"
MAP=main_attila_map
[ -f "$GAME/assembly_kit/raw_data/terrain/campaigns/$MAP/tile_map.png" ] || { echo "no kit campaign map $MAP under '$GAME' (set WCE_GAME)"; exit 1; }
bad=0
fail() { echo "FAILED: $*"; bad=1; }

dir="$OUT/run"; rm -rf "$dir"
for part in plain edited; do
    mkdir -p "$dir/$part/settings"
    cp "$SETTINGS_SRC/settings.toml" "$dir/$part/settings/" 2>/dev/null
    no_mod_packs "$dir/$part/settings/settings.toml"
done

step() { # step <name> <plain | edited>: runs the script on stdin in those folders, which must end well
    cat > "$dir/$1.txt"
    WCE_SETTINGS_DIR="$(winpath "$dir/$2/settings")" WCE_PROJECTS="$(winpath "$dir/$2/projects")" \
        wce_timeout 200 "$BIN/wce$EXE" --tool terrain --script "$(winpath "$dir/$1.txt")" < /dev/null > "$dir/$1.log" 2>&1
    local rc=$?
    [ $rc = 0 ] || { echo "$1: exit $rc"; tail -5 "$dir/$1.log"; } > "$dir/$1.failed"
}
has() { grep -q "$2" "$dir/$1.log" || fail "$1: $3"; }

step game plain <<S &
terrain_start $MAP
terrain_wait 90
terrain_battle_towns
quit
S
step campaign edited <<S
terrain_view 1000 2 4 8
terrain_start campaigns/$MAP
terrain_wait 180
terrain_campaign_start
frames 5
terrain_settlement wait
terrain_settlement move att_reg_germano_sarmatia_palteskja town 545 616
terrain_settlement delete att_reg_italia_neapolis
terrain_settlement create 292 566
terrain_settlement wait
save
quit
S
step battle edited <<S
terrain_start $MAP
terrain_wait 90
terrain_battle_towns
terrain_validate
terrain_battle_town_put att_reg_frisia_new_settlement
terrain_battle_town_put att_reg_germano_sarmatia_palteskja
terrain_battle_town_put att_reg_italia_neapolis
terrain_validate
undo
undo
undo
undo
undo
undo
terrain_refill_wait
terrain_battle_towns
terrain_validate
quit
S

wait
for f in "$dir"/*.failed; do [ -f "$f" ] && fail "$(cat "$f")"; done

has game "terrain_battle_towns -> 186 settlements of $MAP, none changed" "not the game's settlements"
[ "$(grep -c "^.*(att_reg_.* at [0-9.]*, [0-9.]*: " "$dir/game.log")" = 0 ] || fail "game: a settlement without a tile"
has battle "186 settlements of $MAP, 1 made, 1 moved, 1 deleted" "not the project's settlements"
has battle "att_reg_frisia_new_settlement) at .*: no tile; made in the project" "the new town is not told"
has battle "^Error: .*att_reg_frisia_new_settlement) at cell .* no settlement tile is painted there" "the new town's missing tile is not found"
has battle "^Warning: .*palteskja) was moved in the project" "the moved town is not found"
has battle "^Warning: .*neapolis) is deleted in the project" "the deleted town's areas are not found"
has battle "terrain_validate -> 1 error, 2 warnings (" "other findings"
has battle "_new_settlement -> .*: nordic_city_[ab], minor at cell 584, 310; .* new, " "the new town's tile is not put"
has battle "palteskja -> .*: nordic_city_a, small at cell 1092, 207; .* new, " "the moved town's tile is not moved to it"
has battle "neapolis -> .*'s tile taken away.* 0 new, 0 changed, [1-9][0-9]* removed" "the deleted town's tile is not taken away"
[ "$(grep -c "terrain_validate -> 1 error, 2 warnings (" "$dir/battle.log")" = 2 ] || fail "battle: undone, not as it was"
# (The shore painted where Neapolis's port was is still at the ports' height: the one thing left, for Bed the tiles.)
has battle "terrain_validate -> 0 errors, 1 warning (" "something is left to find once the tiles are put"
has battle "^Warning: 4 coast tiles aren't at the beaches' height (the worst by 1.7 m at 651, 710)" "the taken port's shore is not found"
[ $bad = 0 ] && echo "passed: a town made, one moved and one deleted on the campaign map told on the battle map, and their tiles put"
exit $bad
