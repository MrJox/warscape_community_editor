#!/usr/bin/env bash
# Runs every gate and writes one output file per gate to <out dir> (default build/gates).
# Compare two runs with: diff -r <run a> <run b>   (the summary lines must stay identical, see docs/baseline.md).
#
#   scripts/gates.sh [out dir] [--corpus] [--render]
#     --corpus  also runs the multi-hour tile corpus gates (roundtrip, scene_check over the whole manifest)
#     --render  also renders the reference screenshots (opens editor windows for a few seconds)
#
# Inputs are fixed so runs are comparable. Override with environment variables:
#   WCE_GAME   game folder (contains data/ and the kit: assembly_kit_battle_tilemap + assembly_kit_campaign_tilemap, or one assembly_kit)
#   WCE_CACHE  a folder of files extracted from the packs for the XML and model gates (default <out dir>/extract, filled from the game's
#              vanilla packs at each run: weather/, vfx/ and a sample of rigidmodels/ with every model version; about 75 MB)
#   WCE_BIN    folder with the built wce binary for the scripted app gates (default target/release, or $CARGO_TARGET_DIR/release)
#   WCE_CBS    a dump_cbs.py output for env_vs_dump (skipped when not set)
#   WCE_ROME2  Rome 2's folder: its gates run too (skipped when not set)
#   WCE_THRONES  Thrones of Britannia's folder: its audio and campaign gates run too (skipped when not set)
#   WCE_THREE_KINGDOMS  Three Kingdoms' folder: its audio gates run too (skipped when not set)
#   WCE_ROME2_DB  Rome 2's tile database in the kit's format (the Terrain tool's packs tree: <cache>/neighbours/rome_2_*/raw_data/terrain/tiles/battle/_tile_database)
#   WCE_TREE_IMAGES  a folder with <map>/trees.png and <map>/tree_database.xml of Attila's campaign maps: their trees are compared with them (skipped when not set)
#   WCE_BOB_KIT  a scratch Assembly Kit BOB_Terrain ran in: the Heights & Normals and Tilemap gates compare with its outputs (skipped when not set)
#   WCE_BOB_BUILDINGS  the working_data BOB made of assembly_kit's buildings (scripts/re/bob_oracle.py run --processor Building): the importer's are compared with it (skipped when not set)
#   WCE_BOB_PARTS, WCE_BOB_CLIPS  the same of --processor Cs2: unit parts, and animations and skeletons, whose sources WCE_BOB_CLIPS_RAW has
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/scripts/lib.sh"
OUT="${1:-$ROOT/build/gates}"; shift || true
CORPUS=0; RENDER=0
for a in "$@"; do case "$a" in --corpus) CORPUS=1;; --render) RENDER=1;; esac; done

CBS="${WCE_CBS:-}"
WB="${WCE_BIN:-${CARGO_TARGET_DIR:-$ROOT/target}/release}"
MANIFEST="$ROOT/manifest/corpus.tsv"
BKIT="$GAME/assembly_kit_battle_tilemap"
TILE="$BKIT/raw_data/terrain/tiles/battle/atlantic_mountains/custom_monte_rosa/aa"

# The kit(s) for the crate tests that read kit tiles (wce_tile_io's kit_samples).
if [ -d "$GAME/assembly_kit/raw_data/terrain/tiles" ]; then
    export WCE_ATTILA_KIT="${WCE_ATTILA_KIT:-$GAME/assembly_kit}"
else
    export WCE_ATTILA_KIT="${WCE_ATTILA_KIT:-$BKIT$SEP$GAME/assembly_kit_campaign_tilemap}"
fi

export WCE_ATTILA_GAME="${WCE_ATTILA_GAME:-$GAME}"   # wce_tile_io's pack_samples read the game's packs

mkdir -p "$OUT"
FAILED=()
run() { # run <name> <command...>: output (stdout+stderr) to <name>.txt, exit code appended
    local name="$1"; shift
    local t0=$SECONDS
    "$@" > "$OUT/$name.txt" 2>&1
    local rc=$?
    echo "exit $rc" >> "$OUT/$name.txt"
    printf '%-20s exit %-3s %4ss\n' "$name" "$rc" "$((SECONDS - t0))"
    [ "$rc" = 0 ] || FAILED+=("$name")
}

ex() { # ex <crate> <example> [args...]: a Cargo example of the workspace, release build
    local crate="$1" example="$2"; shift 2
    cargo run --release -q --manifest-path "$ROOT/Cargo.toml" -p "$crate" --example "$example" -- "$@"
}

