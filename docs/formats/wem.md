# Wwise sound files (`.wem`)

Read and written by `wce_audio_format::wem`; gate `audio_formats_check`. Checked 2026-11-19: all 44,802 WEMs of Attila + TDD v1.2.0
and 42,371 of Rome 2 are Wwise Vorbis and written back byte for byte, and every one's codebook hash is the FNV-1 of its setup packet.

## Container

RIFF `WAVE`: `fmt ` (0x42 bytes), `data`, and in some files `JUNK` + `akd `, or `LIST` + `cue ` (+ `smpl` for loops). Odd chunks
are padded to even.

`fmt `: u16 codec (0xFFFF Wwise Vorbis), u16 channels, u32 rate, u32 average bytes per second (data size x rate / frames), u16
block align 0, u16 bits 0, u16 extension size 0x30, u16 (0 from Wwise 2014.1 for 16-bit sources; 16 or 24 in some multichannel
vanilla files: metadata), u32 channel mask (mono 0x4, stereo 0x3, quad 0x603, 5 channels 0x607, 5.1 0x60F), then the 0x2A-byte
Vorbis header:

| Offset | Field | Value |
|---|---|---|
| 0x00 | total PCM frames | |
| 0x04 | loop start packet offset | the setup packet's size with its 2-byte header: the first audio packet, relative to the end of the seek table |
| 0x08 | loop end packet offset | data size minus the seek table |
| 0x0C | u16 loop begin extra, u16 loop end extra | 0, last granule extra |
| 0x10 | seek table size | 0 (Wwise's Voice preset), 0x80 (Music preset) |
| 0x14 | Vorbis data offset | seek table + setup packet |
| 0x18 | u16 max packet size, u16 last granule extra | largest audio packet; samples decoded past the frame count |
| 0x1C, 0x20 | decoder alloc size, x64 alloc size | fixed per setup (the same for any channel count) |
| 0x24 | codebook hash | FNV-1 32 (no lower-casing, `fnv::bytes`) of the setup packet's payload |
| 0x28, 0x29 | blocksize exponents | 8/11 in most files |

`data`: [seek table], the setup packet (u16 size + payload), then audio packets (u16 size + payload; no granule).

## Vanilla files (the 1,478 WEMs of Attila's `sound.pack`, 2026-11-19)

- All Wwise Vorbis (codec `0xFFFF`), all with a 0x42-byte `fmt ` (the `vorb` data embedded: sample count, setup and first audio packet
  offsets, uid, blocksize exponents). Chunks: `fmt`+`data` (1,314), plus `JUNK`+`akd ` (155), `LIST`+`cue `(+`smpl`) (9).
- Channels 1 (1,227), 2 (230), 6 (7), 5 (12), 4 (2). Sample rates mostly 28,000 Hz (1,132) and 32,000 (189); 15 others from 11,025 to
  48,000 (Wwise's sample-rate conversion settings).
- Blocksizes 2^8/2^11 (1,389), 2^9/2^9, 2^9/2^10, 2^10/2^10.
- The setup packet references codebooks by 10-bit ID (18 to 44 per file, highest ID 462): Wwise's built-in codebook library, not inline
  codebooks. An encoder must emit streams that use only codebooks of that library.
- Bitrate: median 57 kbps per channel (10th percentile 47, 90th 67).

## Thrones of Britannia's files (the 41,040 Vorbis WEMs of its packs, 2026-12-06)

- The same container as Attila's: every one a 0x42-byte `fmt ` with a 0x30 extension, the same chunk sets (`fmt`+`data` 28,654;
  plus `JUNK`+`akd `, `cue `+`LIST`, `smpl`), blocksizes 2^8/2^11, 2^9/2^10, 2^9/2^9. Plus 16 PCM files (codec `0xFFFE`).
- 26 setups. Wwise 2014's own (rate independent) are common and played at any rate: `0xb3dea448` (8,120, mono 44.1 kHz),
  `0xfc772c73` (4,860), `0xa9c4c4fd` (1,548), `0x062701c9` (398, stereo **48 kHz**), `0xd54ba8e8`, `0x1c16ebee` (6 channels).
  The rest are made for the file's rate (as Attila's older files): `0x081e7c2f` (12,973, mono 48 kHz), `0x87334b8f` (7,973),
  `0xccdf0543`, `0xc28e8c38`, `0xec69cb18`...; three (`0x175ef0e9`, `0x2608a43a`, `0x6d241351`, mono 31 and 36 kHz) are not in the
  oracle grid. Every file's decoder alloc sizes equal `setup_allocs::SETUP_ALLOCS` wherever the table has its setup.
