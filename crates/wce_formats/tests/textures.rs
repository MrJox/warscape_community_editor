//! Tests of the importer's textures: reading TGA files, the compression and the rules by name. How good the compression is against BOB's
//! is measured by the example `texture_check`.

use wce_formats::dds_decode::{Rgba8Image, dds_decode_mip};
use wce_formats::image_containers::TgaFile;
use wce_formats::texture_convert::{Compression, TextureError, TextureName, TextureRole, convert, levels};

fn tga(kind: u8, bits: u8, descriptor: u8, size: (u8, u8), map: (u16, u8), body: &[u8]) -> Vec<u8> {
    let n = map.0.to_le_bytes();
    let mut b = vec![0, u8::from(map.0 > 0), kind, 0, 0, n[0], n[1], map.1, 0, 0, 0, 0, size.0, 0, size.1, 0, bits, descriptor];
    b.extend_from_slice(body);
    b
}

fn pixels(b: &[u8]) -> Vec<[u8; 4]> {
    TgaFile::parse(b).unwrap().decode().unwrap().px.as_chunks::<4>().0.to_vec()
}

fn image(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Rgba8Image {
    Rgba8Image { w, h, px: (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| pixel(x, y)).collect() }
}

fn made(role: TextureRole, images: &[Option<&Rgba8Image>]) -> Vec<u8> {
    convert(role, images, &role.options()).unwrap().write()
}

#[test]
fn tga_of_every_kind() {
    let (red, green) = ([255, 0, 0, 255], [0, 255, 0, 255]);

    // Blue, green, red; the first row is the bottom one unless bit 5 says otherwise, and bit 4 turns a row round.
    let two = [0, 0, 255, 0, 255, 0];
    assert_eq!(pixels(&tga(2, 24, 0, (1, 2), (0, 0), &two)), [green, red]);
    assert_eq!(pixels(&tga(2, 24, 0x20, (1, 2), (0, 0), &two)), [red, green]);
    assert_eq!(pixels(&tga(2, 24, 0x10, (2, 1), (0, 0), &two)), [green, red]);
    assert_eq!(pixels(&tga(2, 32, 8, (1, 1), (0, 0), &[1, 2, 3, 4])), [[3, 2, 1, 4]]);
    assert_eq!(pixels(&tga(2, 16, 0, (1, 1), (0, 0), &0x7C1Fu16.to_le_bytes())), [[255, 0, 255, 255]]);
    assert_eq!(pixels(&tga(3, 8, 0, (2, 1), (0, 0), &[7, 9])), [[7, 7, 7, 255], [9, 9, 9, 255]]);

    // A colour map of two, and runs: three times the first pixel, then two of their own.
    assert_eq!(pixels(&tga(1, 8, 0, (2, 1), (2, 24), &[0, 0, 255, 0, 255, 0, 1, 0])), [green, red]);
    assert_eq!(pixels(&tga(11, 8, 0, (5, 1), (0, 0), &[0x82, 5, 1, 6, 7])).iter().map(|p| p[0]).collect::<Vec<_>>(), [5, 5, 5, 6, 7]);

    for (what, bad) in [
        ("cut short", tga(2, 24, 0, (2, 2), (0, 0), &two)),
        ("a run cut short", tga(10, 24, 0, (2, 2), (0, 0), &[0x83, 1])),
        ("outside the colour map", tga(1, 8, 0, (1, 1), (2, 24), &[0, 0, 255, 0, 255, 0, 2])),
        ("bits", tga(2, 12, 0, (1, 1), (0, 0), &[0; 8])),
    ] {
        assert!(TgaFile::parse(&bad).unwrap().decode().is_err(), "{what}");
    }
}

#[test]
fn names_say_what_a_texture_is() {
    let of = |s: &str| {
        let n = TextureName::of(s);
        (n.role, n.part, n.output)
    };
    assert_eq!(of("Wall_Diffuse"), (TextureRole::Colour, 0, "Wall_Diffuse".into()));
    assert_eq!(of("wall_level"), (TextureRole::Gloss, 1, "wall_gloss_map".into()));
    assert_eq!(of("arm_MASK3"), (TextureRole::Mask, 2, "arm_mask".into()));
    for (name, role) in [
        ("a_specular", TextureRole::Specular),
        ("a_packed_normal", TextureRole::Normal),
        ("a_decaldirtmask", TextureRole::Data),
        ("a_diffuse_ab", TextureRole::Blended),
        ("a_diffuse_alpha_data", TextureRole::ColourAndData),
        ("a_dirtmap", TextureRole::Plain),
        ("wall", TextureRole::Plain),
    ] {
        assert_eq!(TextureName::of(name).role, role, "{name}");
    }
}

#[test]
fn channels_go_where_the_game_reads_them() {
    let one = |c: [u8; 4]| image(8, 8, move |_, _| c);
    let first = |dds: &[u8]| dds_decode_mip(dds, 0).unwrap().px[..4].to_vec();
    let near = |a: &[u8], b: [u8; 4]| assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1), "{a:?} for {b:?}");

    let (gloss, level) = (one([200, 0, 0, 255]), one([90, 90, 90, 255]));
    near(&first(&made(TextureRole::Gloss, &[Some(&gloss), Some(&level)])), [200, 90, 0, 255]);

    let masks = [10, 100, 250].map(|v| one([v, v, v, 255]));
    near(&first(&made(TextureRole::Mask, &masks.each_ref().map(Some))), [10, 100, 250, 1]);
    near(&first(&made(TextureRole::Mask, &[Some(&masks[2]), None, None])), [250, 0, 0, 1]);
    near(&first(&made(TextureRole::Normal, &[Some(&one([255, 128, 128, 255]))])), [255, 128, 0, 255]);
    near(&first(&made(TextureRole::Parallax, &[Some(&one([30, 60, 90, 120]))])), [255, 60, 120, 30]);
}

