# Audio: Thrones of Britannia support

**Status** (2026-12-06, branch `audio-thrones`, PR to master): steps 1 to 9 done; the in-game test passed. Step 8 settled from Thrones'
own WEMs (no Wwise 2017.1 oracle needed for the game to read WCE's files); the oracle stays optional, only to match which setup
Wwise 2017.1 picks per rate. Harness: `scripts/gates.sh` with `WCE_THRONES` set (`thrones_audio_formats`, `_decode`, `_edit`,
`_music`, `_recipes`), plus `audio_library_check` by hand.

User report: the Audio tool opens Thrones' banks but plays nothing. The Audio tool for Attila and Rome 2: [audio.md](audio.md).

## Decisions (user, 2026-12-06)

| Area | Decision |
|---|---|
| Scope | Full parity with Attila, staged: playback first, then every edit, music, recipes, DB, VO and save, each checked on Thrones' files. |
| Oracle | The Wwise build that matches Thrones' banks, installed by the user as a second dev-only oracle next to 2014.1.3. |
| In game | No in-game checks: Attila's rules for mod packs (edited `*_data.bnk` ignored, UI sounds not changed by banks) are assumed, and noted as unverified for Thrones in docs/re/audio.md. |

## What Thrones has (checked 2026-12-06)

- `sound.pack`: 26 banks, `event_data.dat` and 29,474 WEMs, all under `audio/wwise/` (Attila: `audio/`). `music.pack`: 303 WEMs, no
  banks (the music banks `battle_music`, `campaign_music`, `global_music` are in `sound.pack`). `local_en_shared_rome2.pack`: 11,289
  files in `audio/wwise/` (the VO banks, 10 of the 36, and their WEMs); `local_en.pack` has no audio.
- Banks: `BKHD` version `0x8000007E` (126 with the high bit set), header 0x18 bytes (`init.bnk` 0x20). Attila's are 112. The layout:
  docs/formats/wwise_bank.md, "Version 126".
- WEMs: 41,040 Wwise Vorbis as Attila's (0x42-byte `fmt`, codebook hash = FNV-1 of the setup: all match) and 16 of 16-bit PCM
  (codec `0xFFFE`).

## Why nothing played (fixed in steps 2 to 5)

- `wce_audio_format::hirc::parse` typed objects only for bank version 112: a v126 bank had no typed objects, so nothing resolved to
  a source.
- `SoundLibrary::media_of` and every edit used `audio/<id>.wem`; Thrones' are at `audio/wwise/<id>.wem`, so they showed as missing.
  `event_data.dat` was read at a fixed `audio/` path too (the triggers CSV is at `audio/` in Thrones as well).

## Steps

1. **done** The Wwise build: wwiser's version table gives `0x8000007E` as CA's custom 126, "same as 125": **Wwise 2017.1**. The
   user installs a 2017.1.x build for step 8. Recorded in docs/formats/wwise_bank.md.
2. **done** Bank version: `hirc::Layout::of` maps 112 to `V112` and `0x8000007E` to `V126` (stock 125 lacks CA's fields: not typed).
   All 36 banks were already written back byte for byte.
3. **done** Paths: `wce_audio::library::sound_folder` (`audio/wwise/` where `init.bnk` is, else `audio/`), `SoundLibrary::folder` and
   `wem_path`, used by the library, names, references, edits, music, unit voices and the tool. Chosen over a `GameProfile` field: it
   follows the data, and later games (Warhammer...) also use `audio/wwise/`.
4. **done** v126 HIRC layouts: every kind (18) of every Thrones bank typed and written back byte for byte (`audio_formats_check`);
   fields only one layout has are `Option`s (`Event::layout` for the count), so `Object::write` needs no version. Attila's 126 banks
   unchanged. Events resolve: 205,592 sound leaves loose, 1,073 in banks, 270 distinct media in no pack (`audio_library_check`).
5. **done** WEMs: every codebook hash matches; all 41,056 decode (`audio_decode_check`), the 16 PCM ones through a new PCM path.
6. **done** Game data: `event_data.dat`, `.snd.meta`, the triggers CSV and campaign `.amb` read as Attila's (the gates' music and
   recipe paths now use `SoundLibrary::wem_path`). Voices differ (docs/re/audio.md, "Thrones of Britannia's voices"): Audio Game
   Data shows "Voice-over by subculture" (`cultures_subcultures`) and "Faction voices" (`factions`) when the game has them, and
   hides Attila's subculture-and-religion list when empty. Recipes: `recipes::voice_culture_group` picks `vo_battle_subculture`
   (Attila) or `vo_subculture` (Thrones), so `new_voice_culture` copies a culture's lines on either; new
   `unit_voices::EditSet::add_selection_line` adds a `vo_battle_unit_selection` value like another to every dialogue event on it, each
   new line one take of the given file (36 lines on Thrones). `audio_recipes_check` and `audio_music_check` pass on both games.
7. **done** Edits on v126: `audio_edit_check`, `audio_music_check` and `audio_recipes_check` pass on Thrones (replace,
   redirect, add and remove a variation, properties, action delay, references, delete, new event, music, voices). Fixed on the way:
   `remove_variation` left the sound's copies in other banks. Action delay and fade in the tool and the property names follow the
   layout (v126: 0x0F / 0x10, integer ms); the tool edits the same properties as on Attila (volume and pitch, IDs 0 and 2 in both
   layouts). In the app (a scripted run on Thrones): the 36 banks list, a dialogue event resolves with its groups, Audio Game Data
   reads 2,566 animations and shows a `.snd.meta` timeline with its trigger rows.
8. **done** Encoder on Thrones, without the 2017.1 oracle (docs/formats/wem.md, "Thrones of Britannia's files"): Thrones' 41,040
   Vorbis WEMs have the container WCE writes, use Wwise 2014's own setups at any rate (48 kHz included), and carry the same alloc
   sizes as `setup_allocs` wherever it has the setup; WCE's encoded mono and stereo at 48, 44.1 and 16 kHz match them field for
   field. Left for the oracle, if installed: Wwise 2017.1's own setup choice per rate (three Thrones setups, mono 31 and 36 kHz,
   are not in the 2014 grid).
