#!/usr/bin/env bash
# The battle catchment areas (BCAs) of the kit's main battle map generated again in the Terrain tool of wce, scripted, in throw-away
# settings and projects folders (about half a minute): a protected one keeps its text whatever is generated, generating twice changes
# nothing, and the saved map opened again has nothing left to change.
#   scripts/terrain_areas_check.sh [out dir]        Environment: WCE_BIN (default target/release, or $CARGO_TARGET_DIR/release), WCE_GAME
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/scripts/lib.sh"
OUT="${1:-$ROOT/build/terrain_areas_check}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
BIN="${WCE_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release}"
MAP=main_attila_map
KIT="$GAME/assembly_kit/raw_data/terrain/battles/$MAP/$MAP.terry"
[ -f "$KIT" ] || { echo "no $KIT (set WCE_GAME)"; exit 1; }
bad=0
fail() { echo "FAILED: $*"; bad=1; }

dir="$OUT/run"; rm -rf "$dir"; mkdir -p "$dir/settings"
cp "$SETTINGS_SRC/settings.toml" "$dir/settings/" 2>/dev/null
no_mod_packs "$dir/settings/settings.toml"
kit_before="$(sha256sum < "$KIT")"

step() { # step <name>: runs the script on stdin, which must end well
    cat > "$dir/$1.txt"
    WCE_SETTINGS_DIR="$(winpath "$dir/settings")" WCE_PROJECTS="$(winpath "$dir/projects")" \
        wce_timeout 100 "$BIN/wce$EXE" --tool terrain --script "$(winpath "$dir/$1.txt")" < /dev/null > "$dir/$1.log" 2>&1
    local rc=$?
    [ $rc = 0 ] || { fail "$1: exit $rc"; tail -5 "$dir/$1.log"; }
}
said() { grep -E "terrain_terry $2 ?.* -> " "$dir/$1.log" | sed 's/.* -> //'; }
entity() { awk -v id="id=\"$2\"" 'index($0, "<entity ") && index($0, id) { on = 1 } on { print } on && /<\/entity>/ { exit }' "$1"; }

# Two the generator would change or take away on the unedited map.
id_of() { grep -m1 "name=\"$1\"" "$KIT" | grep -o 'id="[0-9a-f]*"' | cut -d'"' -f2; }
A="$(id_of 'BCA 00521')"; B="$(id_of 'BCA 00030')"
SAVED="$dir/projects/assembly_kit/raw_data/terrain/battles/$MAP/$MAP.terry"
step generate <<S
terrain_start $MAP
terrain_wait 90
terrain_terry protect $A $B
terrain_terry generate
undo
undo
terrain_terry plan
redo
redo
terrain_terry generate
terrain_terry plan
save
quit
S
step reopen <<S
terrain_start $MAP
terrain_wait 90
terrain_terry plan
quit
S

none='^0 new, 0 changed, 0 removed, '
mapfile -t plans < <(said generate plan)
[[ "${plans[0]:-}" =~ ^[1-9][0-9]*\ new ]] || fail "undone, there should be something to generate again: ${plans[0]:-nothing}"
[[ "${plans[1]:-}" =~ $none ]] || fail "generated twice: ${plans[1]:-nothing}"
again="$(said reopen plan)"
[[ "$again" =~ $none ]] || fail "opened again: ${again:-nothing}"
for id in "$A" "$B"; do
    [ -n "$id" ] || { fail "no such area in the kit's map"; continue; }
    want="$(entity "$KIT" "$id" | sed 's/<ECProcedural active="true"/<ECProcedural active="false"/')"
    [ -n "$want" ] && [ "$want" = "$(entity "$SAVED" "$id")" ] || fail "the protected area $id is not as it was"
done
[ "$kit_before" = "$(sha256sum < "$KIT")" ] || fail "the kit's map changed"
[ $bad = 0 ] && { echo "battle areas: ${plans[0]}; again: ${plans[1]}"; rm -rf "$dir"; }
exit $bad
