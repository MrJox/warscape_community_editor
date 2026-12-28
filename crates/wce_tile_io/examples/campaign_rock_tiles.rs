//! Rock for a campaign map's plain land, as the game's flat land sets are made: three tile sets, `rocky_01` (the climate's ground with some
//! rock showing) to `rocky_03` (mostly rock), of 1 x 1 to 8 x 8 cells over the shared geometry of `grass_01`. Their sources are written as
//! kit tiles below a `raw_data` folder (from the kit's `sand_01`: its flat maps, a blend map of their own, the entries and the settings with
//! the sets) and exported into a pack with the tile database in effect.
//!
//!   cargo run -p wce_tile_io --example campaign_rock_tiles -- <game folder> <raw_data to write> <out .pack> [<mod's file name> ...]
//!
//! The mod packs are those the map is played with: the pack's tile database is the last one's with the sets added.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rpfm_lib::files::Encodeable as _;
use wce_foundation::game::GameProfile;
use wce_tile::blend_field::BlendField;
use wce_tile_io::attila::workflow::{Game, exported_pack_files, merge_entries};
use wce_vfs::{Config, Vfs};

/// A set: its name, its colour on the tile map and the share of it that is rock.
const SETS: [(&str, [u8; 3], f64); 3] =
    [("rocky_01", [150, 140, 125], 0.2), ("rocky_02", [128, 118, 105], 0.45), ("rocky_03", [106, 97, 86], 0.6)];
const SIZES: [u32; 4] = [1, 2, 4, 8];
const VARIATIONS: [&str; 2] = ["aa", "ab"];

/// The weights' channels (4 x group + variation of the texture), of those the game's mountains use: the climate's ground, dark rock
/// (`atlantic_mountains`), light rock and dry earth (`mediterranean_mountains`). The two rocks are groups of their own: a group blends the
/// variations between two of its own, and the one between these is snow.
const GROUPS: [&str; 4] = ["climate", "rock_b", "rock_b", "mud_a"];
const DARK: usize = 4;
const LIGHT: usize = 8 + 2;
const EARTH: usize = 12 + 3;

const KIT: &str = "terrain/tiles/campaign";

fn hash(x: i32, y: i32, seed: u32) -> f64 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    f64::from(h ^ (h >> 15)) / f64::from(u32::MAX)
}

/// Value noise, 0 .. 1.
fn noise(x: f64, y: f64, seed: u32) -> f64 {
    let (ix, iy) = (x.floor(), y.floor());
    let s = |t: f64| t * t * (3.0 - 2.0 * t);
    let (u, v) = (s(x - ix), s(y - iy));
    let at = |dx: i32, dy: i32| hash(ix as i32 + dx, iy as i32 + dy, seed);
    let row = |dy: i32| at(0, dy) * (1.0 - u) + at(1, dy) * u;
    row(0) * (1.0 - v) + row(1) * v
}

fn octaves(x: f64, y: f64, seed: u32) -> f64 {
    let (mut sum, mut a, mut f, mut of) = (0.0, 1.0, 1.0, 0.0);
    for o in 0..5 {
        sum += a * noise(x * f, y * f, seed.wrapping_add(o));
        of += a;
        a *= 0.55;
        f *= 2.1;
    }

    sum / of
}

fn step(a: f64, b: f64, v: f64) -> f64 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The value that a share of the noise lies above.
fn threshold(share: f64) -> f64 {
    let mut all = (0..40_000).map(|i| octaves(f64::from(i % 200) * 0.37, f64::from(i / 200) * 0.37, 7)).collect::<Vec<_>>();
    all.sort_by(f64::total_cmp);
    all[((1.0 - share) * (all.len() - 1) as f64) as usize]
}

/// The blend map of a tile from the kit's: rock where the noise is high, light with dark veins, and earth around it.
fn paint(blend: &mut BlendField, t: f64, seed: u32) {
    blend.begin_edit().expect("edit");
    for y in 0..blend.height() {
        for x in 0..blend.width() {
            // In cells: a patch is about two cells across.
            let (cx, cy) = (f64::from(x) / 128.0, f64::from(y) / 128.0);
            let n = octaves(cx * 0.55, cy * 0.55, seed);
            let rock = step(t - 0.02, t + 0.05, n);
            let dark = rock * step(0.42, 0.6, octaves(cx * 1.1, cy * 1.1, seed ^ 0x5A5A));
            let earth = step(t - 0.1, t, n) * (1.0 - rock) * 0.85;
            let mut w = [0u16; 16];
            w[DARK] = (dark * 65535.0) as u16;
            w[LIGHT] = ((rock - dark) * 65535.0) as u16;
            w[EARTH] = (earth * 65535.0) as u16;
            w[0] = 65535 - w[DARK] - w[LIGHT] - w[EARTH];
            blend.set_pixel(x, y, &w);
        }
    }

    blend.end_edit();
}

/// What `work` makes of each item, a few at a time (each takes some hundreds of MB), in no order.
fn each<T: Sync, R: Send>(items: Vec<T>, work: impl Fn(&T) -> Result<R, String> + Sync) -> Result<Vec<R>, String> {
    let next = AtomicUsize::new(0);
    let made = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let one = work(item);
                    made.lock().unwrap().push(one);
                }
            });
        }
    });

    made.into_inner().unwrap().into_iter().collect()
}

