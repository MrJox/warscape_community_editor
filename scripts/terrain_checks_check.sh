#!/usr/bin/env bash
# The checks of the kit's main battle map in the Terrain tool of wce, scripted, in throw-away settings and projects folders (under a
# minute): unedited it has nothing but the game's own findings; a settlement's battle area deleted (a custom battle stands on it too),
# an ambush area moved off its tile and a settlement's tile painted away are found, each alone, and are found again, the game's own
# still apart, when the saved map is opened. The settlements' tiles by owner and level (tile_upgrades.xml) are the game's; one changed is
# in the project's own copy, the other lines byte for byte the packs' (a line added and taken out, a culture copied and undone), and is
# exported with the map.
#   scripts/terrain_checks_check.sh [out dir]        Environment: WCE_BIN (default target/release, or $CARGO_TARGET_DIR/release), WCE_GAME
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/scripts/lib.sh"
OUT="${1:-$ROOT/build/terrain_checks_check}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
BIN="${WCE_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release}"
MAP=main_attila_map
[ -f "$GAME/assembly_kit/raw_data/terrain/battles/$MAP/tile_map.png" ] || { echo "no kit map $MAP under '$GAME' (set WCE_GAME)"; exit 1; }
bad=0
fail() { echo "FAILED: $*"; bad=1; }

dir="$OUT/run"; rm -rf "$dir"; mkdir -p "$dir/settings"
cp "$SETTINGS_SRC/settings.toml" "$dir/settings/" 2>/dev/null
no_mod_packs "$dir/settings/settings.toml"

step() { # step <name>: runs the script on stdin, which must end well
    cat > "$dir/$1.txt"
    WCE_SETTINGS_DIR="$(winpath "$dir/settings")" WCE_PROJECTS="$(winpath "$dir/projects")" \
        wce_timeout 100 "$BIN/wce$EXE" --tool terrain --script "$(winpath "$dir/$1.txt")" < /dev/null > "$dir/$1.log" 2>&1
    local rc=$?
    [ $rc = 0 ] || { fail "$1: exit $rc"; tail -5 "$dir/$1.log"; }
}
counts() { grep -o "terrain_validate -> [0-9]* errors\?, [0-9]* warnings\? ([0-9]* more" "$dir/$1.log" | sed 's/.*-> //'; }

step edit <<S
terrain_start $MAP
terrain_wait 90
terrain_validate
terrain_terry delete 14a304ffeaed86f
terrain_validate
terrain_terry move 14a304feba9ca0b 512 0
terrain_validate
terrain_cells tile_map rect 1060 196 1084 220 0 0 0
terrain_refill_wait 60
terrain_validate
save
quit
S
TILE='settlement_western_cities\western_city_a\small'
step reopen <<S
terrain_start $MAP
terrain_wait 90
terrain_validate
terrain_upgrades
terrain_upgrades missing
terrain_upgrades change att_reg_italia_fiorentia att_sub_cult_roman_west 4 people $TILE
terrain_upgrades line road add roads_stone roads
terrain_upgrades line road 2 drop
terrain_upgrades culture att_cult_roman att_cult_nomadic add
terrain_upgrades undo
terrain_upgrades save
terrain_export $(winpath "$dir/out") --wait
terrain_upgrades game
terrain_upgrades save
quit
S

grep -q "terrain_upgrades -> .*: 185 settlements, 9 peoples, 6660 cases on 68 tiles; 0 errors, 13 warnings; \[\]" "$dir/reopen.log" \
    || fail "the settlements' tiles by owner and level: $(grep -o "terrain_upgrades -> .*" "$dir/reopen.log")"
grep -q "terrain_upgrades missing -> nothing is missing" "$dir/reopen.log" || fail "lines missing in the game's own file"
edited="$dir/out/terrain/tiles/battle/tile_upgrades.xml"
packs="$(find "$dir/projects" -name tile_upgrades.xml)"
{ [ -f "$edited" ] && [ -f "$packs" ]; } || fail "the project's tile_upgrades.xml is not saved or not exported"
lines="$(diff "$packs" "$edited" | grep -c '^[<>]')"
{ [ "$lines" -ge 1 ] && [ "$lines" -le 3 ]; } || fail "a settlement's tile changed: $lines lines of tile_upgrades.xml differ"
diff "$packs" "$edited" | grep -qF "dst='terrain\\tiles\\battle\\$TILE'" || fail "the changed line does not lead to the tile"
own="$(counts edit | head -1 | sed 's/.*(\([0-9]*\) more/\1/')"
[ "$(counts edit | sed -n 1p)" = "0 errors, 0 warnings (${own:-none} more" ] || fail "the unedited map: $(counts edit | sed -n 1p)"
[ "$(counts edit | sed -n 2p)" = "2 errors, 0 warnings ($own more" ] || fail "a battle area deleted: $(counts edit | sed -n 2p)"
[ "$(counts edit | sed -n 3p)" = "2 errors, 1 warning ($own more" ] || fail "a battle area moved: $(counts edit | sed -n 3p)"
last() { tac "$dir/$1.log" | sed '/terrain_validate ->/q' | grep "^Error:\|^Warning:" | sort; }   # the last check's
last edit > "$dir/edit.found"; last reopen > "$dir/reopen.found"
grep -q "^Error: .* has no settlement_standard area" "$dir/edit.found" || fail "the deleted battle area is not found"
grep -q "^Error: the custom battle att_nordic_city_a " "$dir/edit.found" || fail "the deleted battle area's custom battle is not found"
grep -q "^Warning: BCA 00025 (land_ambush) .* no tile there makes" "$dir/edit.found" || fail "the moved battle area is not found"
grep -q "^Error: .* no settlement tile is painted there" "$dir/edit.found" || fail "the settlement's missing tile is not found"
cmp -s "$dir/edit.found" "$dir/reopen.found" || { fail "opened again, other findings"; diff "$dir/edit.found" "$dir/reopen.found" | head; }
rm -rf "$dir/out"   # (300 MB)
[ $bad = 0 ] && echo "passed: $(wc -l < "$dir/edit.found") findings, $own of the game's own apart"
exit $bad
