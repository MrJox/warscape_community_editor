//! Exports a sound as a file other programs play: a 16-bit PCM WAV, or an Ogg Vorbis. The Ogg is the WEM's own Vorbis stream in
//! Ogg pages (no re-encode, the game's exact sound) where Vorbis and WAVE agree on the channel order (mono, stereo, quad); 3, 5 and
//! 6-channel sounds and PCM WEMs (Thrones) are decoded, put in Vorbis's channel order and encoded with aoTuV. docs/formats/wem.md,
//! "Export".

use wce_audio_format::fnv;

use crate::decode::{Pcm, decode_wem, vorbis_stream};
use crate::encode::{EncodedPacket, run_encoder};
use crate::{AudioError, Result};

/// A file format to export to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// 16-bit PCM WAV.
    Wav,
    /// Ogg Vorbis.
    Ogg,
}

impl Format {
    pub const ALL: [Self; 2] = [Self::Ogg, Self::Wav];

    /// The file extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Ogg => "ogg",
        }
    }

    /// The name shown in the editor.
    pub fn label(self) -> &'static str {
        match self {
            Self::Wav => "WAV (16-bit PCM)",
            Self::Ogg => "Ogg Vorbis",
        }
    }
}

/// The aoTuV quality (-0.1 to 1) of the Ogg export's encode (3, 5 and 6 channels, PCM WEMs): above the game's own (0 to 0.4) so a
/// second generation loses little.
const REENCODE_QUALITY: f32 = 0.6;

/// The vendor string in the Ogg's comment header.
const VENDOR: &str = "Warscape Community Editor";

/// Exports a WEM; `title` goes in the Ogg's `TITLE` comment (none when empty).
///
/// # Errors
///
/// When the WEM does not decode (not a v112 Wwise Vorbis WEM), or the re-encode fails.
pub fn export_wem(wem: &[u8], format: Format, title: &str) -> Result<Vec<u8>> {
    match format {
        Format::Wav => Ok(wav_bytes(&decode_wem(wem)?)),
        Format::Ogg => ogg_from_wem(wem, title),
    }
}

