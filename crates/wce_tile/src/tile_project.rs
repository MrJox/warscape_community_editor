//! One tile opened for editing. Its root is its tile database entry (_tile_database/TILES/*.xml, `tile_entry`): the entry says where the files
//! are (location + variation -> the folder with tile.ted, height_map_0.png, blend_map.tif), how big the tile is, its colour, the ground texture
//! groups, the height and normal map parameters of the variation and the tile links. The project holds the entry, tile.ted (`TedScene`) and the
//! height map; opening a bare folder or tile.ted looks its entry up from the path (indexed: `tile_index`) and warns when there is none. Reads and
//! writes the raw files only.

use std::path::{Path, PathBuf};

use wce_formats::dds_decode::Rgba8Image;
use wce_formats::png_file::PngFile;
use wce_formats::tile_entry::TileEntry;
use wce_formats::tile_index::TileIndex;
use wce_foundation::wce_prof;

use crate::blend_field::{BlendField, three_kingdoms_slot};
use crate::ground_type_field::GroundTypeField;
use crate::height_field::HeightField;
use crate::project_files::{TED_FILE, TedReport, WCE_FILE, is_three_kingdoms, mark_wce_text, strip_prefab_contents_with};
use crate::ted_scene::TedScene;
use crate::world_transform::world_transform;

pub type Result<T> = std::result::Result<T, String>;

/// The ground type map's file name in a variation folder: `ground_type_map.png` in any case (BOB's own tiles have
/// `ground_type_map.PNG`), that name when there is none.
#[must_use]
pub fn ground_file_name(dir: &Path) -> String {
    std::fs::read_dir(dir)
        .ok()
        .and_then(|read| {
            read.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| n.eq_ignore_ascii_case("ground_type_map.png"))
        })
        .unwrap_or_else(|| "ground_type_map.png".to_owned())
}

/// What the tool needs from the entry every frame, copied out of it (the entry itself is `TileProject::entry`).
#[derive(Clone, Debug, PartialEq)]
pub struct TileInfo {
    /// terrain\tiles\battle\<set>\<tile> (TILE@location).
    pub location: String,

    /// Leaf folder, e.g. "medium", "aa".
    pub variation: String,

    /// TILE width / height in cells (128 m each).
    pub cells_x: u32,
    pub cells_y: u32,

    /// VARIATION min_height / scale (metres).
    pub min_height: f64,
    pub scale: f64,

    /// VARIATION values (overlap: cells of the height map's border).
    pub normal_strength: f64,
    pub overlap_border_size: f64,
    pub raw_data_tri_density: u32,

    /// The entry and the variation were found.
    pub found: bool,
}

impl Default for TileInfo {
    fn default() -> Self {
        Self {
            location: String::new(),
            variation: String::new(),
            cells_x: 0,
            cells_y: 0,
            min_height: 0.0,
            scale: 100.0,
            normal_strength: 0.0,
            overlap_border_size: 0.0,
            raw_data_tri_density: 0,
            found: false,
        }
    }
}

/// Whether a battle tile's map of `map` pixels fits its entry: `(cells + 2) * raw_data_tri_density` a side (one cell of border all round;
/// every tile of the Assembly Kits does). The editor places the map by its own size, BOB and the compiler by the density, so a map made at
/// another density opens right and builds the wrong size (twice the density: twice as wide each way). `None` when it fits or the entry gives
/// no size; otherwise what is wrong and, when the map fits another density, that one.
#[must_use]
pub fn map_size_problem(file: &str, cells: (u32, u32), density: u32, map: (u32, u32)) -> Option<String> {
    let (cx, cy) = (cells.0 + 2, cells.1 + 2);
    if cells.0 == 0 || cells.1 == 0 || density == 0 || map == (cx * density, cy * density) {
        return None;
    }

    let fits = (map.0.is_multiple_of(cx) && map.1.is_multiple_of(cy) && map.0 / cx == map.1 / cy).then_some(map.0 / cx);
    let mut out = format!(
        "{file} is {} x {}, but the entry's {} x {} cells at raw_data_tri_density {density} want {} x {} (one border cell each side)",
        map.0,
        map.1,
        cells.0,
        cells.1,
        cx * density,
        cy * density
    );
    match fits {
        Some(d) if d != 0 && 128u32.is_multiple_of(d) => out.push_str(&format!(
            "; the map fits density {d}: with {density} the game builds the terrain {} times as wide as the editor shows it, so set \
             raw_data_tri_density='{d}' in the tile's entry",
            f64::from(d) / f64::from(density)
        )),
        Some(d) if d != 0 => {
            out.push_str(&format!("; the map fits density {d}, which does not divide 128 (BOB's subtile): resize the map"))
        }
        _ => out.push_str("; no density fits the map: resize it"),
    }

    Some(out)
}

/// The `raw_data_tri_density` a battle tile's map of `map` pixels fits ([`map_size_problem`]): one BOB can build (a divisor of 128, its
/// subtile), `None` when there is none or the entry gives no size.
#[must_use]
pub fn fitting_density(cells: (u32, u32), map: (u32, u32)) -> Option<u32> {
    let (cx, cy) = (cells.0 + 2, cells.1 + 2);
    if cells.0 == 0 || cells.1 == 0 || !map.0.is_multiple_of(cx) || !map.1.is_multiple_of(cy) || map.0 / cx != map.1 / cy {
        return None;
    }

    let d = map.0 / cx;
    (d != 0 && 128u32.is_multiple_of(d)).then_some(d)
}

/// The line `baked = a + b * map` through (map metres with the entry's numbers, baked metres) samples, or `None` when no line fits 60 % of
/// them within 5 cm, with a relief (not only on flat ground), and clearly better than the identity (the entry's own numbers). The baked heights
/// differ from the map where the bake blended neighbours or carved rivers, so this is a robust line (RANSAC over pairs of samples, then a
/// least squares fit of its inliers), not a plain regression. Returns (a, b, inliers).
pub fn fit_baked_heights(pairs: &[(f64, f64)]) -> Option<(f64, f64, usize)> {
    if pairs.len() < 100 {
        return None;
    }

    let near = |a: f64, b: f64, p: &(f64, f64)| (p.1 - (a + b * p.0)).abs() <= 0.05;
    let count = |a: f64, b: f64| pairs.iter().filter(|p| near(a, b, p)).count();
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize % pairs.len()
    };

    let mut best = (0.0, 1.0, 0usize);
    for _ in 0..3000 {
        let (p, q) = (pairs[next()], pairs[next()]);
        if (q.0 - p.0).abs() < 1.0 {
            continue;
        }

        let b = (q.1 - p.1) / (q.0 - p.0);
        if !(0.2..5.0).contains(&b) {
            continue;
        }

        let a = p.1 - b * p.0;
        let c = count(a, b);
        if c > best.2 {
            best = (a, b, c);
        }
    }

    let (mut a, mut b) = (best.0, best.1);
    for _ in 0..3 {
        let inliers = pairs.iter().filter(|p| near(a, b, p)).collect::<Vec<_>>();
        let n = inliers.len() as f64;
        if n < 2.0 {
            return None;
        }

        let (mc, mb) = (inliers.iter().map(|p| p.0).sum::<f64>() / n, inliers.iter().map(|p| p.1).sum::<f64>() / n);
        let var = inliers.iter().map(|p| (p.0 - mc) * (p.0 - mc)).sum::<f64>() / n;
        if var < 0.25 {
            return None;
        }

        b = inliers.iter().map(|p| (p.0 - mc) * (p.1 - mb)).sum::<f64>() / n / var;
        a = mb - b * mc;
    }

    let inliers = pairs.iter().filter(|p| near(a, b, p)).collect::<Vec<_>>();
    let n = inliers.len() as f64;
    let mc = inliers.iter().map(|p| p.0).sum::<f64>() / n;
    let spread = (inliers.iter().map(|p| (p.0 - mc) * (p.0 - mc)).sum::<f64>() / n).sqrt();
    if !(0.2..5.0).contains(&b) || inliers.len() * 5 < pairs.len() * 3 || spread < 0.5 || inliers.len() * 2 < count(0.0, 1.0) * 3 {
        return None;
    }

    Some((a, b, inliers.len()))
}

/// The game units a scene unit is for a tile's heights in a map's view: its database's `RENDER_PARAMS` `unit_scale`, 2 for a battle
/// tile (a cell 256 m; the tile project's `unit_scale`), 0.2 for a campaign tile (`terrain/tiles/campaign`; its LF's metres too). The
/// game's own campaign `lf_normal.dds` agrees: its normals tilt about 14 times as far for a slope of the LF as the battle map's do
/// against its LF, `normal_lf_scale` taken out (`campaign_normal_scale`; 10 by the unit scales).
pub fn height_unit(dir: &Path) -> f64 {
    if is_campaign_tile(dir) { 0.2 } else { 2.0 }
}

/// Whether a tile is a campaign map's (`terrain/tiles/campaign`): its database's unit is 0.2, its cells 128 game units.
pub fn is_campaign_tile(dir: &Path) -> bool {
    dir.to_string_lossy().replace('\\', "/").to_lowercase().contains("/terrain/tiles/campaign/")
}

/// Whether a folder holds a tile: the editor's tile.wce or TEd's tile.ted.
pub fn has_tile(dir: &Path) -> bool {
    dir.join(WCE_FILE).exists() || dir.join(TED_FILE).exists()
}

/// The raw_data folder an entry file or a tile path lives under (the part before terrain/tiles), if there is one.
pub fn kit_raw_root(path: &Path) -> Option<PathBuf> {
    let g = path.to_string_lossy().replace('\\', "/");
    let at = g.to_lowercase().find("/terrain/tiles/")?;
    Some(PathBuf::from(&g[..at]))
}

/// The numbers of TileInfo from the entry and one of its variations (`None`: the tile folder itself, no variation numbers).
fn fill_info(e: &TileEntry, variation: Option<usize>, info: &mut TileInfo) {
    info.location = e.location();
    info.cells_x = e.width();
    info.cells_y = e.height();
    let vars = e.variations();
    let Some(v) = variation.and_then(|v| vars.get(v)) else { return };
    info.variation = v.location.clone();
    info.min_height = v.min_height;
    info.scale = v.scale;
    info.normal_strength = v.normal_strength;
    info.overlap_border_size = v.overlap_border_size;
    info.raw_data_tri_density = v.raw_data_tri_density;
    info.found = true;
}

/// The tile database entry of a raw tile folder (<...>/raw_data/terrain/tiles/<battle|campaign>/<set>/.../<variation>), found through the
/// kit's index (no scan per call).
#[derive(Debug, Default)]
pub struct FoundTile {
    pub info: TileInfo,
    pub entry: Option<TileEntry>,
    pub variation: Option<usize>,
    pub raw_root: Option<PathBuf>,
}

pub fn find_tile_info(tile_dir: &Path) -> FoundTile {
    let Some(root) = kit_raw_root(tile_dir) else { return FoundTile::default() };
    let index = TileIndex::shared(&root);
    let r = index.resolve(tile_dir);
    let Some(indexed) = r.entry else { return FoundTile::default() };
    let Ok(entry) = TileEntry::load(&indexed.xml) else { return FoundTile::default() };
    let mut info = TileInfo::default();
    fill_info(&entry, r.variation, &mut info);

    // The folder is not one of the entry's variations: say which tile it is anyway.
    if info.variation.is_empty() {
        let g = tile_dir.to_string_lossy().replace('\\', "/");
        info.variation = g.rsplit('/').next().unwrap_or_default().to_owned();
    }

    FoundTile { info, entry: Some(entry), variation: r.variation, raw_root: Some(root) }
}

#[derive(Debug)]
pub struct TileProject {
    /// The variation folder (holds tile.ted).
    pub dir: PathBuf,
    pub info: TileInfo,

    /// The tile's database entry, `None` when there is none (a tile.ted outside a kit).
    pub entry: Option<TileEntry>,

    /// Index in the entry's variations, `None` when unknown.
    pub variation: Option<usize>,

    /// The kit's raw_data folder, `None` outside a kit.
    pub raw_root: Option<PathBuf>,

    /// What is off about how it opened (no entry, ...), empty when nothing.
    pub warning: String,
    pub scene: TedScene,
    /// The terrain layers (`terrain_layers`), when the tile has any; `height`, `blend` and `ground` hold what they compose.
    pub layers: Option<crate::terrain_layers::TerrainLayers>,

    /// The texture rules (`texture_rules`), when the tile has them; their layer is in `layers`' blend stack. `texture_rules_dirty`: changed
    /// since saved (or taken away, the file to remove).
    pub texture_rules: Option<crate::texture_rules::RuleSet>,
    pub texture_rules_dirty: bool,

    /// The tile generator's record (`tile_gen::record`), when the tile was generated; its layers are in `layers` (owned
    /// `tile_gen#<stage>`). `tile_gen_dirty`: changed since it was saved.
    pub tile_gen: Option<crate::tile_gen::record::Record>,
    pub tile_gen_dirty: bool,

    /// The biomes the tile's areas use (`biomes`, their own file); `biomes_dirty`: changed since saved.
    pub biomes: Vec<crate::biomes::Biome>,

    /// Its sea coast's setting (`biomes::Coast`, in the biomes' file; none: no coast shore), saved with them (`biomes_dirty`).
    pub coast: Option<crate::biomes::Coast>,
    pub biomes_dirty: bool,
    pub height_png: Option<PngFile>,
    pub height: Option<HeightField>,
    pub height_dirty: bool,