ex_rome2() { # ex_rome2 <crate> <example> [args...]: the same for Rome 2 (WCE_GAME_KEY=rome_2)
    WCE_GAME_KEY=rome_2 ex "$@"
}

ex_thrones() { # ex_thrones <crate> <example> [args...]: the same for Thrones of Britannia (WCE_GAME_KEY=thrones_of_britannia)
    WCE_GAME_KEY=thrones_of_britannia ex "$@"
}

ex_three_kingdoms() { # ex_three_kingdoms <crate> <example> [args...]: the same for Three Kingdoms (WCE_GAME_KEY=three_kingdoms)
    WCE_GAME_KEY=three_kingdoms ex "$@"
}

# ---- unit tests (the C++ foundation_check, editor_check, unit_tests and height_check are crate tests)
run tests             cargo test --release -q --manifest-path "$ROOT/Cargo.toml" --workspace

# ---- weather gates
# The XML and model gates walk files extracted from the game's packs: WCE_CACHE, or a fresh extract of the vanilla packs.
if [ -n "${WCE_CACHE:-}" ]; then
    CACHE="$WCE_CACHE"
else
    CACHE="$OUT/extract"
    rm -rf "$CACHE"
    for p in weather/ vfx/; do
        ex wce_vfs vfs_ls "$GAME" "$p" --vanilla --extract-all "$CACHE" > /dev/null || echo "extract $p FAILED"
    done
    # Models of every version Attila has (1, 3, 5, 6; rmv2_all in --corpus reads them all): version 6 props and trees, the battle decals
    # (5 and 6), the effects' pieces (5 and 6), the skybox's test box (1), two Greek agora buildings (3).
    for p in rigidmodels/campaign/prop/ rigidmodels/campaign/vegetation/ rigidmodels/decals/battle/ rigidmodels/vfx/ rigidmodels/skybox/ \
        rigidmodels/buildings/greek_agora_main_hall_big/ rigidmodels/buildings/greek_agora_small_building01/; do
        ex wce_vfs vfs_ls "$GAME" "$p" --vanilla --ext rigid_model_v2 --extract-all "$CACHE" > /dev/null || echo "extract $p FAILED"
    done
fi
run xml_roundtrip     ex wce_formats xml_roundtrip "$CACHE"
run format_check      ex wce_formats format_check "$CACHE"
run variation_check   ex wce_weather variation_check
run rmv2_check        ex wce_formats rmv2_check "$CACHE"
run cas2_check        ex wce_formats cas2_check "$BKIT/raw_data"

# The importer's textures against those BOB left in the campaign kit.
CKIT="$GAME/assembly_kit_campaign_tilemap"
if [ -d "$CKIT/working_data/rigidmodels/campaign" ]; then
    run texture_check ex wce_formats texture_check "$CKIT/raw_data/art/campaign" "$CKIT/working_data/rigidmodels/campaign"
fi

# The importer: textures of the campaign kit go where BOB put them, again and away; the kind of every .cs2 of the battle kit.
if [ -d "$CKIT/working_data/rigidmodels/campaign" ]; then
    run import_check ex wce_import import_check "$CKIT/raw_data/art/campaign/prop" --into "$CKIT/working_data/rigidmodels" --kinds "$BKIT/raw_data"
fi
# The importer's buildings against BOB's, made of the same kit's sources (docs/re/bob_assets.md).
if [ -n "${WCE_BOB_BUILDINGS:-}" ]; then
    run building_check ex wce_import building_check "$GAME/assembly_kit/raw_data/art/battle/land/models/architecture" --bob "$WCE_BOB_BUILDINGS"
fi
# The importer's unit parts and weapons against BOB's (working_data of `bob_oracle.py run --processor Cs2`).
if [ -n "${WCE_BOB_PARTS:-}" ]; then
    run part_check ex wce_import part_check "$GAME/assembly_kit/raw_data/VariantMeshes" --bob "$WCE_BOB_PARTS" --skeletons "$WCE_BOB_PARTS"
fi
# The events of the game's clips fitted to themselves: footsteps found, and nothing else changed.
run events_check      ex wce_import events_check "$GAME" --least 70

