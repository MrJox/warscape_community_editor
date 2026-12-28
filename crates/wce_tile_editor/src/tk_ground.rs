//! Three Kingdoms' ground as the game's terrain shaders take it: a decompiled 3K tile has no `blend_map.tif` but
//! `decompiled_terrain/blend0.dds` and `blend1.dds` (DXT5), the weights of its variation's eight textures (r g b a of blend0, then of
//! blend1). They become the [`TerrainMaterial`] of Attila's pipeline: texture `i` is its `three_kingdoms_slot` (group i % 4, variation
//! i / 4), reduced to the blend and index maps as BOB's 16 weights are (`blend_field::reduce_pixel`); a slot's file is
//! `terrain/textures/<kind>/<climate prefix>_<texture>[_<season>]_base_colour.dds`. The eight names are the variation's in the packs' 3K
//! database (the decompiled entry's TEXTURE_GROUP keeps the first four).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use wce_formats::dds_decode::dds_decode_mip;
use wce_formats::three_kingdoms_tile_database::ThreeKingdomsTileDatabase;
use wce_formats::tile_entry::TileTextureGroup;
use wce_scene::render_scene::{TerrainImage, TerrainMaterial, TkArray};
use wce_tile::blend_field::{reduce_pixel, three_kingdoms_slot};
use wce_vfs::files::Files;

use crate::terrain_bake::TerrainLook;
use crate::terrain_material::MaterialRequest;

/// What the packs' 3K tile database of a kind (`battle`, `campaign`) says of the ground.
#[derive(Default)]
struct Database {
    /// The variations' eight textures by their folder (`terrain\tiles\battle\<set>\<tile>\<variation>`, lower case, `\`).
    textures: HashMap<String, [String; 8]>,

    /// The climates' texture records' floats by climate and texture (lower case): repeat at 2 and 3 (near, far; `grass0` 12 and 12,
    /// `rock0` 80 and 300), see [`BattleArray`].
    records: HashMap<(String, String), [f32; 7]>,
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

