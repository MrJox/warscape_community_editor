use super::*;
use wce_formats::dds_decode::dds_decode_mip;

const W: u32 = 128;
const H: u32 = 64;
const CELLS: u32 = 32;
const METRES: f64 = 712.0;

/// A field with a gentle rise, and the same with a hill of `top` at (64, 32).
fn fields(top: f64) -> (Vec<u16>, Vec<u16>) {
    let old: Vec<u16> = (0..W * H).map(|i| 5000 + (i % W) as u16 * 10).collect();
    let hill = |i: u32| {
        let (x, y) = (f64::from(i % W) - 64.0, f64::from(i / W) - 32.0);
        (top * (1.0 - x.hypot(y) / 8.0).max(0.0)) as u16
    };
    let new = old.iter().enumerate().map(|(i, v)| v + hill(i as u32)).collect();
    (old, new)
}

fn change<'a>(old: &'a [u16], new: &'a [u16]) -> LfChange<'a> {
    LfChange { w: W, h: H, old, new }
}

#[test]
fn normals_tilt_away_from_a_hill_and_stay_elsewhere() {
    let flat: Vec<u8> = (0..W * H).flat_map(|_| [0u8, 128, 255, 128]).collect();
    let shipped = wce_tile_io::attila::bob_tile::dds_dxt5(&flat, W as usize, H as usize);
    let (old, new) = fields(4000.0);
    assert_eq!(normals(&shipped, &change(&old, &old), METRES, CELLS), None);

    let out = normals(&shipped, &change(&old, &new), METRES, CELLS).expect("normals");
    assert_eq!(out.len(), shipped.len());
    let top = dds_decode_mip(&out, 0).expect("the first level");
    // A slope of 500 a sample, 0.0017 a unit: the normal's x (alpha) falls to the west of the top (rising ground), rises to the east.
    assert!(top.at(60, 32)[3] < 60, "{:?}", top.at(60, 32));
    assert!(top.at(68, 32)[3] > 195, "{:?}", top.at(68, 32));
    assert!(top.at(64, 28)[1] < 60 && top.at(64, 36)[1] > 195);
    assert_eq!(top.at(10, 10), dds_decode_mip(&shipped, 0).expect("the shipped level").at(10, 10));
    // The next level leans the same way.
    assert!(dds_decode_mip(&out, 1).expect("the second level").at(30, 16)[3] < 80);
    // Blocks outside the edit keep their bytes.
    assert_eq!(out[128..128 + 16 * 32 * 4], shipped[128..128 + 16 * 32 * 4]);
}

#[test]
fn trees_rise_with_the_ground_under_them() {
    let world = (32.0f32 * 0.25, 16.0f32 * 0.25);
    let mut list: Vec<u8> = 3u32.to_le_bytes().to_vec();
    for v in [0.0, 0.0, world.0, world.1] {
        list.extend(v.to_le_bytes());
    }

    list.extend(1u32.to_le_bytes());
    list.extend([4, 0]);
    list.extend(b"tree");
    list.extend(2u32.to_le_bytes());
    // One tree at the hill's top (the middle), one in a corner.
    for (x, z) in [(world.0 / 2.0, world.1 / 2.0), (0.5, 0.5)] {
        for v in [x, 1.5, z] {
            list.extend(v.to_le_bytes());
        }

        list.extend([0, 1, 15]);
    }

    let (old, new) = fields(4000.0);
    let out = trees(&list, &change(&old, &new), METRES, CELLS).expect("trees");
    let y = |b: &[u8], i: usize| f32::from_le_bytes(b[34 + i * 15 + 4..][..4].try_into().expect("4 bytes"));
    // The hill's middle, between four samples about 0.7 from its top.
    let rise = 4000.0 * (1.0 - 0.5 / 8.0) * METRES / 65535.0 * 5.0 * 0.25 / 128.0;
    assert!((f64::from(y(&out, 0)) - 1.5 - rise).abs() < rise * 0.06, "{} for {rise}", y(&out, 0));
    assert_eq!(y(&out, 1), 1.5);
    assert_eq!(trees(&list, &change(&old, &old), METRES, CELLS), None);
}

#[test]
fn the_camera_map_moves_over_the_edit_alone() {
    let (old, new) = fields(9000.0);
    let png = PngFile {
        width: 32,
        height: 16,
        bit_depth: 8,
        color_type: 0,
        pixels: (0..32 * 16).map(|i| 40 + (i % 32) as u8).collect(),
        ..Default::default()
    };
    let shipped = png.encode().expect("a picture");
    assert_eq!(camera(&shipped, &change(&old, &old)), Ok(None));
    let out = PngFile::parse(&camera(&shipped, &change(&old, &new)).expect("made").expect("changed")).expect("reads");
    let at = |x: usize, y: usize| y * 32 + x;
    assert!(out.pixels[at(16, 8)] > png.pixels[at(16, 8)]);
    assert_eq!(out.pixels[at(1, 1)], png.pixels[at(1, 1)]);
    assert_eq!(out.pixels[at(31, 15)], png.pixels[at(31, 15)]);
}

#[test]
fn the_coarse_files_of_a_built_map_follow_an_edit() {
    let (old, new) = fields(4000.0);
    let (a, b) = (PagedU16::from_le_rows(W, H, &rows(&old)), PagedU16::from_le_rows(W, H, &rows(&new)));
    let c = change(&old, &new);

    let (shipped, whole) = (crate::attila::heights::campaign_lf_dds(&a, 1), crate::attila::heights::campaign_lf_dds(&b, 1));
    let made = coarse(&shipped, &c).expect("coarse");
    let samples = |d: &[u8]| -> Vec<u16> { d[128..].as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect() };
    assert!(samples(&made).iter().zip(samples(&whole)).all(|(a, b)| a.abs_diff(b) <= 1));

    let cells = (CELLS, H / 4);
    let (shipped, whole) = (crate::attila::heights::campaign_lf_data(&a, cells), crate::attila::heights::campaign_lf_data(&b, cells));
    let made = data(&shipped, &c, CELLS).expect("reads").expect("changed");
    let (mut made, mut whole) = (ChmfFile::parse(&made).expect("made"), ChmfFile::parse(&whole).expect("whole"));
    assert_eq!((made.width, made.height, made.cells_x, made.cells_y), (whole.width, whole.height, whole.cells_x, whole.cells_y));
    (made.cells_x, made.cells_y, whole.cells_x, whole.cells_y) = (1, 1, 1, 1);
    for i in 0..whole.regions.len() {
        let (a, b) = (made.region_samples(i).expect("made").2, whole.region_samples(i).expect("whole").2);
        assert!(a.iter().zip(&b).all(|(a, b)| a.abs_diff(*b) <= 2), "region {i}");
    }

    assert_eq!(data(&shipped, &change(&old, &old), CELLS), Ok(None));
}

fn rows(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|s| s.to_le_bytes()).collect()
}