# The importer's animations and skeletons against BOB's: WCE_BOB_CLIPS is its working_data, WCE_BOB_CLIPS_RAW the raw_data it had.
if [ -n "${WCE_BOB_CLIPS:-}" ] && [ -n "${WCE_BOB_CLIPS_RAW:-}" ]; then
    run clip_check ex wce_import clip_check "$WCE_BOB_CLIPS_RAW" --bob "$WCE_BOB_CLIPS"
fi
run vfx_check_rain    ex wce_assets vfx_check "rain heavy"
run vfx_files         ex wce_vfx_tool vfx_files_check   # every effect saved back byte for byte, every curve text read, moved, added to
run unit_formats      ex wce_assets unit_formats_check "$GAME"
run audio_formats     ex wce_audio_format audio_formats_check "$GAME"   # every bank, WEM and event_data.dat written back byte for byte (docs/plans/audio.md)
run audio_decode      ex wce_audio audio_decode_check "$GAME"           # every WEM and bank media decoded to its frame count
run audio_export      ex wce_audio audio_export_check "$GAME"           # every WEM exported as Ogg and WAV reads back as the WEM decodes
run audio_encode      ex wce_audio audio_encode_check                   # every offered quality x channels x rate encodes with a known setup and decodes back
run audio_edit        ex wce_audio audio_edit_check "$GAME"             # replace / add / remove / property edits keep the banks consistent
run audio_music       ex wce_audio audio_music_check "$GAME"            # playlist entries added / removed, segments replaced, item weights
run audio_links       ex wce_audio audio_links_check "$GAME"            # what in the game's data names an event: each kind found, no cell twice, only events
run audio_recipes     ex wce_audio audio_recipes_check "$GAME"          # music named by its switches, animation sounds (existing / new), culture lines
run mod_list          ex wce_vfs mod_list_check "$GAME"                 # the mod packs offered: the data folder and the Workshop, none of the game's own; one mounted
run game_lists        ex wce_game_lists game_lists_check "$GAME"       # units and factions named, generals, siege equipment and wall artillery of the in-game gates, a tile's walls
run video_check       ex wce_video video_check "$GAME"                  # every movie written back byte for byte through rpfm_lib and decoded; an encoded clip read back (docs/plans/cinematic.md)
run movie_catalog     ex wce_cinematic movie_catalog_check "$GAME"      # every movie with its videos row, sound event versions and subtitles inside its frames
run battle_export     ex wce_cinematic battle_export_check "$GAME" "$OUT/battle_export"   # a sample historical battle: XML, Lua (ticks, orders, logic), tables and loc read back, a pack
run music            ex wce_cinematic music_check "$GAME"   # the game's music by mood: the moods read, two of them and the battle mode render music
run movie_export      ex wce_cinematic movie_export_check "$GAME" "$OUT/movie_export"   # a clip encoded as a movie, its sound as a new Play_Movie_ event over the game, videos and subtitle rows, loc
run movie_edit        ex wce_cinematic movie_edit_check "$GAME" "$OUT/movie_edit"   # subtitles edited and read back, a movie sound replaced, PNGs and (with ffmpeg: WCE_FFMPEG or the PATH) a video imported
run models_naval      ex wce_formats models_naval_check "attila=$GAME"   # the ships' logic table read and written back, against the kit's logic.xml (docs/formats/models_naval.md)
run unit_render       ex wce_render unit_render_check "$OUT/unit_render"
run unit_db           ex wce_unit_tool unit_db_check "$OUT/unit_db"   # the Unit tool's DB files: game rows read back, files written again to the same bytes
[ -n "$CBS" ] && [ -f "$CBS" ] && run env_vs_dump_all ex wce_render env_vs_dump --all "$CBS"