#[test]
fn a_file_has_the_layout_of_bobs() {
    let i = image(64, 32, |x, y| [x as u8 * 4, y as u8 * 8, 0, 255]);
    let dds = made(TextureRole::Colour, &[Some(&i)]);
    let word = |b: &[u8], n: usize| u32::from_le_bytes(b[4 + 4 * n..8 + 4 * n].try_into().unwrap());

    // 7 sizes, 64 x 32 to 1 x 1, of 8 bytes a block.
    assert_eq!((&dds[84..88], word(&dds, 6), word(&dds, 4)), (&b"DXT1"[..], 7, 1024));
    assert_eq!(dds.len(), 128 + 8 * (128 + 32 + 8 + 2 + 1 + 1 + 1));
    assert!(dds_decode_mip(&dds, 6).is_ok());

    // One size fewer on a gloss map; the largest left out on request.
    assert_eq!(word(&made(TextureRole::Gloss, &[Some(&i), Some(&i)]), 6), 6);
    let small = convert(TextureRole::Specular, &[Some(&i)], &{
        let mut o = TextureRole::Specular.options();
        o.max_size = Some(16);
        o
    })
    .unwrap();
    assert_eq!((small.width(), small.height(), small.mip_count()), (16, 8, 5));

    // The density's format depends on its alpha.
    let clear = image(8, 8, |x, _| [9, 9, 9, if x == 0 { 0 } else { 255 }]);
    assert_eq!(&made(TextureRole::Density, &[Some(&i)])[84..88], b"DXT1");
    assert_eq!(&made(TextureRole::Density, &[Some(&clear)])[84..88], b"DXT3");
}

#[test]
fn holes_stay_as_dense_in_every_size() {
    // Three clear pixels of four: an average alpha of a quarter would lose every leaf after the first size.
    let net = image(64, 64, |x, y| [80, 120, 40, if x % 2 == 0 && y % 2 == 0 { 255 } else { 0 }]);
    let dds = made(TextureRole::Colour, &[Some(&net)]);
    for mip in 0..5 {
        let size = dds_decode_mip(&dds, mip).unwrap();
        let opaque = size.px.as_chunks::<4>().0.iter().filter(|p| p[3] == 255).count();
        assert_eq!(opaque * 4, size.px.len() / 4, "size {mip}");
    }

    // Half and more is there, less is a hole; without holes nothing is clear, whatever the alpha.
    let edge = image(8, 8, |x, _| [80, 120, 40, if x < 4 { 127 } else { 128 }]);
    let alphas =
        |role| dds_decode_mip(&made(role, &[Some(&edge)]), 0).unwrap().px.as_chunks::<4>().0[..8].iter().map(|p| p[3]).collect::<Vec<_>>();
    assert_eq!(alphas(TextureRole::Colour), [0, 0, 0, 0, 255, 255, 255, 255]);
    assert_eq!(alphas(TextureRole::Specular), [255; 8]);
}

#[test]
fn one_colour_is_as_near_as_the_format_allows() {
    // Between the steps of 5 and 6 bits an interpolated colour is nearer: never more than 1 off.
    for v in 0..=255u8 {
        let c = [v, 255 - v, v / 2, 255];
        let dds = made(TextureRole::Plain, &[Some(&image(4, 4, |_, _| c))]);
        let got = dds_decode_mip(&dds, 0).unwrap();
        assert!(got.px.chunks_exact(4).all(|p| p.iter().zip(c).all(|(a, b)| a.abs_diff(b) <= 1)), "{c:?} is {:?}", &got.px[..4]);
    }
}

#[test]
fn averages_are_bobs() {
    // Black and white by turns: BOB's colours come out darker than the numbers' mean, its other textures as amounts of light.
    let i = image(8, 8, |x, _| if x % 2 == 0 { [0, 0, 0, 255] } else { [255; 4] });
    let second = |role: TextureRole| levels(role, &[Some(&i)], &role.options()).unwrap().1[1].px[0][0];
    assert!((second(TextureRole::Specular) - 255.0 * 0.5f32.powf(2.2)).abs() < 0.1);
    assert!((second(TextureRole::Data) - 255.0 * 0.5f32.powf(1.0 / 2.2)).abs() < 0.1);
}

#[test]
fn what_cannot_be_a_texture_is_refused() {
    let (a, b, odd) = (image(8, 8, |_, _| [1; 4]), image(4, 8, |_, _| [1; 4]), image(6, 8, |_, _| [1; 4]));
    let of = |role: TextureRole, images: &[Option<&Rgba8Image>]| convert(role, images, &role.options()).map(|_| ()).unwrap_err();
    assert_eq!(of(TextureRole::Colour, &[Some(&odd)]), TextureError::Size(6, 8));
    assert_eq!(of(TextureRole::Gloss, &[Some(&a), Some(&b)]), TextureError::Sizes(8, 8, 4, 8));
    assert_eq!(of(TextureRole::Gloss, &[Some(&a), None]), TextureError::Missing("_level"));
    assert_eq!(of(TextureRole::Gloss, &[None, Some(&a)]), TextureError::Missing("_gloss"));
    assert_eq!(of(TextureRole::Mask, &[None, None, None]), TextureError::Missing("_mask1"));
    assert_eq!(of(TextureRole::Colour, &[Some(&image(0, 0, |_, _| [0; 4]))]), TextureError::Size(0, 0));
    assert_eq!(TextureRole::Colour.options().compression, Compression::Dxt1WithHoles);
}
