//! The importer's textures against BOB's: every `.tga` under a raw folder is converted, and both files' errors are measured from the same
//! uncompressed pixels, size by size.
//!
//!   cargo run --release -p wce_formats --example texture_check -- <raw_data> <a folder BOB wrote>... [--write <folder>]
//!
//! Prints a line a texture: the root mean square error of the largest size and of all sizes, BOB's and ours. What folder rules change
//! (format, largest size) is taken from BOB's file and named in the line. `--write` also writes ours. Exit code 1 when an error of ours is
//! larger than BOB's, or a header differs.
//!
//! "seen" weighs the colours by brightness; "card" is the error with the colours as an NVIDIA card rounds them, which differs from the
//! rounding down of the others.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use wce_formats::dds_decode::{Rgba8Image, dds_decode_mip};
use wce_formats::image_containers::{DdsFile, TgaFile};
use wce_formats::texture_convert::{Compression, Level, TextureName, TextureOptions, TextureRole, convert, levels};

fn files(folder: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            files(&path, extension, out);
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension)) {
            out.push(path);
        }
    }
}

/// How many folders two files have in common, counted from the file up.
fn common_tail(a: &Path, b: &Path) -> usize {
    let names = |p: &Path| p.parent().into_iter().flat_map(|p| p.components().rev()).map(|c| c.as_os_str().to_ascii_lowercase()).collect();
    let (a, b): (Vec<_>, Vec<_>) = (names(a), names(b));
    a.iter().zip(&b).take_while(|(a, b)| a == b).count()
}

/// Sums of squared differences: the largest size and all, each with the number of values.
#[derive(Clone, Copy, Default)]
struct Error {
    first: (f64, f64),
    all: (f64, f64),

    /// The same as `all` with the weights of brightness.
    seen: (f64, f64),

    /// The colours of all sizes as an NVIDIA card has them.
    card: (f64, f64),
}

fn rms(e: (f64, f64)) -> f64 {
    (e.0 / e.1.max(1.0)).sqrt()
}

/// The colours of a DXT file's size as an NVIDIA card decodes them (its formulas, checked on a GeForce RTX 4070 Ti).
fn card_colours(dds: &[u8], at: usize, w: usize, h: usize, dxt1: bool) -> Vec<[u8; 3]> {
    let (size, across) = (if dxt1 { 8 } else { 16 }, w.div_ceil(4));
    let mut out = vec![[0; 3]; w * h];
    for (n, block) in dds[at..at + across * h.div_ceil(4) * size].chunks_exact(size).enumerate() {
        let b = &block[size - 8..];
        let c = [u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]])];
        let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        let part = |i: usize, shift: u32, mask: u16| i32::from(c[i] >> shift & mask);
        let five = |shift: u32, index: u32| {
            let (x, y) = (part(0, shift, 31), part(1, shift, 31));
            match index {
                0 => x << 3 | x >> 2,
                1 => y << 3 | y >> 2,
                2 if !dxt1 || c[0] > c[1] => (2 * x + y) * 22 / 8,
                2 => (x + y) * 33 / 8,
                _ if !dxt1 || c[0] > c[1] => (x + 2 * y) * 22 / 8,
                _ => 0,
            }
        };
        let six = |index: u32| {
            let [x, y] = [0, 1].map(|i| part(i, 5, 63)).map(|v| v << 2 | v >> 4);
            let d = y - x;
            match index {
                0 => x,
                1 => y,
                2 if !dxt1 || c[0] > c[1] => (256 * x + d / 4 + 128 + d * 80) / 256,
                2 => (256 * x + d / 4 + 128 + d * 128) / 256,
                _ if !dxt1 || c[0] > c[1] => (256 * y - d / 4 + 128 - d * 80) / 256,
                _ => 0,
            }
        };
        for i in 0..16 {
            let (x, y) = (n % across * 4 + i % 4, n / across * 4 + i / 4);
            if x < w && y < h {
                let index = bits >> (2 * i) & 3;
                out[y * w + x] = [five(11, index), six(index), five(0, index)].map(|v| v.clamp(0, 255) as u8);
            }
        }
    }

    out
}

