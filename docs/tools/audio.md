# Audio tool (`wce_audio_tool`)

Behind the `audio` feature (on by default and in releases); the plan, its decisions and what is open are
[plans/audio.md](../plans/audio.md). The game's Wwise sound banks with names instead of IDs, on panels of their own (no 3D viewport):
**Audio Banks** (every bank, and the player: the waveform as the progress bar, play / pause / stop, loop, volume), **Audio Bank** (one
bank's events, dialogue events, music, media and objects as readable trees; a unit voice bank's Containers and Sounds tabs), **Audio
Search** (names across every bank), **Audio Object** (the selected object's fields, its waveform, *Used by*, *Delete...* with the
game's uses as warnings, *New event playing this*, *Add to the animation triggers*, the "Nothing triggers this event" warning) and
**Audio Game Data** (animation sounds on a timeline, campaign ambience, the sound DB tables, the localised voice banks). Edits (a sound
replaced from WAV, Ogg or WEM, variations added and removed, properties, music playlists and switches, unit voice lines) are one
document, "Audio edits": Edit > Undo / Redo, History, File > Save (the edited banks and files under the project's loose folder, the
names given in the editor in `audio/names.txt`), File > Revert. Commands: `audio_bank`, `audio_search`, `audio_select`, `audio_expand`,
`audio_show`, `audio_volume`, `audio_animation`.
