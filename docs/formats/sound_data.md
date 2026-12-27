# The game's other sound data

`event_data.dat`, `.snd.meta` with `sound_animation_triggers.csv`, and campaign ambience (`.amb` + `.xml`). Read and written by
`wce_audio_format` (`event_data`, `triggers`, `amb`) and `wce_formats::anim_meta` (`.snd.meta`); gates `audio_formats_check` and
`unit_formats_check`. Checked 2026-11-19 on Attila + TDD v1.2.0 and Rome 2: every copy written back byte for byte.

## `audio/event_data.dat`

The game's list of sound names. u32 integers, strings as u32 length + UTF-8. Six sections, in order:

1. Events: [n] (name, 4-byte value read as f32: 0 for most, 57 distinct values in Attila such as 32, 35, 133, 140; meaning not known).
2. State groups: [n] (name, [n] state names): `VO_battle_actor`, `VO_battle_culture`, `VO_battle_order` (517 states)...
3. More state groups, same shape: `Mixer`, `Music_Dynamic`, `animation_data_pool`...
4. Dialogue events: [n] (name, [n] u32 state group IDs).
5. Game parameters: [n] names (`meter_advice`, `setting_music_battle_intensity_...`).
6. Dialogue trees: [n] (u32 dialogue event ID, [n] (u32 state ID, [n] u32 child state IDs)).

Attila: 1,864 events, 32 + 37 groups, 171 dialogue events, 393 parameters, 98 trees. Rome 2: 1,361 (`sound.pack`) and 1,523
(`sound_rome2.pack`) events. Every string hashes (FNV-1, lower case) to an ID the banks use, so the file is a names source. The same
layout reads exactly in all three files; TheAssetEditor's variant with min/max floats per parameter fits neither game.

### Three Kingdoms' `audio/wwise/event_data.dat`

The same first four sections, but each event has a u32 after its value: 1 for 38,531 of the 38,636 events, 0 for 105 (such as
`Play_hbc_lady_zhurong_ai_land_aggressive_01`); its meaning is not known. Then:

5. Game parameters: [n] (name, f32 min, f32 max).
6. Names: [n] (57: the environments' reverb buses, `Battle_Reverb_Forest_FL`...).
7. Per language: [n] (language, [n] (event, f32 volume)); nine languages, about 8,030 events in six of them and 94 in the others.
   The file may end before this section (`None` in `ThreeKingdoms::language_volumes`), which is not the same as a count of 0.

It has no dialogue trees. The game's file is written back byte for byte (`audio_formats_check`).

## Three Kingdoms' music scripts: `audio/scripts/*_music.dat`

`campaign_music.dat` (version 2) and `battle_music.dat` (version 1) are compiled state machines that post the music's events. Little
endian, a string an i32 length and its bytes: i32 version, [n] (string name, i32 value), [n] (name, f32 value), [n] (name, string
value), then the string pool [n] string. The states and their code follow (11,854 of `campaign_music.dat`'s 71,833 bytes are before
them); they are not read. `wce_audio::game_links::music_script_strings` takes the names and the pool, among them the events' names.

## `.snd.meta` and `audio/sound_animation_triggers.csv`

A `.snd.meta` sits next to an animation (`animations/.../<clip>.snd.meta`, 2,924 in Attila's `data.pack`) and has the `.meta` layout
(`wce_formats::anim_meta`): u32 version 2, u32 count, entries (u16-length kind, u32 version, f32 start, f32 end, u16-length tag,
fields). Its entries are `SOUND_TRIGGER` (two u32: the trigger and the bone it comes from, 0 in the files seen) at the frame the sound
fires, `SOUND_IMPACT` (what hits, what it lands on), `SOUND_ATTACK_TYPE` and `SOUND_DEFEND_TYPE` (one of the two, and how long it
blends in and out). Sounds are also in 1,415 `.meta` files, mostly where the clip's `.snd.meta` has none. Both files hold the same
kinds of entry; what the 27 kinds and their fields are is in `wce_formats::anim_events`. An entry whose start and end are 0 is there
all through the clip, if it is of a kind that lasts.

The trigger is a 0-based data-row index into `sound_animation_triggers.csv` (`bird_cycle.snd.meta`'s 84 is `50_Bird_Wing_Flaps`; a
boar's 92 to 94 are footsteps). The row names the events it fires (`sound_event_name_battle`, `..._battle_end`,
`..._campaign`, `..._campaign_end`) and its conditions (entities inside and outside, ground, entity, armour, gender, melee weapon,
shield...). Attila: 168 rows, 24 columns; Rome 2: 163 rows, 18 (`sound.pack`) and 20 (`sound_rome2.pack`) columns.

## Campaign ambience: `audio/<map>.amb` + `.xml`

`.amb` (Attila: `main_attila_map`, `bel_attila_map`, `cha_attila_map` in `data.pack`; Rome 2: seven maps): u32 count, then per
emitter a u32 event ID, a u32 point count and the points (f32 x, y, z; y is 0 in every file). The events are
`campaign_spot_ambience_*`: coastal waves (cliff, beach), forests (alpine, European, Mediterranean, desert), rivers, lakes,
mountains, open fields, a volcano. Attila's main map: 2,799 emitters, 5,798 points. The points are campaign map coordinates (main map
x 0 to about 1,000).

The `.xml` of the same name: `<settings>` with the listener scaling factor and the climate blend distances and offsets (start, end),
optionally per season (`season="Winter"`).