# ---- tile gates
run perf_check        ex wce_tile_tool perf_check "$BKIT/raw_data/terrain/tiles/battle/assembly_kit/khazad_wall_test/battlefield" "$TILE"
run xml_splice_check  ex wce_formats xml_splice_check "$BKIT/raw_data/terrain/tiles/battle/assembly_kit/khazad_wall_test/battlefield/tile.ted" 60
# the tile database entry as the root of a tile: entry round trip (both kits), the index and its cache, open by entry = by folder = by tile.ted, a tile.ted outside the kit (plains/3x1/3x1_aa has a corrupt height map: it must fail the same way each time)
run tile_entry_check  ex wce_tile tile_entry_check "$GAME" "$BKIT/raw_data/terrain/tiles/battle/assembly_kit/khazad_wall_test/battlefield" "$TILE" "$BKIT/raw_data/terrain/tiles/battle/plains/3x1/3x1_aa"
# the tile round trip (docs/plans/tile_roundtrip.md): one tile through the game-neutral model and back, byte for byte, with edits and the cross check against TedScene
run tile_roundtrip    ex wce_tile_io tile_roundtrip_check "$TILE"
# the exported tile format (Phase 2 of docs/plans/tile_roundtrip.md): one settlement tile read from its pack, through the model and back
run tile_binary_roundtrip ex wce_tile_io tile_binary_roundtrip_check "$GAME/data/tiles4.pack" --filter western_city_b/small
# binary -> TEd project (Phase 2 step 3): the settlement tile decompiled, written, read back; exits 1 on a tile that does not decompile or read back
run tile_decompile    ex wce_tile_io tile_decompile_check "$GAME" --filter western_city_b/small
run weather_check     ex wce_weather weather_check "$BKIT/raw_data/warscape_asset_variation_db/environment_map.xml"
run environment_check ex wce_weather environment_check   # every environment file of the packs read into the renderer's parameters
# the terrain colour (Phase 3): DXT decoding, the climates of the kit, the blend map baked with the game's textures
run terrain_check     ex wce_tile_editor terrain_check "$GAME"
run tech_check ex wce_tile_editor tech_check "$GAME"   # every building logic file reads into the technology overlays' shapes (the building technology chip)
run tdb_build         ex wce_formats tdb_build "$BKIT/raw_data/terrain/tiles/battle/_tile_database" - "$BKIT/working_data/terrain/tiles/battle/tile_database.bin"
# ---- map gates (docs/plans/terrain_editor.md): a kit map folder through the Terrain tool's model and back (unedited, made again, minimal
# edits), and the packs' built map files (tile_map, tile_list, locations.blm, CHMF, deployment XML) read and written back, byte for byte
MAPRAW="$GAME/assembly_kit/raw_data"; [ -d "$MAPRAW/terrain/battles" ] || MAPRAW="$BKIT/raw_data"
run map_roundtrip     ex wce_terrain_io map_roundtrip_check "$MAPRAW" --filter settlement_western_city_b_small
run map_built_roundtrip ex wce_terrain_io map_built_roundtrip_check --game "$GAME" --vanilla
# Every reader of a campaign's start (settlements, roads, borders, trade routes, shroud, characters) over the game's map, as digests; over
# a mod's too: WCE_CAMPAIGN_MODS its packs (comma separated, as the settings name them) and WCE_CAMPAIGN_MOD_MAP its map
run campaign_check ex wce_terrain_io campaign_check "$GAME" main_attila_map
if [ -n "${WCE_CAMPAIGN_MODS:-}" ] && [ -n "${WCE_CAMPAIGN_MOD_MAP:-}" ]; then
    run campaign_check_mod env WCE_MODS="$WCE_CAMPAIGN_MODS" bash -c "$(declare -f ex); ROOT='$ROOT'; ex wce_terrain_io campaign_check '$GAME' '$WCE_CAMPAIGN_MOD_MAP'"
fi
# The local fill after an edit of a kit map's cells: nothing without one, else the tiles at the edit alone
run tile_repair ex wce_tile tile_repair_check "$GAME/assembly_kit/raw_data/terrain" battles/settlement_eastern_city_a_medium
run tile_repair_campaign ex wce_tile tile_repair_check "$GAME/assembly_kit/raw_data/terrain" campaigns/main_attila_map 4
# The packs' own lists as cells: unpainted, byte for byte; painted, only the tiles at the paint
run pack_cells ex wce_terrain_io pack_cells_check "$GAME" campaigns/main_attila_map "${TMPDIR:-/tmp}/wce_pack_cells" 4
run pack_cells_battle ex wce_terrain_io pack_cells_check "$GAME" battles/ad_decimum "${TMPDIR:-/tmp}/wce_pack_cells" 4
# The shipped campaign maps' tiles agree with their movement maps, painted ones that don't are told of
run movement ex wce_terrain_io movement_check "$GAME" main_attila_map 2
run movement_cha ex wce_terrain_io movement_check "$GAME" cha_attila_map 0 2
# A campaign's startpos to tables, to the kit's files, to a startpos again: the same tables, and the same view
run startpos env WCE_STARTPOS_LAYOUTS="${TMPDIR:-/tmp}/wce_startpos_layouts" bash -c "$(declare -f ex); ROOT='$ROOT'; ex wce_terrain_io startpos_check '$GAME' main_attila_map"
if [ -n "${WCE_CAMPAIGN_MODS:-}" ] && [ -n "${WCE_CAMPAIGN_MOD_MAP:-}" ]; then
    run startpos_mod env WCE_MODS="$WCE_CAMPAIGN_MODS" WCE_STARTPOS_LAYOUTS="${TMPDIR:-/tmp}/wce_startpos_layouts" bash -c "$(declare -f ex); ROOT='$ROOT'; ex wce_terrain_io startpos_check '$GAME' '$WCE_CAMPAIGN_MOD_MAP'"
