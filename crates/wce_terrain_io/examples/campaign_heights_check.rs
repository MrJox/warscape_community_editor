//! The files that follow a campaign map's heights (`attila::campaign_heights`), over a map of the game's packs: made from its LF as
//! shipped they are nothing; made after a hill and a valley of 12 cells each on its land, only what lies under the two changes, and
//! the normals, trees and camera heights go the way the ground does. Prints the strength of the map's normals over the rule's.
//!
//!   cargo run --release -p wce_terrain_io --example campaign_heights_check -- <game dir> <map, e.g. main_attila_map> [kit lf_heights.tif]
//!
//! `WCE_MODS=<a.pack,b.pack>` mounts mod packs over the game's. With the kit's TIFF, how far the unedited kit map is from
//! the game's (`main_attila_map`: one place of 210 x 210 samples, so three files). Exit 1 when one fails.

use std::path::Path;

use wce_formats::dds_decode::{dds_decode_mip, l16_rows};
use wce_formats::image_containers::TiffFile;
use wce_terrain::paged::PagedU16;
use wce_terrain_io::attila::campaign_heights::{LfChange, coarse, data, derived, strengths};
use wce_vfs::{Config, GameProfile, Vfs};

/// The campaign LF's full range in metres (`_settings.xml` of the campaign tile database).
const METRES: f64 = 712.0;
const CELLS_RADIUS: f64 = 12.0;

struct Check(usize);

