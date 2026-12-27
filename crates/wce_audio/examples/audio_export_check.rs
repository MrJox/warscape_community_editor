//! Gate of the Audio tool's export: exports every WEM of a game (and the given mod packs) as Ogg Vorbis and WAV, reads each file back
//! with the importer's own readers (`import::read_sound`) and compares it with the WEM decoded: a stream-copied Ogg gives the same
//! samples, the WAV the same within 16-bit rounding (written x 32767, read / 32768), an encoded Ogg (3, 5 or 6 channels, PCM WEMs)
//! the same frame and channel counts. Prints the totals and the failures; exits non-zero on a failure. With `--keep <folder>`, writes
//! the first files of each kind (channels, codec) there to open in other players.
//!
//!   audio_export_check <game folder> [--keep <folder>] [mod pack...]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use wce_audio::decode::decode_wem;
use wce_audio::export::{Format, export_wem};
use wce_audio::import::read_sound;
use wce_audio_format::wem::{CODEC_VORBIS, Wem};
use wce_vfs::{Config, GameProfile, Vfs};

/// Files kept per kind with `--keep`.
const KEEP: usize = 2;

/// Files checked at once (Three Kingdoms has 157,576).
const WORKERS: usize = 4;

/// What was exported, and the failures.
#[derive(Default)]
struct Totals {
    copied: usize,
    encoded: usize,
    bytes_in: usize,
    bytes_ogg: usize,
    failed: Vec<String>,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(game) = args.next() else {
        eprintln!("audio_export_check <game folder> [--keep <folder>] [mod pack...]");
        std::process::exit(2);
    };
    let (mut keep, mut packs) = (None, vec![]);
    while let Some(a) = args.next() {
        if a == "--keep" {
            keep = args.next().map(PathBuf::from);
        } else {
            packs.push(a);
        }
    }
    if let Some(dir) = &keep {
        std::fs::create_dir_all(dir).expect("the --keep folder");
    }

    let mut config = Config::new(PathBuf::from(game), GameProfile::from_env().clone());
    config.use_mods = true;
    config.mod_packs = Some(packs);
    let vfs = Vfs::mount(&config).expect("the game's packs");

    let started = Instant::now();
    let paths = vfs.list("", ".wem");
    let next = AtomicUsize::new(0);
    let kept: Mutex<HashMap<String, usize>> = Mutex::default();
    let (vfs, keep, paths, next, kept) = (&vfs, keep.as_deref(), &paths[..], &next, &kept);
    let mut totals = Totals::default();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS).map(|_| scope.spawn(move || export_files(vfs, paths, next, keep, kept))).collect();
        for worker in workers {
            let t = worker.join().expect("a worker");
            totals.copied += t.copied;
            totals.encoded += t.encoded;
            totals.bytes_in += t.bytes_in;
            totals.bytes_ogg += t.bytes_ogg;
            totals.failed.extend(t.failed);
        }
    });
    totals.failed.sort();
    let Totals { copied, encoded, bytes_in, bytes_ogg, failed } = totals;

    println!(
        "{} WEMs exported in {:.1} s: Ogg {copied} stream-copied, {encoded} encoded ({:.1} MB of WEMs -> {:.1} MB of Ogg); {} failures",
        copied + encoded,
        started.elapsed().as_secs_f64(),
        bytes_in as f64 / 1e6,
        bytes_ogg as f64 / 1e6,
        failed.len()
    );
    for f in failed.iter().take(30) {
        println!("FAIL {f}");
    }
    if !failed.is_empty() {
        std::process::exit(1);
    }
}

/// Exports the files no other worker has taken yet and reads them back.
fn export_files(vfs: &Vfs, paths: &[&str], next: &AtomicUsize, keep: Option<&Path>, kept: &Mutex<HashMap<String, usize>>) -> Totals {
    let mut t = Totals::default();
    while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
        let wem = vfs.read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        if wem.is_empty() {
            continue;
        }
        let Ok(source) = decode_wem(&wem) else { continue };
        let format = Wem::read(&wem).ok().and_then(|w| w.format());
        let vorbis = format.is_some_and(|f| f.codec == CODEC_VORBIS);
        let copy = vorbis && matches!(source.channels, 1 | 2 | 4);

        let ogg = match export_wem(&wem, Format::Ogg, path) {
            Ok(ogg) => ogg,
            Err(e) => {
                t.failed.push(format!("{path}: Ogg: {e}"));
                continue;
            }
        };
        match read_sound(&ogg) {
            Ok(back) if copy && back != source => {
                t.failed.push(format!("{path}: the Ogg decodes to {} frames unlike the WEM's {}", back.frames(), source.frames()))
            }
            Ok(back) if (back.channels, back.sample_rate, back.frames()) != (source.channels, source.sample_rate, source.frames()) => {
                t.failed.push(format!(
                    "{path}: the encoded Ogg is {} x {} Hz x {} frames, the WEM {} x {} x {}",
                    back.channels,
                    back.sample_rate,
                    back.frames(),
                    source.channels,
                    source.sample_rate,
                    source.frames()
                ))
            }
            Ok(_) => {
                if copy {
                    t.copied += 1;
                } else {
                    t.encoded += 1;
                }
                t.bytes_in += wem.len();
                t.bytes_ogg += ogg.len();
            }
            Err(e) => t.failed.push(format!("{path}: the Ogg does not read back: {e}")),
        }

        let wav = export_wem(&wem, Format::Wav, path).expect("a decoded WEM writes a WAV");
        match read_sound(&wav) {
            Ok(back)
                if back.channels == source.channels
                    && back.frames() == source.frames()
                    && back.samples.iter().zip(&source.samples).all(|(a, b)| (a - b.clamp(-1.0, 1.0)).abs() <= 2.0 / 32_768.0) => {}
            Ok(back) => {
                t.failed.push(format!("{path}: the WAV reads back as {} x {} frames, unlike the WEM", back.channels, back.frames()))
            }
            Err(e) => t.failed.push(format!("{path}: the WAV does not read back: {e}")),
        }

        if let Some(dir) = keep {
            let kind = format!("{}ch_{}", source.channels, if vorbis { "vorbis" } else { "pcm" });
            let mut kept = kept.lock().expect("no worker panicked");
            let n = kept.entry(kind.clone()).or_default();
            if *n < KEEP {
                *n += 1;
                let stem = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".wem");
                let _ = std::fs::write(dir.join(format!("{kind}_{stem}.ogg")), &ogg);
                let _ = std::fs::write(dir.join(format!("{kind}_{stem}.wav")), &wav);
            }
        }
    }
    t
}
