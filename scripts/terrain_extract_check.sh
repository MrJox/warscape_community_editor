#!/usr/bin/env bash
# A battle map that only a mod's packs have (TDD's by default), opened in the Terrain tool of wce, scripted, in throw-away settings and
# projects folders (about a minute): it is made into a project (attila::from_packs) and exported unedited, every file as the packs have it;
# opened again it is the project's, with its edits; `fresh` makes it again without them; and what the project does not have is not listed as its.
#   scripts/terrain_extract_check.sh [out dir]
#   Environment: WCE_BIN (default target/release, or $CARGO_TARGET_DIR/release), WCE_GAME, WCE_EXTRACT_MAP, and the chosen mods of the settings
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/scripts/lib.sh"
OUT="${1:-$ROOT/build/terrain_extract_check}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
BIN="${WCE_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release}"
MAP="${WCE_EXTRACT_MAP:-rom_third_age_map}"
LS="$BIN/examples/pack_ls$EXE"
[ -x "$LS" ] || { echo "no $LS (cargo build --release -p wce_tile_io --example pack_ls)"; exit 1; }
PACK="$(grep -l "$MAP" "$GAME"/data/*battles*.pack 2>/dev/null | head -1)"
[ -n "$PACK" ] || { echo "skipped: no pack with $MAP under '$GAME/data' (set WCE_EXTRACT_MAP)"; exit 0; }
bad=0
fail() { echo "FAILED: $*"; bad=1; }

dir="$OUT/run"; rm -rf "$dir"; mkdir -p "$dir/settings"
cp "$SETTINGS_SRC/settings.toml" "$dir/settings/" 2>/dev/null
"$LS" "$PACK" "terrain/battles/$MAP/" --extract "$dir/packs" > /dev/null &
PROJECT="$dir/projects/assembly_kit/raw_data/terrain/battles/$MAP"

step() { # step <name>: runs the script on stdin, which must end well
    cat > "$dir/$1.txt"
    WCE_SETTINGS_DIR="$(winpath "$dir/settings")" WCE_PROJECTS="$(winpath "$dir/projects")" \
        wce_timeout 110 "$BIN/wce$EXE" --tool terrain --script "$(winpath "$dir/$1.txt")" < /dev/null > "$dir/$1.log" 2>&1
    local rc=$?
    [ $rc = 0 ] || { fail "$1: exit $rc"; tail -5 "$dir/$1.log"; }
}

step extract <<S
terrain_maps $MAP
terrain_start $MAP
terrain_wait 100
terrain_maps $MAP
terrain_export "$(mixpath "$dir/unedited")" --wait
quit
S
wait
SHIPPED="$dir/packs/$(basename "$PACK")/terrain/battles/$MAP"
for f in tile_map.png wce_placements.tile_list wce_source.xml lf_heights.tif "$MAP.terry"; do [ -s "$PROJECT/$f" ] || fail "the project has no $f"; done
differ="$(LC_ALL=C diff -rq "$SHIPPED" "$dir/unedited/terrain/battles/$MAP" | grep -v "^Only in $dir/unedited.*: \(terrain.tile_list\|tile_map.png\)$")"
[ -z "$differ" ] || { fail "the unedited export is not the packs' files"; echo "$differ" | head -5; }
rm -rf "$dir/unedited" "$dir/packs"
before="$(cd "$PROJECT" && sha256sum tile_map.png lf_heights.tif | sort -k2)"

step edit <<S
terrain_start $MAP
terrain_wait 100
terrain_paint raise 400 400 240 5
save
terrain_export "$(mixpath "$dir/edited")" --wait
quit
S
edited="$(cd "$PROJECT" && sha256sum tile_map.png lf_heights.tif | sort -k2)"
[ "$before" != "$edited" ] || fail "the edit is not in the project"
[ -d "$dir/edited/terrain/battles/$MAP" ] || fail "the edited map is not exported"
rm -rf "$dir/edited"

step again <<S
terrain_start $MAP game
terrain_wait 100
quit
S
[ "$edited" = "$(cd "$PROJECT" && sha256sum tile_map.png lf_heights.tif | sort -k2)" ] || fail "opening the packs' map wrote over the project"

step fresh <<S
terrain_start $MAP game fresh
terrain_wait 100
quit
S
[ "$before" = "$(cd "$PROJECT" && sha256sum tile_map.png lf_heights.tif | sort -k2)" ] || fail "fresh did not make the project again"
[ ! -e "$dir/projects/assembly_kit/raw_data/terrain/.wce_extract" ] || fail "the extraction left its work folder"

[ $bad = 0 ] && { rm -rf "$dir/projects"; echo "ok: $MAP extracted, exported as shipped, kept and made again"; }
exit $bad
