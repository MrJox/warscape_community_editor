//! Three Kingdoms' ground as the game's terrain shaders take it: a decompiled 3K tile has no `blend_map.tif` but
//! `decompiled_terrain/blend0.dds` and `blend1.dds` (DXT5), the weights of its variation's eight textures (r g b a of blend0, then of
//! blend1). They become the [`TerrainMaterial`] of Attila's pipeline: texture `i` is its `three_kingdoms_slot` (group i / 2, variation
//! i % 2), reduced to the blend and index maps as BOB's 16 weights are (`blend_field::reduce_pixel`); a slot's file is
//! `terrain/textures/<kind>/<climate prefix>_<texture>[_<season>]_base_colour.dds`. The eight names are the variation's in the packs' 3K
//! database (the decompiled entry's TEXTURE_GROUP keeps the first four).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use wce_formats::dds_decode::dds_decode_mip;
use wce_formats::three_kingdoms_tile_database::ThreeKingdomsTileDatabase;
use wce_scene::render_scene::{TerrainImage, TerrainMaterial};
use wce_tile::blend_field::{reduce_pixel, three_kingdoms_slot};
use wce_vfs::files::Files;

use crate::terrain_bake::TerrainLook;
use crate::terrain_material::MaterialRequest;

/// What the packs' 3K tile database of a kind (`battle`, `campaign`) says of the ground.
#[derive(Default)]
struct Database {
    /// The variations' eight textures by their folder (`terrain\tiles\battle\<set>\<tile>\<variation>`, lower case, `\`).
    textures: HashMap<String, [String; 8]>,
}

/// The database of a kind, read once for a mount of the game's files.
fn database(files: &dyn Files, kind: &str) -> Result<Arc<Database>, String> {
    /// Per kind the last mount's.
    static READ: Mutex<BTreeMap<String, (u64, Arc<Database>)>> = Mutex::new(BTreeMap::new());
    let mount = files.mount_id();
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, db)) = read.get(kind).filter(|(of, _)| *of == mount) {
        return Ok(db.clone());
    }

    let db = ThreeKingdomsTileDatabase::from_files(&|p| files.read(p), &|d, e| files.list(d, e), kind)?;
    let mut out = Database::default();
    for v in db.tiles.values().flat_map(|t| &t.variations) {
        out.textures.insert(key(&v.location), v.textures.clone());
    }

    let out = Arc::new(out);
    read.insert(kind.to_owned(), (mount, out.clone()));
    Ok(out)
}

fn key(location: &str) -> String {
    location.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// The tile folder's location in the packs (`terrain\tiles\battle\...`), and its kind, from a path that has `terrain/tiles/<kind>/`.
fn location_of(dir: &Path) -> Option<(String, String)> {
    let parts: Vec<String> = dir.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
    let at = parts.windows(2).position(|w| w[0] == "terrain" && w[1] == "tiles")?;
    let kind = parts.get(at + 2)?.clone();
    Some((parts[at..].join("\\"), kind))
}

/// The prefixes of a climate's texture files (`ard_grass0_base_colour.dds`), the first that has a file wins: as the game's
/// `warscape_asset_variation_db.bin` (`battle_base_colour`, `battle_texture`) gives its climates their files.
fn prefixes(climate: &str) -> &'static [&'static str] {
    match climate.to_lowercase().as_str() {
        "arid" | "arid_fertile" => &["ard"],
        "cold" => &["cld"],
        "subtropical" => &["sbt"],
        // of its own it has the detail maps alone
        "tropical" => &["trp", "sbt"],
        "dyn_temperate" => &["dyn_tem"],
        "dyn_subtropical" => &["dyn_sbt", "sbt"],
        "nanman" => &["nanman"],
        _ => &[],
    }
}

/// The file a ground texture has among the Nanman climate's: one a kind, numbered from 1 (the same database).
fn nanman_name(name: &str) -> &str {
    match name {
        "grass0" | "grass1" => "grass_01",
        "dirt0" | "dirt1" => "dirt_01",
        "mud0" | "mud1" => "mud_01",
        "forest0" | "forest1" => "forest_01",
        "large_rock_01" | "scree_02" => "large_rock01",
        other => other,
    }
}

/// Whether a tile folder is a decompiled 3K tile's: its ground is `blend0.dds`, with `blend1.dds` when it has more than four textures (59 of
/// the packs' 706 battle tiles with a `blend0.dds` have it alone, `plains_grass_infield_small/1x1_a` among them).
pub fn is_three_kingdoms(dir: &Path) -> bool {
    dir.join("decompiled_terrain").join("blend0.dds").is_file()
}