    /// blend_map.tif, read when first needed (the ground's material, a paint brush); `None` until then or without one.
    pub blend: Option<BlendField>,

    /// Write blend_map.tif at the next save.
    pub blend_dirty: bool,

    /// ground_type_map.png, read when first needed (the ground types brush or debug view), and whether the next save writes it.
    pub ground: Option<GroundTypeField>,
    pub ground_dirty: bool,

    /// Its file name as read (`ground_type_map.png` in some case).
    pub ground_file: String,

    /// TEd's units a scene unit is (the tile database's `RENDER_PARAMS` `unit_scale`): 2 for a battle tile, 0.2 for a campaign tile, whose
    /// TEd positions BOB writes times 5 (the packs' `prop_marker.markers` of `swamp_01/4x3/aa`: its water plane at TEd's (59.85, 29.34)
    /// is at (299.2, 384 - 146.7), its scale 30 x 20 is 150 x 100). Every axis, as the tile document's world is TEd's divided by it.
    pub unit_scale: f64,

    /// Which min_height / scale the height map uses when it is not the entry's (see `calibrate_from_final_heights`), empty otherwise.
    pub height_calibration: String,

    /// The rivers' text when the tile was opened or last saved (`river_files`): a save writes the rivers' files only when one changed.
    pub river_texts: Vec<Vec<u8>>,

    /// The prefabs' contents (`PrefabLibrary::contents`): a save keeps what the references' contents differ by from them as their
    /// overrides (`prefab_refs`). Without it, a save drops them.
    pub prefab_base: Option<PrefabSource>,

    /// The prefabs' height layers (`prefab_terrain`), for the references' ground. Without it, references have none.
    pub prefab_ground: Option<PrefabGroundSource>,

    /// What the last save found about the references (each one that kept its contents: they differ from its prefab by more than values).
    pub prefab_notes: Vec<String>,

    /// The kit (its folder) with the vegetation and grass parameters, the first of the sources that has them (`vegetation::params_kit`):
    /// they come from it when the tile's own kit has none (the projects' kit layout, where new tiles are, holds raw_data only), as the
    /// exports take theirs.
    pub game_kit: Option<PathBuf>,

    /// A combined project's variations (its scene root's `wce_variations`; docs/plans/tile_variations.md), empty for a project of one.
    /// `variation` is then the viewed one's row in the entry, `view` how it sees the scene, and the fields hold its terrain, composed
    /// from the layers: a combined project has no maps of its own, an export makes them.
    pub variations: Vec<String>,
    pub view: Option<crate::variations::View>,
}

/// A key's prefab contents, as a copy holds them (`PrefabLibrary::contents`).
#[derive(Clone)]
pub struct PrefabSource(pub std::sync::Arc<SourceFn>);

type SourceFn = dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync;

/// A key's height layer with a hash of what it holds (the same in every run: the layers it makes are known again by it), none when the
/// prefab has none.
#[derive(Clone)]
pub struct PrefabGroundSource(pub std::sync::Arc<GroundFn>);

type GroundFn = dyn Fn(&str) -> Option<(u64, std::sync::Arc<crate::prefab_terrain::PrefabTerrain>)> + Send + Sync;

impl std::fmt::Debug for PrefabGroundSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrefabGroundSource")
    }
}

impl std::fmt::Debug for PrefabSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrefabSource")
    }
}

/// What the parallel half of opening reads besides the scene.
struct Side {
    found: Option<FoundTile>,
    height: Option<(PngFile, HeightField)>,
}

impl TileProject {
    /// A variation folder, a tile.ted or a tile folder: the entry is resolved from the path (warning when there is none).
    ///
    /// # Errors
    ///
    /// No tile.ted, or a file that does not read.
    pub fn open(path: &Path) -> Result<Self> {
        let named = |n: &std::ffi::OsStr| n == TED_FILE || n == WCE_FILE;
        let dir = if path.is_file() && path.file_name().is_some_and(named) {
            path.parent().unwrap_or(path).to_path_buf()
        } else {
            path.to_path_buf()
        };

        // A variation of a combined project: the project, viewing it.
        if !has_tile(&dir)
            && let Some(tile) = crate::variations::combined_for(&dir)
        {
            return Self::open_dir(tile, Some(find_tile_info(&dir)));
        }

        if !has_tile(&dir) {
            // A tile folder that holds its variations: the first one (the entry lists them in order).
            if let Some(root) = kit_raw_root(&dir) {
                let index = TileIndex::shared(&root);
                let r = index.resolve(&dir);
                if let Some(indexed) = r.entry
                    && r.variation.is_none()
                    && !indexed.variations.is_empty()
                {
                    let entry = TileEntry::load(&indexed.xml).map_err(|error| error.to_string())?;
                    return Self::open_entry_resolved(entry, 0, root);
                }
            }
        }

        Self::open_dir(dir, None)
    }

    /// The entry file (_tile_database/TILES/x.xml) and one of its variations (`None` = the first).
    ///
    /// # Errors
    ///
    /// The entry does not read, is not inside a kit, or has no such variation.
    pub fn open_entry(entry_xml: &Path, variation: Option<usize>) -> Result<Self> {
        let entry = TileEntry::load(entry_xml).map_err(|error| error.to_string())?;
        let root = entry
            .raw_root()
            .ok_or_else(|| format!("{} is not inside <kit>/raw_data/terrain/tiles/<kind>/_tile_database/TILES", entry_xml.display()))?;
        Self::open_entry_resolved(entry, variation.unwrap_or(0), root)
    }

    fn open_entry_resolved(entry: TileEntry, v: usize, root: PathBuf) -> Result<Self> {
        let vars = entry.variations();
        if vars.is_empty() {
            return Err(format!("{} lists no variations", entry.file().display()));
        }

        if v >= vars.len() {
            let name = entry.file().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            return Err(format!("{name} has {} variations, no number {v}", vars.len()));
        }

        let mut info = TileInfo::default();
        fill_info(&entry, Some(v), &mut info);
        let mut dir = entry.variation_folder(&root, v);
        if !has_tile(&dir)
            && let Some(tile) = crate::variations::combined_for(&dir)
        {
            dir = tile;
        }

        let found = FoundTile { info, entry: Some(entry), variation: Some(v), raw_root: Some(root) };
        Self::open_dir(dir, Some(found))
    }

    /// Reads the three parts of a tile side by side: the scene (the long one), the height map (needs the entry's min_height / scale) and, when
    /// the caller did not bring it, the entry.
    fn open_dir(dir: PathBuf, found: Option<FoundTile>) -> Result<Self> {
        wce_prof!("tile.open");

        // The editor's tile.wce, else TEd's tile.ted.
        let ted = if dir.join(WCE_FILE).exists() { dir.join(WCE_FILE) } else { dir.join(TED_FILE) };
        if !ted.exists() {
            return Err(format!("no {WCE_FILE} or {TED_FILE} in {}", dir.display()));
        }

        let (scene, side) = rayon::join(
            || -> Result<TedScene> {
                let bytes = {
                    wce_prof!("tile.open.slurp_ted");
                    std::fs::read(&ted).map_err(|error| format!("{}: {error}", ted.display()))?
                };

                wce_prof!("tile.open.parse_ted");
                TedScene::parse(bytes).and_then(crate::project_files::migrate_walls)
            },
            || -> Result<Side> {
                let found = found.unwrap_or_else(|| {
                    wce_prof!("tile.open.tile_info");
                    find_tile_info(&dir)
                });

                let hm = dir.join("height_map_0.png");
                let height = if hm.exists() {
                    wce_prof!("tile.open.height");
                    let bytes = std::fs::read(&hm).map_err(|error| format!("{}: {error}", hm.display()))?;
                    let png = PngFile::parse(&bytes).map_err(|error| error.to_string())?;
                    let field = HeightField::from_png(&png, found.info.min_height, found.info.scale)?;
                    Some((png, field))
                } else {
                    None
                };

                Ok(Side { found: Some(found), height })
            },
        );

        let scene = scene?;
        let side = side?;
        let found = side.found.unwrap_or_default();
        let (height_png, height) = side.height.map_or((None, None), |(png, field)| (Some(png), Some(field)));
        let warning = match &found.entry {
            None => {
                format!("no tile database entry for {}: the tile opens without its height scale, size, colour and links", dir.display())
            }
            Some(entry) if !found.info.found => format!(
                "the folder '{}' is not a variation of the tile database entry {}",
                dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                entry.file().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            ),

            Some(_) => String::new(),
        };

        let unit_scale = height_unit(&dir);
        let mut project = Self {
            dir,
            info: found.info,
            entry: found.entry,
            variation: found.variation,
            raw_root: found.raw_root,
            warning,
            scene,
            height_png,
            height,
            layers: None,
            height_dirty: false,
            blend: None,
            blend_dirty: false,
            ground: None,
            ground_dirty: false,
            ground_file: String::new(),
            unit_scale,
            height_calibration: String::new(),
            river_texts: vec![],
            prefab_base: None,
            prefab_ground: None,
            prefab_notes: vec![],
            game_kit: None,
            variations: vec![],
            view: None,
            texture_rules: None,
            texture_rules_dirty: false,
            tile_gen: None,
            tile_gen_dirty: false,
            biomes: vec![],
            coast: None,
            biomes_dirty: false,
        };

        let biomes_file = project.dir.join(crate::biomes::FILE);
        if biomes_file.exists() {
            project.biomes = std::fs::read(&biomes_file)
                .map_err(|error| format!("{}: {error}", biomes_file.display()))
                .and_then(|b| crate::biomes::parse(&b).map_err(|e| format!("{}: {e}", biomes_file.display())))?;
            project.coast = std::fs::read(&biomes_file).ok().and_then(|b| crate::biomes::parse_coast(&b));
        }

        let rules_file = project.dir.join(crate::texture_rules::FILE);
        if rules_file.exists() {
            project.texture_rules = Some(
                std::fs::read(&rules_file)
                    .map_err(|error| format!("{}: {error}", rules_file.display()))
                    .and_then(|b| crate::texture_rules::parse(&b).map_err(|e| format!("{}: {e}", rules_file.display())))?,
            );
        }

        let record_file = project.dir.join(crate::tile_gen::record::FILE);
        if record_file.exists() {
            project.tile_gen = Some(
                std::fs::read(&record_file)
                    .map_err(|error| format!("{}: {error}", record_file.display()))
                    .and_then(|b| crate::tile_gen::record::parse(&b).map_err(|e| format!("{}: {e}", record_file.display())))?,
            );
        }

        let layers_file = project.dir.join(crate::terrain_layers::FILE);
        if layers_file.exists() {
            project.layers = Some(
                std::fs::read(&layers_file)
                    .map_err(|error| format!("{}: {error}", layers_file.display()))
                    .and_then(|b| crate::terrain_layers::TerrainLayers::from_bytes(&b))?,
            );
        }

        project.river_texts = project.current_river_texts();

        // A combined project: every variation shown (the user works on the tile itself; docs/plans/tile_variations.md, Revision 1); its
        // terrain from the layers (no maps to calibrate).
        project.variations = crate::variations::project_variations(project.scene.doc());
        if !project.variations.is_empty() {
            let all = project.variations.clone();
            project.show_variations(&all)?;
            return Ok(project);
        }

        project.calibrate_from_final_heights();
        if project.height_calibration.is_empty() {
            project.calibrate_from_instances();
        }

        Ok(project)
    }

    /// The folder of what the viewed variation has of its own: a combined project's `variations/<v>/` (a decompiled tile's carried
    /// `decompiled_terrain` and `decompiled_vegetation` among them), else the project's folder.
    #[must_use]
    pub fn own_dir(&self) -> PathBuf {
        match self.view.as_ref().filter(|_| self.is_combined()) {
            Some(v) => self.dir.join(crate::variations::materialize::OWN_DIR).join(&v.variation),
            None => self.dir.clone(),
        }
    }

    /// A file of the project by its name: the viewed variation's own (`own_dir`) when it has one, else the project folder's.
    #[must_use]
    pub fn own_file(&self, name: &str) -> PathBuf {
        let own = self.own_dir().join(name);
        if own.exists() { own } else { self.dir.join(name) }
    }

    /// The variations shown of a combined project, in its order (empty for a project of one).
    #[must_use]
    pub fn shown_variations(&self) -> &[String] {
        self.view.as_ref().filter(|_| self.is_combined()).map_or(&[], |v| v.shown.as_slice())
    }

    /// Whether it holds several variations (or one, listed on its root): a combined project.
    #[must_use]
    pub fn is_combined(&self) -> bool {
        !self.variations.is_empty()
    }

    /// Views another variation of a combined project: its row's numbers (`info`, `variation`), what of the scene is its ([`Self::view`]),
    /// and its terrain in the fields (the layers of other variations hidden). The fields' undo records stay: they go by the stacks'
    /// states, which hold every variation's layers.
    ///
    /// # Errors
    ///
    /// Not a variation of the project, no entry with a row for it, or no terrain layers.
    pub fn view_variation(&mut self, name: &str) -> Result<()> {
        self.show_variations(&[name.to_owned()])
    }

