//! Gate of `three_kingdoms::terrain`: BOB's battle-tile terrain files of the parity corpus made again from each project's Height TIF
//! and compared byte for byte (the corpus's masks applied). A texture that is not BOB's to the byte is compared by its pixels: the codec
//! comes to another result on a few blocks (`three_kingdoms::dxt5`).
//!
//! `cargo run --release -p wce_tile_io --example tk_battle_terrain_parity -- <corpus>` (else `$WCE_TK_PARITY_CORPUS`): the
//! corpus' folder, each project's `src/tile/*.terry` and height TIF, `bob_run1/tile/` BOB's files, `masks.json` the bytes BOB leaves
//! uninitialised.

use std::path::Path;

use wce_formats::dds_decode::{dds_decode_mip, dds_info};
use wce_formats::image_containers::{TiffEntry, TiffFile};
use wce_tile_io::three_kingdoms::river::{RiverPoint, RiverSpline, battle_river_files, hf_water_map};
use wce_tile_io::three_kingdoms::terrain::{
    Field, blend_textures, ground_type_value, ground_types_dds, kit_heights, normal_texture, terrain_files,
};

/// db `ground_type_to_texture_groups` of the game's packs (`$WCE_GAME`): texture group -> ground type.
fn ground_types_db() -> std::collections::HashMap<String, u8> {
    use rpfm_lib::files::{Decodeable, DecodeableExtraData, db::DB};
    let mut map = std::collections::HashMap::new();
    let Ok(game) = std::env::var("WCE_GAME") else { return map };
    let profile = wce_vfs::GameProfile::by_key("three_kingdoms").expect("3K profile").clone();
    let vfs = wce_vfs::Vfs::mount(&wce_vfs::Config::new(&game, profile.clone())).expect("vfs");
    let path = wce_foundation::settings::rpfm_schema_path(&profile).expect("an rpfm schema");
    let schema = rpfm_lib::schema::Schema::load(&path, None).expect("the schema");
    let table = "ground_type_to_texture_groups_tables";
    for n in vfs.list(&format!("db/{table}/"), "") {
        let bytes = vfs.read(n).expect("read");
        let mut extra = DecodeableExtraData::default();
        extra.set_schema(Some(&schema));
        extra.set_table_name(Some(table));
        let Ok(db) = DB::decode(&mut std::io::Cursor::new(&bytes), &Some(extra)) else { continue };
        let names: Vec<String> = db.definition().fields_processed().iter().map(|f| f.name().to_owned()).collect();
        let (gi, ti) = (names.iter().position(|n| n == "texture_group").unwrap(), names.iter().position(|n| n == "ground_type").unwrap());
        for row in db.data().iter() {
            if let Some(v) = ground_type_value(&row[ti].data_to_string()) {
                map.entry(row[gi].data_to_string().into_owned()).or_insert(v);
            }
        }
    }
    map
}

fn attr<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let at = text.find(&format!(" {name}=\""))? + name.len() + 3;
    text[at..].split('"').next()
}

fn v3(text: &str, sep: char) -> [f64; 3] {
    let v: Vec<f64> = text.split(sep).map(|t| t.trim().parse().unwrap_or(0.0)).collect();
    [v[0], v[1], v[2]]
}