/// The texture file of a 3K ground texture for a look: the climate's (with the season's, else without), else the temperate one's, else
/// the generic one's, else the Nanman climate's (the ground of its tiles that no other climate has a file for: `large_rock_01`).
fn texture(files: &dyn Files, kind: &str, look: &TerrainLook, name: &str, suffix: &str) -> String {
    // The city ground's keys name no `<climate>_cityN` file: the game's battle array holds the city stone floors for them (a RenderDoc
    // capture, the Han city tile's instance: its eight textures' slices 0 10 9 20 21 22 7 8 against grass0 stones1 forest0 city1
    // city2 city3 dirt0 dirt1, slices 20 / 21 / 22 matched by colour to these files). ASSUMPTION: city0 the one city stone floor left
    // (`cty_stone_floor_tile_new`; not in that capture).
    let city = match name {
        "city0" => Some("cty_stone_floor_tile_new"),
        "city1" => Some("cty_stone_floor_tshape_new"),
        "city2" => Some("cty_stone_floor_jaggedtile"),
        "city3" => Some("cty_stone_floor_pebble"),
        _ => None,
    };
    if let Some(file) = city {
        let path = format!("terrain/textures/{kind}/{file}_{suffix}.dds");
        if files.exists(&path) {
            return path;
        }
    }

    // Fertile arid ground has the cold climate's grass (the game's database).
    let fertile = name.starts_with("grass") && look.climate.eq_ignore_ascii_case("arid_fertile");
    let climate: &[&str] = if fertile { &["cld"] } else { prefixes(&look.climate) };
    for p in climate.iter().chain(&["tem", "gen", "nanman"]) {
        let name = if *p == "nanman" { nanman_name(name) } else { name };
        for path in [
            format!("terrain/textures/{kind}/{p}_{name}_{}_{suffix}.dds", look.season),
            format!("terrain/textures/{kind}/{p}_{name}_{suffix}.dds"),
        ] {
            if files.exists(&path) {
                return path;
            }
        }
    }

    String::new()
}

/// The material of a decompiled 3K tile (see the module).
///
/// # Errors
///
/// The blend maps do not read, or none of its textures is found.
pub fn material(rq: &MaterialRequest, files: &dyn Files) -> Result<(TerrainMaterial, String), String> {
    let dir = rq.folder.join("decompiled_terrain");
    let read = |n: &str| -> Result<_, String> {
        let bytes = std::fs::read(dir.join(n)).map_err(|e| format!("{n}: {e}"))?;
        dds_decode_mip(&bytes, 0).map_err(|e| format!("{n}: {e}"))
    };
    let b0 = read("blend0.dds")?;
    // No `blend1.dds`: textures 5 - 8 weigh nothing.
    let b1 = if dir.join("blend1.dds").is_file() {
        read("blend1.dds")?
    } else {
        wce_formats::dds_decode::Rgba8Image { w: b0.w, h: b0.h, px: vec![0; b0.px.len()] }
    };
    if (b0.w, b0.h) != (b1.w, b1.h) {
        return Err(format!("blend0 is {} x {}, blend1 {} x {}", b0.w, b0.h, b1.w, b1.h));
    }

    let (location, kind) = location_of(&rq.folder).ok_or("the tile's folder is not under terrain/tiles/<kind>")?;
    let db = database(files, &kind)?;
    let textures = db.textures.get(&location).ok_or_else(|| format!("{location}: not in the packs' 3K {kind} tile database"))?;

    let mut m = TerrainMaterial {
        id: rq.id,
        x0: rq.x0,
        z0: rq.z0,
        x1: rq.x1,
        z1: rq.z1,
        y0: rq.y0 - 20.0,
        y1: rq.y1 + 200.0,
        campaign: kind == "campaign",
        ..Default::default()
    };

    let n = (b0.w * b0.h) as usize;
    let (mut blend, mut index) = (vec![0u8; n * 4], vec![0u8; n * 4]);
    for i in 0..n {
        let mut w = [0u16; 16];
        for t in 0..8 {
            let v = if t < 4 { b0.px[i * 4 + t] } else { b1.px[i * 4 + t - 4] };
            w[three_kingdoms_slot(t)] = u16::from(v) * 257;
        }

        let (bb, ii) = reduce_pixel(&w);
        blend[i * 4..i * 4 + 4].copy_from_slice(&bb);
        index[i * 4..i * 4 + 4].copy_from_slice(&ii);
    }

    m.blend = TerrainImage { w: b0.w, h: b0.h, rgba: Some(Arc::new(blend)) };
    m.index = TerrainImage { w: b0.w, h: b0.h, rgba: Some(Arc::new(index)) };
    m.normal = crate::terrain_material::flat_normal();

    let mut missing = vec![];
    for (t, name) in textures.iter().enumerate() {
        if name.is_empty() {
            continue;
        }

        let slot = three_kingdoms_slot(t);
        m.diffuse[slot] = texture(files, &kind, &rq.look, name, "base_colour");
        m.normal_tex[slot] = texture(files, &kind, &rq.look, name, "normal_roughness_occlusion_map");
        if m.diffuse[slot].is_empty() {
            missing.push(name.clone());
        }
    }

    // Attila's default repeat for every texture: its shaders have one a group, 3K's own blend pass one a texture (not drawn yet).
    for g in 0..4 {
        m.pixel_scale[g] = 40.1;
        m.outfield_scale[g] = 40.1;
        m.mid_strength[g] = 0.0;
    }

    if m.diffuse.iter().all(String::is_empty) {
        return Err(format!("none of the tile's eight textures was found ({})", textures.join(" ")));
    }

    let report = format!(
        "3K ground ({} {}): {} of 8 textures{}, {} x {} blend maps",
        rq.look.climate,
        rq.look.season,
        textures.iter().filter(|t| !t.is_empty()).count() - missing.len(),
        if missing.is_empty() { String::new() } else { format!(" (missing {})", missing.join(", ")) },
        b0.w,
        b0.h
    );
    Ok((m, report))
}