    /// Shows variations of a combined project at once (Revision 1 of docs/plans/tile_variations.md: the user works on the tile, the
    /// variations shown are a filter): what belongs to one of them shows, each element as its display variation has it (the first of
    /// them it belongs to), the terrain with the layers of the shown variations. The first shown, in the project's order, is the tile's:
    /// its row's numbers (`info`, `variation`), what the editor makes over the terrain.
    ///
    /// # Errors
    ///
    /// None of them is the project's, no entry with a row for the first, or no terrain layers.
    pub fn show_variations(&mut self, list: &[String]) -> Result<()> {
        let shown = self.variations.iter().filter(|v| list.contains(v)).cloned().collect::<Vec<_>>();
        let Some(name) = shown.first().cloned() else {
            return Err(format!("the project has none of {} (it has {})", list.join(", "), self.variations.join(", ")));
        };
        let name = name.as_str();

        let entry =
            self.entry.as_ref().ok_or_else(|| format!("{}: a combined project needs its tile database entry", self.dir.display()))?;
        let row = entry
            .variations()
            .iter()
            .position(|v| v.location == name)
            .ok_or_else(|| format!("{} has no variation '{name}'", entry.file().display()))?;
        fill_info(entry, Some(row), &mut self.info);
        self.variation = Some(row);
        self.warning.clear();
        self.view = Some(crate::variations::View::of_shown(self.scene.doc(), &shown));
        self.scene.set_shown(Some(shown.clone()));

        let layers = self
            .layers
            .as_mut()
            .ok_or_else(|| format!("{}: a combined project has no {}", self.dir.display(), crate::terrain_layers::FILE))?;
        let keys = crate::variations::layer_key_variations(self.scene.doc(), &self.variations);
        layers.set_view(Some(&shown), &|k, v| keys.get(k).is_none_or(|l| l.iter().any(|x| x == v)));
        if let Some(stack) = &layers.height {
            let (w, h) = stack.size();
            let field = self.height.get_or_insert_with(|| HeightField::flat(w, h, 0.0));
            field.set_range(self.info.min_height, self.info.scale);
            stack.apply_all(field);
            if self.height_png.is_none() {
                self.height_png = Some(field.blank_png());
            }
        }

        if let (Some(stack), Some(field)) = (&layers.blend, &mut self.blend) {
            stack.apply_all(field);
        }

        if let (Some(stack), Some(field)) = (&layers.ground, &mut self.ground) {
            stack.apply_all(field);
        }

        Ok(())
    }

    /// The viewed variation's terrain composed again where what it has changed: a terrain layer's variations, or the scene layers' that
    /// layers export with (`TerrainLayers::set_view`). Whether any field changed.
    pub fn refresh_view(&mut self) -> bool {
        let (Some(view), Some(layers)) = (self.view.as_ref().filter(|_| self.is_combined()), self.layers.as_mut()) else { return false };
        let shown = view.shown.clone();
        let keys = crate::variations::layer_key_variations(self.scene.doc(), &self.variations);
        let [h, b, g] = layers.set_view(Some(&shown), &|k, v| keys.get(k).is_none_or(|l| l.iter().any(|x| x == v)));
        if let (true, Some(s), Some(f)) = (h, &layers.height, &mut self.height) {
            s.apply_all(f);
        }

        if let (true, Some(s), Some(f)) = (b, &layers.blend, &mut self.blend) {
            s.apply_all(f);
        }

        if let (true, Some(s), Some(f)) = (g, &layers.ground, &mut self.ground) {
            s.apply_all(f);
        }

        h || b || g
    }