9. **done** Docs: docs/formats/wwise_bank.md ("Version 126"), docs/re/audio.md (Thrones' files and voices; mod rules assumed, not
   checked in game), docs/tools/audio.md ("Games").

## In-game test pack (2026-12-06, user asked; both tests passed)

`wce_audio_test.pack` (built from Thrones' own packs, no launcher mods, by a throw-away example kept next to the pack as
`target/thrones_audio_test/make_pack.rs`; read back over the game's packs before handing over). Every sound in it is a tone
encoded by WCE (48 kHz mono, quality 4):

| Test | What changes | What to hear | If it is not heard |
|---|---|---|---|
| A, main menu | `frontend_environment`'s 5 loose WEMs: slow low pulses; `Front_End_Intro_Boom`'s loose WEM: a rising three-note chime | the chime as the menu comes up, then pulses instead of the ambience | loose WEMs from a mod pack, or WCE's encoding, are not taken by Thrones |
| B, battle | `battle_vo_orders.bnk` edited: a new `vo_battle_unit_selection` value `vo_battle_unit_wce_test` (36 lines like `vo_battle_unit_generic`, each a new streamed WEM), and every land unit's `selection_vo`, `selected_vo_secondary` and `selected_vo_tertiary` set to it | two short high beeps when selecting any unit (other order lines unchanged) | silence: the new value or the edited bank is not used; the original voices: the DB rows are not read for selection |

Result (user, 2026-12-06): **both worked**: the chime and the pulses on the main menu, the beeps on selecting units. Recorded in
docs/re/audio.md ("What a mod pack can change", "Thrones of Britannia's voices") and docs/tools/audio.md. Not covered: data
banks and UI sounds (assumed as in Attila), a new `vo_subculture` value in game.