fi
# What follows an edit of a campaign map's heights (its normals, trees, camera heights and coarse files), over the game's maps
run campaign_heights ex wce_terrain_io campaign_heights_check "$GAME" main_attila_map
run campaign_heights_cha ex wce_terrain_io campaign_heights_check "$GAME" cha_attila_map
# The campaign maps' trees against the images they were planted from (WCE_TREE_IMAGES: a folder of maps' trees.png and tree_database.xml)
if [ -n "${WCE_TREE_IMAGES:-}" ]; then
    run campaign_tree_images ex wce_terrain_io campaign_tree_image_check "$GAME" "$WCE_TREE_IMAGES" main_attila_map cha_attila_map bel_attila_map
fi
# BOB_Terrain's Heights & Normals outputs made from a kit map's LF, against a BOB run's (a scratch kit: docs/re/bob.md; skipped without one)
BOBKIT="${WCE_BOB_KIT:-}"
if [ -n "$BOBKIT" ] && [ -d "$BOBKIT/working_data/terrain/battles" ]; then
    for m in $(ls "$BOBKIT/working_data/terrain/battles"); do
        [ -f "$BOBKIT/working_data/terrain/battles/$m/lf_height_map.data" ] && run "heights_build_$m" ex wce_terrain_io heights_build_check "$BOBKIT/raw_data/terrain/battles/$m" "$BOBKIT/working_data/terrain/battles/$m"
        # The fill (tile map and battle field) of the map as BOB filled it (an edited map's too: wce_edit, docs/plans/terrain_editor.md Phase 4)
        [ -f "$BOBKIT/working_data/terrain/battles/$m/tile_map.index" ] && run "tilemap_$m" ex wce_tile tile_map_check "$BOBKIT/raw_data/terrain" "$m" "$BOBKIT/working_data/terrain/battles/$m"
        # Tilemap's metadata (save_meta_data_map): the deployment files, locations.blm and its masks from the map's .terry and images
        [ -f "$BOBKIT/working_data/terrain/battles/$m/locations.blm" ] && run "built_$m" ex wce_terrain built_check "$BOBKIT/raw_data" "$m" "$BOBKIT/working_data/terrain/battles/$m"
        # The whole build as the Terrain tool exports it (the folder through the model, every built file), against every file BOB wrote
        [ -f "$BOBKIT/working_data/terrain/battles/$m/tile_map.index" ] && run "build_$m" ex wce_terrain_io build_check "$BOBKIT/raw_data" "$m" "$BOBKIT/working_data/terrain/battles/$m"
    done
fi
# The same of the kit's campaign maps BOB built (Terry file on terrain/campaigns/<map>: the markers, environment, LF and the fill)
if [ -n "$BOBKIT" ] && [ -d "$BOBKIT/working_data/terrain/campaigns" ]; then
    for m in $(ls "$BOBKIT/working_data/terrain/campaigns"); do
        [ -f "$BOBKIT/working_data/terrain/campaigns/$m/tile_map.index" ] && run "build_campaign_$m" ex wce_terrain_io build_check "$BOBKIT/raw_data" "campaigns/$m" "$BOBKIT/working_data/terrain/campaigns/$m"
    done
fi
# Terry's BCA generator (wce_terrain::bca) against a .terry Thrones' Terry generated (docs/re/terry.md, "The BCA generator"): WCE_BCA_ORACLE a
# folder with <map>_generated.terry and tile_map/ (the tile map Terry read: the game packs' tile_map.index and .tiles), WCE_BCA_KIT its kit,
# WCE_BCA_MAP the map (skipped without them)
if [ -n "${WCE_BCA_ORACLE:-}" ] && [ -n "${WCE_BCA_KIT:-}" ] && [ -n "${WCE_BCA_MAP:-}" ]; then
    run "bca_$WCE_BCA_MAP" env BCA_TILEMAP="$WCE_BCA_ORACLE/tile_map" bash -c "$(declare -f ex); ROOT='$ROOT'; ex wce_terrain bca_check '$WCE_BCA_KIT/raw_data/terrain' '$WCE_BCA_MAP' '$WCE_BCA_KIT/editor_working_data/Terry/bca_generation_spec.xml' '$WCE_BCA_ORACLE/${WCE_BCA_MAP}_generated.terry'"