/// The rivers of a Terry project's layers (every `ECLayerFile` entity's `<stem>.<id>.layer`, recursively, in order).
fn rivers(terry: &Path) -> Vec<RiverSpline> {
    let dir = terry.parent().unwrap();
    let stem = terry.file_stem().unwrap().to_string_lossy().into_owned();
    let mut layers: Vec<std::path::PathBuf> = vec![];
    fn visit(text: &str, dir: &Path, stem: &str, layers: &mut Vec<std::path::PathBuf>) {
        for chunk in text.split("<entity ").skip(1) {
            let head = chunk.split("</entity>").next().unwrap_or(chunk);
            if !head.contains("<ECLayerFile") {
                continue;
            }
            let padded = format!(" {chunk}");
            let Some(id) = attr(&padded, "id") else { continue };
            let path = dir.join(format!("{stem}.{id}.layer"));
            if path.is_file() && !layers.contains(&path) {
                layers.push(path.clone());
                visit(&std::fs::read_to_string(&path).unwrap(), dir, stem, layers);
            }
        }
    }
    visit(&std::fs::read_to_string(terry).unwrap(), dir, &stem, &mut layers);
    let mut out = vec![];
    for layer in layers {
        let text = std::fs::read_to_string(layer).unwrap();
        for chunk in text.split("<entity ").skip(1) {
            let Some(at) = chunk.find("<ECRiverSpline") else { continue };
            let body = &chunk[at..chunk[at..].find("</ECRiverSpline>").map_or(chunk.len(), |e| at + e)];
            let transform = chunk.find("<ECTransform").map(|t| &chunk[t..]).unwrap_or("");
            let points = body
                .split("<point ")
                .skip(1)
                .map(|p| {
                    let p = format!(" {p}");
                    RiverPoint {
                        position: v3(attr(&p, "position").unwrap(), ','),
                        tangent_in: v3(attr(&p, "tangent_in").unwrap(), ','),
                        tangent_out: v3(attr(&p, "tangent_out").unwrap(), ','),
                        width: attr(&p, "width").unwrap_or("1").parse().unwrap(),
                    }
                })
                .collect();
            out.push(RiverSpline {
                position: v3(attr(transform, "position").unwrap_or("0 0 0"), ' '),
                yaw_degrees: v3(attr(transform, "rotation").unwrap_or("0 0 0"), ' ')[1],
                reverse: attr(body, "reverse_direction") == Some("true"),
                material: attr(body, "material").unwrap_or("").to_owned(),
                points,
            });
        }
    }
    out
}

/// The river files and the water map of a project's splines (`tile`: its text from the tile's entity on; its size in cells and in samples).
fn river_files(project: &Path, terry: &Path, tile: &str, cells: (usize, usize), (w, h): (usize, usize)) -> Vec<(String, Vec<u8>)> {
    let folder = format!("terrain/tiles/battle/_assembly_kit/{}", project.file_name().unwrap().to_string_lossy());
    let mut made = battle_river_files(&rivers(terry), cells, attr(tile, "river_material").unwrap_or(""), &folder);
    let mesh = &made.iter().find(|(n, _)| n == "river_mesh.wsmodel.rigid_model_v2").unwrap().1;
    if let Some(water) = hf_water_map(mesh, w, h) {
        made.push(("hf_water_map.compressed_map".into(), water));
    }
    made
}

/// One strip of a TIFF packed with LZW: codes of 9 to 12 bits from the top bit down, 256 starts again, 257 ends.
fn unpack_lzw(strip: &[u8], out: &mut Vec<u8>) {
    // A code over 257 is what the code before it gave and the byte after that: a piece of `out`.
    let mut pieces: Vec<(usize, usize)> = vec![];
    let (mut at, mut last) = (0, None);
    while at < strip.len() * 8 {
        let width = match 258 + pieces.len() {
            0..=510 => 9,
            511..=1022 => 10,
            1023..=2046 => 11,
            _ => 12,
        };
        let bits = (0..3).fold(0, |v, i| v << 8 | strip.get(at / 8 + i).copied().map_or(0, usize::from));
        let code = bits >> (24 - at % 8 - width) & ((1 << width) - 1);
        at += width;
        if code == 257 {
            return;
        }
        if code == 256 {
            pieces.clear();
            last = None;
            continue;
        }
        if let Some((start, len)) = last {
            pieces.push((start, len + 1));
        }
        let start = out.len();
        if code < 256 {
            out.push(code as u8);
        } else {
            let (from, len) = pieces[code - 258];
            for i in from..from + len {
                out.push(out[i]);
            }
        }
        last = Some((start, out.len() - start));
    }
}

/// The samples of a Terry map (little endian, in strips packed with LZW, no predictor): width, height, bytes.
fn read_tif(path: &Path, bits: u32) -> (usize, usize, Vec<u8>) {
    let file = std::fs::read(path).expect("tif");
    let tif = TiffFile::parse(&file).expect("tiff");
    let tag = |t: u16| tif.entries.iter().find(|e| e.tag == t);
    assert!(tif.bits_per_sample == bits && tag(259).is_some_and(|e| e.value & 0xffff == 5) && tag(317).is_none(), "{}", path.display());
    let (offsets, sizes) = (tag(273).expect("strips"), tag(279).expect("strip sizes"));
    let at = |list: &TiffEntry, i: usize| {
        let k = list.value as usize + 4 * i;
        if list.count == 1 { list.value as usize } else { u32::from_le_bytes(file[k..k + 4].try_into().unwrap()) as usize }
    };
    let mut out = vec![];
    for i in 0..offsets.count as usize {
        unpack_lzw(&file[at(offsets, i)..][..at(sizes, i)], &mut out);
    }
    assert_eq!(out.len() as u32, tif.width * tif.height * tif.samples_per_pixel.max(1) * bits / 8, "{}", path.display());
    (tif.width as usize, tif.height as usize, out)
}