#[cfg(test)]
mod tests {
    use wce_formats::three_kingdoms_tile_database::{ClimateRecord, SETTINGS_FILE, Settings};

    use super::*;

    /// Files in memory: the settings and tile files of a small battle database, and textures (by name alone).
    struct Packs {
        mount: u64,
        files: BTreeMap<String, Vec<u8>>,
    }

    impl Files for Packs {
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            self.files.get(path).cloned().ok_or_else(|| format!("missing {path}"))
        }

        fn exists(&self, path: &str) -> bool {
            self.files.contains_key(path)
        }

        fn list(&self, prefix: &str, extension: &str) -> Vec<String> {
            self.files.keys().filter(|p| p.starts_with(prefix) && p.ends_with(extension)).cloned().collect()
        }

        fn mount_id(&self) -> u64 {
            self.mount
        }
    }

    impl Packs {
        /// Packs with these `terrain/textures/battle/<name>_base_colour.dds`.
        fn with_textures(names: &[&str]) -> Self {
            let files = names.iter().map(|n| (format!("terrain/textures/battle/{n}.dds"), vec![])).collect();
            Self { mount: 1, files }
        }
    }

    fn look(climate: &str) -> TerrainLook {
        TerrainLook { climate: climate.to_owned(), season: "su".to_owned(), ..Default::default() }
    }

    #[test]
    fn a_nanman_tiles_textures_are_found() {
        let files = Packs::with_textures(&[
            "nanman_large_rock01_base_colour",
            "nanman_grass_01_base_colour",
            "tem_grass0_base_colour",
            "tem_rock0_base_colour",
        ]);
        let of = |climate: &str, name: &str| {
            let path = texture(&files, "battle", &look(climate), name, "base_colour");
            path.trim_start_matches("terrain/textures/battle/").trim_end_matches("_base_colour.dds").to_owned()
        };
        assert_eq!(of("nanman", "large_rock_01"), "nanman_large_rock01");
        assert_eq!(of("nanman", "grass1"), "nanman_grass_01");
        assert_eq!(of("nanman", "rock0"), "tem_rock0", "none of its own");
        assert_eq!(of("temperate", "grass0"), "tem_grass0");
        assert_eq!(of("temperate", "large_rock_01"), "nanman_large_rock01", "no other climate has one");
    }

    #[test]
    fn a_database_that_did_not_read_is_read_again() {
        // a kind of the test's own: the cache is the process's
        let kind = "a_database_that_did_not_read";
        let mut files = Packs { mount: 7, files: BTreeMap::new() };
        assert!(database(&files, kind).is_err(), "another game's packs");
        let folder = ThreeKingdomsTileDatabase::folder(kind);
        let climate = ClimateRecord { version: 7, name: "temperate".to_owned(), colour: [0.0; 3], textures: vec![], tail: [0.0; 2] };
        let settings = Settings { version: 1, params: vec![0; 60], climates: vec![climate], tile_sets: vec![], campaign_layout: false };
        files.files.insert(format!("{folder}{SETTINGS_FILE}"), settings.write());
        assert!(database(&files, kind).is_ok());
        files.mount = 8;
        files.files.clear();
        assert!(database(&files, kind).is_err(), "another mount's is not the one read before");
    }
}
