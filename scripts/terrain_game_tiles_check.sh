#!/usr/bin/env bash
# The kit's main battle map in the Terrain tool of wce, scripted, in throw-away settings and projects folders (about a minute, two at a time): it opens
# with the game's own placements, painted cells change the tiles at them alone, the saved map exports the same when it is opened again,
# and with every tile chosen again as BOB does it stays BOB's when it is opened again.
#   scripts/terrain_game_tiles_check.sh [out dir]    Environment: WCE_BIN (default target/release, or $CARGO_TARGET_DIR/release), WCE_GAME
# Needs the example tile_map_compare: cargo build --release -p wce_tile --example tile_map_compare
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/scripts/lib.sh"
OUT="${1:-$ROOT/build/terrain_game_tiles_check}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
BIN="${WCE_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release}"
MAP=main_attila_map
KIT="$GAME/assembly_kit/raw_data/terrain/battles/$MAP"
COMPARE="$BIN/examples/tile_map_compare$EXE"
[ -f "$KIT/tile_map.png" ] || { echo "no $KIT (set WCE_GAME)"; exit 1; }
[ -x "$COMPARE" ] || { echo "no $COMPARE (see above)"; exit 1; }
bad=0
fail() { echo "FAILED: $*"; bad=1; }

dir="$OUT/run"; rm -rf "$dir"
for part in painted bobs; do
    mkdir -p "$dir/$part/settings"
    cp "$SETTINGS_SRC/settings.toml" "$dir/$part/settings/" 2>/dev/null
    no_mod_packs "$dir/$part/settings/settings.toml"
done

step() { # step <painted | bobs> <name>: runs the script on stdin in that part's folders; what went wrong goes to <name>.failed
    cat > "$dir/$2.txt"
    WCE_SETTINGS_DIR="$(winpath "$dir/$1/settings")" WCE_PROJECTS="$(winpath "$dir/$1/projects")" \
        wce_timeout 100 "$BIN/wce$EXE" --tool terrain --script "$(winpath "$dir/$2.txt")" < /dev/null > "$dir/$2.log" 2>&1
    local rc=$?
    [ $rc = 0 ] || { echo "$2: exit $rc"; tail -5 "$dir/$2.log"; } > "$dir/$2.failed"
}
opened() { grep "terrain open $MAP: filled" "$dir/$1.log"; }
built() { echo "$dir/$1/terrain/battles/$MAP"; }
other_tiles() { "$COMPARE" "$(built "$1")" "$(built "$2")"; }

painted() {
    step painted edit <<S
terrain_start $MAP
terrain_wait 90
terrain_export "$(mixpath "$dir/plain")" --wait
terrain_cells tile_map brush 1000 700 2 0 0 0
terrain_refill_wait 60
terrain_export "$(mixpath "$dir/edited")" --wait
save
quit
S
    step painted again <<S
terrain_start $MAP
terrain_wait 90
terrain_export "$(mixpath "$dir/again")" --wait
quit
S
}
bobs() {
    step bobs bob <<S
terrain_start $MAP
terrain_wait 90
terrain_refill_bob
terrain_refill_wait 90
save
terrain_export "$(mixpath "$dir/bob")" --wait
quit
S
    step bobs bob_again <<S
terrain_start $MAP
terrain_wait 90
terrain_export "$(mixpath "$dir/bob_again")" --wait
quit
S
}
painted & bobs & wait
for f in "$dir"/*.failed; do [ -s "$f" ] && fail "$(cat "$f")"; done

opened edit | grep -q "the game's placements" || fail "it does not open with the game's placements: $(opened edit)"
said="$(other_tiles plain edited)"
echo "painted 21 cells at 1000, 700: $said"
read -r x0 x1 y0 y1 <<< "$(sed -n 's/.* in \([0-9]*\)\.\.\([0-9]*\) x \([0-9]*\)\.\.\([0-9]*\),.*/\1 \2 \3 \4/p' <<< "$said")"
[ "${x0:-0}" -ge 960 ] && [ "${x1:-9999}" -le 1040 ] && [ "${y0:-0}" -ge 660 ] && [ "${y1:-9999}" -le 740 ] || fail "tiles changed away from the edit"
for f in tile_map.index tile_map.tiles terrain.tile_list; do
    cmp -s "$(built edited)/$f" "$(built again)/$f" || fail "$f differs after a save and a reopen"
    cmp -s "$(built bob)/$f" "$(built bob_again)/$f" || fail "$f of BOB's tiles differs after a save and a reopen"
done
cmp -s "$(built plain)/tile_map.tiles" "$(built bob)/tile_map.tiles" && fail "BOB's tiles are the ones before"
[ $bad = 0 ] && echo "the game's tiles but at the edit, and the same after a reopen; BOB's stay BOB's"
rm -rf "$dir"/{plain,edited,again,bob,bob_again}
exit $bad