fn read_float_tif(path: &Path) -> (usize, usize, Vec<f32>) {
    let (w, h, bytes) = read_tif(path, 32);
    (w, h, bytes.as_chunks::<4>().0.iter().map(|v| f32::from_le_bytes(*v)).collect())
}

fn masks(project: &Path) -> std::collections::HashMap<String, Vec<(usize, usize)>> {
    let Ok(text) = std::fs::read_to_string(project.join("masks.json")) else { return Default::default() };
    let json: serde_json::Value = serde_json::from_str(&text).expect("masks.json");
    json.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| {
                    let ranges = v
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| Some((r.get(0)?.as_u64()? as usize, r.get(1)?.as_u64()? as usize)))
                        .collect();
                    (k.clone(), ranges)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Two DXT5 files of the same size: the blocks that differ, all blocks, and the largest difference of a channel on the first level.
fn texture_difference(ours: &[u8], bob: &[u8]) -> Option<(usize, usize, u8)> {
    let at = dds_info(bob).data_offset;
    if dds_info(ours).format != "DXT5" || ours.len() != bob.len() || ours[..at] != bob[..at] {
        return None;
    }

    let blocks = ours[at..].as_chunks::<16>().0.iter().zip(bob[at..].as_chunks::<16>().0);
    let (all, differ) = (blocks.len(), blocks.filter(|(a, b)| a != b).count());
    let (a, b) = (dds_decode_mip(ours, 0).ok()?, dds_decode_mip(bob, 0).ok()?);
    Some((differ, all, a.px.iter().zip(&b.px).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)))
}