/// Writes the sources; the variation folders.
fn write_sources(kit: &Path, raw: &Path) -> Result<Vec<PathBuf>, String> {
    let err = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let read = |p: PathBuf| std::fs::read_to_string(&p).map_err(|e| err(&p, e));
    let entries = raw.join(KIT).join("_tile_database/TILES");
    std::fs::create_dir_all(&entries).map_err(|e| err(&entries, e))?;
    let mut settings = read(kit.join(KIT).join("_tile_database/_settings.xml"))?;
    let (mut folders, mut blends) = (vec![], vec![]);
    for (i, (set, [r, g, b], share)) in SETS.iter().enumerate() {
        let element = format!(
            "<TILE_SET link_as_set=\"\" serialise_version=\"1\" linking_tile=\"\" shared_geometry=\"grass_01\" also_place_tile_set=\"\" \
             red=\"{r}.000000\" blue=\"{b}.000000\" name=\"{set}\" green=\"{g}.000000\"/>\n    "
        );
        let end = settings.find("</TILE_SETS>").ok_or("the settings have no TILE_SETS")?;
        settings.insert_str(end, &element);
        for n in SIZES {
            let size = format!("{n}x{n}");
            let from = kit.join(KIT).join("sand_01").join(&size).join("aa");
            let mut entry = read(kit.join(KIT).join(format!("_tile_database/TILES/sand_01_{size}.xml")))?.replace("sand_01", set);
            for (channel, name) in ["red", "green", "blue", "alpha"].into_iter().zip(GROUPS) {
                entry = entry.replace(&format!("{channel}='sand_a'"), &format!("{channel}='{name}'"));
            }

            // The blend and index maps are the tile's own.
            entry = entry.replace("'terrain/textures/common/r.dds'", "''").replace("'terrain/textures/common/i0.dds'", "''");

            // One more variation for each of ours, as the kit's.
            let start = entry.find("<VARIATION ").ok_or("the entry has no variation")?;
            let stop = start + entry[start..].find("/>").ok_or("the variation doesn't end")? + 2;
            let one = entry[start..stop].to_owned();
            let all = VARIATIONS.map(|v| one.replace("location='aa'", &format!("location='{v}'"))).join("\n\t\t");
            entry.replace_range(start..stop, &all);
            let file = entries.join(format!("{set}_{size}.xml"));
            std::fs::write(&file, entry).map_err(|e| err(&file, e))?;
            for (k, v) in VARIATIONS.iter().enumerate() {
                let to = raw.join(KIT).join(set).join(&size).join(v);
                std::fs::create_dir_all(&to).map_err(|e| err(&to, e))?;
                for name in ["height_map_0.png", "lf_influence_map.png", "nogo.png", "tile.ted"] {
                    std::fs::copy(from.join(name), to.join(name)).map_err(|e| err(&from.join(name), e))?;
                }

                blends.push((
                    from.join("blend_map.tif"),
                    to.join("blend_map.tif"),
                    threshold(*share),
                    1000 * (i as u32 + 1) + 10 * n + k as u32,
                ));
                folders.push(to);
            }
        }
    }

    each(blends.iter().rev().collect(), |(from, to, threshold, seed)| {
        let mut blend = BlendField::read(from).map_err(|e| e.to_string())?;
        paint(&mut blend, *threshold, *seed);
        blend.write(to).map_err(|e| e.to_string())
    })?;

    let file = raw.join(KIT).join("_tile_database/_settings.xml");
    std::fs::write(&file, settings).map_err(|e| err(&file, e))?;
    Ok(folders)
}

fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).map(PathBuf::from).collect::<Vec<_>>();
    let [dir, raw, out, mods @ ..] = args.as_slice() else {
        return Err("usage: campaign_rock_tiles <game folder> <raw_data to write> <out .pack> [<mod's file name> ...]".to_owned());
    };

    let kit = dir.join("assembly_kit/raw_data");
    let folders = write_sources(&kit, raw)?;
    let mut config = Config::new(dir, GameProfile::from_env().clone());
    config.use_mods = false;
    config.mod_packs = Some(mods.iter().map(|m| m.to_string_lossy().into_owned()).collect());
    let game = Game::from_vfs(Arc::new(Vfs::mount(&config).map_err(|e| e.to_string())?), &[kit])?;

    // The largest tiles first.
    let mut made = each(folders.iter().rev().collect(), |folder| exported_pack_files(&game, folder, None, &|_| None))?;
    made.sort_by(|a, b| a.0.cmp(&b.0));

    let (mut names, mut files) = (vec![], vec![]);
    for (name, out, notes) in made {
        let own = out.into_iter().filter(|(p, _)| p.starts_with(&format!("{name}/"))).collect::<Vec<_>>();
        println!("{name}: {} files, {} bytes", own.len(), own.iter().map(|(_, b)| b.len()).sum::<usize>());
        notes.notes.iter().for_each(|n| println!("    note: {n}"));
        files.extend(own);
        names.push(name);
    }

    let read = |p: PathBuf| std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()));
    let database = raw.join(KIT).join("_tile_database");
    let entries = SETS
        .iter()
        .flat_map(|(set, ..)| SIZES.map(|n| read(database.join(format!("TILES/{set}_{n}x{n}.xml")))))
        .collect::<Result<Vec<_>, _>>()?;
    let base = game.data.database("campaign").ok_or("the game has no campaign tile database")?;
    let entries = entries.iter().map(String::as_str).collect::<Vec<_>>();
    let mut db = merge_entries(base, &read(database.join("_settings.xml"))?, &entries)?;
    let mut bytes = vec![];
    db.encode(&mut bytes, &None).map_err(|e| e.to_string())?;
    println!(
        "tile database: {} tiles and {} sets, {} and {} before",
        db.tiles().len(),
        db.tile_sets().len(),
        base.tiles().len(),
        base.tile_sets().len()
    );
    files.push((format!("{KIT}/tile_database.bin"), bytes));
    wce_vfs::mod_pack::write_files(GameProfile::from_env(), out, &names.iter().map(String::as_str).collect::<Vec<_>>(), &files)
}