    /// The scene as the viewed variation has it, for what reads the whole scene rather than elements the editor shows (the vegetation
    /// generator's exclusion polygons, seeds and static trees): of a combined project, the viewed variation's own tile.wce
    /// ([`crate::variations::to_variation`], made on each call); else the scene itself.
    ///
    /// # Errors
    ///
    /// The combined text does not give that variation back.
    pub fn variation_scene(&self) -> Result<std::borrow::Cow<'_, TedScene>> {
        let Some(view) = self.view.as_ref().filter(|_| self.is_combined()) else { return Ok(std::borrow::Cow::Borrowed(&self.scene)) };
        let text = crate::variations::to_variation(&self.scene.save(), &view.variation)?;
        TedScene::parse(text).map(std::borrow::Cow::Owned)
    }

    /// A tile without a usable `final_heights.dds` (or whose bake does not fit): the landscape instances say what the terrain was when they were
    /// placed. TEd puts a Landscape instance on the terrain at placement, so the heights of the map at their places, with the numbers it had then,
    /// are their y. When most of them (60 %) fit one line of (map metres, y) and the entry's own numbers fit far fewer, the map has other numbers
    /// than the entry (the entry changed after the placing), and those numbers are used, as with the baked heights.
    fn calibrate_from_instances(&mut self) {
        let Some(field) = self.height.as_ref() else { return };
        if !self.bordered() {
            return;
        }

        let sc = &self.scene;
        let els = sc.doc().elements();
        let landscape = |e: usize| {
            matches!(els[e].name.as_str(), "BUILDING_INSTANCE" | "VEGETATION_INSTANCE" | "ProjectedDecalInstance")
                && els[e].children.is_empty()
                && sc.doc().get(e, "surface_mode").is_some_and(|m| m == "MSM_LANDSCAPE")
                && sc.doc().get(e, crate::project_files::GROUND_OFFSET_ATTR).is_none()
                && sc.position(e).is_some()
        };

        let all = (0..els.len()).filter(|&e| landscape(e)).collect::<Vec<_>>();
        let stride = (all.len() / 20_000).max(1);
        let pairs = all
            .iter()
            .step_by(stride)
            .map(|&e| {
                let w = world_transform(sc, e);
                (field.sample(self.pixel_x(w.position.x / self.unit_scale), self.pixel_z(w.position.z / self.unit_scale)), w.position.y)
            })
            .collect::<Vec<_>>();

        let (min, scale) = (field.min_height(), field.scale());
        let Some((a, b, inliers)) = fit_baked_heights(&pairs) else { return };
        let (new_min, new_scale) = (a + b * min, b * scale);
        if (new_min - min).abs() <= 0.03 * scale.abs() && (new_scale - scale).abs() <= 0.03 * scale.abs() {
            return;
        }

        self.height_calibration = format!(
            "height scale from the placed landscape instances: min {new_min:.3} scale {new_scale:.3} (the entry says min {min:.3} scale {scale:.3}; {inliers} of {} instances sit on it within 5 cm)",
            pairs.len()
        );
        wce_foundation::log::info(format!("{}: {}", self.dir.display(), self.height_calibration));
        if let Some(field) = self.height.as_mut() {
            field.recalibrate(new_min, new_scale);
        }
    }

    /// BOB's `final_heights.dds` (R32F metres over the tile without its border, one sample per `extent / (n - 1)` m) is what the game draws, and
    /// what the instances were snapped to. In some tiles the entry's min_height / scale are not the numbers the height map was baked with
    /// (dunedain_city_a: entry -12.26 / 24.55, the bake -14 / 17.75: the terrain came out 5 m off and every building floated or sank). When
    /// the samples of the map fit the baked heights with other numbers (most of the samples within centimetres), those numbers are used.
    fn calibrate_from_final_heights(&mut self) {
        let Some(field) = self.height.as_ref() else { return };
        if !self.bordered() {
            return;
        }

        let Ok(bytes) = std::fs::read(self.dir.join("final_heights.dds")) else { return };
        let word = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));

        // "DDS ", the header size, D3DFMT_R32F as the pixel format's FourCC.
        let (fw, fh) = (word(16) as usize, word(12) as usize);
        if bytes.len() < 128
            || &bytes[..4] != b"DDS "
            || word(4) != 124
            || word(84) != 114
            || fw < 2
            || fh < 2
            || bytes.len() < 128 + fw * fh * 4
        {
            return;
        }

        let sample = |i: usize, j: usize| {
            f64::from(f32::from_le_bytes([
                bytes[128 + (j * fw + i) * 4],
                bytes[129 + (j * fw + i) * 4],
                bytes[130 + (j * fw + i) * 4],
                bytes[131 + (j * fw + i) * 4],
            ]))
        };
        let (si, sj) = ((fw / 100).max(1), (fh / 100).max(1));
        let mut pairs = vec![];
        for j in (0..fh).step_by(sj) {
            for i in (0..fw).step_by(si) {
                let (x, z) = (i as f64 * self.extent_x() / (fw - 1) as f64, j as f64 * self.extent_z() / (fh - 1) as f64);
                let baked = sample(i, j);
                if baked.is_finite() {
                    pairs.push((field.sample(self.pixel_x(x), self.pixel_z(z)), baked));
                }
            }
        }

        if pairs.len() < 100 {
            return;
        }

        let (min, scale) = (field.min_height(), field.scale());
        let Some((a, b, inliers)) = fit_baked_heights(&pairs) else { return };
        let (new_min, new_scale) = (a + b * min, b * scale);

        // The bake of every tile comes out about 1.2 % lower than its entry says (the buildings of those tiles follow the entry): not a stale entry.
        if (new_min - min).abs() <= 0.03 * scale.abs() && (new_scale - scale).abs() <= 0.03 * scale.abs() {
            return;
        }

        self.height_calibration = format!(
            "height scale from final_heights.dds: min {new_min:.3} scale {new_scale:.3} (the entry says min {min:.3} scale {scale:.3}; {} of {} samples fit to 0.05 m)",
            inliers,
            pairs.len()
        );
        wce_foundation::log::info(format!("{}: {}", self.dir.display(), self.height_calibration));
        if let Some(field) = self.height.as_mut() {
            field.recalibrate(new_min, new_scale);
        }
    }

    /// Writes tile.ted (when the scene is modified, or `force_scene`) and height_map_0.png (when `height_dirty`, or `force_height`); the
    /// message says what was written, `false` if nothing was. A file that is overwritten the first time gets a `.bak` copy.
    ///
    /// # Errors
    ///
    /// A file could not be written.
    /// Every river's text (its element with its points), in document order.
    pub fn current_river_texts(&self) -> Vec<Vec<u8>> {
        crate::river_files::rivers(&self.scene).into_iter().map(|r| self.scene.element_text(r)).collect()
    }

    pub fn save(&mut self, out_dir: &Path, force_scene: bool, force_height: bool) -> Result<(bool, String)> {
        let mut msg = String::new();
        let mut wrote = false;
        let elsewhere = out_dir != self.dir;

        // Into another folder (the first save of a kit's tile into the projects, "Save as"): the tile's other files go with it.
        if elsewhere {
            std::fs::create_dir_all(out_dir).map_err(|error| error.to_string())?;
            let copied = self.copy_other_files(out_dir)?;
            if copied != 0 {
                msg += &format!("{copied} other file(s) copied. ");
            }
        }

        let write = |name: &str, bytes: &[u8]| -> Result<()> {
            let target = out_dir.join(name);
            let bak = out_dir.join(format!("{name}.bak"));
            if target.exists() && !bak.exists() {
                std::fs::copy(&target, &bak).map_err(|error| error.to_string())?;
            }

            wce_foundation::files::write_replacing(&target, bytes).map_err(|_| format!("could not write {}", target.display()))
        };

        std::fs::create_dir_all(out_dir).map_err(|error| error.to_string())?;
        if self.scene.modified() || force_scene || elsewhere || !out_dir.join(WCE_FILE).exists() {
            let base = self.prefab_base.clone();
            let (text, kept) =
                strip_prefab_contents_with(self.scene.save(), base.as_ref().map(|b| &*b.0 as crate::project_files::PrefabContents<'_>));
            write(WCE_FILE, &mark_wce_text(text))?;
            msg += &format!("{WCE_FILE} saved. ");
            if !kept.is_empty() {
                msg += &format!(
                    "{} prefab reference(s) differ from their prefab by more than values: they keep their own contents ({}). ",
                    kept.len(),
                    kept.join("; ")
                );
            }

            self.prefab_notes = kept;
            wrote = true;
        }

        // The rivers' files (TEd writes them next to tile.ted; BOB reads them): only when a river changed, so that an old river keeps the
        // file TEd left (see `river_files`); saved elsewhere ("Save as") it has gone there with the tile's other files. The files past the
        // last river become empty: BOB reads up to the first missing one.
        let rivers = self.current_river_texts();
        let combined = self.is_combined();
        if !combined && (rivers != self.river_texts || elsewhere) {
            let campaign = self.entry.as_ref().is_some_and(|e| e.kind() == "campaign")
                || self.dir.to_string_lossy().replace('\\', "/").contains("/tiles/campaign/");
            let mut files = crate::river_files::river_files(&self.scene, Some(&self.dir), campaign);
            if !campaign && is_three_kingdoms(&self.dir) {
                // Read the surviving rivers before any renumbering overwrites their files. Even an unedited decompiled
                // spline can lose digits when its relative scene coordinates are converted back to file coordinates.
                for (n, (_, file)) in files.iter_mut().enumerate() {
                    let mut previous = self.river_texts.iter().enumerate().filter(|(_, old)| *old == &rivers[n]);
                    if let (Some((old, _)), None) = (previous.next(), previous.next())
                        && old != n
                    {
                        let path = self.dir.join(format!("river_spline{old}.xml"));
                        if path.try_exists().map_err(|e| e.to_string())? {
                            *file = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                        }
                    }
                }
            }
            for (n, (name, text)) in files.iter().enumerate() {
                if self.river_texts.get(n) != rivers.get(n) || !self.dir.join(name).exists() {
                    wce_foundation::files::write_replacing(out_dir.join(name), text)
                        .map_err(|_| format!("could not write {}", out_dir.join(name).display()))?;
                }
            }

            let mut n = files.len();
            while out_dir.join(format!("river_spline{n}.xml")).exists() {
                wce_foundation::files::write_replacing(out_dir.join(format!("river_spline{n}.xml")), b"<SEGMENTED_SPLINE/>\r\n")
                    .map_err(|e| e.to_string())?;
                n += 1;
            }

            msg += &format!("river_spline*.xml saved ({} river{}). ", files.len(), if files.len() == 1 { "" } else { "s" });
            wrote = true;
        }

        // The range follows the heights, as TEd saves them; the entry gets it. A folder the entry does not point to (Save as somewhere else,
        // a tile without an entry) has no entry to hold a new range: the heights keep the one they are stored with unless they have left
        // it, and no entry is written (the tile's own entry stays right for its own folder).
        let home = self.range_home(out_dir);
        if let (Some(field), Some(base)) = (&mut self.height, &self.height_png)
            && !combined
            && (self.height_dirty || force_height || (elsewhere && !out_dir.join("height_map_0.png").exists()))
        {
            let (min, scale) = if home.is_some() || !field.holds_range() { field.fit_range() } else { (field.min_height(), field.scale()) };
            let kept = (min, scale) == (field.min_height(), field.scale());
            if !kept {
                msg += &format!(
                    "height range {:.3} .. {:.3} (was {:.3} .. {:.3}). ",
                    min,
                    min + scale,
                    field.min_height(),
                    field.min_height() + field.scale()
                );
                field.set_range(min, scale);
            }

            let png = field.to_png(base);
            let bytes = if png.has_ancillary { png.encode() } else { png.write() }.map_err(|error| error.to_string())?;
            write("height_map_0.png", &bytes)?;
            msg += if png.has_ancillary {
                "height_map_0.png saved (source had extra chunks: re-encoded). "
            } else {
                "height_map_0.png saved. "
            };
            wrote = true;
            msg += &match home {
                Some(entry_file) => self.save_height_range(&entry_file, min, scale)?,
                None => self.unhomed_range_note(out_dir, min, scale, kept),
            };
        }

        for part in [self.save_texture_groups(out_dir)?, self.save_links(out_dir)?, self.save_properties(out_dir)?] {
            wrote |= !part.is_empty();
            msg += &part;
        }
        // A 3K tile's ground is its two DDS (`three_kingdoms_blend_maps`, written by the editor's save): no blend_map.tif, which stage B
        // would take for Attila's blend.dds.
        if let Some(blend) = &self.blend
            && !combined
            && !self.three_kingdoms_ground()
            && (self.blend_dirty || elsewhere)
        {
            let target = out_dir.join("blend_map.tif");
            let bak = out_dir.join("blend_map.tif.bak");
            if target.exists() && !bak.exists() {
                std::fs::copy(&target, &bak).map_err(|error| error.to_string())?;
            }

            blend.write(&target)?;
            msg += "blend_map.tif saved. ";
            wrote = true;
        }

        if let Some(ground) = &self.ground
            && !combined
            && (self.ground_dirty || elsewhere)
        {
            let target = out_dir.join(&self.ground_file);
            let bak = out_dir.join(format!("{}.bak", self.ground_file));
            if target.exists() && !bak.exists() {
                std::fs::copy(&target, &bak).map_err(|error| error.to_string())?;
            }

            wce_foundation::files::write_replacing(&target, ground.to_bytes()?)
                .map_err(|_| format!("could not write {}", target.display()))?;
            msg += &format!("{} saved. ", self.ground_file);
            wrote = true;
        }

        // A kit save goes by the maps above, which hold the composite: TEd gets the terrain, the layers stay here. A combined project's
        // terrain is only its layers.
        let layers_file = out_dir.join(crate::terrain_layers::FILE);
        match &mut self.layers {
            Some(layers) if !layers.is_empty() && (layers.dirty || elsewhere) => {
                wce_foundation::files::write_replacing(&layers_file, layers.to_bytes()?)
                    .map_err(|_| format!("could not write {}", layers_file.display()))?;
                layers.dirty = false;
                msg += "terrain layers saved. ";
                wrote = true;
            }

            Some(layers) if layers.is_empty() && layers_file.exists() => {
                std::fs::remove_file(&layers_file).map_err(|_| format!("could not remove {}", layers_file.display()))?;
                layers.dirty = false;
                wrote = true;
            }

            // Emptied with no file to remove (a kit wall's layer made and swept again before any save): nothing to write, and saved.
            Some(layers) if layers.is_empty() => layers.dirty = false,

            _ => {}
        }

        // The texture rules, the editor's as the layers are.
        let rules_file = out_dir.join(crate::texture_rules::FILE);
        match &self.texture_rules {
            Some(rules) if self.texture_rules_dirty || elsewhere => {
                wce_foundation::files::write_replacing(&rules_file, crate::texture_rules::text(rules))
                    .map_err(|_| format!("could not write {}", rules_file.display()))?;
                msg += "texture rules saved. ";
                wrote = true;
            }

            None if self.texture_rules_dirty && rules_file.exists() => {
                std::fs::remove_file(&rules_file).map_err(|_| format!("could not remove {}", rules_file.display()))?;
                wrote = true;
            }

            _ => {}
        }

        self.texture_rules_dirty = false;

        // The tile generator's record, as the rules.
        let record_file = out_dir.join(crate::tile_gen::record::FILE);
        match &self.tile_gen {
            Some(record) if self.tile_gen_dirty || elsewhere => {
                wce_foundation::files::write_replacing(&record_file, crate::tile_gen::record::text(record))
                    .map_err(|_| format!("could not write {}", record_file.display()))?;
                wrote = true;
            }

            None if self.tile_gen_dirty && record_file.exists() => {
                std::fs::remove_file(&record_file).map_err(|_| format!("could not remove {}", record_file.display()))?;
                wrote = true;
            }

            _ => {}
        }

        self.tile_gen_dirty = false;

        // The biomes, as the rules.
        let biomes_file = out_dir.join(crate::biomes::FILE);
        let has_biomes = !self.biomes.is_empty() || self.coast.is_some();
        if has_biomes && (self.biomes_dirty || elsewhere) {
            wce_foundation::files::write_replacing(&biomes_file, crate::biomes::text_with(&self.biomes, self.coast.as_ref()))
                .map_err(|_| format!("could not write {}", biomes_file.display()))?;
            msg += "biomes saved. ";
            wrote = true;
        } else if !has_biomes && self.biomes_dirty && biomes_file.exists() {
            std::fs::remove_file(&biomes_file).map_err(|_| format!("could not remove {}", biomes_file.display()))?;
            wrote = true;
        }

        self.biomes_dirty = false;

        Ok((wrote, if wrote { msg } else { "nothing to save".to_owned() }))
    }

    /// The ground type map's file name in the variation folder ([`ground_file_name`]).
    fn ground_file_name(&self) -> String {
        ground_file_name(&self.dir)
    }

    /// The ground type map, read from the variation folder the first time. A Three Kingdoms tile comes without one: an empty one of its
    /// blend maps' size.
    ///
    /// # Errors
    ///
    /// The tile has no ground_type_map.png, or it does not read.
    pub fn load_ground(&mut self) -> Result<&mut GroundTypeField> {
        if self.ground.is_none()
            && let Some(stack) = self.layers.as_ref().and_then(|l| l.ground.as_ref()).filter(|_| self.is_combined())
        {
            let (w, h) = stack.size();
            let mut field = crate::variations::materialize::blank_ground(w, h)?;
            stack.apply_all(&mut field);
            self.ground = Some(field);
            self.ground_file = "ground_type_map.png".to_owned();
        }

        if self.ground.is_none() {
            let name = self.ground_file_name();
            let path = self.dir.join(&name);
            let field = if path.exists() {
                GroundTypeField::read(&path)?
            } else if self.three_kingdoms_ground() {
                let (w, h) = self.load_blend().map(|b| (b.width(), b.height()))?;
                crate::variations::materialize::blank_ground(w, h)?
            } else {
                return Err("no ground_type_map.png".to_owned());
            };
            self.ground = Some(field);
            self.ground_file = name;
        }

        Ok(self.ground.as_mut().expect("read above"))
    }

    /// Whether the tile's ground is Three Kingdoms' (`decompiled_terrain/blend0.dds`, `blend1.dds` with more than four textures; no
    /// blend_map.tif).
    pub fn three_kingdoms_ground(&self) -> bool {
        !self.dir.join("blend_map.tif").exists() && self.dir.join("decompiled_terrain").join("blend0.dds").is_file()
    }

    /// A 3K tile's two blend maps from its field as it is now, B G R A bytes (texture t from its `three_kingdoms_slot`; blend0's r g b a
    /// the first four, blend1's the others): what its `blend0.dds` / `blend1.dds` hold. None without a field.
    pub fn three_kingdoms_blend_maps(&self) -> Option<(u32, u32, Vec<u8>, Vec<u8>)> {
        let blend = self.blend.as_ref()?;
        let (w, h) = (blend.width(), blend.height());
        let (mut b0, mut b1) = (vec![0u8; (w * h * 4) as usize], vec![0u8; (w * h * 4) as usize]);
        for y in 0..h {
            for x in 0..w {
                let px = blend.pixel(x, y);
                let v = |t: usize| (px[three_kingdoms_slot(t)] / 257) as u8;
                let at = ((y * w + x) * 4) as usize;
                b0[at..at + 4].copy_from_slice(&[v(2), v(1), v(0), v(3)]);
                b1[at..at + 4].copy_from_slice(&[v(6), v(5), v(4), v(7)]);
            }
        }

        Some((w, h, b0, b1))
    }

    /// The blend map, read from the variation folder the first time.
    ///
    /// # Errors
    ///
    /// The tile has no blend maps, or they do not read.
    pub fn load_blend(&mut self) -> Result<&mut BlendField> {
        if self.blend.is_none()
            && let Some(stack) = self.layers.as_ref().and_then(|l| l.blend.as_ref()).filter(|_| self.is_combined())
        {
            let (w, h) = stack.size();
            let mut field = crate::variations::materialize::blank_blend(w, h)?;
            stack.apply_all(&mut field);
            self.blend = Some(field);
        }

        // A decompiled Three Kingdoms tile: its ground is `decompiled_terrain/blend0.dds` + `blend1.dds` (the weights of its eight
        // textures), no blend_map.tif. The brush's field from them: each texture in its `three_kingdoms_slot`.
        if self.blend.is_none()
            && self.three_kingdoms_ground()
            && let Some(field) = three_kingdoms_blend(&self.dir)?
        {
            self.blend = Some(field);
        }

        if self.blend.is_none() {
            let path = self.dir.join("blend_map.tif");
            if !path.exists() {
                let one_texture = is_three_kingdoms(&self.dir);
                let why = if one_texture { "the tile has no blend maps: its ground is one texture" } else { "no blend_map.tif" };
                return Err(why.to_owned());
            }

            self.blend = Some(BlendField::read(&path)?);
        }

        Ok(self.blend.as_mut().expect("read above"))
    }

    /// The entry's copy next to a tile saved into `out_dir` (the same place under its raw_data), `None` when `out_dir` is not in a kit's
    /// layout or the tile has no entry.
    pub fn entry_file_for(&self, out_dir: &Path) -> Option<PathBuf> {
        let entry = self.entry.as_ref()?;
        let relative = entry.file().strip_prefix(entry.raw_root()?).ok()?.to_path_buf();
        Some(kit_raw_root(out_dir)?.join(relative))
    }

    /// The entry file that holds the height range of a tile saved into `out_dir`: the entry's copy next to it (`entry_file_for`) when the
    /// entry points to that folder (`out_dir` is the entry's location with this variation, under a kit's layout); `None` otherwise (Save as
    /// into another folder, a tile without an entry), where no entry would read the range back.
    fn range_home(&self, out_dir: &Path) -> Option<PathBuf> {
        let entry = self.entry.as_ref()?;
        let variation = entry.variations().get(self.variation?)?.location.clone();
        let own = format!("{}/{}", entry.location().replace('\\', "/"), variation);
        let g = out_dir.to_string_lossy().replace('\\', "/");
        let folder = &g[g.to_lowercase().find("terrain/tiles/")?..];
        if !folder.trim_end_matches('/').eq_ignore_ascii_case(&own) {
            return None;
        }

        self.entry_file_for(out_dir)
    }

    /// What a save into a folder no entry points to (`range_home` none) says about the heights' range, which no file holds there.
    /// `kept`: the range is the one the heights were stored with before.
    fn unhomed_range_note(&mut self, out_dir: &Path, min: f64, scale: f64, kept: bool) -> String {
        self.info.min_height = min;
        self.info.scale = scale;
        let range = format!("min_height {min:.6}, scale {scale:.6}");
        let heights = if kept {
            format!("the heights keep the range they were stored with ({range})")
        } else {
            format!("the heights left the range they were stored with: they are stored with {range} now")
        };

        let own = self.entry.as_ref().and_then(|e| Some((e.location(), e.variations().get(self.variation?)?.location.clone())));
        match own {
            Some((location, variation)) => format!(
                "no tile database entry points to {} (the tile's entry is {location}, variation {variation}): it opens again without its \
                 height range, size and colour; {heights}. File > Save tile as... makes a new tile with its own entry. ",
                out_dir.display()
            ),
            None => {
                format!("the tile has no database entry: {heights}, which no file holds (an entry needs them to read the heights right). ")
            }
        }
    }

    /// The variation's height range into the entry, and into the entry file `target` (the entry's copy next to the tile saved, see
    /// `range_home`) when its text differs; the message says what was written.
    fn save_height_range(&mut self, target: &Path, min: f64, scale: f64) -> Result<String> {
        self.info.min_height = min;
        self.info.scale = scale;
        let (Some(entry), Some(v)) = (self.entry.as_mut(), self.variation) else { return Ok(String::new()) };
        entry.set_height_range(v, min, scale);
        let target = target.to_path_buf();

        // Only this variation's numbers change in the file there: the others are the ones their own saves wrote.
        let mut there = if target.is_file() { TileEntry::load(&target).map_err(|error| error.to_string())? } else { entry.clone() };
        let name = entry.variations().get(v).map(|x| x.location.clone()).unwrap_or_default();
        there.set_height_range(there.find_variation(&name).unwrap_or(v), min, scale);
        let bytes = there.save();
        if std::fs::read(&target).is_ok_and(|old| old == bytes) {
            return Ok(String::new());
        }

        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        }

        wce_foundation::files::write_replacing(&target, &bytes).map_err(|_| format!("could not write {}", target.display()))?;
        TileIndex::forget_shared();
        Ok(format!("{} saved. ", target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
    }

    /// The entry's texture groups into the entry file next to a tile saved into `out_dir`, when they differ there; the message says what
    /// was written.
    fn save_texture_groups(&mut self, out_dir: &Path) -> Result<String> {
        let (Some(entry), Some(target)) = (self.entry.as_ref(), self.entry_file_for(out_dir)) else { return Ok(String::new()) };
        if !target.is_file() {
            return Ok(String::new());
        }

        let mut there = TileEntry::load(&target).map_err(|error| error.to_string())?;
        let groups = entry.texture_group();
        let mut changed = false;
        for (slot, name) in [&groups.red, &groups.green, &groups.blue, &groups.alpha].into_iter().enumerate() {
            changed |= there.set_texture_group(slot, name);
        }

        if !changed {
            return Ok(String::new());
        }

        wce_foundation::files::write_replacing(&target, there.save()).map_err(|_| format!("could not write {}", target.display()))?;
        TileIndex::forget_shared();
        Ok(format!("{} saved (texture groups). ", target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
    }

    /// The tile properties the editor edits (`TileDocument::set_entry_attr`: the colour, the mask, the flags, the variation's normal
    /// strength) into the entry file next to a tile saved into `out_dir`, when they differ there; the message says what was written.
    fn save_properties(&mut self, out_dir: &Path) -> Result<String> {
        const TILE_ATTRS: [&str; 8] =
            ["red", "green", "blue", "mask", "requires_infield_lodding", "random_rotatable", "scalable", "encampable"];
        let (Some(entry), Some(target)) = (self.entry.as_ref(), self.entry_file_for(out_dir)) else { return Ok(String::new()) };
        if !target.is_file() {
            return Ok(String::new());
        }

        let mut there = TileEntry::load(&target).map_err(|error| error.to_string())?;
        let mut changed = false;
        for a in TILE_ATTRS {
            if let Some(v) = entry.tile_attr(a) {
                changed |= there.set_tile_attr(a, &v);
            }
        }

        if let Some(v) = self.variation {
            let name = entry.variations().get(v).map(|x| x.location.clone()).unwrap_or_default();
            if let (Some(i), Some(ns)) = (there.find_variation(&name), entry.variation_attr(v, "normal_strength")) {
                changed |= there.set_variation_attr(i, "normal_strength", &ns);
            }
        }

        if !changed {
            return Ok(String::new());
        }

        wce_foundation::files::write_replacing(&target, there.save()).map_err(|_| format!("could not write {}", target.display()))?;
        TileIndex::forget_shared();
        Ok(format!("{} saved (tile properties). ", target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
    }

    /// The entry's links (Tile links) into the entry file next to a tile saved into `out_dir`, when they differ there; the message says what
    /// was written.
    fn save_links(&mut self, out_dir: &Path) -> Result<String> {
        let (Some(entry), Some(target)) = (self.entry.as_ref(), self.entry_file_for(out_dir)) else { return Ok(String::new()) };
        if !target.is_file() {
            return Ok(String::new());
        }

        let mut there = TileEntry::load(&target).map_err(|error| error.to_string())?;
        if !there.set_links(&entry.link_targets(), &entry.links()).map_err(|error| error.to_string())? {
            return Ok(String::new());
        }

        wce_foundation::files::write_replacing(&target, there.save()).map_err(|_| format!("could not write {}", target.display()))?;
        TileIndex::forget_shared();
        Ok(format!("{} saved (links). ", target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
    }

    /// Fills in the prefab references' contents from their prefabs (`contents`: a key's group contents; `PrefabLibrary::contents`), as the
    /// editor holds them; the scene is read again (unmodified) only when it has references. Returns the keys no prefab was found for (their
    /// references stay empty, and are kept as they are).
    ///
    /// # Errors
    ///
    /// The filled text does not read.
    pub fn fill_prefab_references(&mut self, contents: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Vec<String>> {
        let text = self.scene.save();
        if !text.windows(crate::project_files::PREFAB_ATTR.len()).any(|w| w == crate::project_files::PREFAB_ATTR.as_bytes()) {
            return Ok(vec![]);
        }

        let (filled, missing) = crate::project_files::expand_prefabs(text, contents)?;
        self.scene = TedScene::parse(filled)?;
        self.river_texts = self.current_river_texts();
        if !missing.is_empty() {
            let note = format!("no prefab {} for the references placed in the tile (kept empty)", missing.join(", "));
            self.warning = if self.warning.is_empty() { note } else { format!("{}; {note}", self.warning) };
        }

        Ok(missing)
    }

    /// Makes instance groups references to prefabs (each with its key: the copies `prefab_refs::recognise` found) as the tile opens: the
    /// scene is read again, unmodified.
    ///
    /// # Errors
    ///
    /// The text does not read again.
    pub fn make_references(&mut self, groups: &[(usize, String)]) -> Result<()> {
        if groups.is_empty() {
            return Ok(());
        }

        for (g, key) in groups {
            self.scene.set_attr(*g, crate::project_files::PREFAB_ATTR, key);
        }

        self.scene = TedScene::parse(self.scene.save())?;
        self.river_texts = self.current_river_texts();
        Ok(())
    }

    /// Copies the tile's files that the save does not write (blend map, ground types, the other height maps, ...) into `out_dir`: every
    /// file of the folder but the tile itself, its height map (the save writes it) and the backups, replacing what is there. Returns how many.
    /// A Three Kingdoms tile's carried folders (its ground, objects and rivers are only there) go with it, in place of
    /// those of the tile that was there. Nothing to do when `out_dir` is the tile's own folder by another path.
    ///
    /// # Errors
    ///
    /// A file can't be copied.
    fn copy_other_files(&self, out_dir: &Path) -> Result<usize> {
        let skip = |name: &str| {
            name == TED_FILE
                || name == WCE_FILE
                || name == crate::terrain_layers::FILE
                || name == crate::texture_rules::FILE
                || name == crate::tile_gen::record::FILE
                || name == crate::biomes::FILE
                || name == "height_map_0.png"
                || (name == "blend_map.tif" && self.blend.is_some())
                || (name.eq_ignore_ascii_case("ground_type_map.png") && self.ground.is_some())
                || name.ends_with(".bak")
        };
        let mut n = 0;
        if is_three_kingdoms(&self.dir) {
            // Check both trees before removing anything. A tile can be inside another tile, but never inside its carried files.
            let source = project_members(&self.dir)?;
            let target = project_members(out_dir)?;
            let own = self.dir.canonicalize().map_err(|e| e.to_string())?;
            let out = out_dir.canonicalize().map_err(|e| e.to_string())?;
            if own == out {
                return Ok(n);
            }

            let inside =
                |root: &Path, path: &Path| path.strip_prefix(root).ok().and_then(|tail| tail.iter().next()).is_some_and(is_carried_folder);
            if inside(&own, &out) || inside(&out, &own) {
                return Err(format!("{} and {} overlap a tile's carried files", self.dir.display(), out_dir.display()));
            }

            // Copy *all* side files to a separate folder before moving even one of the destination's originals.
            return crate::project_replace::replace(
                out_dir,
                |stage, files| {
                    let folder = stage.join("new");
                    std::fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
                    for path in &source {
                        let name = path.file_name().and_then(|s| s.to_str()).ok_or("invalid project file name")?;
                        if path.is_file() && skip(name) {
                            continue;
                        }
                        let staged = folder.join(name);
                        n += copy_tree(path, &staged)?;
                        files.new.push((staged, out_dir.join(name)));
                    }
                    files.old = target.into_iter().filter(|p| p.is_dir() || files.new.iter().any(|(_, to)| to == p)).collect();
                    Ok(n)
                },
                Ok,
            );
        } else if std::fs::canonicalize(out_dir).is_ok_and(|out| std::fs::canonicalize(&self.dir).is_ok_and(|own| own == out)) {
            return Ok(n);
        }

        let Ok(read) = std::fs::read_dir(&self.dir) else { return Ok(n) };
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_file() && !skip(&name) {
                std::fs::copy(entry.path(), out_dir.join(&name)).map_err(|error| format!("{}: {error}", entry.path().display()))?;
                n += 1;
            }
        }

        Ok(n)
    }

    /// "Save for Assembly Kit": the tile as TEd reads it in `kit_dir` (a variation folder of the kit): tile.ted (the conversion's polyfills
    /// applied, what TEd lacks dropped), every river's file, the height map and the tile's other files. A file it replaces gets a `.bak`.
    /// Returns the message and the conversion's report.
    ///
    /// # Errors
    ///
    /// The scene does not convert, or a file can't be written.
    pub fn save_for_kit(&self, kit_dir: &Path) -> Result<(String, TedReport)> {
        self.save_for_kit_scene(kit_dir, self.scene.save(), vec![], &[])
    }

    /// [`Self::save_for_kit`] with the scene given as text (the project's with a feature's polyfill applied that needs more than the
    /// scene, the procedural walls), its polyfills listed in the report with the conversion's.
    ///
    /// # Errors
    ///
    /// As `save_for_kit`.
    /// The scene layer with this `wce_layer_id`.
    #[must_use]
    pub fn layer_by_key(&self, key: &str) -> Option<usize> {
        self.scene.find_all("LayerInstance").into_iter().find(|&e| self.scene.doc().get(e, "wce_layer_id").as_deref() == Some(key))
    }

    /// How a scene layer exports, as TEd's export goes by it: its own `export_type`, or for a normal one in another layer that layer's
    /// (docs/formats/tile_compile.md). `Normal`, `Off`, `Separate`, `Escalation1`..`3`.
    #[must_use]
    pub fn layer_export(&self, elem: usize) -> String {
        let els = self.scene.doc().elements();
        let mut p = Some(elem);
        while let Some(q) = p {
            let t = self.scene.doc().get(q, "export_type").unwrap_or_default();
            let t = t.strip_prefix("LayerExportType_").unwrap_or(&t);
            if !t.is_empty() && t != "Normal" {
                return t.to_owned();
            }

            p = els[q].parent;
        }

        "Normal".to_owned()
    }

    /// Whether the terrain layers that depend on a scene layer go into an export: not when it is "Don't Export". One that is gone leaves
    /// them in. An escalation layer has no terrain of its own (its `bmd_data_escalation<n>` holds buildings, props, effects, capture points,
    /// no-go regions and zones), so they go in with the tile's.
    #[must_use]
    pub fn key_exported(&self, key: &str) -> bool {
        self.layer_by_key(key).is_none_or(|e| self.layer_export(e) != "Off")
    }

    /// The maps an export writes where the terrain layers leave some out (a layer depending on a scene layer that is not exported), by file
    /// name; none where an export takes the tile's own. The height map keeps the tile's range, so the entry needs nothing.
    ///
    /// # Errors
    ///
    /// A map can't be read or written.
    pub fn export_maps(&mut self) -> Result<Vec<(String, Vec<u8>)>> {
        let Some(layers) = self.layers.as_ref() else { return Ok(vec![]) };
        let keys: Vec<String> = [
            layers.height.as_ref().map(|s| s.layers.iter().map(|l| l.depends.clone()).collect::<Vec<_>>()),
            layers.blend.as_ref().map(|s| s.layers.iter().map(|l| l.depends.clone()).collect()),
            layers.ground.as_ref().map(|s| s.layers.iter().map(|l| l.depends.clone()).collect()),
        ]
        .into_iter()
        .flatten()
        .flatten()
        .filter(|k| !k.is_empty())
        .collect();
        let off: std::collections::HashSet<String> = keys.into_iter().filter(|k| !self.key_exported(k)).collect();
        if off.is_empty() {
            return Ok(vec![]);
        }

        let keep = |depends: &str| !off.contains(depends);
        let exported = |k: &str| keep(k);
        let mut out = vec![];
        let layers = self.layers.as_ref().expect("checked above");
        let (height, blend, ground) = (
            layers.height.as_ref().is_some_and(|s| s.leaves_out(&exported)),
            layers.blend.as_ref().is_some_and(|s| s.leaves_out(&exported)),
            layers.ground.as_ref().is_some_and(|s| s.leaves_out(&exported)),
        );

        if blend {
            self.load_blend()?;
        }

        if ground {
            self.load_ground()?;
        }

        let layers = self.layers.as_ref().expect("checked above");
        if let (true, Some(s), Some(f), Some(base)) = (height, &layers.height, &self.height, &self.height_png) {
            let mut f = f.clone();
            s.export_into(&mut f, &|l| keep(&l.depends));
            let png = f.to_png(base);
            out.push((
                "height_map_0.png".to_owned(),
                if png.has_ancillary { png.encode() } else { png.write() }.map_err(|error| error.to_string())?,
            ));
        }

        if let (true, Some(s), Some(f)) = (blend, &layers.blend, &self.blend) {
            let mut f = f.clone();
            s.export_into(&mut f, &|l| keep(&l.depends));
            out.push(("blend_map.tif".to_owned(), f.to_bytes()));
        }

        if let (true, Some(s), Some(f)) = (ground, &layers.ground, &self.ground) {
            let mut f = f.clone();
            s.export_into(&mut f, &|l| keep(&l.depends));
            out.push((self.ground_file.clone(), f.to_bytes()?));
        }

        Ok(out)
    }

    pub fn save_for_kit_scene(
        &self,
        kit_dir: &Path,
        scene: Vec<u8>,
        polyfilled: Vec<String>,
        maps: &[(String, Vec<u8>)],
    ) -> Result<(String, TedReport)> {
        std::fs::create_dir_all(kit_dir).map_err(|error| format!("{}: {error}", kit_dir.display()))?;
        // A file the kit has the same bytes of is left alone; one it has otherwise keeps a `.bak` of the kit's own, the first time only (as
        // a project's save does): made again at every save it would hold only the save before, and the kit's file would be lost at the second.
        let write = |name: &str, bytes: &[u8]| -> Result<bool> {
            let target = kit_dir.join(name);
            match std::fs::read(&target) {
                Ok(old) if old == bytes => return Ok(false),
                Ok(_) => {
                    let bak = kit_dir.join(format!("{name}.bak"));
                    if !bak.exists() {
                        std::fs::copy(&target, &bak).map_err(|error| error.to_string())?;
                    }
                }

                Err(_) => {}
            }

            wce_foundation::files::write_replacing(&target, bytes).map_err(|_| format!("could not write {}", target.display()))?;
            Ok(true)
        };

        let (ted, mut report) = crate::project_files::to_ted(scene)?;
        report.polyfilled.splice(0..0, polyfilled);
        write(TED_FILE, &ted)?;

        // Every river's file, with the factors of the project's (`river_files`); the files past the last river become empty.
        let campaign = self.entry.as_ref().is_some_and(|e| e.kind() == "campaign")
            || self.dir.to_string_lossy().replace('\\', "/").contains("/tiles/campaign/");
        let files = crate::river_files::river_files(&self.scene, Some(&self.dir), campaign);
        for (name, text) in &files {
            write(name, text)?;
        }

        let mut n = files.len();
        while kit_dir.join(format!("river_spline{n}.xml")).exists() {
            write(&format!("river_spline{n}.xml"), b"<SEGMENTED_SPLINE/>\r\n")?;
            n += 1;
        }

        // An export's own maps where the terrain layers leave some out (`export_maps`).
        let given = |name: &str| maps.iter().find(|(n, _)| n == name).map(|(_, b)| b.as_slice());
        if let (Some(field), Some(base)) = (&self.height, &self.height_png) {
            match given("height_map_0.png") {
                Some(b) => write("height_map_0.png", b)?,
                None => {
                    let png = field.to_png(base);
                    write(
                        "height_map_0.png",
                        &if png.has_ancillary { png.encode() } else { png.write() }.map_err(|error| error.to_string())?,
                    )?
                }
            };
        }

        if let Some(blend) = &self.blend {
            match given("blend_map.tif") {
                Some(b) => write("blend_map.tif", b)?,
                None => write("blend_map.tif", &blend.to_bytes())?,
            };
        }

        if let Some(ground) = &self.ground {
            match given(&self.ground_file) {
                Some(b) => write(&self.ground_file, b)?,
                None => write(&self.ground_file, &ground.to_bytes()?)?,
            };
        }

        // The other files, as the project has them.
        let mut others = 0;
        if let Ok(read) = std::fs::read_dir(&self.dir) {
            for entry in read.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let ours = name == TED_FILE
                    || name == WCE_FILE
                    || name == crate::terrain_layers::FILE
                    || name == crate::texture_rules::FILE
                    || name == crate::tile_gen::record::FILE
                    || name == crate::biomes::FILE
                    || name == "height_map_0.png"
                    || (name == "blend_map.tif" && self.blend.is_some())
                    || (name.eq_ignore_ascii_case("ground_type_map.png") && self.ground.is_some())
                    || name.starts_with("river_spline")
                    || name.ends_with(".bak");
                if !ours && entry.path().is_file() && write(&name, &std::fs::read(entry.path()).map_err(|error| error.to_string())?)? {
                    others += 1;
                }
            }
        }

        Ok((
            format!(
                "saved for the Assembly Kit in {} ({TED_FILE}, {} river file(s), {others} other file(s) changed); {}",
                kit_dir.display(),
                files.len(),
                report.summary()
            ),
            report,
        ))
    }

    pub fn has_entry(&self) -> bool {
        self.entry.is_some()
    }

    pub fn has_height(&self) -> bool {
        self.height.is_some()
    }

    pub fn scene_modified(&self) -> bool {
        self.scene.modified()
    }

    /// [`map_size_problem`] for the project's height map (a battle tile's, with its entry found).
    #[must_use]
    pub fn height_map_size_problem(&self) -> Option<String> {
        let h = self.height.as_ref()?;
        let campaign = self.entry.as_ref().is_some_and(|e| e.kind() == "campaign")
            || self.dir.to_string_lossy().replace('\\', "/").contains("/tiles/campaign/");
        if !self.info.found || campaign {
            return None;
        }

        map_size_problem(
            "height_map_0.png",
            (self.info.cells_x, self.info.cells_y),
            self.info.raw_data_tri_density,
            (h.width(), h.height()),
        )
    }

    /// The height map's size in pixels, if the tile has one.
    #[must_use]
    pub fn height_size(&self) -> Option<(u32, u32)> {
        self.height.as_ref().map(|h| (h.width(), h.height()))
    }

    /// Sets the entry's `raw_data_tri_density` to the one the height map fits ([`fitting_density`]), in the entry and its file (the entry's
    /// copy next to the tile; the old file kept as `.bak`). Returns what was done.
    ///
    /// # Errors
    ///
    /// The map fits its entry already, fits no density BOB builds, the entry is not the tile's own (no file to write), or the file can't be
    /// written.
    pub fn fix_map_density(&mut self) -> Result<String> {
        if self.height_map_size_problem().is_none() {
            return Err("the height map fits its entry's density already".to_owned());
        }

        let h = self.height.as_ref().ok_or("the tile has no height map")?;
        let d = fitting_density((self.info.cells_x, self.info.cells_y), (h.width(), h.height()))
            .ok_or("no density BOB builds fits the height map: resize it")?;
        let v = self.variation.ok_or("the tile's variation is not in its entry")?;
        let target = self.range_home(&self.dir.clone()).ok_or("the tile's entry does not point to its folder: no entry file to fix")?;
        let entry = self.entry.as_mut().ok_or("the tile has no database entry")?;
        entry.set_density(v, d);

        // Only this variation's density changes in the file there.
        let mut there = if target.is_file() { TileEntry::load(&target).map_err(|error| error.to_string())? } else { entry.clone() };
        let name = entry.variations().get(v).map(|x| x.location.clone()).unwrap_or_default();
        there.set_density(there.find_variation(&name).unwrap_or(v), d);
        if target.is_file() {
            let mut bak = target.clone().into_os_string();
            bak.push(".bak");
            std::fs::copy(&target, &bak).map_err(|error| format!("{}: {error}", target.display()))?;
        }

        std::fs::write(&target, there.save()).map_err(|error| format!("{}: {error}", target.display()))?;
        let old = self.info.raw_data_tri_density;
        self.info.raw_data_tri_density = d;
        Ok(format!("raw_data_tri_density {old} -> {d} in {} (the old file kept as .bak)", target.display()))
    }

    /// Tile side in metres along x.
    pub fn extent_m(&self) -> f64 {
        if self.info.found { f64::from(self.info.cells_x) * 128.0 } else { 256.0 }
    }

    pub fn extent_x(&self) -> f64 {
        self.extent_m()
    }

    /// Along z (the height map's rows).
    pub fn extent_z(&self) -> f64 {
        if self.info.found && self.info.cells_y != 0 { f64::from(self.info.cells_y) * 128.0 } else { self.extent_m() }
    }

    /// Where the height map sits. Measured on the shipped tiles (docs/formats/tile_ted.md): the map has a border of one cell (128 m) on every
    /// side, (cells + 2) * ppc pixels per axis, one pixel per 128 / ppc metres, pixel (0, 0) at (-128, -128) m, no flip; instance heights then
    /// sit on the terrain (mean error 0.7 m on western_city_rome, 1.9 m with the map stretched over the tile). Without a tile database entry (or
    /// when the sizes do not fit) the map is stretched over the tile.
    pub fn bordered(&self) -> bool {
        let Some(h) = &self.height else { return false };
        let (cx, cy) = (self.info.cells_x + 2, self.info.cells_y + 2);
        self.info.found
            && self.info.cells_x != 0
            && self.info.cells_y != 0
            && h.width() % cx == 0
            && h.height() % cy == 0
            && h.width() / cx == h.height() / cy
    }

    pub fn border_m(&self) -> f64 {
        if self.bordered() { 128.0 } else { 0.0 }
    }

    pub fn mpp_x(&self) -> f64 {
        match &self.height {
            None => 1.0,
            Some(h) if self.bordered() => 128.0 / f64::from(h.width() / (self.info.cells_x + 2)),
            Some(h) => self.extent_x() / f64::from(h.width() - 1),
        }
    }

    pub fn mpp_z(&self) -> f64 {
        match &self.height {
            None => 1.0,
            Some(h) if self.bordered() => 128.0 / f64::from(h.height() / (self.info.cells_y + 2)),
            Some(h) => self.extent_z() / f64::from(h.height() - 1),
        }
    }

    pub fn pixel_x(&self, x_m: f64) -> f64 {
        (x_m + self.border_m()) / self.mpp_x()
    }

    pub fn pixel_z(&self, z_m: f64) -> f64 {
        (z_m + self.border_m()) / self.mpp_z()
    }

    /// `HeightField::region_hash` of the heights `height_at` reads in the rectangle `lo`..`hi` (x, z, as `height_at` takes them); 0 without
    /// a height map.
    pub fn height_region_hash(&self, lo: [f64; 2], hi: [f64; 2]) -> u64 {
        self.height
            .as_ref()
            .map_or(0, |h| h.region_hash(self.pixel_x(lo[0]), self.pixel_z(lo[1]), self.pixel_x(hi[0]), self.pixel_z(hi[1])))
    }

    pub fn height_at(&self, x_m: f64, z_m: f64) -> f64 {
        self.height.as_ref().map_or(0.0, |h| h.sample(self.pixel_x(x_m), self.pixel_z(z_m)))
    }

    /// BOB's `final_heights.dds` of the tile (the heights the game draws), when it is there and still the tile's: more than 64 m from every
    /// edge an export is the editing heights (checked on the kit: 0 .. 0.16 m, 0.97 m on an 8 x 8 baked 1.2 % low), so it is current when
    /// 90 % of samples there agree within 0.25 m or 2 % of the height scale (a tile without such an inside, 1 x 1, takes it). The files'
    /// times say nothing: the kit's height maps are often minutes newer than their export (the install's copy order).
    pub fn final_heights(&self) -> Option<FinalHeights> {
        let f = FinalHeights::parse(&std::fs::read(self.dir.join("final_heights.dds")).ok()?, self.extent_x(), self.extent_z())?;
        let tol = 0.25f64.max(0.02 * self.height.as_ref().map_or(0.0, |h| h.scale().abs()));
        let (ex, ez) = (self.extent_x(), self.extent_z());
        let (mut n, mut ok) = (0, 0);
        let mut z = 70.0;
        while z < ez - 70.0 {
            let mut x = 70.0;
            while x < ex - 70.0 {
                n += 1;
                ok += usize::from((f.at(x, z) - self.height_at(x, z)).abs() <= tol);
                x += 8.0;
            }

            z += 8.0;
        }

        (n == 0 || ok * 10 >= n * 9).then_some(f)
    }

    /// The editing height at a point of the tile with the export's edge fade (`edge_fade` of the distances to the nearest edge across x
    /// and along z): what the game would draw of the tile as it is now (the map context's open tile, edited live).
    pub fn faded_height_at(&self, x_m: f64, z_m: f64) -> f64 {
        let (dx, dz) = (x_m.min(self.extent_x() - x_m), z_m.min(self.extent_z() - z_m));
        self.height_at(x_m, z_m) * edge_fade(dx) * edge_fade(dz)
    }
}

/// The export's weight of a tile's own height at `d` m from a land edge (BOB's final_heights against the editing heights, the kit's
/// `western_city_rome/small` and `plains/2x2/2x2_aa`, `final_fade_check`): 0 to 2 m, `1 - exp(-(d - 2)^2 / 930)` to 16 m, then through
/// the measured 0.4087 (24), 0.6253 (32), 0.7959 (40), 0.9067 (48), 0.9674 (56), 0.9933 (63) to 1 from 64 m. ASSUMPTION: a corner takes
/// the product of its two edges' weights; BOB's corners fade more (0.10 against 0.38 at (32, 32)), its rule not found. Edges linked to the
/// sea (kept at -20 by the export) are not told apart.
pub fn edge_fade(d: f64) -> f64 {
    const KNOTS: [(f64, f64); 8] =
        [(16.0, 0.1912), (24.0, 0.4087), (32.0, 0.6253), (40.0, 0.7959), (48.0, 0.9067), (56.0, 0.9674), (63.0, 0.9933), (64.0, 1.0)];
    if d <= 2.0 {
        return 0.0;
    }

    if d <= 16.0 {
        return 1.0 - (-(d - 2.0).powi(2) / 930.0).exp();
    }

    KNOTS.windows(2).find(|k| d <= k[1].0).map_or(1.0, |k| k[0].1 + (k[1].1 - k[0].1) * (d - k[0].0) / (k[1].0 - k[0].0))
}

/// BOB's `final_heights.dds`: R32F metres over the tile without its border, sample (i, j) at (i, j) * extent / (n - 1) of the tile's frame.
#[derive(Clone, Debug)]
pub struct FinalHeights {
    w: usize,
    h: usize,
    sx: f64,
    sz: f64,
    values: Vec<f32>,
}

impl FinalHeights {
    /// None when it is not an R32F DDS of at least 2 x 2 samples.
    pub fn parse(bytes: &[u8], extent_x: f64, extent_z: f64) -> Option<Self> {
        let word = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let (w, h) = (word(16) as usize, word(12) as usize);
        if bytes.len() < 128
            || &bytes[..4] != b"DDS "
            || word(4) != 124
            || word(84) != 114
            || w < 2
            || h < 2
            || bytes.len() < 128 + w * h * 4
        {
            return None;
        }

        let values = bytes[128..128 + w * h * 4].as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        Some(Self { w, h, sx: (w - 1) as f64 / extent_x, sz: (h - 1) as f64 / extent_z, values })
    }

    /// Bilinear at a point of the tile's frame (metres), clamped to the tile.
    pub fn at(&self, x: f64, z: f64) -> f64 {
        let (fx, fz) = ((x * self.sx).clamp(0.0, (self.w - 1) as f64), (z * self.sz).clamp(0.0, (self.h - 1) as f64));
        let (i0, j0) = ((fx.floor() as usize).min(self.w - 2), (fz.floor() as usize).min(self.h - 2));
        let (tx, tz) = (fx - i0 as f64, fz - j0 as f64);
        let v = |i: usize, j: usize| f64::from(self.values[j * self.w + i]);
        let top = v(i0, j0) * (1.0 - tx) + v(i0 + 1, j0) * tx;
        let bottom = v(i0, j0 + 1) * (1.0 - tx) + v(i0 + 1, j0 + 1) * tx;
        top * (1.0 - tz) + bottom * tz
    }
}

/// The blend maps of a decompiled Three Kingdoms tile's ground (`decompiled_terrain/blend0.dds`, `blend1.dds`), the weights of its eight
/// textures: r g b a of the first map, then of the second. Without a `blend1.dds` (a tile of four textures) the other four weigh nothing;
/// without a `blend0.dds` the first texture is everywhere (one pixel). None for another game's tile.
///
/// # Errors
///
/// The files do not decode, or their sizes differ.
pub fn three_kingdoms_blend_images(dir: &Path) -> Result<Option<[Rgba8Image; 2]>> {
    if !is_three_kingdoms(dir) {
        return Ok(None);
    }

    let read = |name: &str| -> Result<Option<Rgba8Image>> {
        let path = dir.join("decompiled_terrain").join(name);
        if !path.is_file() {
            return Ok(None);
        }

        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        wce_formats::dds_decode::dds_decode_mip(&bytes, 0).map(Some).map_err(|e| format!("{}: {e}", path.display()))
    };
    let Some(b0) = read("blend0.dds")? else {
        return Ok(Some([255, 0].map(|first| Rgba8Image { w: 1, h: 1, px: vec![first, 0, 0, 0] })));
    };
    let b1 = read("blend1.dds")?.unwrap_or_else(|| Rgba8Image { w: b0.w, h: b0.h, px: vec![0; b0.px.len()] });
    if (b0.w, b0.h) != (b1.w, b1.h) {
        return Err(format!("blend0 is {} x {}, blend1 {} x {}", b0.w, b0.h, b1.w, b1.h));
    }

    Ok(Some([b0, b1]))
}

/// [`three_kingdoms_blend_images`] as a blend field, each texture in its `three_kingdoms_slot` (see [`TileProject::load_blend`]).
///
/// # Errors
///
/// As [`three_kingdoms_blend_images`].
pub fn three_kingdoms_blend(dir: &Path) -> Result<Option<BlendField>> {
    let Some([b0, b1]) = three_kingdoms_blend_images(dir)? else { return Ok(None) };
    let mut bytes = wce_formats::image_containers::TiffFile::ted_header(b0.w, b0.h);
    for i in 0..(b0.w * b0.h) as usize {
        let mut w = [0u16; 16];
        for t in 0..8 {
            let v = if t < 4 { b0.px[i * 4 + t] } else { b1.px[i * 4 + t - 4] };
            w[three_kingdoms_slot(t)] = u16::from(v) * 257;
        }
        bytes.extend(w.iter().flat_map(|s| s.to_le_bytes()));
    }

    let tif = wce_formats::image_containers::TiffFile::parse(&bytes).map_err(|e| format!("a 3K blend field: {e}"))?;
    BlendField::from_tiff(tif).map(Some)
}

/// The folders written by the decompiler. Other folders may hold independent tiles or a user's own files.
fn is_carried_folder(name: &std::ffi::OsStr) -> bool {
    ["decompiled_terrain", "decompiled_vegetation", crate::project_files::TK_OBJECTS_DIR, "decompiled_logic"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// The paths a replacement owns, including its carried folders as a whole. Other tiles in this folder keep their own files.
///
/// # Errors
///
/// A member can't be read, is a link or has an ambiguous name, or a carried folder contains a project.
pub fn project_members(dir: &Path) -> Result<Vec<PathBuf>> {
    fn collect(dir: &Path, top: bool, members: &mut Vec<PathBuf>) -> Result<()> {
        let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
        let mut names = std::collections::HashSet::new();
        for entry in std::fs::read_dir(dir).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let path = entry.path();
            let name = entry.file_name();
            let kind = entry.file_type().map_err(failed)?;
            if name.to_str().is_none() || !names.insert(name.to_ascii_lowercase()) || !(kind.is_file() || kind.is_dir()) {
                return Err(format!("{} is a link or an ambiguous project member", path.display()));
            }

            let scene = name.eq_ignore_ascii_case(WCE_FILE) || name.eq_ignore_ascii_case(TED_FILE);
            if scene && (!top || kind.is_dir()) {
                return Err(format!("{} is a project inside a carried folder or an invalid tile file", path.display()));
            }

            if top && is_carried_folder(&name) && !kind.is_dir() {
                return Err(format!("{} is not a carried folder", path.display()));
            }
            if kind.is_dir() {
                if top && !is_carried_folder(&name) {
                    continue;
                }
                collect(&path, false, members)?;
            } else {
                std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            }

            if top {
                members.push(path);
            }
        }
        Ok(())
    }

    if !dir.symlink_metadata().map_err(|e| format!("{}: {e}", dir.display()))?.is_dir() {
        return Err(format!("{} is not a project folder or is a link", dir.display()));
    }
    let mut members = Vec::new();
    collect(dir, true, &mut members)?;
    Ok(members)
}

/// Removes a tile's files and carried folders ([`project_members`]) to make it again. Another tile in its folder stays in place.
///
/// # Errors
///
/// The folder can't be read, or something in it not removed.
pub fn remove_project(dir: &Path) -> Result<()> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    for path in project_members(dir)? {
        let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        removed.map_err(|e| failed(&path, e))?;
    }
    if std::fs::read_dir(dir).map_err(|e| failed(dir, e))?.next().is_none() {
        std::fs::remove_dir(dir).map_err(|e| failed(dir, e))?;
    }
    Ok(())
}

/// Copies a file, or a folder with what is in it; how many files.
///
/// # Errors
///
/// A folder can't be read or made, or a file not copied.
pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result<usize> {
    if from.is_file() {
        std::fs::copy(from, to).map_err(|e| format!("{}: {e}", from.display()))?;
        return Ok(1);
    }

    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut n = 0;
    for f in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let f = f.map_err(|e| format!("{}: {e}", from.display()))?;
        n += copy_tree(&f.path(), &to.join(f.file_name()))?;
    }

    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::fit_baked_heights;

    /// Samples of `baked = -14 + 17.75 / 24.55 * (map - -12.26 ...)`: the map in metres with the entry's numbers, the baked heights with
    /// the numbers the map was baked with, a third of them overwritten (blended neighbours, carved rivers).
    fn samples(entry: (f64, f64), baked: (f64, f64)) -> Vec<(f64, f64)> {
        (0..4000)
            .map(|i| {
                let raw = f64::from((i * 7919) % 65536);
                let on_map = entry.0 + raw / 65535.0 * entry.1;
                let truth = baked.0 + raw / 65535.0 * baked.1;
                (on_map, if i % 3 == 0 { truth + 3.0 + f64::from(i % 17) } else { truth })
            })
            .collect()
    }

    #[test]
    fn a_stale_entry_is_found_through_the_outliers() {
        let (a, b, inliers) = fit_baked_heights(&samples((-12.26, 24.553), (-14.0, 17.75))).expect("a fit");
        let (min, scale) = (a + b * -12.26, b * 24.553);
        assert!((min - -14.0).abs() < 0.01 && (scale - 17.75).abs() < 0.01, "min {min} scale {scale}");
        assert!(inliers > 2500);
    }

    #[test]
    fn the_entrys_own_numbers_need_no_fit() {
        assert!(fit_baked_heights(&samples((-5.0, 40.0), (-5.0, 40.0))).is_none());
    }

    #[test]
    fn flat_ground_and_noise_fit_nothing() {
        let flat = (0..500).map(|i| (1.0 + f64::from(i % 3) * 0.001, 2.0)).collect::<Vec<_>>();
        assert!(fit_baked_heights(&flat).is_none());
        let noise = (0..2000).map(|i| (f64::from((i * 31) % 97), f64::from((i * 57) % 101) * 0.37)).collect::<Vec<_>>();
        assert!(fit_baked_heights(&noise).is_none());
    }

    /// A new tile (its entry in the projects) with one sample raised to `metres` (its range is 10 .. 60 m).
    fn edited_tile(raw: &std::path::Path, metres: f64) -> (super::TileProject, std::path::PathBuf, std::path::PathBuf) {
        let t = crate::new_tile::NewTile { name: "range_home".to_owned(), cells_x: 1, cells_y: 1, height: 10.0, density: 32, seed: 1 };
        let dir = crate::new_tile::create(&t, raw, &[]).unwrap();
        let mut p = super::TileProject::open(&dir).unwrap();
        let field = p.height.as_mut().unwrap();
        field.begin_edit().unwrap();
        field.set_metres(40, 40, metres).unwrap();
        field.end_edit();
        p.height_dirty = true;
        (p, dir, t.entry_file(raw))
    }

    #[test]
    fn a_save_where_the_entry_does_not_point_keeps_the_range_and_leaves_the_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let raw = tmp.path().join("assembly_kit/raw_data");
        let (mut p, _, entry_file) = edited_tile(&raw, 30.0);
        let entry = std::fs::read(&entry_file).unwrap();

        // Save as into a folder no entry points to (the user's `battle/<name>`): the heights keep 10 .. 60 (fitted they would be
        // 10 .. 30, which nothing would read back), and the tile's own entry is not given another range.
        let other = raw.join("terrain/tiles/battle/elsewhere");
        let (_, msg) = p.save(&other, false, false).unwrap();
        assert!(msg.contains("no tile database entry points to") && msg.contains("keep the range"), "{msg}");
        assert_eq!(std::fs::read(&entry_file).unwrap(), entry, "the tile's own entry is untouched");
        let png = wce_formats::png_file::PngFile::parse(&std::fs::read(other.join("height_map_0.png")).unwrap()).unwrap();
        let field = crate::height_field::HeightField::from_png(&png, 10.0, 50.0).unwrap();
        assert!((field.metres(40, 40) - 30.0).abs() < 1e-3 && (field.metres(0, 0) - 10.0).abs() < 1e-3);
    }

    #[test]
    fn a_save_elsewhere_takes_a_three_kingdoms_tiles_carried_folders_along() {
        let tmp = tempfile::tempdir().unwrap();
        let raw = tmp.path().join("assembly_kit/raw_data");
        let (mut p, dir, _) = edited_tile(&raw, 30.0);
        let other = raw.join("terrain/tiles/battle/elsewhere");
        let put = |file: std::path::PathBuf, text: &str| {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        // over another decompiled tile
        put(other.join("decompiled_terrain/blend0.dds"), "theirs");
        put(other.join("decompiled_objects/bmd_data.bin"), "theirs");
        put(other.join("decompiled_backup/child/tile.wce"), "keep");
        put(dir.join("decompiled_notes/notes.txt"), "private");
        put(dir.join("decompiled_terrain/index.dds"), "ours");

        // another game's tile: as before, nothing of the folders
        p.save(&other, false, false).unwrap();
        assert_eq!(std::fs::read(other.join("decompiled_terrain/blend0.dds")).unwrap(), b"theirs");
        assert!(!other.join("decompiled_terrain/index.dds").exists());

        put(dir.join("decompiled_terrain/blend0.dds"), "ours");
        p.save(&other, false, false).unwrap();
        assert_eq!(std::fs::read(other.join("decompiled_terrain/blend0.dds")).unwrap(), b"ours");
        assert!(other.join("decompiled_terrain/index.dds").is_file());
        assert!(!other.join("decompiled_objects").exists(), "the other tile's objects are gone");
        assert_eq!(std::fs::read(other.join("decompiled_backup/child/tile.wce")).unwrap(), b"keep");
        assert!(!other.join("decompiled_notes").exists());

        p.save(&dir.join("..").join(dir.file_name().unwrap()), false, false).unwrap();
        assert_eq!(std::fs::read(dir.join("decompiled_terrain/blend0.dds")).unwrap(), b"ours", "its own folder by another path");
        assert!(p.save(&dir.join("decompiled_terrain/copy"), false, false).is_err());
        assert!(!dir.join("decompiled_terrain/copy/tile.wce").exists());
    }

    #[test]
    fn a_save_to_a_side_file_collision_restores_the_old_carried_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut p, dir, _) = edited_tile(&tmp.path().join("raw_data"), 30.0);
        let other = tmp.path().join("other");
        for (root, value) in [(&dir, "ours"), (&other, "theirs")] {
            std::fs::create_dir_all(root.join("decompiled_terrain")).unwrap();
            std::fs::write(root.join("decompiled_terrain/blend0.dds"), value).unwrap();
            std::fs::write(root.join("side.txt"), value).unwrap();
        }
        std::fs::write(dir.join("nested"), "file").unwrap();
        std::fs::create_dir(other.join("nested")).unwrap();
        std::fs::write(other.join("nested/tile.wce"), "child").unwrap();
        std::fs::write(other.join("tile.wce"), "parent").unwrap();
        assert!(p.save(&other, false, false).unwrap_err().contains("already exists"));
        assert_eq!(std::fs::read(other.join("nested/tile.wce")).unwrap(), b"child");
        assert_eq!(std::fs::read(other.join("tile.wce")).unwrap(), b"parent");
        assert_eq!(std::fs::read(other.join("decompiled_terrain/blend0.dds")).unwrap(), b"theirs");
        assert_eq!(std::fs::read(other.join("side.txt")).unwrap(), b"theirs");
        assert_eq!(std::fs::read_dir(other).unwrap().count(), 4);
    }

    #[test]
    fn carried_folders_are_checked_before_a_project_is_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut p, dir, _) = edited_tile(&tmp.path().join("raw_data"), 30.0);
        let other = tmp.path().join("other");
        for (root, value) in [(&dir, "ours"), (&other, "theirs")] {
            std::fs::create_dir_all(root.join("decompiled_terrain")).unwrap();
            std::fs::write(root.join("decompiled_terrain/blend0.dds"), value).unwrap();
        }
        let old = other.join("decompiled_terrain/blend0.dds");
        let saved = std::fs::read(&old).unwrap();
        std::fs::write(other.join("tile.wce"), "original").unwrap();
        let nested = other.join("decompiled_objects/child");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("tile.ted"), "another").unwrap();
        assert!(p.save(&other, false, false).is_err());
        assert!(super::remove_project(&other).is_err());
        assert_eq!(std::fs::read(nested.join("tile.ted")).unwrap(), b"another");
        assert_eq!(std::fs::read(other.join("tile.wce")).unwrap(), b"original");
        assert_eq!(std::fs::read(&old).unwrap(), saved);

        // A bad source must leave a valid destination alone too.
        std::fs::rename(other.join("decompiled_objects"), dir.join("decompiled_objects")).unwrap();
        assert!(p.save(&other, false, false).is_err());
        assert_eq!(std::fs::read(&old).unwrap(), saved);
        std::fs::write(other.join("decompiled_logic"), "a file").unwrap();
        assert!(super::remove_project(&other).is_err());
        assert_eq!(std::fs::read(&old).unwrap(), saved);
    }

    #[cfg(unix)]
    #[test]
    fn a_project_with_a_link_in_its_carried_files_cannot_be_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("project");
        let carried = dir.join("decompiled_terrain");
        std::fs::create_dir_all(&carried).unwrap();
        std::fs::write(dir.join("tile.wce"), "original").unwrap();
        std::os::unix::fs::symlink(&dir, carried.join("loop")).unwrap();
        assert!(super::remove_project(&dir).is_err());
        assert_eq!(std::fs::read(dir.join("tile.wce")).unwrap(), b"original");
    }

    #[test]
    fn a_removed_project_leaves_the_tile_in_its_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let (outer, inner) = (tmp.path().join("4x4_a"), tmp.path().join("4x4_a/forest0"));
        for dir in [&outer, &inner] {
            std::fs::create_dir_all(dir.join("decompiled_terrain")).unwrap();
            std::fs::write(dir.join("tile.wce"), "").unwrap();
            std::fs::write(dir.join("decompiled_terrain/blend0.dds"), "").unwrap();
        }

        let backup = outer.join("decompiled_backup");
        std::fs::create_dir(&backup).unwrap();
        std::fs::write(backup.join("tile.wce"), "backup").unwrap();
        let mut owned = super::project_members(&outer).unwrap();
        owned.sort();
        assert_eq!(owned, [outer.join("decompiled_terrain"), outer.join("tile.wce")]);
        super::remove_project(&outer).unwrap();
        assert!(!super::has_tile(&outer) && !outer.join("decompiled_terrain").exists());
        assert!(super::has_tile(&inner) && inner.join("decompiled_terrain/blend0.dds").is_file());
        assert_eq!(std::fs::read(backup.join("tile.wce")).unwrap(), b"backup");
        super::remove_project(&inner).unwrap();
        assert!(!inner.exists());
    }

    #[test]
    fn a_three_kingdoms_tile_without_blend_maps_is_its_first_texture() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, dir, _) = edited_tile(&tmp.path().join("assembly_kit/raw_data"), 30.0);
        let _ = std::fs::remove_file(dir.join("blend_map.tif"));
        let why = || super::TileProject::open(&dir).unwrap().load_blend().err().unwrap();
        assert!(super::three_kingdoms_blend(&dir).unwrap().is_none(), "another game's tile");
        assert_eq!(why(), "no blend_map.tif");

        std::fs::create_dir(dir.join("decompiled_terrain")).unwrap();
        std::fs::write(dir.join("decompiled_terrain/hf_height_map.compressed_map"), "").unwrap();
        let ground = super::three_kingdoms_blend(&dir).unwrap().unwrap();
        assert_eq!((ground.width(), ground.height()), (1, 1));
        assert!(ground.pixel(0, 0).iter().enumerate().all(|(slot, w)| *w == if slot == 0 { 65535 } else { 0 }));
        assert_eq!(why(), "the tile has no blend maps: its ground is one texture");
    }

    #[test]
    fn removing_a_middle_three_kingdoms_river_keeps_the_survivors_files_when_saving_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut p, dir, _) = edited_tile(&tmp.path().join("raw_data"), 30.0);
        std::fs::create_dir(dir.join(crate::project_files::TK_OBJECTS_DIR)).unwrap();
        let graph = p.scene.doc().elements().iter().position(|e| e.name == "SCENE_GRAPH").unwrap();
        for (x, y, width) in [(40, 36, 40), (80, -6, 20), (120, 113, 10), (160, 40, 22)] {
            let river = format!(
                r#"<SplineRiverInstance position="vector({x},{y},0)" orientation="euler(0,0,0)"><points>
<point position="0,0,0" width="{width}"/><point position="0,1,20" width="16"/>
</points></SplineRiverInstance>"#
            );
            p.scene.insert_element_text(graph, river.as_bytes()).unwrap();
        }
        p.save(&dir, false, false).unwrap();
        let file = |n: usize| dir.join(format!("river_spline{n}.xml"));
        // Keep a harmless formatting difference so that regeneration cannot pass for moving the original file.
        let before = [0, 1, 2, 3].map(|n| {
            let text = std::fs::read_to_string(file(n)).unwrap().replace("/>", " />");
            std::fs::write(file(n), &text).unwrap();
            text
        });
        let mut p = super::TileProject::open(&dir).unwrap();
        let second = crate::river_files::rivers(&p.scene)[1];
        p.scene.remove(second).unwrap();
        p.save(&dir, false, false).unwrap();
        for (n, old) in [0, 2, 3].into_iter().enumerate() {
            assert_eq!(std::fs::read_to_string(file(n)).unwrap(), before[old]);
        }
        assert_eq!(std::fs::read_to_string(file(3)).unwrap(), "<SEGMENTED_SPLINE/>\r\n");
    }

    #[test]
    fn a_save_elsewhere_keeps_the_files_of_the_rivers_that_were_not_edited() {
        let tmp = tempfile::tempdir().unwrap();
        let raw = tmp.path().join("assembly_kit/raw_data");
        let (mut p, dir, _) = edited_tile(&raw, 30.0);
        let river = |x: u32| {
            let point = |z: u32| format!("        <point position=\"0,1,{z}\" width=\"40\"/>\n");
            format!(
                "<SplineRiverInstance position=\"vector({x},0,0)\" orientation=\"euler(0,0,0)\">\n    <points>\n{}{}    </points>\n\
                 </SplineRiverInstance>\n",
                point(0),
                point(20)
            )
        };
        let graph = p.scene.doc().elements().iter().position(|e| e.name == "SCENE_GRAPH").unwrap();
        for x in [40, 80, 120] {
            p.scene.insert_element_text(graph, river(x).as_bytes()).unwrap();
        }

        p.save(&dir, false, false).unwrap();
        let file = |dir: &std::path::Path, n: usize| std::fs::read_to_string(dir.join(format!("river_spline{n}.xml"))).unwrap();
        let made = file(&dir, 0);
        assert!(made.contains("x=\"20\""), "{made}");

        // Two files that say it in another way than the save would, as TEd's and a decompiled tile's do in their last digits; none of
        // the third.
        for n in 0..2 {
            std::fs::write(dir.join(format!("river_spline{n}.xml")), file(&dir, n).replace("y=\"0.8\"", "y=\"0.80001\"")).unwrap();
        }

        std::fs::remove_file(dir.join("river_spline2.xml")).unwrap();
        let mut p = super::TileProject::open(&dir).unwrap();
        let second = crate::river_files::rivers(&p.scene)[1];
        p.scene.set_attr(second, "position", "vector(90,0,0)");

        // over another tile with rivers
        let other = raw.join("terrain/tiles/battle/elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        for n in 0..5 {
            std::fs::write(other.join(format!("river_spline{n}.xml")), "theirs").unwrap();
        }

        p.save(&other, false, false).unwrap();
        assert_eq!(file(&other, 0), file(&dir, 0), "not edited: its own file, byte for byte");
        assert!(file(&other, 1).contains("x=\"45\"") && !file(&other, 1).contains("0.80001"), "edited: written");
        assert!(file(&other, 2).contains("x=\"60\""), "no file of its own: written");
        for n in 3..5 {
            assert_eq!(file(&other, n), "<SEGMENTED_SPLINE/>\r\n", "no river");
        }
    }

    #[test]
    fn heights_out_of_the_range_are_fitted_but_only_the_entrys_own_folder_writes_it() {
        let tmp = tempfile::tempdir().unwrap();
        let raw = tmp.path().join("assembly_kit/raw_data");
        let (mut p, dir, entry_file) = edited_tile(&raw, 80.0);
        let entry = std::fs::read(&entry_file).unwrap();
        let (_, msg) = p.save(&raw.join("terrain/tiles/battle/elsewhere"), false, false).unwrap();
        assert!(msg.contains("left the range") && msg.contains("scale 70.000000"), "{msg}");
        assert_eq!(std::fs::read(&entry_file).unwrap(), entry, "the tile's own entry is untouched");

        // Saved in place: the entry follows the heights.
        p.height_dirty = true;
        p.save(&dir, false, false).unwrap();
        let e = wce_formats::tile_entry::TileEntry::load(&entry_file).unwrap();
        assert!((e.variations()[0].min_height - 10.0).abs() < 1e-3 && (e.variations()[0].scale - 70.0).abs() < 1e-3);
    }

    #[test]
    fn a_map_at_another_density_than_the_entry_is_named() {
        use super::map_size_problem;
        // The kit's sizes: 8 x 8 at 128, a 27 x 32 mountain at 32, a 2 x 2 at 127.
        assert_eq!(map_size_problem("h", (8, 8), 128, (1280, 1280)), None);
        assert_eq!(map_size_problem("h", (27, 32), 32, (928, 1088)), None);
        assert_eq!(map_size_problem("h", (2, 2), 127, (508, 508)), None);
        // No entry size: nothing to check.
        assert_eq!(map_size_problem("h", (0, 0), 128, (1280, 1280)), None);

        // A shared 10 x 10 tile whose entry says 64 and whose maps are at 128: the game built it twice as wide.
        let p = map_size_problem("height_map_0.png", (10, 10), 64, (1536, 1536)).unwrap();
        assert!(p.contains("want 768 x 768") && p.contains("fits density 128") && p.contains("2 times as wide"), "{p}");
        assert_eq!(super::fitting_density((10, 10), (1536, 1536)), Some(128));
        assert_eq!(super::fitting_density((10, 10), (768, 768)), Some(64));
        assert_eq!(super::fitting_density((10, 10), (1000, 1000)), None);
        assert_eq!(super::fitting_density((10, 10), (1200, 1200)), None, "100 does not divide 128");
        assert!(map_size_problem("h", (10, 10), 128, (768, 768)).unwrap().contains("0.5 times as wide"));
        assert!(map_size_problem("h", (10, 10), 64, (1000, 1000)).unwrap().contains("no density fits"));
        assert!(map_size_problem("h", (10, 10), 64, (1440, 1440)).unwrap().contains("does not divide 128"));
    }
}
