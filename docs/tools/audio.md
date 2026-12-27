# Audio tool (`wce_audio_tool`)

Behind the `audio` feature (on by default and in releases); the plan, its decisions and what is open are
[plans/audio.md](../plans/audio.md). The game's Wwise sound banks with names instead of IDs, on panels of their own (no 3D viewport):
**Audio Banks** (every bank, with its language where the game has one per language, and the player: the waveform as the progress bar,
play / pause / stop, loop, volume), **Audio Bank** (one bank's events, dialogue events, music, media and objects as readable trees; a
unit voice bank's Containers and Sounds tabs), **Audio Search** (names across every bank), **Audio Object** (the selected object's
fields, its waveform, *Used by*, *Delete...* with the game's uses as warnings, *New event playing this*, *Add to the animation
triggers*, the "Nothing triggers this event" warning) and **Audio Game Data** (animation sounds on a timeline, campaign ambience, the
sound DB tables, the localised voice banks). Edits (a sound replaced from WAV, Ogg or WEM, variations added and removed, properties,
music playlists and switches, unit voice lines) are one document, "Audio edits": Edit > Undo / Redo, History, File > Save (the edited
banks and files under the project's loose folder, the names given in the editor in `audio/names.txt`), File > Revert. Commands:
`audio_bank`, `audio_search`, `audio_select`, `audio_expand`, `audio_show`, `audio_volume`, `audio_animation`, `audio_replace`,
`audio_export`.

## Export

Sounds leave the editor as files other programs play, as edited (unsaved replacements included): **Audio Object > Export...** saves
what the selected object plays (one sound to a file; a container's variations or an event's sounds to a folder, one file each, named
after their objects), and right-clicking a bank in **Audio Banks** exports all its sounds (its sounds' and music tracks' files and the
media it holds). Formats: Ogg Vorbis (the WEM's own Vorbis data, no re-encode, where Vorbis and WAVE share the channel order; 3, 5
and 6-channel sounds and Thrones' PCM WEMs are encoded at aoTuV quality 0.6) and 16-bit PCM WAV (WAVE_FORMAT_EXTENSIBLE with Wwise's
speaker mask above 2 channels). `wce_audio::export`; format notes in [wem.md](../formats/wem.md), "Export"; gate `audio_export_check`.
`audio_export <ogg | wav> <object id | bank:name> <file or folder>` does the same from a script, without dialogs.

## Games

Attila and Rome 2 (bank version 112, files under `audio/`) and Thrones of Britannia (CA's version 126 of Wwise 2017.1, banks, WEMs
and `event_data.dat` under `audio/wwise/`; the triggers CSV and campaign `.amb` under `audio/`): the same panels and edits on each,
the property names, action delay and fade following the bank's layout (docs/formats/wwise_bank.md). Thrones' voices are dialogue
events on `vo_subculture`, `vo_actor` and `vo_battle_unit_selection`, chosen by the DB (docs/re/audio.md, "Thrones of Britannia's
voices"); Audio Game Data shows its subculture and faction voices. The library's recipes for a new voice culture and a new selection
line (`wce_audio::recipes::new_voice_culture`, `unit_voices::EditSet::add_selection_line`) are checked by `audio_recipes_check` and
have no panel yet. In Thrones, replaced loose WEMs, an edited event bank and a new selection value with its DB rows work in game
(2026-12-06); data banks and UI sounds are assumed to behave as in Attila.

Three Kingdoms (CA's version 129, `audio/wwise/`; docs/formats/wwise_bank_three_kingdoms.md): the banks, the music and their edits. Its
banks and voices come per language: the one the installed game speaks is shown, or the one the Audio language of the settings picks
(applying another one reads the banks again; edits not saved stay with their banks, the undo steps go). What the languages have alike
is edited in all of them. **Replace audio...** on a voice replaces it in the language shown, **In every language...** beside it in each
one the game's files have; a sound the languages share is replaced for all. It has no triggers CSV and no campaign `.amb`; its
`.snd.meta` (version 10) and the voices' actors are not read yet, and a new event is not added to `event_data.dat`. *Used by* also
lists what in the game's data names an event (`wce_audio::game_links`, on every game): DB rows, advice, movies, Lua scripts, and for
Three Kingdoms the music scripts and what its engine posts by itself.