impl Check {
    fn that(&mut self, ok: bool, what: &str) {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        self.0 += usize::from(!ok);
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (game_dir, map) = (Path::new(&a[0]), a[1].as_str());
    let mut cfg = Config::new(game_dir, GameProfile::from_env().clone());
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = Vfs::mount(&cfg).expect("vfs");
    let read = |p: &str| vfs.read(p).ok();
    let folder = format!("terrain/campaigns/{map}");
    let file = read(&format!("{folder}/lf_height_map.dds")).expect("the LF");
    let (w, h, rows) = l16_rows(&file).expect("an L16 LF");
    let cells = w / 4;
    let lf = PagedU16::from_le_rows(w, h, rows);
    let old = lf.to_vec();
    let mut c = Check(0);

    let (files, messages) = derived(map, &lf, true, METRES, cells, &read);
    c.that(files.is_empty() && messages.is_empty(), &format!("the shipped LF gives nothing ({} files, {messages:?})", files.len()));
    if let Some(tif) = a.get(2) {
        let t = TiffFile::parse(&std::fs::read(tif).expect("the TIFF")).expect("a TIFF");
        let kit = PagedU16::from_le_rows(t.width, t.height, &t.pixels);
        let (files, messages) = derived(map, &kit, false, METRES, cells, &read);
        println!("     the kit's own LF: {} files, {messages:?}", files.len());
    }

    // Two places on land under trees, far from each other: a tree's of the list's first third and another's.
    let trees = read(&format!("campaign_maps/{map}/display/trees/trees.campaign_tree_list")).expect("the trees");
    let list = tree_list(&trees);
    let spot = |t: &[f32; 3]| (f64::from(t[0]) * f64::from(w), f64::from(t[2]) * f64::from(h));
    let hill = spot(&list[list.len() / 3]);
    let far = |t: &&[f32; 3]| (spot(t).0 - hill.0).hypot(spot(t).1 - hill.1) > 2000.0;
    let valley = spot(list.iter().skip(list.len() / 2).find(far).expect("a second place"));
    let r = CELLS_RADIUS * 4.0;
    let bump = |x: f64, y: f64, at: (f64, f64)| (1.0 - ((x - at.0).hypot(y - at.1) / r).min(1.0).powi(2)).powi(2);
    let new: Vec<u16> = old
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let (x, y) = ((i % w as usize) as f64, (i / w as usize) as f64);
            (f64::from(v) + 6000.0 * bump(x, y, hill) - 3000.0 * bump(x, y, valley)).clamp(0.0, 65535.0) as u16
        })
        .collect();
    let edited = PagedU16::from_le_rows(w, h, &new.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let t0 = std::time::Instant::now();
    let (files, messages) = derived(map, &edited, true, METRES, cells, &read);
    println!("hill at {hill:.0?}, valley at {valley:.0?} (LF samples): {} files in {:.1?} {messages:?}", files.len(), t0.elapsed());
    c.that(files.len() == 3 && messages.is_empty(), "an edit makes the normals, the trees and the camera's heights");
    let made = |end: &str| files.iter().find(|f| f.0.ends_with(end)).map(|f| f.1.as_slice()).unwrap_or_default();
    let near = |x: f64, y: f64, more: f64| [hill, valley].iter().any(|p| (x - p.0).hypot(y - p.1) <= r + more);

    // The normals: the blocks changed on the first level all under the edit; the hill's west side leans west.
    let (shipped, normals) = (read(&format!("{folder}/lf_normal.dds")).expect("the normals"), made("lf_normal.dds"));
    let changed: Vec<usize> =
        (128..shipped.len().min(normals.len())).step_by(16).filter(|&o| shipped[o..o + 16] != normals[o..o + 16]).collect();
    let blocks = (w.div_ceil(4) * h.div_ceil(4)) as usize;
    let first = changed.iter().map(|o| (o - 128) / 16).filter(|b| *b < blocks);
    let place = |b: usize| ((b % w.div_ceil(4) as usize * 4 + 2) as f64, (b / w.div_ceil(4) as usize * 4 + 2) as f64);
    let inside = first.clone().all(|b| near(place(b).0, place(b).1, 8.0));
    c.that(normals.len() == shipped.len() && inside, &format!("{} blocks of the normals change, all under the edit", changed.len()));
    let (n0, n1) = (dds_decode_mip(&shipped, 0).expect("shipped"), dds_decode_mip(normals, 0).expect("made"));
    let mean = |n: &wce_formats::dds_decode::Rgba8Image, at: (f64, f64)| -> f64 {
        let (x, y) = (at.0 as u32, at.1 as u32);
        (0..256).map(|i| f64::from(n.at(x + i % 16, y + i / 16)[3])).sum::<f64>() / 256.0
    };
    let west = (hill.0 - r / 2.0 - 8.0, hill.1 - 8.0);
    println!("     the hill's west side: x {:.0} -> {:.0}", mean(&n0, west), mean(&n1, west));
    c.that(mean(&n1, west) < mean(&n0, west), "the hill's west side leans west");

    let own = strengths(&shipped, &LfChange { w, h, old: &old, new: &new }, METRES / 65535.0 * 5.0 / 32.0);
    println!("     the normals' strength over the rule's: {:.2} across, {:.2} down", own[0], own[1]);
    c.that(own.iter().all(|s| (0.3..4.0).contains(&s.abs())), "the shipped normals follow the LF");

    // The trees: only those over the edit move.
    let after = tree_list(made("campaign_tree_list"));
    let moved: Vec<_> = list.iter().zip(&after).filter(|(a, b)| a != b).collect();
    let ok = moved.iter().all(|(t, _)| near(spot(t).0, spot(t).1, 2.0));
    let most = moved.iter().map(|(a, b)| b[1] - a[1]).fold((0f32, 0f32), |m, d| (m.0.min(d), m.1.max(d)));
    c.that(
        ok && !moved.is_empty() && after.len() == list.len(),
        &format!("{} trees move ({:.2} .. {:.2}), all over the edit", moved.len(), most.0, most.1),
    );

    // The camera's heights.
    let png = |b: &[u8]| wce_formats::png_file::PngFile::parse_indexed(b).expect("a picture");
    let (p0, p1) =
        (png(&read(&format!("campaign_maps/{map}/camera_heightmap.png")).expect("the camera's")), png(made("camera_heightmap.png")));
    let scale = f64::from(w) / f64::from(p0.width);
    let moved: Vec<_> = (0..p0.pixels.len()).filter(|&i| p0.pixels[i] != p1.pixels[i]).collect();
    let spot = |i: usize| ((i % p0.width as usize) as f64 * scale, (i / p0.width as usize) as f64 * scale);
    let most = moved.iter().map(|&i| i32::from(p1.pixels[i]) - i32::from(p0.pixels[i])).fold((0, 0), |m, d| (m.0.min(d), m.1.max(d)));
    c.that(
        !moved.is_empty() && moved.iter().all(|&i| near(spot(i).0, spot(i).1, 8.0 * scale)),
        &format!("{} pixels of the camera's heights move ({} .. {}), near the edit", moved.len(), most.0, most.1),
    );

    // The built form's coarse files: their regions outside the edit as they were.
    let change = LfChange { w, h, old: &old, new: &new };
    let quarter = read(&format!("{folder}/lf_height_map_lq.dds")).expect("the coarse LF");
    let made = coarse(&quarter, &change).unwrap_or_default();
    let ok = (128..quarter.len()).step_by(2).filter(|&o| made.get(o..o + 2) != Some(&quarter[o..o + 2])).all(|o| {
        let i = (o - 128) / 2;
        near((i % (w / 2) as usize * 2) as f64, (i / (w / 2) as usize * 2) as f64, 4.0)
    });
    c.that(!made.is_empty() && ok, "the coarse LF changes under the edit alone");
    let chmf = read(&format!("{folder}/lf_height_map.data")).expect("the CHMF");
    let made = data(&chmf, &change, cells).expect("the CHMF reads").expect("the CHMF changes");
    let parse = |b: &[u8]| wce_formats::chmf::ChmfFile::parse(b).expect("a CHMF");
    let (f0, f1) = (parse(&chmf), parse(&made));
    let moved: Vec<_> =
        f0.regions.iter().zip(&f1.regions).filter(|(a, b)| (&a.tag, &a.offsets, &a.data) != (&b.tag, &b.offsets, &b.data)).collect();
    let ok = moved.iter().all(|(a, _)| near(f64::from(a.rect[0] * 4 + 32), f64::from(a.rect[1] * 4 + 32), 64.0));
    c.that(
        ok && !moved.is_empty() && f0.write() == chmf,
        &format!("{} of the CHMF's {} regions change, all by the edit", moved.len(), f0.regions.len()),
    );

    std::process::exit(i32::from(c.0 > 0));
}

/// The trees of a list: x and y down of the map (0 .. 1), with the file's y between.
fn tree_list(b: &[u8]) -> Vec<[f32; 3]> {
    let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().expect("4 bytes"));
    let f32_at = |o: usize| f32::from_bits(u32_at(o));
    let (x1, z1) = (f32_at(12), f32_at(16));
    let (mut out, mut at) = (vec![], 24);
    for _ in 0..u32_at(20) {
        at += 2 + usize::from(u16::from_le_bytes([b[at], b[at + 1]]));
        let n = u32_at(at) as usize;
        at += 4;
        out.extend((0..n).map(|k| at + k * 15).map(|o| [f32_at(o) / x1, f32_at(o + 4), 1.0 - f32_at(o + 8) / z1]));
        at += n * 15;
    }

    out
}