- So WCE's encoder output fits Thrones without a Wwise 2017.1 oracle: it writes Wwise 2014's setups (mono 48 kHz at quality 4:
  `0xb3dea448`, allocs 18,180 / 18,636; stereo: `0xd54ba8e8`), `fmt`+`data`, blocksizes 2^8/2^11, all as Thrones' own files have
  them. What only the oracle could add: which setup Wwise 2017.1 itself picks for a rate (the per-rate ones above suggest it may
  differ from 2014's), which matters for matching Wwise's output, not for the game reading WCE's.

## Wwise Vorbis

A Vorbis stream with Wwise's packing (what ww2ogg undoes; the encoder does the reverse):

- The setup packet drops the `vorbis` header, the time section, the floor types (always 1), the mappings' types, the modes' window
  and transform types and the framing bit, and writes residue types in 2 bits. Codebooks are 10-bit IDs into Wwise's built-in
  library (aoTuV 6.03's books, 598 entries; ww2ogg's `packed_codebooks_aoTuV_603.bin`). Vanilla setups use 18 to 44 codebooks, IDs
  up to 462; all of vanilla uses 23 distinct setups.
- 26 codebook contents are in the library twice. Wwise uses the copies that keep a quality level's block of IDs contiguous: choose
  the assignment minimising the sum of each ID's distance to its nearest other ID (ties: lowest IDs). This reproduces all 18
  distinct setups of vanilla and Wwise 2014.1.3's output.
- Audio packets drop the packet-type bit and, for long blocks, the previous/next window flags (a decoder recomputes them from the
  neighbouring packets' modes). A packet is ceil((bits - 1 - 2 for long blocks) / 8) bytes of the encoder's exact bit count.

## The Wwise 2014.1.3 oracle (2026-11-19)

Headless conversion works: `WwiseCLI.exe <project>.wproj -ConvertExternalSources Windows <list>.wsources -ExternalSourcesOutput Windows
<dir>` on a scratch copy of the SDK's `samples/IntegrationDemo/WwiseProject` (2014 has no `-CreateNewProject`); its `Voice` and `Music`
conversion ShareSets are Vorbis on Windows. The output has vanilla's exact layout (0x42 `fmt`, external codebook IDs, blocksizes 8/11);
only the `uid` differs per file.

## Setups by quality, channels and rate (oracle grid, 2026-11-19)

Wwise 2014.1.3 converting test WAVs for every Vorbis quality 0 to 10, 1, 2, 4, 5 and 6 channels and 8 rates (11,025 to 48,000 Hz):

- One setup per quality and channel layout, **whatever the sample rate**: Wwise chooses the Vorbis setup as for 44.1 kHz and writes
  the real rate in the header (so most vanilla 28 kHz mono files share setup 997642109, aoTuV's quality 0 at 44.1 kHz).
- aoTuV at quality Q/10 and 44.1 kHz gives Wwise's setup for qualities 0 and 2 to 10 with 1 to 5 channels. Quality 1 differs (Wwise's
  899852801 is not any aoTuV quality from -0.2 to 0.15: its aoTuV build differs in that band).
- More than 2 channels: Wwise uses the uncoupled setup, the mono one (6-channel quality 4 = mono quality 4 = 3017712712). Stock aoTuV
  picks its 5.1 template for 6 channels, whose codebooks are not in Wwise's library.
- The decoder alloc sizes depend only on the setup (the same for every channel count); the x64 size is the 32-bit one plus 8 bytes per
  codebook plus 144 (92 for the 512/512 blocksize setups). The sizes are kept in a table (`wce_audio::setup_allocs`, 35 setups: the
  grid's and vanilla's); a formula from the codebooks came close (about 4 bytes per used entry) but not exact.

## Export (`wce_audio::export`)

- **Ogg**: the rebuilt standard packets (what [`decode`] feeds lewton) in Ogg pages: the identification header alone on page 0, the
  comment (vendor, `TITLE`) and setup headers on page 1, audio pages closed at the first packet boundary past 4 KB. Granules: a
  packet ends previous/4 + own/4 frames after the one before (none for the first); the last page's granule is the header's frame
  count, which cuts the samples Wwise decodes past the end, so the Ogg decodes to exactly what `decode_wem` gives.
- **Channel order**: Wwise keeps WAVE order (FL FR FC LFE SL SR). Vorbis's is the same for 1, 2 and 4 channels, so those are stream
  copies; for 3, 5 and 6 channels (Vorbis: L C R / FL C FR RL RR / + LFE last) the channels would be swapped in a player, so these
  are decoded, reordered and encoded again (aoTuV at the sound's own rate, quality 0.6). Thrones' 16-bit PCM WEMs are encoded too.
- **WAV**: 16-bit PCM; above 2 channels WAVE_FORMAT_EXTENSIBLE with Wwise's speaker mask (3: 0x7, 4: 0x603, 5: 0x607, 6: 0x60F).

## Encoding (docs/plans/audio.md, step 1)

aoTuV (libvorbis 1.3.x with aoTuV's encoder) produces Wwise's own setups: at quality 0.4 the setup of Wwise's Voice preset byte
for byte, at 0.0 vanilla's most common mono setup. Re-encoding 7 vanilla files (mono to 5.1): the same setup as Wwise's, size 0.1 to
3.1 % smaller, SNR equal or higher; not bit-identical (Wwise's encoder is a modified aoTuV). An aoTuV-encoded WEM plays in the game
(2026-11-19, the main menu's ambience stream replaced by a mod pack).