/// `holes`: only the pixels opaque in the file and in the target count, in colour alone.
fn measure(target: &[Level], dds: &[u8], holes: bool) -> Result<Error, String> {
    let mut e = Error::default();
    let dxt1 = &dds[84..88] == b"DXT1";
    let mut at = 128;
    for (i, level) in target.iter().enumerate() {
        let image = dds_decode_mip(dds, i as u32)?;
        if (image.w as usize, image.h as usize) != (level.w, level.h) {
            return Err(format!("size {i} is {} x {}, not {} x {}", image.w, image.h, level.w, level.h));
        }

        let card = card_colours(dds, at, level.w, level.h, dxt1);
        at += level.w.div_ceil(4) * level.h.div_ceil(4) * if dxt1 { 8 } else { 16 };
        let (mut sum, mut seen, mut n) = (0.0, 0.0, 0.0);
        for ((t, p), c) in level.px.iter().zip(image.px.as_chunks::<4>().0).zip(&card) {
            if holes && (t[3] < 128.0 || p[3] < 128) {
                continue;
            }

            let d: [f64; 4] = std::array::from_fn(|k| (f64::from(t[k]) - f64::from(p[k])).powi(2));
            sum += d[0] + d[1] + d[2] + if holes { 0.0 } else { d[3] };
            seen += 0.299 * d[0] + 0.587 * d[1] + 0.114 * d[2];
            e.card.0 += (0..3).map(|k| (f64::from(t[k]) - f64::from(c[k])).powi(2)).sum::<f64>();
            n += 1.0;
        }

        let values = n * if holes { 3.0 } else { 4.0 };
        if i == 0 {
            e.first = (sum, values);
        }

        e.all = (e.all.0 + sum, e.all.1 + values);
        e.seen = (e.seen.0 + seen, e.seen.1 + n);
        e.card.1 += n * 3.0;
    }

    Ok(e)
}

struct Compared {
    line: String,
    worse: bool,
    bob: Error,
    ours: Error,
    seconds: f64,
}