    for c in &db.settings.climates {
        for t in &c.textures {
            out.records.entry((c.name.to_lowercase(), t.name.to_lowercase())).or_insert(t.values);
        }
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

/// The eight textures of the variation at `location`, from the packs' database, the first four as the tile's entry has them now, where
/// they can be changed. None for a tile the packs don't have.
fn names(location: &str, db: &Database, entry: &TileTextureGroup) -> Option<[String; 8]> {
    let mut names = db.textures.get(location)?.clone();
    let entry = [&entry.red, &entry.green, &entry.blue, &entry.alpha];
    for (name, now) in names.iter_mut().zip(entry).filter(|(_, now)| !now.is_empty()) {
        name.clone_from(now);
    }

    Some(names)
}

/// The names of a decompiled 3K tile's eight ground textures (empty: it has none there), the first four its entry's. Of a tile that is not
/// in the packs' database those its blend maps have a channel for are numbered (`texture 5`), where the entry has no names.
pub fn textures(folder: &Path, entry: &TileTextureGroup, files: Option<&dyn Files>) -> [String; 8] {
    let recorded = files.zip(location_of(folder)).and_then(|(f, (at, kind))| names(&at, database(f, &kind).ok()?.as_ref(), entry));
    recorded.unwrap_or_else(|| {
        let second = folder.join("decompiled_terrain").join("blend1.dds").is_file();
        let entry = [&entry.red, &entry.green, &entry.blue, &entry.alpha];
        let named = entry.iter().any(|name| !name.is_empty());
        std::array::from_fn(|i| match entry.get(i) {
            Some(name) if named => (*name).clone(),
            None if !second => String::new(),
            _ => format!("texture {}", i + 1),
        })
    })
}

/// The picture of a ground texture (its base colour's file) as the tile in `folder` shows it in a look.
pub fn picture(folder: &Path, look: &TerrainLook, name: &str, files: &dyn Files) -> Option<String> {
    let (_, kind) = location_of(folder)?;
    Some(texture(files, &kind, look, name, "base_colour")).filter(|path| !path.is_empty())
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
    let textures = names(&location, &db, &rq.groups).ok_or_else(|| format!("{location}: not in the packs' 3K {kind} tile database"))?;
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

    // What a renderer without 3K's blend pass draws: every texture at the repeat of Attila's default.
    for g in 0..4 {
        m.pixel_scale[g] = 40.1;
        m.outfield_scale[g] = 40.1;
        m.mid_strength[g] = 0.0;
    }

    if m.diffuse.iter().all(String::is_empty) {
        return Err(format!("none of the tile's eight textures was found ({})", textures.join(" ")));
    }

    // Its own blend pass's inputs: the blend maps and its slices / rows of the battle's arrays (one set for every 3K tile opened).
    let (slices, params, array) = battle_slots(files, &kind, &rq.look, &textures, &db);
    let image = |b: &wce_formats::dds_decode::Rgba8Image| TerrainImage { w: b.w, h: b.h, rgba: Some(Arc::new(b.px.clone())) };
    let file = |n: &str| std::fs::read(rq.folder.join("decompiled_terrain").join(n)).ok().map(Arc::new);
    m.three_kingdoms = Some(Arc::new(wce_scene::render_scene::TkGround {
        blend0: image(&b0),
        blend1: image(&b1),
        slices,
        params,
        normal_dds: file("normal.dds"),
        overlay_dds: file("overlay_color.dds"),
        detail_colour: detail(files, &kind, &rq.look, "colour"),
        detail_normal: detail(files, &kind, &rq.look, "normal_roughness_occlusion_map"),
        array,
    }));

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

/// A climate's mid-distance detail map (`terrain/textures/<kind>/<prefix>_medium_detail_<suffix>.dds`; the cold one has the temperate one's:
/// the game's database, as [`prefixes`]), else the temperate one's, else the default one's; empty if none is found.
fn detail(files: &dyn Files, kind: &str, look: &TerrainLook, suffix: &str) -> String {
    let climate = prefixes(&look.climate).iter().filter(|p| **p != "cld");
    climate
        .chain(&["tem", "default"])
        .map(|p| format!("terrain/textures/{kind}/{p}_medium_detail_{suffix}.dds"))
        .find(|p| files.exists(p))
        .unwrap_or_default()
}

/// The metres a 3K ground texture repeats over when the climate records do not say (the records' usual 12).
pub(crate) const REPEAT_M: f64 = 12.0;

/// What 3K's battle terrain blend pass reads for the placed tiles (`ps40_blend8_battle`, as a RenderDoc capture of a battle
/// has it): the texture arrays' slices (a base colour and a normal / roughness / occlusion file each, one slice per distinct pair) and
/// `g_blend_pixel_scale_array`'s rows (a climate texture record's floats 2, 3 and 6: near repeat, far repeat, mid-distance strength;
/// a RenderDoc capture: grass0 (16, 12, 0.9), rock0 (80, 300, 0.5)) with, at the same index, `g_near_and_mid_distance_params`'
/// (the record's floats 0, 1, 4 and 5: the capture's cold grass0 (0.35, 0.35, 0, 0.5), city1 (0.2, 0.2, 0, 0.2), every one of the city
/// tile's eight as the records say). The game's arrays are per battle in an order of its own; the tiles' instance data index them, so
/// any order draws the same.
#[derive(Debug, Default)]
struct BattleArray {
    slices: Vec<(String, String)>,
    /// Per row: `g_blend_pixel_scale_array`'s four floats, then `g_near_and_mid_distance_params`' four.
    params: Vec<[f32; 8]>,
    slice_of: HashMap<(String, String), u32>,
    param_of: HashMap<[u32; 8], u32>,
}

impl BattleArray {
    /// A tile's eight slices and blend parameter rows (its TEXCOORD0/1 and TEXCOORD5/6), adding what is new. An empty name, or one whose
    /// files are not found, takes slice and row 0 (the game's unused slots are 0).
    fn add(&mut self, files: &dyn Files, kind: &str, look: &TerrainLook, names: &[String; 8], db: &Database) -> ([u32; 8], [u32; 8]) {
        let climate = look.climate.to_lowercase();
        let (mut slices, mut params) = ([0u32; 8], [0u32; 8]);
        for (k, name) in names.iter().enumerate() {
            if name.is_empty() {
                continue;
            }

            let (colour, normal) =
                (texture(files, kind, look, name, "base_colour"), texture(files, kind, look, name, "normal_roughness_occlusion_map"));
            if colour.is_empty() {
                continue;
            }

            let n = self.slices.len() as u32;
            slices[k] = *self.slice_of.entry((colour.clone(), normal.clone())).or_insert_with(|| {
                self.slices.push((colour, normal));
                n
            });

            let lower = name.to_lowercase();
            let v = db
                .records
                .get(&(climate.clone(), lower.clone()))
                .or_else(|| db.records.get(&("temperate".to_owned(), lower)))
                .copied()
                .unwrap_or([0.0, 0.0, REPEAT_M as f32, REPEAT_M as f32, 0.0, 0.0, 1.0]);
            let row = [v[2], v[3], v[6], 0.0, v[0], v[1], v[4], v[5]];
            let n = self.params.len() as u32;
            params[k] = *self.param_of.entry(row.map(f32::to_bits)).or_insert_with(|| {
                self.params.push(row);
                n
            });
        }

        (slices, params)
    }
}

/// The battle's arrays every 3K tile opened adds to, per kind, and their latest snapshot, made again when they grow and for another mount
/// of the game's files (the textures of a slice can be a mod's now).
fn battle_slots(
    files: &dyn Files,
    kind: &str,
    look: &TerrainLook,
    names: &[String; 8],
    db: &Database,
) -> ([u32; 8], [u32; 8], Arc<TkArray>) {
    #[derive(Default)]
    struct Shared {
        mount: u64,
        array: BattleArray,
        snapshot: Arc<TkArray>,
    }
    static ARRAYS: Mutex<BTreeMap<String, Shared>> = Mutex::new(BTreeMap::new());
    let mut all = ARRAYS.lock().unwrap_or_else(PoisonError::into_inner);
    let s = all.entry(kind.to_owned()).or_default();
    let (slices, params) = s.array.add(files, kind, look, names, db);
    let mount = files.mount_id();
    if s.snapshot.slices.len() != s.array.slices.len() || s.snapshot.params.len() != s.array.params.len() || s.mount != mount {
        s.mount = mount;
        let id = crate::tile_document::next_id(&crate::tile_document::ARRAY_IDS);
        s.snapshot = Arc::new(TkArray { slices: s.array.slices.clone(), params: s.array.params.clone(), id });
    }

    (slices, params, s.snapshot.clone())
}

#[cfg(test)]
mod tests {
    use wce_formats::three_kingdoms_tile_database::{ClimateRecord, SETTINGS_FILE, Settings, TextureRecord};
    use wce_formats::tile_climate::ClimateList;

    use super::*;
    use crate::terrain_bake::{BakeRequest, bake_terrain_colour};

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

    fn named(names: [&str; 2]) -> [String; 8] {
        std::array::from_fn(|k| names.get(k).copied().unwrap_or_default().to_owned())
    }

    #[test]
    fn a_nanman_tiles_textures_are_found() {
        let files = Packs::with_textures(&[
            "nanman_large_rock01_base_colour",
            "nanman_grass_01_base_colour",
            "tem_grass0_base_colour",
            "tem_rock0_base_colour",
            "nanman_medium_detail_colour",
            "tem_medium_detail_colour",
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
        assert_eq!(detail(&files, "battle", &look("nanman"), "colour"), "terrain/textures/battle/nanman_medium_detail_colour.dds");
        assert_eq!(detail(&files, "battle", &look("cold"), "colour"), "terrain/textures/battle/tem_medium_detail_colour.dds");
    }

    #[test]
    fn the_baked_ground_is_of_the_tiles_own_textures() {
        // a DXT5 block of one colour (R5 G6 B5), its alpha 0
        let dds = |colour: u16| {
            let mut f = vec![0u8; 128];
            for (at, v) in [(0, *b"DDS "), (12, [4, 0, 0, 0]), (16, [4, 0, 0, 0]), (28, [1, 0, 0, 0]), (80, [4, 0, 0, 0]), (84, *b"DXT5")] {
                f[at..at + 4].copy_from_slice(&v);
            }

            f.extend([0; 8]);
            f.extend(colour.to_le_bytes().repeat(2));
            f.extend([0; 4]);
            f
        };
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("terrain/tiles/battle/a/b");
        std::fs::create_dir_all(folder.join("decompiled_terrain")).unwrap();
        // red: the first texture alone
        std::fs::write(folder.join("decompiled_terrain/blend0.dds"), dds(0xf800)).unwrap();
        let mut files = Packs::with_textures(&[]);
        files.files.insert("terrain/textures/battle/gen_mud0_base_colour.dds".to_owned(), dds(0x07e0));
        let groups = TileTextureGroup { red: "mud0".to_owned(), ..Default::default() };
        let request = BakeRequest { folder, groups, w_m: 8.0, h_m: 8.0, look: look("temperate"), ..Default::default() };
        let baked = bake_terrain_colour(&request, None, &ClimateList::default(), &files).unwrap();
        assert_eq!((baked.layers, baked.missing), (1, 0), "{}", baked.report);
        assert!(baked.rgba.chunks(4).all(|p| p == [0, 255, 0, 255]), "the mud's green");
    }

    #[test]
    fn a_climates_own_records_are_used() {
        let files = Packs::with_textures(&["tem_rock0_base_colour"]);
        let record = |repeat: f32| [0.2, 1.0, repeat, 300.0, 0.0, 0.0, 0.5];
        let db = Database {
            records: HashMap::from([
                (("temperate".to_owned(), "rock0".to_owned()), record(80.0)),
                (("arid_fertile".to_owned(), "rock0".to_owned()), record(60.0)),
            ]),
            ..Default::default()
        };
        let mut array = BattleArray::default();
        array.add(&files, "battle", &look("arid_fertile"), &named(["rock0", ""]), &db);
        assert_eq!(array.params[0][0], 60.0);
        array.add(&files, "battle", &look("cold"), &named(["rock0", ""]), &db);
        assert_eq!(array.params[1][0], 80.0, "a climate without records has the temperate one's");
    }

    #[test]
    fn a_database_that_did_not_read_is_read_again() {
        // a kind of the test's own: the cache is the process's
        let kind = "a_database_that_did_not_read";
        let mut files = Packs { mount: 7, files: BTreeMap::new() };
        assert!(database(&files, kind).is_err(), "another game's packs");
        let folder = ThreeKingdomsTileDatabase::folder(kind);
        let texture = TextureRecord { version: 9, name: "grass0".to_owned(), values: [0.35, 0.35, 12.0, 12.0, 0.0, 0.2, 0.9] };
        let climate = ClimateRecord { version: 7, name: "temperate".to_owned(), colour: [0.0; 3], textures: vec![texture], tail: [0.0; 2] };
        let settings = Settings { version: 1, params: vec![0; 60], climates: vec![climate], tile_sets: vec![], campaign_layout: false };
        files.files.insert(format!("{folder}{SETTINGS_FILE}"), settings.write());
        assert!(database(&files, kind).is_ok_and(|db| db.records.len() == 1));
        files.mount = 8;
        files.files.clear();
        assert!(database(&files, kind).is_err(), "another mount's is not the one read before");
    }

    #[test]
    fn the_arrays_of_two_kinds_have_different_ids() {
        let mut files = Packs::with_textures(&[]);
        for path in ["test_battle/gen_grass0", "test_campaign/gen_rock0", "test_battle/gen_rock0"] {
            files.files.insert(format!("terrain/textures/{path}_base_colour.dds"), vec![]);
        }
        let db = Database::default();
        let ground = |files: &Packs, kind: &str, name: &str| battle_slots(files, kind, &look(""), &named([name, ""]), &db).2;
        let (battle, campaign) = (ground(&files, "test_battle", "grass0"), ground(&files, "test_campaign", "rock0"));
        assert_eq!((battle.slices.len(), campaign.slices.len()), (1, 1));
        assert_ne!(battle.id, campaign.id);
        // The same tile again: the same snapshot, until the packs are mounted anew.
        assert_eq!(ground(&files, "test_battle", "grass0").id, battle.id);
        assert!(ground(&files, "test_battle", "rock0").id > campaign.id);
        files.mount = 2;
        assert!(ground(&files, "test_battle", "rock0").id > campaign.id + 1);
    }
}