fi
if [ "$CORPUS" = 1 ]; then
    # every model of the vanilla packs (3,788, about 760 MB extracted) read and written back
    rm -rf "$OUT/extract_models"
    ex wce_vfs vfs_ls "$GAME" rigidmodels/ --vanilla --ext rigid_model_v2 --extract-all "$OUT/extract_models" > /dev/null
    run rmv2_all      ex wce_formats rmv2_check "$OUT/extract_models"
    rm -rf "$OUT/extract_models"
    run roundtrip    ex wce_formats roundtrip "$MANIFEST" "$GAME"
    run map_roundtrip_all ex wce_terrain_io map_roundtrip_check "$MAPRAW"   # every battle and campaign map folder of the kit (about 25 s)
    run scene_check   ex wce_tile scene_check "$GAME"   # every tile.ted of both kits
    run tile_roundtrip_all ex wce_tile_io tile_roundtrip_check "$GAME"   # every TEd project of the kit(s) through the model and back (about 2 min)
    run tile_binary_roundtrip_all ex wce_tile_io tile_binary_roundtrip_check "$GAME/data"   # every exported tile folder of the packs through the model and back (about 3 min)
    run tile_decompile_all ex wce_tile_io tile_decompile_check "$GAME"   # every exported tile folder of the packs decompiled and read back; the kit agreement is in the output, not gated (about 8 min)
    run tile_entry_check_all ex wce_tile tile_entry_check "$GAME" --all   # every kit tile opens by folder, tile.ted and entry as the same document (about 80 s)
    run placement_check ex wce_tile_editor placement_check "$BKIT"   # the tool's building placement against TEd's own building_list.xml export (Phase 0 oracle of docs/plans/tile_ted_parity.md)
    run tile_open_check env WCE_BIN="$WB" bash "$ROOT/scripts/tile_open_check.sh" "$OUT/tile_open_check"   # wce.exe opens one tile of every tile set and renders a frame
fi

# ---- Rome 2 gates (docs/formats/rome2_tiles.md): the XML tile databases written back byte for byte, a settlement tile's folders
# decompiled and compiled again (the multi-list capture file of the release pack's copy is a known loss), the editor's round trip
if [ -n "${WCE_ROME2:-}" ]; then
    run rome2_tile_database ex wce_tile_io rome2_tile_database_check "$WCE_ROME2"
    run rome2_mod_list ex_rome2 wce_vfs mod_list_check "$WCE_ROME2"
    run rome2_unit_formats ex_rome2 wce_assets unit_formats_check "$WCE_ROME2"
    run rome2_audio_formats ex_rome2 wce_audio_format audio_formats_check "$WCE_ROME2"
    run rome2_audio_decode ex_rome2 wce_audio audio_decode_check "$WCE_ROME2"
    run rome2_audio_export ex_rome2 wce_audio audio_export_check "$WCE_ROME2"
    run rome2_tile_decompile ex_rome2 wce_tile_io tile_decompile_check "$WCE_ROME2" --filter roads_stone/2x2
    run rome2_tile_workflow ex_rome2 wce_tile_io tile_workflow_check "$WCE_ROME2" "$OUT/rome2_workflow" terrain/tiles/battle/settlement_roman_cities/roman_city_a/small
    # Its maps' built files (the only form they have) read and written back, and the CHMF an LF edit makes (Terrain tool, Phase 9)
    run rome2_map_built_roundtrip ex_rome2 wce_terrain_io map_built_roundtrip_check --game "$WCE_ROME2" --vanilla
    run rome2_built_lf ex_rome2 wce_terrain_io built_lf_check "$WCE_ROME2" --vanilla
    run rome2_built_scene ex_rome2 wce_terrain_io built_scene_check "$WCE_ROME2" --vanilla
    # The LF normal chunks an LF edit makes from the shipped ones: a campaign battle map, a settlement map, one with a layout kept
    for m in main_gaul settlement_greek_city_d alesia; do
        run "rome2_built_normals_$m" ex_rome2 wce_terrain_io built_normals_check "$WCE_ROME2" "terrain/battles/$m"
    done
    # The campaign battle maps' tile maps made again from their placements (the database: the Terrain tool's packs tree, WCE_ROME2_DB)
    [ -n "${WCE_ROME2_DB:-}" ] && run rome2_tile_map_rebuild ex_rome2 wce_tile tile_map_rebuild_check "$WCE_ROME2" "$WCE_ROME2_DB"
    if [ "$CORPUS" = 1 ]; then
        run rome2_tile_binary_roundtrip_all ex wce_tile_io tile_binary_roundtrip_check "$WCE_ROME2/data"
        run rome2_tile_decompile_all ex_rome2 wce_tile_io tile_decompile_check "$WCE_ROME2"
    fi