fn compare(role: TextureRole, sources: &[Option<PathBuf>], bob_path: &Path, write: Option<&Path>) -> Result<Compared, String> {
    let read = |p: &PathBuf| -> Result<Rgba8Image, String> {
        TgaFile::parse(&std::fs::read(p).map_err(|e| e.to_string())?).and_then(|t| t.decode()).map_err(|e| e.to_string())
    };
    let images: Vec<Option<Rgba8Image>> = sources.iter().map(|p| p.as_ref().map(read).transpose()).collect::<Result<_, _>>()?;
    let images: Vec<Option<&Rgba8Image>> = images.iter().map(Option::as_ref).collect();
    let bob_bytes = std::fs::read(bob_path).map_err(|e| e.to_string())?;
    let bob = DdsFile::parse(&bob_bytes).map_err(|e| e.to_string())?;

    let mut notes = vec![];
    let mut role = role;
    let first = images.iter().flatten().next().ok_or("no source")?;
    let largest = first.w.max(first.h);
    let full = bob.width().max(bob.height()).ilog2() + 1;
    if role == TextureRole::Colour && bob.mip_count() < full {
        role = TextureRole::Blended;
        notes.push("blended");
    }

    let mut options: TextureOptions = role.options();
    let (format, _) = levels(role, &images, &options).map_err(|e| e.to_string())?;
    if format.fourcc() != bob.fourcc().to_le_bytes() {
        options.compression = if &bob.fourcc().to_le_bytes() == b"DXT5" { Compression::Dxt5 } else { Compression::Dxt1 };
        notes.push("other format");
    }

    if bob.width().max(bob.height()) < largest {
        options.max_size = Some(bob.width().max(bob.height()));
        notes.push("smaller");
    }

    let start = std::time::Instant::now();
    let ours = convert(role, &images, &options).map_err(|e| e.to_string())?;
    let seconds = start.elapsed().as_secs_f64();
    let (_, target) = levels(role, &images, &options).map_err(|e| e.to_string())?;
    let ours_bytes = ours.write();
    if let Some(folder) = write {
        std::fs::write(folder.join(bob_path.file_name().unwrap_or_default()), &ours_bytes).map_err(|e| e.to_string())?;
    }

    // The reserved words hold the name of BOB's compressor.
    let same_header = (0..31).filter(|i| !(7..18).contains(i)).all(|i| bob.header[i] == ours.header[i]);
    if !same_header {
        notes.push("HEADER DIFFERS");
    }

    if bob.payload.len() != ours.payload.len() {
        notes.push("LENGTH DIFFERS");
    }

    let holes = options.compression == Compression::Dxt1WithHoles;
    let (b, o) = (measure(&target, &bob_bytes, holes)?, measure(&target, &ours_bytes, holes)?);

    // To a thousandth: two files as good as each other aren't "worse".
    let more = |o: (f64, f64), b: (f64, f64)| rms(o) > rms(b) + 0.001;
    let worse = more(o.first, b.first) || more(o.all, b.all) || !same_header || bob.payload.len() != ours.payload.len();
    let line = format!(
        "{:44} {:13} {:4} x {:4}  first {:6.3} {:6.3}  all {:6.3} {:6.3}  seen {:6.3} {:6.3}  card {:6.3} {:6.3} {} {}",
        bob_path.file_stem().unwrap_or_default().to_string_lossy(),
        format!("{role:?}"),
        bob.width(),
        bob.height(),
        rms(b.first),
        rms(o.first),
        rms(b.all),
        rms(o.all),
        rms(b.seen),
        rms(o.seen),
        rms(b.card),
        rms(o.card),
        if worse { "WORSE" } else { "" },
        notes.join(", ")
    );
    Ok(Compared { line, worse, bob: b, ours: o, seconds })
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let write = args.iter().position(|a| a == "--write").map(|i| {
        args.remove(i);
        PathBuf::from(args.remove(i))
    });
    let [raw, bobs @ ..] = args.as_slice() else {
        eprintln!("texture_check <raw_data> <a folder BOB wrote>... [--write <folder>]");
        std::process::exit(2);
    };

    if let Some(folder) = &write {
        std::fs::create_dir_all(folder).expect("the folder to write to");
    }

    let (mut sources, mut outputs) = (vec![], vec![]);
    files(Path::new(raw), "tga", &mut sources);
    bobs.iter().for_each(|b| files(Path::new(b), "dds", &mut outputs));
    sources.sort();
    outputs.sort();

    // The files of one texture together.
    let mut textures: BTreeMap<(PathBuf, String), (TextureRole, Vec<Option<PathBuf>>)> = BTreeMap::new();
    for path in sources {
        let name = TextureName::of(&path.file_stem().unwrap_or_default().to_string_lossy());
        let key = (path.parent().unwrap_or(Path::new("")).to_owned(), name.output);
        let parts = name.role.parts().len().max(1);
        textures.entry(key).or_insert_with(|| (name.role, vec![None; parts])).1[name.part] = Some(path);
    }

    let (mut worse, mut failed, mut alone, mut n, mut seconds) = (0, 0, 0, 0, 0.0);
    let mut totals: BTreeMap<String, (usize, Error, Error)> = BTreeMap::new();
    for ((folder, name), (role, parts)) in &textures {
        let here = folder.join(name);
        let bob = outputs.iter().filter(|o| o.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(name)));
        let Some(bob) = bob.max_by_key(|o| common_tail(o, &here)) else {
            println!("{name:44} no file of BOB's");
            alone += 1;
            continue;
        };

        match compare(*role, parts, bob, write.as_deref()) {
            Ok(c) => {
                println!("{}", c.line);
                n += 1;
                worse += usize::from(c.worse);
                seconds += c.seconds;
                let t = totals.entry(format!("{role:?}")).or_default();
                t.0 += 1;
                for (sum, e) in [(&mut t.1, c.bob), (&mut t.2, c.ours)] {
                    for (s, e) in [(&mut sum.first, e.first), (&mut sum.all, e.all), (&mut sum.seen, e.seen), (&mut sum.card, e.card)] {
                        *s = (s.0 + e.0, s.1 + e.1);
                    }
                }
            }
            Err(e) => {
                println!("{name:44} FAILED: {e}");
                failed += 1;
            }
        }
    }

    println!("\nrole            files   first: BOB   ours   all: BOB   ours   seen: BOB   ours   card: BOB   ours");
    for (role, (files, b, o)) in &totals {
        println!(
            "{role:13} {files:7} {:12.3} {:6.3} {:10.3} {:6.3} {:11.3} {:6.3} {:11.3} {:6.3}",
            rms(b.first),
            rms(o.first),
            rms(b.all),
            rms(o.all),
            rms(b.seen),
            rms(o.seen),
            rms(b.card),
            rms(o.card)
        );
    }

    println!("{n} textures, {worse} worse than BOB's, {failed} failed, {alone} without a file of BOB's; converted in {seconds:.1} s");
    std::process::exit(i32::from(worse + failed > 0));
}