/// A 16-bit PCM WAV of a sound; more than 2 channels get WAVE_FORMAT_EXTENSIBLE with the speaker mask Wwise uses.
pub fn wav_bytes(pcm: &Pcm) -> Vec<u8> {
    let ch = pcm.channels.max(1);
    let rate = pcm.sample_rate.max(1);
    let data: Vec<u8> = pcm.samples.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16).flat_map(i16::to_le_bytes).collect();
    let extensible = ch > 2;

    let mut fmt = vec![];
    fmt.extend((if extensible { 0xFFFEu16 } else { 1 }).to_le_bytes());
    fmt.extend(ch.to_le_bytes());
    fmt.extend(rate.to_le_bytes());
    fmt.extend((rate * u32::from(ch) * 2).to_le_bytes());
    fmt.extend((ch * 2).to_le_bytes());
    fmt.extend(16u16.to_le_bytes());
    if extensible {
        fmt.extend(22u16.to_le_bytes());
        fmt.extend(16u16.to_le_bytes());
        fmt.extend(speaker_mask(ch).to_le_bytes());
        // KSDATAFORMAT_SUBTYPE_PCM.
        fmt.extend([0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
    }

    let mut out = Vec::with_capacity(28 + fmt.len() + data.len());
    out.extend(b"RIFF");
    out.extend((20 + fmt.len() as u32 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend((fmt.len() as u32).to_le_bytes());
    out.extend(fmt);
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

/// The WAVE speaker mask for a channel count, as Wwise writes them (docs/formats/wem.md).
fn speaker_mask(channels: u16) -> u32 {
    match channels {
        1 => 0x4,
        2 => 0x3,
        3 => 0x7,
        4 => 0x603,
        5 => 0x607,
        6 => 0x60F,
        7 => 0x70F,
        8 => 0x63F,
        _ => 0,
    }
}

/// For the channel counts where Vorbis's order differs from WAVE's: Vorbis's channel `i` is the WEM's channel `order[i]`.
fn vorbis_order(channels: u16) -> Option<&'static [usize]> {
    match channels {
        // L C R from FL FR FC.
        3 => Some(&[0, 2, 1]),
        // FL C FR RL RR from FL FR FC SL SR.
        5 => Some(&[0, 2, 1, 3, 4]),
        // FL C FR RL RR LFE from FL FR FC LFE SL SR.
        6 => Some(&[0, 2, 1, 4, 5, 3]),
        _ => None,
    }
}

/// An Ogg Vorbis of a WEM: its own stream where it is Vorbis in an order Vorbis shares, else encoded from its samples.
fn ogg_from_wem(wem: &[u8], title: &str) -> Result<Vec<u8>> {
    let serial = fnv::bytes(wem);
    let stream = match vorbis_stream(wem) {
        Ok(stream) if vorbis_order(stream.channels).is_none() => stream,
        Ok(_) | Err(AudioError::Unsupported(_)) => return ogg_encoded(&decode_wem(wem)?, serial, title),
        Err(e) => return Err(e),
    };

    // A packet decodes the right half of the previous block and the left half of its own: previous/4 + own/4 frames, none for the
    // first. The last page's granule is the sound's length, which cuts what Wwise decodes past it.
    let mut granule = 0u64;
    let mut previous = None;
    let packets: Vec<(&[u8], i64)> = stream
        .packets
        .iter()
        .map(|(bytes, block)| {
            if let Some(p) = previous {
                granule += u64::from(p / 4 + block / 4);
            }
            previous = Some(*block);
            (bytes.as_slice(), granule.min(stream.total_frames) as i64)
        })
        .collect();
    Ok(ogg(serial, &stream.ident, &comment_header(title), &stream.setup, &packets))
}

/// An Ogg Vorbis encoded with aoTuV from a sound in WAVE channel order.
fn ogg_encoded(pcm: &Pcm, serial: u32, title: &str) -> Result<Vec<u8>> {
    if pcm.frames() == 0 {
        return Err(AudioError::Invalid("an empty sound".into()));
    }
    let reordered;
    let pcm = match vorbis_order(pcm.channels) {
        Some(order) => {
            let ch = usize::from(pcm.channels);
            let samples = pcm.samples.chunks_exact(ch).flat_map(|frame| order.iter().map(|&c| frame[c])).collect();
            reordered = Pcm { samples, ..pcm.clone() };
            &reordered
        }
        None => pcm,
    };
    let encoded = unsafe { run_encoder(pcm, i64::from(pcm.sample_rate), REENCODE_QUALITY)? };
    let packets: Vec<(&[u8], i64)> =
        encoded.packets.iter().map(|EncodedPacket { bytes, granule, .. }| (bytes.as_slice(), *granule)).collect();
    Ok(ogg(serial, &encoded.ident, &comment_header(title), &encoded.setup, &packets))
}

/// A Vorbis comment header with the vendor and, when given, a title.
fn comment_header(title: &str) -> Vec<u8> {
    let mut out = vec![3];
    out.extend(b"vorbis");
    out.extend((VENDOR.len() as u32).to_le_bytes());
    out.extend(VENDOR.as_bytes());
    if title.is_empty() {
        out.extend(0u32.to_le_bytes());
    } else {
        let comment = format!("TITLE={title}");
        out.extend(1u32.to_le_bytes());
        out.extend((comment.len() as u32).to_le_bytes());
        out.extend(comment.as_bytes());
    }
    out.push(1);
    out
}

/// An Ogg stream: the identification header alone on the first page, the comment and setup headers on the second, then the audio
/// packets (with their granule positions).
fn ogg(serial: u32, ident: &[u8], comment: &[u8], setup: &[u8], packets: &[(&[u8], i64)]) -> Vec<u8> {
    let mut pager = Pager::new(serial);
    pager.packet(ident, 0);
    pager.flush(false);
    pager.packet(comment, 0);
    pager.packet(setup, 0);
    pager.flush(false);
    for &(bytes, granule) in packets {
        pager.packet(bytes, granule);
    }
    pager.flush(true);
    pager.out
}

/// The body size after which a page is closed at the next packet boundary.
const PAGE_BODY: usize = 4096;

/// Lays packets out in Ogg pages.
struct Pager {
    out: Vec<u8>,
    serial: u32,
    sequence: u32,
    lacing: Vec<u8>,
    body: Vec<u8>,
    /// The granule of the last packet that ends on the page being built; -1 while none does.
    granule: i64,
    /// The page being built starts inside a packet.
    continued: bool,
}

impl Pager {
    fn new(serial: u32) -> Self {
        Self { out: vec![], serial, sequence: 0, lacing: vec![], body: vec![], granule: -1, continued: false }
    }

    fn packet(&mut self, bytes: &[u8], granule: i64) {
        if self.body.len() >= PAGE_BODY {
            self.flush(false);
        }
        let mut rest = bytes;
        loop {
            let take = rest.len().min(255);
            self.lacing.push(take as u8);
            self.body.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            let ends = take < 255;
            if ends {
                self.granule = granule;
            }
            if self.lacing.len() == 255 {
                self.flush(false);
                self.continued = !ends;
            }
            if ends {
                break;
            }
        }
    }

    /// Writes the page being built (also an empty one when it is the last, to carry the end-of-stream flag).
    fn flush(&mut self, last: bool) {
        if self.lacing.is_empty() && !last {
            return;
        }
        let mut flags = 0u8;
        if self.continued {
            flags |= 1;
        }
        if self.sequence == 0 {
            flags |= 2;
        }
        if last {
            flags |= 4;
        }

        let start = self.out.len();
        self.out.extend(b"OggS");
        self.out.push(0);
        self.out.push(flags);
        self.out.extend(self.granule.to_le_bytes());
        self.out.extend(self.serial.to_le_bytes());
        self.out.extend(self.sequence.to_le_bytes());
        self.out.extend(0u32.to_le_bytes());
        self.out.push(self.lacing.len() as u8);
        self.out.extend(&self.lacing);
        self.out.extend(&self.body);
        let crc = crc(&self.out[start..]);
        self.out[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());

        self.sequence += 1;
        self.lacing.clear();
        self.body.clear();
        self.granule = -1;
        self.continued = false;
    }
}

/// Ogg's CRC-32 (polynomial 0x04C11DB7, not reflected, initial 0).
fn crc(bytes: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|i| (0..8).fold((i as u32) << 24, |r, _| if r & 0x8000_0000 != 0 { (r << 1) ^ 0x04C1_1DB7 } else { r << 1 }))
    });
    bytes.iter().fold(0u32, |c, &b| (c << 8) ^ table[((c >> 24) as u8 ^ b) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::encode_wem;

    fn tone(channels: u16, rate: u32, seconds: f32) -> Pcm {
        let frames = (rate as f32 * seconds) as usize;
        let samples = (0..frames)
            .flat_map(|n| {
                (0..channels).map(move |c| 0.3 * (std::f32::consts::TAU * (220.0 + 110.0 * f32::from(c)) * n as f32 / rate as f32).sin())
            })
            .collect();
        Pcm { channels, sample_rate: rate, samples }
    }

    /// The pages of an Ogg: (flags, granule, sequence, lacing values), each page's CRC checked.
    fn pages(ogg: &[u8]) -> Vec<(u8, i64, u32, Vec<u8>)> {
        let mut out = vec![];
        let mut at = 0;
        while at < ogg.len() {
            assert_eq!(&ogg[at..at + 4], b"OggS");
            let count = usize::from(ogg[at + 26]);
            let lacing = ogg[at + 27..at + 27 + count].to_vec();
            let len = 27 + count + lacing.iter().map(|&l| usize::from(l)).sum::<usize>();
            let mut page = ogg[at..at + len].to_vec();
            let stored = u32::from_le_bytes(page[22..26].try_into().unwrap());
            page[22..26].fill(0);
            assert_eq!(crc(&page), stored);
            let granule = i64::from_le_bytes(ogg[at + 6..at + 14].try_into().unwrap());
            let sequence = u32::from_le_bytes(ogg[at + 18..at + 22].try_into().unwrap());
            out.push((ogg[at + 5], granule, sequence, lacing));
            at += len;
        }
        out
    }

    #[test]
    fn crc_matches_ogg() {
        // libogg's CRC of "123456789" (CRC-32/MPEG-2 without the final xor and with initial 0: CRC-32/BZIP2's core).
        assert_eq!(crc(b"123456789"), 0x89A1_897F);
    }

    /// The packets of an Ogg, put back together from the pages' lacing.
    fn packets(ogg: &[u8]) -> Vec<Vec<u8>> {
        let (mut out, mut current, mut at) = (vec![], vec![], 0);
        while at < ogg.len() {
            let count = usize::from(ogg[at + 26]);
            let mut body = at + 27 + count;
            for &l in &ogg[at + 27..at + 27 + count] {
                current.extend_from_slice(&ogg[body..body + usize::from(l)]);
                body += usize::from(l);
                if l < 255 {
                    out.push(std::mem::take(&mut current));
                }
            }
            at = body;
        }
        assert!(current.is_empty());
        out
    }

    /// Decodes an Ogg's packets with lewton, cut at the last granule.
    fn decode_ogg(ogg: &[u8]) -> Pcm {
        use lewton::audio::{PreviousWindowRight, read_audio_packet_generic};
        use lewton::header::{read_header_ident, read_header_setup};
        use lewton::samples::InterleavedSamples;

        let packets = packets(ogg);
        let ident = read_header_ident(&packets[0]).unwrap();
        lewton::header::read_header_comment(&packets[1]).unwrap();
        let setup = read_header_setup(&packets[2], ident.audio_channels, (ident.blocksize_0, ident.blocksize_1)).unwrap();
        let mut pwr = PreviousWindowRight::new();
        let mut samples = vec![];
        for p in &packets[3..] {
            let decoded: InterleavedSamples<f32> = read_audio_packet_generic(&ident, &setup, p, &mut pwr).unwrap();
            samples.extend(decoded.samples);
        }
        let frames = pages(ogg).last().unwrap().1 as usize;
        samples.truncate(frames * usize::from(ident.audio_channels));
        Pcm { channels: u16::from(ident.audio_channels), sample_rate: ident.audio_sample_rate, samples }
    }

    /// The correlation of channel `a` of one sound with channel `b` of another.
    fn correlation(x: &Pcm, a: usize, y: &Pcm, b: usize) -> f32 {
        let xs = x.samples.iter().skip(a).step_by(usize::from(x.channels));
        let ys = y.samples.iter().skip(b).step_by(usize::from(y.channels));
        let (mut xy, mut xx, mut yy) = (0.0, 0.0, 0.0);
        for (p, q) in xs.zip(ys) {
            xy += p * q;
            xx += p * p;
            yy += q * q;
        }
        xy / (xx * yy).sqrt()
    }

    #[test]
    fn lossless_ogg_decodes_to_the_wems_samples() {
        for (channels, rate) in [(1, 28_000), (2, 44_100), (4, 32_000)] {
            let wem = encode_wem(&tone(channels, rate, 1.5), 4).unwrap();
            let ogg = export_wem(&wem, Format::Ogg, "").unwrap();
            let stream = vorbis_stream(&wem).unwrap();
            let packets = packets(&ogg);
            assert_eq!(packets[0], stream.ident);
            assert_eq!(packets[2], stream.setup);
            assert!(packets[3..].iter().zip(&stream.packets).all(|(a, (b, _))| a == b));
            assert_eq!(decode_ogg(&ogg), decode_wem(&wem).unwrap(), "{channels} channels");
        }
    }

    #[test]
    fn surround_ogg_is_in_vorbis_order() {
        // encode_wem folds 5.1 to 5.0, so the 5-channel WEM is the one the encoder makes.
        let wem = encode_wem(&tone(5, 32_000, 1.0), 6).unwrap();
        let source = decode_wem(&wem).unwrap();
        let out = decode_ogg(&export_wem(&wem, Format::Ogg, "").unwrap());
        assert_eq!(out.frames(), source.frames());
        for (v, &w) in vorbis_order(5).unwrap().iter().enumerate() {
            assert!(correlation(&out, v, &source, w) > 0.95, "Vorbis {v} from WAVE {w}");
        }
    }

    #[test]
    fn encodes_the_game_rates() {
        for (channels, rate) in [(1, 11_025), (1, 28_000), (2, 22_050), (6, 48_000)] {
            let pcm = tone(channels, rate, 0.7);
            let out = decode_ogg(&ogg_encoded(&pcm, 1, "").unwrap());
            assert_eq!((out.channels, out.sample_rate, out.frames()), (channels, rate, pcm.frames()), "{channels} x {rate}");
            let order: Vec<usize> = vorbis_order(channels).map_or_else(|| (0..usize::from(channels)).collect(), <[usize]>::to_vec);
            // Vorbis's 5.1 setup low-passes the LFE (WAVE 3), which takes the test tone out.
            for (v, &w) in order.iter().enumerate().filter(|&(_, &w)| channels != 6 || w != 3) {
                assert!(correlation(&out, v, &pcm, w) > 0.9, "{channels} x {rate}: Vorbis {v} from WAVE {w}");
            }
        }
    }

    #[test]
    fn big_packets_span_pages() {
        let big = vec![7u8; 255 * 300];
        let ogg = ogg(1, &[1], &[3], &[5], &[(&big, 100), (&[9], 200)]);
        let pages = pages(&ogg);
        assert_eq!(pages[2].1, -1, "no packet ends on the first audio page");
        assert_eq!(pages[3].0 & 1, 1, "the next page continues the packet");
        assert_eq!(packets(&ogg)[3], big);
        assert_eq!(pages.last().unwrap().1, 200);
    }

    #[test]
    fn ogg_is_the_wems_stream_in_pages() {
        for (channels, rate) in [(1, 28_000), (2, 44_100), (4, 32_000), (5, 48_000)] {
            let pcm = tone(channels, rate, 1.5);
            let wem = encode_wem(&pcm, 4).unwrap();
            let ogg = export_wem(&wem, Format::Ogg, "tone").unwrap();
            let pages = pages(&ogg);
            assert_eq!(pages[0].0, 2, "{channels}: the first page begins the stream");
            assert_eq!(pages[0].3.len(), 1, "{channels}: the identification header is alone");
            assert_eq!(pages.last().unwrap().0 & 4, 4, "{channels}: the last page ends the stream");
            assert!(pages.iter().enumerate().all(|(i, p)| p.2 == i as u32));
            let frames = decode_wem(&wem).unwrap().frames() as i64;
            assert_eq!(pages.last().unwrap().1, frames, "{channels}: the last granule is the length");
        }
    }

    #[test]
    fn wav_has_the_sound() {
        let pcm = tone(6, 32_000, 0.25);
        let wav = wav_bytes(&pcm);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
        assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 0xFFFE);
        assert_eq!(wav.len(), 8 + 4 + 8 + 40 + 8 + pcm.samples.len() * 2);
        let mono = wav_bytes(&tone(1, 28_000, 0.1));
        assert_eq!(u16::from_le_bytes([mono[20], mono[21]]), 1);
        assert_eq!(mono.len(), 44 + 2800 * 2);
    }
}
