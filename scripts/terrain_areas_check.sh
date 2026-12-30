#!/usr/bin/env bash
# The battle catchment areas (BCAs) of the kit's main battle map generated again in the Terrain tool of wce, scripted, in throw-away
# settings and projects folders (about a minute): a protected one keeps its text whatever is generated, generating twice changes
# nothing, and the saved map opened again has nothing left to change. Then areas and zones made by hand (see below).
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
# By hand, on the generated map: the zones of some areas made again are those they have; an area deleted and made again a cell off its
# centre is the generator's own; one moved takes its zones with it; and all of it undone is the file as it was.
cp "$SAVED" "$dir/before.terry"
of_type() { awk -v t="catchment_type=\"$1\"" '/<entity /{ e = $0 } index($0, t) { print e }' "$dir/before.terry" | grep -o ' id="[0-9a-f]*"' | cut -d'"' -f2 | sed -n "$2"; }
SOME="$(of_type land_bridge '5~40p') $(of_type coastal_battle '3~20p')"
BRIDGE="$(of_type land_bridge 20p)"
LAST="$(grep -o '<entity [^>]*id="[0-9a-f]*"' "$dir/before.terry" | grep -v "\"$BRIDGE\"" | grep -o 'id="[0-9a-f]*"' | cut -d'"' -f2 | awk '{ printf "%16s\n", $0 }' | sort | tail -1 | tr -d ' ')"
NEW="$(printf '%x' $((0x$LAST + 1)))"; REGION="$(printf '%x' $((0x$LAST + 4)))"
read -r X Z < <(entity "$dir/before.terry" "$BRIDGE" | grep -o 'position="[^"]*"' | head -1 | tr -d '"' | sed 's/position=//' | awk '{ print $1 + 100, $3 - 90 }')
step hand <<S
terrain_start $MAP
terrain_wait 90
terrain_terry zones $(echo $SOME)
terrain_terry plan
terrain_terry delete $BRIDGE
terrain_terry bca $X $Z land_bridge
terrain_terry unprotect $NEW
terrain_terry plan
terrain_terry get $REGION
terrain_terry move $NEW 1000 0
terrain_terry get $REGION
undo
undo
undo
undo
save
quit
S
mapfile -t plans2 < <(said hand plan)
[[ "$(said hand zones)" =~ again:\ 0\;\ as\ they\ were:\ $(echo $SOME | wc -w)$ ]] || fail "zones made again: $(said hand zones)"
[[ "${plans2[0]:-}" =~ $none ]] || fail "after making zones again: ${plans2[0]:-nothing}"
said hand bca | grep -q "$NEW$" || fail "the area made by hand: $(said hand bca)"
[[ "${plans2[1]:-}" =~ $none ]] || fail "the area made by hand is not the generator's: ${plans2[1]:-nothing}"
mapfile -t at < <(said hand get | sed -n 's/.* world \[\(-\?[0-9.]*\),.*/\1/p')
[ "${#at[@]}" = 2 ] && [ "$(awk -v a="${at[0]}" -v b="${at[1]}" 'BEGIN { print b - a }')" = 1024 ] || fail "the zones did not move with their area: ${at[*]}"
cmp -s "$dir/before.terry" "$SAVED" || fail "undone, the map's file is not as it was"

# The rules: edited and saved, they are the kit's file but for the line taken out, in the projects; the next session uses them.
RULES="editor_working_data/Terry/bca_generation_spec.xml"
rules_before="$(sha256sum < "$GAME/assembly_kit/$RULES")"
step rules <<S
terrain_start $MAP
terrain_wait 90
terrain_rules
terrain_rules remove coastal_battle infield sea_coast_landing
terrain_rules add coastal_battle infield sea_coast
terrain_rules undo
terrain_rules save
terrain_terry plan
quit
S
step rules2 <<S
terrain_start $MAP
terrain_wait 90
terrain_rules
terrain_terry plan
quit
S
grep -q "terrain_rules -> the kit's: coastal_battle 1," "$dir/rules.log" || fail "not the kit's rules at first"
grep -q "terrain_rules -> the project's: land_ambush" "$dir/rules2.log" || fail "the saved rules are not used"
gone="$(diff <(tr -d '\r' < "$GAME/assembly_kit/$RULES") <(tr -d '\r' < "$dir/projects/assembly_kit/$RULES") | grep '^[<>]' | tr -s ' ')"
[ "$gone" = "< sea_coast_landing" ] || fail "the saved rules differ in more than the edit: $gone"
[[ "$(said rules2 plan)" =~ ^0\ new,\ 0\ changed,\ [1-9][0-9]*\ removed ]] || fail "the coasts' areas are still made: $(said rules2 plan)"
[ "$(said rules plan)" = "$(said rules2 plan)" ] || fail "saved, the rules make others than when opened again"

# The ambushes the no-go map keeps the game from using: with none allowed, all go; undone, they stay; the rules can have them all made.
step unused <<S
terrain_start $MAP
terrain_wait 90
terrain_terry plan
terrain_cells nogo rect 0 0 5000 5000 255 0 0
terrain_terry plan
undo
terrain_terry plan
terrain_rules global wce_keep_unused_ambushes true
terrain_rules save
terrain_terry plan
quit
S
mapfile -t unused < <(said unused plan)
number() { grep -o "[0-9]* $2" <<< "$1" | cut -d' ' -f1; }
[ "$(number "${unused[1]:-}" removed)" -gt $(($(number "${unused[0]:-}" removed) + 10000)) ] || fail "with no land battles, ambushes stay: ${unused[1]:-nothing}"
[ "${unused[0]:-}" = "${unused[2]:-nothing}" ] || fail "undone, the plan is another: ${unused[2]:-nothing}"
[ "$(number "${unused[3]:-}" new)" -gt 10000 ] || fail "told to keep them, the unused ambushes are not made: ${unused[3]:-nothing}"
[ "$rules_before" = "$(sha256sum < "$GAME/assembly_kit/$RULES")" ] || fail "the kit's rules changed"

[ "$kit_before" = "$(sha256sum < "$KIT")" ] || fail "the kit's map changed"
[ $bad = 0 ] && { echo "battle areas: ${plans[0]}; again: ${plans[1]}"; rm -rf "$dir"; }
exit $bad
