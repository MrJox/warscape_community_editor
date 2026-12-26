# Three Kingdoms' sound banks (bank version 129)

`BKHD` version `0x80000081`: CA's build of Wwise 2017.2, the next after Thrones of Britannia's 126 ([wwise_bank.md](wwise_bank.md),
which also has the containers and the objects of 112). `wce_audio_format::hirc::Layout::V129` names the layout; an object keeps what it
needs to be written back in it (`Object::write`), as for the other two. The layouts were checked against every bank of the game.

Gate: `audio_formats_check <game folder>` with `WCE_GAME_KEY=three_kingdoms` reads every copy of every bank, WEM and `event_data.dat`,
types each object and writes it back: all 86 banks and every typed object byte for byte (State 2427, Sound 309 167, Action 77 445,
Event 74 758, the containers, Bus 691, Auxiliary Bus 159, Attenuation 434, Dialogue Event 778, Effect ShareSet 238, Effect 1910, the
music objects). Left as bytes: the LFO and envelope modulators and the audio device (24 objects; not typed for Attila either).
`audio_edit_check` (replacing media, adding and removing variations, properties, new events) and `audio_music_check` pass on its banks.
`audio_decode_check` decodes every WEM to its header's frame count (157,576 WEMs, 121 hours of sound, and the 4,485 sounds held in
banks), `audio_export_check` exports them as Ogg and WAV files.

## What version 129 has of version 126

Sources without a file ID and offset, the state chunk's variable-length counts, an RTPC's variable-length parameter ID (all below 128),
an event's variable-length action count, the 3D positioning bit 4, the blend containers' and the dialogue events' fields, CA's music
fields, the property IDs (but 0x07 is the priority), and an action's delay (0x0F) and fade time (0x10) in integer milliseconds (its
Play actions: delays 10 to 60,000, fades 100 to 5,000).

## What it changes

- **Kinds after 15 are renumbered** (`bank::kind_name_in`): 16 Effect ShareSet, 17 Effect, 18 Auxiliary Bus, 19 LFO, 20 Envelope, 21
  Audio Device, 22 Time Modulator. The parser reads 16 / 17 / 18 as the earlier versions' 18 / 19 / 20; a bank keeps each object's own
  kind byte.
- **Sources:** stream type 1 is streamed from a loose file and 2 prefetched, then streamed (112 and 126: the other way round). Only
  source plug-ins (low nibble 2) have a parameter block. A type 0 source may have its media in a loose file too: its size in memory is
  then the file's (72,288 of 72,288).
- **Positioning:** the path is there when the 3D bits' bit 6 is not set (126: bit 4).
- **State chunk:** a third byte per state property, whether it is in dB.
- **State:** u16 count, u16 property IDs, then the f32 values.
- **Bus:** a u32 device share set after a parent ID of 0; the aux bits' bit 4 adds the reflections' bus after the four aux buses; the
  first effect and its share-set byte come before the override-attachment byte.
- **Effects:** after the RTPCs the state chunk, then u16 n, n (var parameter ID, u8 accumulation, f32 value).
- **`event_data.dat`** has a layout of its own ([sound_data.md](sound_data.md)).

## Languages

Three Kingdoms keeps a set of banks and voice files per language (`audio/wwise/english/`, `audio/wwise/chinese/`) holding the same
objects. `SoundLibrary::load` reads the audio language's first (the one the installed game speaks, unless Settings > Game > Audio
language or `WCE_AUDIO_LANGUAGE` names one): that language's copy of an object is the one shown. An edit goes into it and into every
copy equal to it, in the other language's bank too. That is nearly every object but the sounds: the 36,368 actions, 36,092 events,
6,679 random containers, 670 actor-mixers, 304 dialogue events and 100 switches in both languages' banks are the same byte for byte,
while 70,547 sounds differ and 938 are the same. So a container's volume or a variation is edited in both languages, a differing
sound's own properties in the chosen one only. The tool names such a bank with its language, `global_movies__core (english)`
(`BankEntry::label`), and the message of an edit names the banks it went to.

Seven more languages come in a language pack instead (`local_fr`, `_ge`, `_it`, `_kr`, `_pl`, `_ru`, `_sp`; the other packs have no
sounds): 17 banks of the same names as the two folders' and about 62,300 WEMs, all directly in `audio/wwise/`, at the same paths in
each pack. The pack a bank comes from tells its language (`GameProfile::voice_packs`). The game looks in `audio/wwise/<language>/`
first and then in `audio/wwise/` (read in its program, not tested with a mod's French file), so an edit of a French bank is written to
`audio/wwise/french/`: beside the shared banks it would be every other language pack's too.

## Media: where it is, and what a bank says of it

A source's language bit (`source_bits` 1) is the file's folder: 142,446 sources of the language banks have it and name a file of their
language's folder (7 have none), all others are without it and name one of `audio/wwise/`, those 214 of the language banks too. No ID
is in both kinds of folder. `SoundLibrary::media_path` gives the path from it.

| Stream type | In memory | Sources |
|---|---|---|
| 0, a loose file | the whole file: its size | 72,288 |
| 0, in the bank | the media's size (only `campaign_environment__core.bnk` holds sounds) | 47,868 |
| 1, streamed | not used, though not 0 (857 bytes and more) | 45 |
| 2, prefetched | the file's start, 202 to 13,080 bytes (half under 1,850); 7 without a file: 0 | 188,752 |

A file replaced under its ID makes that number stale. `EditSet::replace_audio` sets it to the new file's size for type 0 and makes a
type 2 source stream (type 1, size 0), in every bank whose sources play that file and in no other: type 1 with size 0 is what every new
sound gets and plays in game, type 2 with size 0 crashed a battle's loading screen. What a wrong size other than 0 does is not known.
Media held in a bank goes to a loose file of a new ID, streamed, as for the other games.
