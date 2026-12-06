# Audio: Thrones of Britannia support

**Status** (2026-12-06, branch `audio-thrones`): decisions taken, nothing built. Next: step 1 (find the Wwise build), then step 2.
Harness: Thrones' own banks and WEMs (round trips, decode), and the matching Wwise as a dev-only oracle once installed.

User report: the Audio tool opens Thrones' banks but plays nothing. The Audio tool for Attila and Rome 2: [audio.md](audio.md).

## Decisions (user, 2026-12-06)

| Area | Decision |
|---|---|
| Scope | Full parity with Attila, staged: playback first, then every edit, music, recipes, DB, VO and save, each checked on Thrones' files. |
| Oracle | The Wwise build that matches Thrones' banks, installed by the user as a second dev-only oracle next to 2014.1.3. |
| In game | No in-game checks: Attila's rules for mod packs (edited `*_data.bnk` ignored, UI sounds not changed by banks) are assumed, and noted as unverified for Thrones in docs/re/audio.md. |

## What Thrones has (checked 2026-12-06)

- `sound.pack`: 26 banks, `event_data.dat` and 29,474 WEMs, all under `audio/wwise/` (Attila: `audio/`). `music.pack`: 303 WEMs, no
  banks (the music banks `battle_music`, `campaign_music`, `global_music` are in `sound.pack`). Also `local_en.pack` and
  `local_en_shared_rome2.pack`: not looked at yet.
- Banks: `BKHD` version `0x8000007E` (126 with the high bit set), header 0x18 bytes (`init.bnk` 0x20). Attila's are 112.
- WEMs: the same RIFF layout as Attila's (0x42-byte `fmt`, Wwise Vorbis codec `0xFFFF`, `JUNK` + `akd ` in some); the codebook
  library and setups are not checked yet.

## Why nothing plays

- `wce_audio_format::hirc::parse` types objects only for bank version 112 (`hirc::VERSION`): a v126 bank has no typed objects, so
  nothing resolves to a source.
- `SoundLibrary::media_of` and every edit write streamed WEMs at `audio/<id>.wem`; Thrones' are at `audio/wwise/<id>.wem`, so they show
  as missing. `event_data.dat` and `sound_animation_triggers.csv` are read at fixed `audio/` paths too.

## Steps

1. **todo** Find the Wwise build that writes bank v126 (wwiser's version table, the banks' plug-in IDs) and tell the user which to
   install; record it in docs/formats/wwise_bank.md.
2. **todo** Bank version: compare the version without the high bit; keep the stored value byte for byte. Round-trip all 26 banks.
3. **todo** Game paths: an audio folder per game (`GameProfile`: `audio/` or `audio/wwise/`) used by the library, names, references,
   edits, music, unit voices and recipes; writes go to the game's folder.
4. **todo** v126 HIRC layouts for every kind the tool types (sounds, containers, events, actions, buses, music): diff against v112,
   typed views keyed on version, typed round trip of every object of every Thrones bank.
5. **todo** WEM: check the codebook library and setups of Thrones' WEMs; decode all of them (playback works here).
6. **todo** `event_data.dat`, `.snd.meta`, triggers, campaign `.amb`, sound DB tables, VO packs: read Thrones' versions and fill the
   names and Audio Game Data.
7. **todo** Edits on v126: replace, add and remove variations, music, recipes, unit voices; minimal-edit diffs on Thrones' banks.
8. **todo** Encoder against the new oracle: Thrones' setups and alloc sizes; tests skipped without the oracle.
9. **todo** Docs: docs/re/audio.md (Thrones section, rules unverified in game), docs/tools/audio.md, docs/formats/*.