fi

# ---- Thrones of Britannia gates (docs/plans/audio_thrones.md): its v126 banks typed and written back byte for byte, every WEM decoded,
# the edits, music and recipes on its banks and game data
if [ -n "${WCE_THRONES:-}" ]; then
    run thrones_audio_formats ex_thrones wce_audio_format audio_formats_check "$WCE_THRONES"
    run thrones_audio_decode ex_thrones wce_audio audio_decode_check "$WCE_THRONES"
    run thrones_audio_export ex_thrones wce_audio audio_export_check "$WCE_THRONES"
    run thrones_audio_edit ex_thrones wce_audio audio_edit_check "$WCE_THRONES"
    run thrones_audio_music ex_thrones wce_audio audio_music_check "$WCE_THRONES"
    run thrones_audio_recipes ex_thrones wce_audio audio_recipes_check "$WCE_THRONES"

    # Its campaign in the Terrain tool (docs/plans/terrain_thrones.md): the readers, the start to tables and back and edited, the
    # battles' tile upgrades, the heights, and the armies' map (5 of its shipped small areas disagree with the tiles)
    run thrones_campaign ex_thrones wce_terrain_io campaign_check "$WCE_THRONES" vik_attila_map
    run thrones_startpos env WCE_STARTPOS_LAYOUTS="${TMPDIR:-/tmp}/wce_startpos_layouts_thrones" bash -c "$(declare -f ex ex_thrones); ROOT='$ROOT'; ex_thrones wce_terrain_io startpos_check '$WCE_THRONES' vik_attila_map"
    run thrones_tile_upgrades ex_thrones wce_terrain_io tile_upgrades_check "$WCE_THRONES" vik_attila_map
    run thrones_heights ex_thrones wce_terrain_io campaign_heights_check "$WCE_THRONES" vik_attila_map
    run thrones_movement ex_thrones wce_terrain_io movement_check "$WCE_THRONES" vik_attila_map 5
    # Its Assembly Kit, which Steam installs beside the game: its two maps read and written back
    for kit in "$WCE_THRONES"/assembly_kit "$WCE_THRONES"\ [0-9]*/assembly_kit; do
        [ -d "$kit/raw_data/terrain" ] && run thrones_map_roundtrip ex_thrones wce_terrain_io map_roundtrip_check "$kit/raw_data"
    done
fi

# ---- Three Kingdoms gates (docs/plans/three_kingdoms.md): its v129 banks typed and written back byte for byte, every bank loaded, the
# edits and the music on its banks, what in its data names an event
if [ -n "${WCE_THREE_KINGDOMS:-}" ]; then
    run three_kingdoms_audio_formats ex_three_kingdoms wce_audio_format audio_formats_check "$WCE_THREE_KINGDOMS"
    run three_kingdoms_audio_library ex_three_kingdoms wce_audio audio_library_check "$WCE_THREE_KINGDOMS"
    run three_kingdoms_audio_decode ex_three_kingdoms wce_audio audio_decode_check "$WCE_THREE_KINGDOMS"
    run three_kingdoms_audio_export ex_three_kingdoms wce_audio audio_export_check "$WCE_THREE_KINGDOMS"
    run three_kingdoms_audio_edit ex_three_kingdoms wce_audio audio_edit_check "$WCE_THREE_KINGDOMS"
    run three_kingdoms_audio_music ex_three_kingdoms wce_audio audio_music_check "$WCE_THREE_KINGDOMS"
    run three_kingdoms_audio_recipes ex_three_kingdoms wce_audio audio_recipes_check "$WCE_THREE_KINGDOMS"
    run three_kingdoms_audio_links ex_three_kingdoms wce_audio audio_links_check "$WCE_THREE_KINGDOMS"