fn main() {
    let ground_db = ground_types_db();
    println!("ground_type_to_texture_groups: {} groups", ground_db.len());
    // The corpus: the argument, else `WCE_TK_PARITY_CORPUS`.
    let Some(corpus) = std::env::args().nth(1).or_else(|| std::env::var("WCE_TK_PARITY_CORPUS").ok()) else {
        eprintln!("usage: tk_battle_terrain_parity <corpus> (or set WCE_TK_PARITY_CORPUS)");
        std::process::exit(2);
    };
    let (mut same, mut near, mut total) = (0, 0, 0);
    let mut projects: Vec<_> = std::fs::read_dir(&corpus).expect("corpus").flatten().map(|e| e.path()).collect();
    projects.sort();
    for project in projects.into_iter().filter(|p| p.join("src/tile").is_dir() && p.join("bob_run1/tile").is_dir()) {
        let src = project.join("src/tile");
        let files: Vec<_> = std::fs::read_dir(&src).expect("src").flatten().map(|e| e.path()).collect();
        let Some(terry) = files.iter().find(|p| p.extension().is_some_and(|e| e == "terry")) else { continue };
        let Some(tif) = files.iter().find(|p| p.file_name().unwrap().to_string_lossy().contains(".height.")) else { continue };
        let text = std::fs::read_to_string(terry).expect("terry");
        let tile_at = text.find("QTU::ProjectTileWithVista").unwrap_or(0);
        let tile = &text[tile_at..];
        let size: Vec<usize> = attr(tile, "size").unwrap_or("8x8").split('x').map(|v| v.parse().unwrap()).collect();
        let density: usize = attr(tile, "triangle_density").unwrap_or("128").parse().unwrap();
        let db_at = tile.find("<tile_database").unwrap_or(0);
        let normal_strength: f32 = attr(&tile[db_at..], "normal_strength").unwrap_or("2").parse().unwrap();
        let infield = attr(&tile[db_at..], "infield_tile").unwrap_or("true") == "true";

        let (tw, th, values) = read_float_tif(tif);
        let trim = density * 2 - 1;
        let (w, h) = (tw - trim, th - trim);
        let off = density + 1;
        let heights: Vec<f32> = (0..h).flat_map(|r| values[(r + off) * tw + off..(r + off) * tw + off + w].to_vec()).collect();
        let field = Field { heights: &heights, w, h, density, cells: (size[0], size[1]), mask: &[], normal_strength };

        let t0 = std::time::Instant::now();
        let mut made = terrain_files(&field, infield);
        made.extend(river_files(&project, terry, tile, (size[0], size[1]), (w, h)));
        // the no-go outlines, spliced into BOB's own bmd_nogo_data (its other lists are empty)
        if let Ok(bob_nogo) = std::fs::read(project.join("bob_run1/tile/bmd_nogo_data.bin")) {
            let cell = size[0] as f32 * 256.0 / (w - 1) as f32;
            let outlines = wce_tile_io::three_kingdoms::nogo::outlines(&heights, &field.ground(), w, h, cell);
            match wce_tile_io::three_kingdoms::nogo::with_terrain_outlines(&bob_nogo, &outlines) {
                Ok(bytes) => made.push(("bmd_nogo_data.bin".into(), bytes)),
                Err(e) => println!("nogo: {e}"),
            }
        }
        // ground types: the project's texture channels through the db
        let channel_types: [u8; 8] =
            std::array::from_fn(|i| attr(tile, &format!("texture_channel_{i}")).and_then(|g| ground_db.get(g).copied()).unwrap_or(1));
        let blend_file = files.iter().find(|p| p.file_name().unwrap().to_string_lossy().contains(".blend."));
        let blend_px = blend_file.map(|b| {
            let (bw, bh, b8) = read_tif(b, 8);
            (b8, bw, bh)
        });
        made.push((
            "ground_types.dds".into(),
            ground_types_dds(blend_px.as_ref().map(|(b, bw, _)| (&b[..], *bw)), density, (size[0], size[1]), channel_types),
        ));
        // the textures, written when the blend map is painted
        if let Some((b8, bw, bh)) = &blend_px
            && let Some([b0, b1]) = blend_textures(b8, *bw, *bh)
        {
            made.push(("blend0.dds".into(), b0));
            made.push(("blend1.dds".into(), b1));
            // through a project's height map, as the export makes it (the TIF's first row and first column are not in one)
            let mut project = vec![0f32; tw * th];
            for (y, x) in (1..th).flat_map(|y| (1..tw).map(move |x| (y, x))) {
                project[(y - 1) * tw + x - 1] = values[y * tw + x];
            }
            made.push(("normal.dds".into(), normal_texture(&kit_heights(&project, tw, th), tw, th, normal_strength)));
        }
        let masks = masks(&project);
        let name = project.file_name().unwrap().to_string_lossy()[..8].to_owned();
        for (file, bytes) in made {
            total += 1;
            // WCE_TK_DUMP=<dir>: our files, for a closer look
            if let Ok(dir) = std::env::var("WCE_TK_DUMP") {
                let dir = Path::new(&dir).join(&name);
                std::fs::create_dir_all(&dir).expect("dump dir");
                std::fs::write(dir.join(&file), &bytes).expect("dump");
            }
            let Ok(bob) = std::fs::read(project.join("bob_run1/tile").join(&file)) else {
                println!("{name} {file}: BOB has none");
                continue;
            };
            let mask = masks.get(&format!("tile/{file}")).cloned().unwrap_or_default();
            let masked = |i: usize| mask.iter().any(|&(a, b)| (a..b).contains(&i));
            let verdict = if bytes == bob {
                same += 1;
                "identical".to_owned()
            } else if bytes.len() == bob.len() && (0..bytes.len()).all(|i| bytes[i] == bob[i] || masked(i)) {
                same += 1;
                "masked-identical".to_owned()
            } else if let Some((differ, all, most)) = texture_difference(&bytes, &bob) {
                near += 1;
                format!("{differ} of {all} blocks differ, a channel by {most} at most")
            } else {
                let first = bytes.iter().zip(&bob).position(|(a, b)| a != b).unwrap_or(bytes.len().min(bob.len()));
                format!("DIFFERS at {first} (ours {} bytes, BOB {})", bytes.len(), bob.len())
            };
            println!("{name} {file}: {verdict}");
        }
        println!("{name}: {:.1} s", t0.elapsed().as_secs_f32());
    }
    println!("{same} / {total} files match, {near} textures differ in some blocks");
}