fi

# ---- render gates (fixed camera and inputs; see docs/baseline.md for what is deterministic; the pixel regression is scripts/shots.sh)
if [ "$RENDER" = 1 ]; then
    run app_check     env WCE_BIN="$WB" bash "$ROOT/scripts/app_check.sh" "$OUT/app_check"   # wce.exe scripted: tools, documents, selection, gizmo edits, undo, layouts, first run, capture; two runs identical
    run weather_tool_check env WCE_BIN="$WB" bash "$ROOT/scripts/weather_check.sh" "$OUT/weather_tool_check"   # the weather tool of wce.exe scripted: documents, structural edits, save (minimal edit), weather database, capture; two runs identical
    run tile_tool_check env WCE_BIN="$WB" bash "$ROOT/scripts/tile_check.sh" "$OUT/tile_tool_check"   # the tile tool of wce.exe scripted: edits, undo, mouse and keys, save (minimal edit, byte-identical round trip, .bak); two runs identical
    run tile_entry_script env WCE_BIN="$WB" bash "$ROOT/scripts/tile_entry_run.sh" "$OUT/tile_entry_script"   # the tile tool opens tiles by entry, name, folder and tile.ted; assert_entry; the tile browser's rows
    run terrain_battle_check env WCE_BIN="$WB" bash "$ROOT/scripts/terrain_battle_check.sh" "$OUT/terrain_battle_check"   # the Terrain tool scripted: a battle map edited, saved, exported, opened again and exported the same
    run terrain_areas_check env WCE_BIN="$WB" bash "$ROOT/scripts/terrain_areas_check.sh" "$OUT/terrain_areas_check"   # the Terrain tool scripted: the main battle map's catchment areas generated, twice, undone, saved and opened again; the protected ones as they were
    run terrain_game_tiles_check bash -c "cargo build --release -q -p wce_tile --example tile_map_compare && WCE_BIN='$WB' bash '$ROOT/scripts/terrain_game_tiles_check.sh' '$OUT/terrain_game_tiles_check'"   # the main battle map opens with the game's own tiles, an edit changes those at it alone
    run terrain_checks_check env WCE_BIN="$WB" bash "$ROOT/scripts/terrain_checks_check.sh" "$OUT/terrain_checks_check"   # the main battle map's checks: nothing new unedited, each kind of break found
    run terrain_towns_check env WCE_BIN="$WB" bash "$ROOT/scripts/terrain_towns_check.sh" "$OUT/terrain_towns_check"   # towns made, moved and deleted on the campaign map, told on the battle map
    run terrain_launch_check env WCE_BIN="$WB" bash "$ROOT/scripts/terrain_launch_check.sh" "$OUT/terrain_launch_check"   # Launch in game's dialog at battle areas (dry runs): each its own setup, the battle's weather the setup's, the view's or the climate's
    run terrain_extract_check bash -c "cargo build --release -q -p wce_tile_io --example pack_ls && WCE_BIN='$WB' bash '$ROOT/scripts/terrain_extract_check.sh' '$OUT/terrain_extract_check'"   # a battle map only a mod's packs have (TDD's) made into a project: exported as shipped, its edits kept, made again
    run cinematic_tool_check env WCE_BIN="$WB" bash "$ROOT/scripts/cinematic_check.sh" "$OUT/cinematic_tool_check"   # the Cinematic tool scripted: movies opened, seeks, playback on the fixed clock, subtitles; two runs identical
    run cross_tool_check env WCE_BIN="$WB" bash "$ROOT/scripts/cross_tool_check.sh" "$OUT/cross_tool_check"   # wce.exe scripted: a tile lit by a weather file of the packs, then that file open at once and edited live, one edit in each, the unsaved-changes prompts, Save All writes only the two edited spans; two runs identical
    run import_tool_check env WCE_BIN="$WB" bash "$ROOT/scripts/import_check.sh" "$OUT/import_tool_check"   # wce.exe scripted: a texture imported, imported again after a change, deleted
    run render_check  ex wce_render render_check   # scene, picking, terrain, overlays and capture through a headless D3D11 device
fi

echo "outputs in $OUT"
if [ ${#FAILED[@]} -gt 0 ]; then echo "FAILED: ${FAILED[*]}"; exit 1; fi
