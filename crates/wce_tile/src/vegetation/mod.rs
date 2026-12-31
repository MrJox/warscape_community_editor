//! A tile's procedural vegetation as BOB generates it (stage C, docs/plans/tile_roundtrip.md) from the raw tile (heights, blend map, mask, the seeds
//! and static trees of tile.ted) and the Assembly Kit's vegetation parameters: the trees of `<category>.tree_list.bin` (static trees
//! included, converted per climate), the props, decals and VFX of `<category>_procedural_bmd_data.bin`, and the grass list.
//! docs/re/vegetation.md has the RE.

pub mod ca_map;
pub mod ca_xml;
pub mod generate;
pub mod grass;
pub mod height_alpha;
pub mod msvc_sort;
pub mod params;
pub mod static_cover;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use wce_formats::image_containers::TiffFile;

use crate::ted_scene::TedScene;
use crate::tile_project::TileProject;
use crate::world_transform::world_transform;

pub use generate::{Chosen, ListTree, TileInputs};
pub use params::GenerationParams;

/// The seeds of `<Vegetation>` in tile.ted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seeds {
    pub trees: u32,
    pub decals: u32,
    pub vfx: u32,

    /// Its vegetation is stable ([`STABLE_ATTR`]).
    pub stable: bool,
}

impl Seeds {
    /// One of its seeds as a generator takes it.
    pub fn of(self, value: u32) -> generate::Seed {
        generate::Seed { value, stable: self.stable }
    }
}

/// `wce_stable_vegetation="true"` on `<Vegetation>`: every point of the tile's generators draws from its own place ([`generate::Seed`]), not
/// from the draws before it as in BOB, so an edit changes only what is by it. The editor's own (its exports have it; TEd's files and BOB's
/// lists do not).
pub const STABLE_ATTR: &str = "wce_stable_vegetation";

pub fn seeds(scene: &TedScene) -> Option<Seeds> {
    let doc = scene.doc();
    let &elem = doc.elements_named("Vegetation").first()?;
    let get = |name: &str| doc.get(elem, name).and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
    let stable = doc.get(elem, STABLE_ATTR).as_deref() == Some("true");
    Some(Seeds { trees: get("generation_seed"), decals: get("decal_generation_seed"), vfx: get("vfx_generation_seed"), stable })
}

/// `<Grass generation_seed>` of tile.ted.
pub fn grass_seed(scene: &TedScene) -> Option<u32> {
    let doc = scene.doc();
    let &elem = doc.elements_named("Grass").first()?;
    doc.get(elem, "generation_seed").and_then(|v| v.trim().parse::<u32>().ok())
}

/// The Assembly Kits a tile's parameters are looked for in: the one of the `raw_data` it is under, then the game's.
fn param_kits(project: &TileProject) -> impl Iterator<Item = PathBuf> + '_ {
    project.raw_root.as_ref().and_then(|raw| raw.parent()).map(Path::to_path_buf).into_iter().chain(project.game_kit.clone())
}

/// The kit (its folder) whose vegetation parameters a tile without its own uses (`TileProject::game_kit`): the first of `roots` (`raw_data`
/// folders, `wce_tile::sources::kit_raw_roots`: the projects' kit layout, then every Assembly Kit in the settings' order) that has them. The
/// packs have none (the exported tiles carry their tree lists).
pub fn params_kit(roots: &[PathBuf]) -> Option<PathBuf> {
    roots.iter().filter_map(|raw| raw.parent()).find(|kit| kit_params_dir(kit).is_some()).map(Path::to_path_buf)
}

/// The Assembly Kit's `max_grass.xml` for a tile (BOB names it `<raw>/terrain/...`; the kit has it in working_data).
pub fn grass_params_path(project: &TileProject) -> Option<PathBuf> {
    param_kits(project)
        .flat_map(|kit| ["working_data", "raw_data"].map(|d| kit.join(d).join("terrain/vegetation/battle/grass/max_grass.xml")))
        .find(|p| p.is_file())
}

/// Whether points are in or near the exclusion polygons ([`exclusions`]): a bounding box per polygon first, then the polygon.
pub struct ExclusionTest {
    polys: Vec<((f32, f32), (f32, f32), Vec<(f32, f32)>)>,
    margin: f32,
}

impl ExclusionTest {
    /// `margin`: how near the outline a point outside counts (the generator's frame).
    pub fn new(polys: Vec<Vec<(f32, f32)>>, margin: f32) -> Self {
        let polys = polys
            .into_iter()
            .map(|p| {
                let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
                for &(x, z) in &p {
                    lo = (lo.0.min(x - margin), lo.1.min(z - margin));
                    hi = (hi.0.max(x + margin), hi.1.max(z + margin));
                }
                (lo, hi, p)
            })
            .collect();
        Self { polys, margin }
    }

    /// Whether (x, z) (the generator's frame) is in a polygon or within the margin of its outline: [`static_trees_for`]'s test with room
    /// for a position computed another way (in f64, or from the editor's index).
    pub fn near(&self, x: f32, z: f32) -> bool {
        let margin = self.margin;
        self.polys.iter().any(|(lo, hi, p)| {
            if x < lo.0 || x > hi.0 || z < lo.1 || z > hi.1 {
                return false;
            }

            generate::point_in(p, x, z)
                || (0..p.len()).any(|i| {
                    let (a, b) = (p[i], p[(i + 1) % p.len()]);
                    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
                    let len2 = dx * dx + dz * dz;
                    let t = if len2 > 0.0 { (((x - a.0) * dx + (z - a.1) * dz) / len2).clamp(0.0, 1.0) } else { 0.0 };
                    (x - (a.0 + t * dx)).hypot(z - (a.1 + t * dz)) <= margin
                })
        })
    }
}

/// The `VegetationExclusionPolygonInstance` outlines in the generator's frame, which is tile.ted's scene (x, z); hidden ones too.
pub fn exclusions(scene: &TedScene) -> Vec<Vec<(f32, f32)>> {
    exclusion_outlines(scene).into_iter().map(|(_, p)| p).collect()
}

/// [`exclusions`] with their elements.
pub fn exclusion_outlines(scene: &TedScene) -> Vec<(usize, Vec<(f32, f32)>)> {
    let doc = scene.doc();
    let mut out = vec![];
    for &elem in doc.elements_named("VegetationExclusionPolygonInstance") {
        let w = world_transform(scene, elem);
        let points: Vec<(f32, f32)> = scene
            .polygon_points(elem)
            .into_iter()
            .filter_map(|p| scene.point_position(p))
            .map(|v| {
                let p = w.position + w.rotation * v;
                (p.x as f32, p.z as f32)
            })
            .collect();
        if points.len() >= 3 {
            out.push((elem, points));
        }
    }

    out
}

/// The Assembly Kit's `working_data/BattleTerrain/vegetation` for a tile.
pub fn params_dir(project: &TileProject) -> Option<PathBuf> {
    param_kits(project).find_map(|kit| kit_params_dir(&kit))
}

/// A kit's `working_data/BattleTerrain/vegetation`, when it has one.
pub fn kit_params_dir(kit: &Path) -> Option<PathBuf> {
    let dir = kit.join("working_data").join("BattleTerrain").join("vegetation");
    dir.is_dir().then_some(dir)
}

/// What a FASTBIN tree or grass list's x and z are multiplied by to be metres. Three Kingdoms' lists (tree lists of its version 3 layout,
/// grass lists of version 2) hold the tile's scene units as its BMD does, `unit` a metre in a battle tile, and their z is the scene's;
/// Attila's hold metres, z from the tile's far edge. A campaign tile's (a unit below 1) are taken as they are: not known.
pub fn list_xz_to_metres(three_kingdoms: bool, unit: f64) -> f64 {
    if three_kingdoms && unit >= 1.0 { 1.0 / unit } else { 1.0 }
}

/// The subtiles generation may use: all of them without a mask, else the mask's '1's (row-major, width first), as BOB stores them: (x,
/// height - 1 - y).
pub fn cells(width: u32, height: u32, mask: &str) -> HashSet<(i32, i32)> {
    let bits = mask.as_bytes();
    let mut out = HashSet::new();
    for x in 0..width {
        for y in 0..height {
            let valid = bits.is_empty() || bits.get((y * width + x) as usize) == Some(&b'1');
            if valid {
                out.insert((x as i32, (height - 1 - y) as i32));
            }
        }
    }

    out
}

pub fn read_blend_map(path: &Path) -> Result<(usize, usize, Vec<f32>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let tif = TiffFile::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let n = tif.width as usize * tif.height as usize;
    if tif.samples_per_pixel != 16 || tif.bits_per_sample != 16 || tif.pixels.len() < n * 32 {
        return Err(format!("{}: not 16 samples of 16 bits", path.display()));
    }

    // As the heights: BOB's image conversion multiplies by 1 / 65535.
    let blend = tif.pixels.as_chunks::<2>().0[..n * 16].iter().map(|b| f32::from(u16::from_le_bytes(*b)) * (1.0 / 65535.0)).collect();
    Ok((tif.width as usize, tif.height as usize, blend))
}

/// The cells of the tile's links that blend with the neighbour (`build_height_alpha_map`): the link's tile set has a linking tile (in the
/// kit's `_settings.xml`), the test is not `TLT_NOT_EQUALS` and the link doesn't have `no_offline_blend`.
fn blending_links(entry: &wce_formats::tile_entry::TileEntry, settings: Option<&Path>) -> Vec<(i32, i32)> {
    let links = entry.links();
    if links.is_empty() {
        return vec![];
    }

    let Some(doc) = settings.and_then(|p| std::fs::read(p).ok()).and_then(|b| wce_formats::xml_doc::XmlDoc::parse(b).ok()) else {
        return vec![];
    };
    let linking: HashSet<String> = doc
        .elements()
        .iter()
        .enumerate()
        .filter(|(i, e)| e.name == "TILE_SET" && doc.get(*i, "linking_tile").is_some_and(|t| !t.is_empty()))
        .filter_map(|(i, _)| doc.get(i, "name"))
        .collect();
    links
        .iter()
        .filter(|l| linking.contains(&l.link_set) && l.test != "TLT_NOT_EQUALS" && !l.no_offline_blend)
        .map(|l| (l.x, l.y))
        .collect()
}

/// The generator's inputs from a raw tile ([`tile_input_source`], then [`TileInputSource::build`]).
pub fn tile_inputs(project: &TileProject) -> Result<TileInputs, String> {
    tile_input_source(project)?.build()
}

/// What a raw tile's generator inputs are made from, copied out of the project as they are ([`tile_input_source`]): made into the
/// inputs ([`TileInputSource::build`]) elsewhere, on a job's thread (the blend map's 16 values a pixel made floats took 40 ms of the
/// editor's frame at each start of the grass or the trees).
pub struct TileInputSource {
    entry: wce_formats::tile_entry::TileEntry,
    variation: usize,
    raw: Vec<u16>,
    size: (usize, usize),
    blend: BlendSource,
    exclusions: Vec<Vec<(f32, f32)>>,
    settings: Option<std::path::PathBuf>,
}

/// The blend map of a [`TileInputSource`]: the painted one's weights, or the file to read.
enum BlendSource {
    Painted(usize, usize, Vec<u16>),
    File(std::path::PathBuf),
}

/// A raw tile's [`TileInputSource`]: its entry (refitted to the heights' range, as the next save writes it), the heights quantized so,
/// the painted blend map's weights (else its file), its exclusion polygons and the tile database's `_settings.xml`.
///
/// # Errors
///
/// No entry, variation or height map, or the scene does not read.
pub fn tile_input_source(project: &TileProject) -> Result<TileInputSource, String> {
    let entry = project.entry.as_ref().ok_or("no tile database entry")?;
    let variation = project.variation.ok_or("no tile variation")?;
    let hf = project.height.as_ref().ok_or("no height map")?;
    let size = (hf.width() as usize, hf.height() as usize);

    // The heights as the next save writes them: in the range they are fitted to, which the entry then has.
    wce_foundation::wce_prof!("veg.inputs");
    let (min, scale) = hf.fit_range();
    let raw = hf.quantized(min, scale);
    let mut entry = entry.clone();
    if (min, scale) != (hf.min_height(), hf.scale()) {
        entry.set_height_range(variation, min, scale);
    }

    // The painted blend map when the tile has one in memory (as the next save writes it).
    let blend = match &project.blend {
        // Copied on the pool: 16 weights a pixel, most of a 40 ms frame after a stroke on a city's map.
        Some(b) => {
            BlendSource::Painted(b.width() as usize, b.height() as usize, b.weights().par_iter().with_min_len(1 << 16).copied().collect())
        }
        None => BlendSource::File(project.dir.join("blend_map.tif")),
    };

    // The tile database's `_settings.xml`, next to the entry's TILES folder.
    let settings = entry.file().parent().and_then(Path::parent).map(|d| d.join("_settings.xml"));
    let exclusions = exclusions(&*project.variation_scene()?);
    Ok(TileInputSource { entry, variation, raw, size, blend, exclusions, settings })
}

impl TileInputSource {
    /// The tile's exclusion polygons (x, z).
    #[must_use]
    pub fn exclusions(&self) -> &[Vec<(f32, f32)>] {
        &self.exclusions
    }

    /// The generator's inputs.
    ///
    /// # Errors
    ///
    /// The blend map does not read or is not the height map's size, or [`tile_inputs_from`]'s.
    pub fn build(self) -> Result<TileInputs, String> {
        let (map_w, map_h) = self.size;
        let (bw, bh, blend) = match self.blend {
            BlendSource::Painted(w, h, v) => (w, h, v.iter().map(|&v| f32::from(v) * (1.0 / 65535.0)).collect()),
            BlendSource::File(path) => read_blend_map(&path)?,
        };

        if (bw, bh) != (map_w, map_h) {
            return Err(format!("blend_map.tif is {bw}x{bh}, the height map {map_w}x{map_h}"));
        }

        tile_inputs_from(&self.entry, self.variation, &self.raw, self.size, blend, self.exclusions, self.settings.as_deref())
    }
}

/// The generator's inputs from a raw tile's parts: its entry and variation, `height_map_0`'s samples (`size` = width, height), the blend
/// map's 16 values per pixel (0..1, as [`read_blend_map`] gives them), the exclusion polygons ([`exclusions`]) and the tile database's
/// `_settings.xml` (for the links that blend).
///
/// # Errors
///
/// The entry has no such variation, or the blend map is not the height map's size.
pub fn tile_inputs_from(
    entry: &wce_formats::tile_entry::TileEntry,
    variation: usize,
    height: &[u16],
    size: (usize, usize),
    blend: Vec<f32>,
    exclusions: Vec<Vec<(f32, f32)>>,
    settings: Option<&Path>,
) -> Result<TileInputs, String> {
    let variation = entry.variations().get(variation).cloned().ok_or("no tile variation")?;
    let (min, scale) = (variation.min_height as f32, variation.scale as f32);
    let (map_w, map_h) = size;
    if height.len() != map_w * map_h || blend.len() != map_w * map_h * 16 {
        return Err(format!("the height map is {map_w}x{map_h} but has {} samples, the blend map {} values", height.len(), blend.len()));
    }

    // BOB's image conversion multiplies by 1 / 65535 (dividing is an ulp off in places).
    let heights = height.iter().map(|&h| (f32::from(h) * (1.0 / 65535.0)) * scale + min).collect();
    let cells = cells(entry.width(), entry.height(), &entry.mask());
    let height_alpha = height_alpha::HeightAlpha::build(
        entry.width(),
        entry.height(),
        variation.raw_data_tri_density,
        &cells,
        &blending_links(entry, settings),
    );
    let tg = entry.texture_group();
    Ok(TileInputs {
        heights,
        blend,
        map_w,
        map_h,
        cells_x: entry.width(),
        cells_y: entry.height(),
        tri_density: variation.raw_data_tri_density,
        texture_groups: vec![tg.red, tg.green, tg.blue, tg.alpha],
        cells,
        height_alpha,
        render_scale: 2.0,
        exclusion_y: exclusions.iter().map(|p| p.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &(_, y)| (lo.min(y), hi.max(y)))).collect(),
        exclusions,
        candidate_cache: Default::default(),
    })
}

/// The generated trees of a category's tree list (no static trees), in BOB's order.
pub fn generated_trees(
    inputs: &TileInputs,
    params: &GenerationParams,
    category: usize,
    seeds: Seeds,
    model_exists: &dyn Fn(&str) -> bool,
) -> Vec<ListTree> {
    tree_list(inputs, params, category, seeds, &[], model_exists)
}

/// A category's tree list as BOB writes it: the generated trees and the static ones (`statics`, from [`static_trees`]) converted for the
/// category, in the list's order.
pub fn tree_list(
    inputs: &TileInputs,
    params: &GenerationParams,
    category: usize,
    seeds: Seeds,
    statics: &[StaticTree],
    model_exists: &dyn Fn(&str) -> bool,
) -> Vec<ListTree> {
    let density = params.densities.get(category).map_or(0.0, |d| d.trees);
    let name = params.categories.get(category).map(String::as_str).unwrap_or_default();
    let statics: Vec<Chosen> = statics.iter().map(|s| static_chosen(params, name, s, model_exists)).collect();
    let chosen = generate::generate_with(params, inputs, category, params::TREE | params::PROP, seeds.of(seeds.trees), density, &statics);
    generate::to_tree_list(inputs, &chosen, model_exists)
}

/// A category's generated trees before BOB adds the static ones: the tree list made again for other static trees ([`Self::tree_list`])
/// without running the generator. The generator depends on the heights, the painting, the exclusion polygons, the seed and the category,
/// never on the static trees (they are added to its map after it), so the editor keeps this while those stay the same.
pub struct GeneratedTrees {
    live: ca_map::CaMap<ca_map::Vec2Key, Chosen>,
    category: String,

    /// The inputs it was generated from, without the painting and the candidates (the list's heights and frame are all it reads).
    inputs: TileInputs,
}

impl std::fmt::Debug for GeneratedTrees {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeneratedTrees").field("category", &self.category).field("chosen", &self.live.len()).finish_non_exhaustive()
    }
}

impl GeneratedTrees {
    /// The tree generator's map of a category (as [`tree_list`] makes it).
    pub fn generate(mut inputs: TileInputs, params: &GenerationParams, category: usize, seeds: Seeds) -> Self {
        let density = params.densities.get(category).map_or(0.0, |d| d.trees);
        let live = generate::generate_map(params, &inputs, category, params::TREE | params::PROP, seeds.of(seeds.trees), density);
        inputs.blend = vec![];
        inputs.candidate_cache = Default::default();
        let category = params.categories.get(category).cloned().unwrap_or_default();
        Self { live, category, inputs }
    }

    /// The exclusion polygons it was generated with (those [`static_trees_for`] collects the static trees by).
    pub fn exclusions(&self) -> &[Vec<(f32, f32)>] {
        &self.inputs.exclusions
    }

    /// The tree list with `statics` added: what [`tree_list`] gives for them.
    pub fn tree_list(&self, params: &GenerationParams, statics: &[StaticTree], model_exists: &dyn Fn(&str) -> bool) -> Vec<ListTree> {
        let statics: Vec<Chosen> = statics.iter().map(|s| static_chosen(params, &self.category, s, model_exists)).collect();
        generate::to_tree_list(&self.inputs, &generate::with_statics(self.live.clone(), &statics), model_exists)
    }
}

/// A category's tree list (as [`tree_list`]) and the tree generator's props (the first part of [`generated_props`]) from one run of the
/// tree generator: BOB runs it twice with the same category, mask, seed and density, which give the same map (the generator depends on
/// nothing else), and the tree list's static trees are added to a copy of it. Each `None` when not asked for.
pub fn trees_and_props(
    inputs: &TileInputs,
    params: &GenerationParams,
    category: usize,
    seeds: Seeds,
    statics: &[StaticTree],
    model_exists: &dyn Fn(&str) -> bool,
    trees: bool,
    props: bool,
) -> (Option<Vec<ListTree>>, Option<Vec<generate::ListProp>>) {
    if !trees && !props {
        return (None, None);
    }

    let density = params.densities.get(category).map_or(0.0, |d| d.trees);
    let live = generate::generate_map(params, inputs, category, params::TREE | params::PROP, seeds.of(seeds.trees), density);
    let props = props.then(|| {
        let chosen: Vec<Chosen> = live.iter().map(|(_, c)| c.clone()).collect();
        generate::to_prop_list(inputs, &chosen)
    });

    let trees = trees.then(|| {
        let name = params.categories.get(category).map(String::as_str).unwrap_or_default();
        let statics: Vec<Chosen> = statics.iter().map(|s| static_chosen(params, name, s, model_exists)).collect();
        generate::to_tree_list(inputs, &generate::with_statics(live, &statics), model_exists)
    });

    (trees, props)
}

/// Fills the tile's candidate cache ([`TileInputs::candidate_cache`]) for every generator of the categories (trees and props, decals, VFX:
/// each seed and density once), on the thread pool, so that the categories' generators, run side by side, find their points made.
pub fn prepare_candidates(inputs: &TileInputs, params: &GenerationParams, seeds: Seeds) {
    use rayon::prelude::*;
    let mut keys: Vec<(u32, f32)> = vec![];
    for d in &params.densities {
        for key in [(seeds.trees, d.trees), (seeds.decals, d.trees), (seeds.vfx, d.vfx)] {
            if !keys.iter().any(|k| k.0 == key.0 && k.1.to_bits() == key.1.to_bits()) {
                keys.push(key);
            }
        }
    }

    keys.par_iter().for_each(|&(seed, density)| {
        let _ = generate::cached_candidates(inputs, density, &mut generate::Rand(seed));
    });
}

/// The decal generator's props of a category (the second part of [`generated_props`]), grouped with the tree generator's `props` by key.
pub fn with_decals(
    inputs: &TileInputs,
    params: &GenerationParams,
    category: usize,
    seeds: Seeds,
    props: Vec<generate::ListProp>,
) -> Vec<generate::ListProp> {
    let d = params.densities.get(category).copied().unwrap_or_default();
    let decals =
        generate::to_decal_list(inputs, &generate::generate(params, inputs, category, params::DECAL, seeds.of(seeds.decals), d.trees));
    by_key(props.into_iter().chain(decals), |p| p.key.clone())
}

/// A `VEGETATION_INSTANCE` BOB adds to every tree list (FUN_1003f390), in the generator's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct StaticTree {
    /// `species.variant` (`beech.beech_f`).
    pub key: String,
    pub x: f32,
    pub y: f32,

    /// The instance's world y.
    pub height: f32,

    /// `scale` (1 when missing).
    pub size: f32,

    /// `surface_mode` is `MSM_FREEFORM`.
    pub freeform: bool,
}

/// `QTU::TedEntity::world_transform`'s translation, in BOB's float arithmetic (QtToolUtility): each element's local matrix from its
/// `position` and `orientation` (`sscanf` floats; `FUN_100af1e0` for the rotation; unit scale, as a `scale` that isn't `vector(..)` leaves
/// it), and the world matrix as the parent's times the local one, the products summed left to right.
fn ted_world_position(scene: &TedScene, elem: usize) -> [f32; 3] {
    let w = crate::world_transform::ted_world_matrix_f32(scene, elem);
    [w[3], w[7], w[11]]
}

/// The `VEGETATION_INSTANCE`s BOB leaves out of the game: those whose world position is in no `VegetationExclusionPolygonInstance` (every
/// one when the tile has none; see `static_trees`). The same test as BOB's, a bounding box per polygon first. Document order.
pub fn trees_outside_exclusions(scene: &TedScene) -> Vec<usize> {
    let polys = exclusions(scene)
        .into_iter()
        .map(|p| {
            let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
            for &(x, z) in &p {
                lo = (lo.0.min(x), lo.1.min(z));
                hi = (hi.0.max(x), hi.1.max(z));
            }

            (lo, hi, p)
        })
        .collect::<Vec<_>>();

    let doc = scene.doc();
    (0..doc.elements().len())
        .filter(|&e| doc.elements()[e].name == "VEGETATION_INSTANCE")
        .filter(|&e| {
            let [x, _, z] = ted_world_position(scene, e);
            !polys.iter().any(|(lo, hi, p)| x >= lo.0 && x <= hi.0 && z >= lo.1 && z <= hi.1 && generate::point_in(p, x, z))
        })
        .collect()
}

/// The tile's static trees as BOB collects them: only when the tile has a `VegetationExclusionPolygonInstance`, every `VEGETATION_INSTANCE`
/// (hidden ones too) whose world position is inside one of the exclusion polygons, the first one at a position; in the order of that
/// position map (a CA map), which is the order BOB adds them to each list in.
pub fn static_trees(scene: &TedScene, inputs: &TileInputs) -> Vec<StaticTree> {
    static_trees_for(scene, &inputs.exclusions)
}

/// [`static_trees`] by the exclusion polygons alone ([`TileInputSource::exclusions`]: before the inputs are made).
pub fn static_trees_for(scene: &TedScene, exclusions: &[Vec<(f32, f32)>]) -> Vec<StaticTree> {
    let doc = scene.doc();
    if doc.elements_named("VegetationExclusionPolygonInstance").is_empty() {
        return vec![];
    }

    // Read and tested on the pool (55 ms of a frame on western_city_rome), then put in the map in the document's order.
    let trees = doc.elements_named("VEGETATION_INSTANCE").par_chunks(256).flat_map_iter(|elems| {
        let mut matrices = crate::world_transform::SiblingMatricesF32::default();
        elems.iter().filter_map(move |&elem| {
            let w = matrices.world(scene, elem);
            let [x, y, z] = [w[3], w[7], w[11]];
            if !exclusions.iter().any(|poly| generate::point_in(poly, x, z)) {
                return None;
            }

            let size = doc.get(elem, "scale").and_then(|s| wce_formats::c_num::strtod(s.trim())).map_or(1.0, |v| v as f32);
            Some(StaticTree {
                key: doc.get(elem, "key").unwrap_or_default(),
                x,
                y: z,
                height: y,
                size,
                freeform: doc.get(elem, "surface_mode").as_deref() == Some("MSM_FREEFORM"),
            })
        })
    });
    let mut map: ca_map::CaMap<ca_map::Vec2Key, StaticTree> = ca_map::CaMap::default();
    for st in trees.collect::<Vec<_>>() {
        map.insert(ca_map::Vec2Key(st.x, st.y), st);
    }

    map.iter().map(|(_, s)| s.clone()).collect()
}

/// FUN_1003fb00: a static tree as the category's list has it. The key goes through the category's `per_climate_tree_conversions.xml` table
/// (lower case: a converted key is lower case, an unconverted one keeps its case); the model is `shrubs\<species>\<variant>` if that exists,
/// else `trees\<species>\<variant>` (also when neither does: the list writer then leaves it out).
fn static_chosen(params: &GenerationParams, category: &str, s: &StaticTree, model_exists: &dyn Fn(&str) -> bool) -> Chosen {
    let split = |key: &str| match key.split_once('.') {
        Some((a, b)) => (a.to_owned(), b.to_owned()),
        None => (key.to_owned(), key.to_owned()),
    };

    let (mut species, mut variant) = split(&s.key);
    if let Some(table) = params.conversions.get(&category.to_lowercase())
        && let Some(new) = table.get(&format!("{}.{}", species.to_lowercase(), variant.to_lowercase()))
    {
        (species, variant) = split(new);
    }

    let shrub = format!("shrubs\\{species}\\{variant}");
    let model = if model_exists(&format!("battleterrain/vegetation/{shrub}.rigid_model_v2")) {
        shrub
    } else {
        format!("trees\\{species}\\{variant}")
    };
    Chosen {
        model,
        x: s.x,
        y: s.y,
        size: s.size,
        min_separation: 0.0,
        grouping_probability: 0.0,
        grouping_radius: 0.0,
        width: 0.0,
        group: String::new(),
        include_in_outfield: false,
        kind: params::TREE,
        height: s.height,
        freeform: s.freeform,
    }
}

/// The static trees as a list of a game without vegetation parameters (Rome 2: no categories, no conversions), in the list frame: the
/// model `trees\<species>\<variant>` (the folder of the older lists' paths, `battleterrain\vegetation\trees\shrubs\<variant>` for the key
/// `shrubs.<variant>`), else `shrubs\<species>\<variant>` when only that exists; trees without a model are left out.
pub fn static_tree_list(inputs: &TileInputs, statics: &[StaticTree], model_exists: &dyn Fn(&str) -> bool) -> Vec<ListTree> {
    let chosen = statics
        .iter()
        .map(|s| {
            let (species, variant) = s.key.split_once('.').unwrap_or((&s.key, &s.key));
            let tree = format!("trees\\{species}\\{variant}");
            let shrub = format!("shrubs\\{species}\\{variant}");
            let path = |m: &str| format!("battleterrain/vegetation/{}.rigid_model_v2", m.replace('\\', "/")).to_lowercase();
            let model = if !model_exists(&path(&tree)) && model_exists(&path(&shrub)) { shrub } else { tree };
            Chosen {
                model,
                x: s.x,
                y: s.y,
                size: s.size,
                min_separation: 0.0,
                grouping_probability: 0.0,
                grouping_radius: 0.0,
                width: 0.0,
                group: String::new(),
                include_in_outfield: false,
                kind: params::TREE,
                height: s.height,
                freeform: s.freeform,
            }
        })
        .collect::<Vec<_>>();
    generate::to_tree_list(inputs, &chosen, model_exists)
}

/// The generated props of a category (the props of its `_procedural_bmd_data`): the tree generator's props, then the decal generator's
/// decals (props of type 1), grouped by key ([`by_key`]). The decal generator runs with the decal seed but the trees' density
/// (`max_trees_per_metre_squared`, not `max_decals`), as BOB does.
pub fn generated_props(inputs: &TileInputs, params: &GenerationParams, category: usize, seeds: Seeds) -> Vec<generate::ListProp> {
    let d = params.densities.get(category).copied().unwrap_or_default();
    let props = generate::to_prop_list(
        inputs,
        &generate::generate(params, inputs, category, params::TREE | params::PROP, seeds.of(seeds.trees), d.trees),
    );
    let decals =
        generate::to_decal_list(inputs, &generate::generate(params, inputs, category, params::DECAL, seeds.of(seeds.decals), d.trees));
    by_key(props.into_iter().chain(decals), |p| p.key.clone())
}

/// Entries grouped by key, each key's in the order they were added, as BOB's marker tables hold them. The keys go in the order they first
/// appear; the writer (`wce_tile_io::attila::stage_c`) puts them in BOB's `MARKER_TABLE` order (`compile::marker_table_order`). The
/// order has no effect in the game.
fn by_key<T>(items: impl Iterator<Item = T>, key: impl Fn(&T) -> String) -> Vec<T> {
    let mut groups: Vec<(String, Vec<T>)> = vec![];
    for item in items {
        let k = key(&item);
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, v)) => v.push(item),
            None => groups.push((k, vec![item])),
        }
    }

    groups.into_iter().flat_map(|(_, v)| v).collect()
}

/// The generated VFX of a category (the particle emitters of its `_procedural_bmd_data`): the VFX generator, with the tile's VFX seed and
/// the category's `max_vfx_per_metre_squared`.
pub fn generated_vfx(inputs: &TileInputs, params: &GenerationParams, category: usize, seeds: Seeds) -> Vec<generate::ListVfx> {
    let density = params.densities.get(category).map_or(0.0, |d| d.vfx);
    let chosen = generate::generate(params, inputs, category, params::VFX, seeds.of(seeds.vfx), density);
    by_key(generate::to_vfx_list(inputs, &chosen).into_iter(), |v| v.key.clone())
}

/// Exclusion polygons that keep `points` (x, z) in the game: BOB leaves out a placed tree outside every exclusion polygon
/// ([`trees_outside_exclusions`]), so generated plants (a river's reeds) need some round them. The points are grouped by squares of
/// `cell`, and each group gets its convex outline grown by `pad` (an octagon round each point): small shapes hugging the plants, so
/// that little else of the game's own vegetation is kept off. Counter-clockwise, in the points' units.
pub fn cover_polygons(points: &[[f64; 2]], cell: f64, pad: f64) -> Vec<Vec<[f64; 2]>> {
    let mut groups: std::collections::BTreeMap<(i64, i64), Vec<[f64; 2]>> = std::collections::BTreeMap::new();
    for p in points.iter().filter(|p| p[0].is_finite() && p[1].is_finite()) {
        let key = ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
        let g = groups.entry(key).or_default();
        for k in 0..8 {
            let a = std::f64::consts::FRAC_PI_4 * f64::from(k);
            g.push([p[0] + pad * a.cos(), p[1] + pad * a.sin()]);
        }
    }

    groups.into_values().map(convex_hull).filter(|h| h.len() >= 3).collect()
}

/// The convex hull of points, counter-clockwise (Andrew's monotone chain), collinear points left out.
pub(crate) fn convex_hull(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }

    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<[f64; 2]> = vec![];
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &[f64; 2]>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
                hull.pop();
            }

            hull.push(p);
        }

        hull.pop();
    }

    hull
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_polygons_hold_every_point_in_small_shapes() {
        // Two reed beds along a bank 40 m apart, and one reed alone.
        let mut pts = (0..20).map(|k| [f64::from(k) * 0.9, 0.3 * f64::from(k % 3)]).collect::<Vec<_>>();
        pts.extend((0..10).map(|k| [40.0 + f64::from(k), 5.0]));
        pts.push([-30.0, -30.0]);
        let polys = cover_polygons(&pts, 12.0, 1.5);
        assert!(polys.len() >= 3 && polys.len() <= 6, "{} polygons", polys.len());
        let f32s = polys.iter().map(|p| p.iter().map(|q| (q[0] as f32, q[1] as f32)).collect::<Vec<_>>()).collect::<Vec<_>>();
        for p in &pts {
            assert!(f32s.iter().any(|poly| generate::point_in(poly, p[0] as f32, p[1] as f32)), "{p:?} uncovered");
        }

        // Small: none much over a cell grown by the pad.
        for poly in &polys {
            let (lo, hi) = poly.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), q| {
                ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])])
            });
            assert!(hi[0] - lo[0] <= 15.1 && hi[1] - lo[1] <= 15.1);
        }

        // Far from any point: not covered.
        assert!(!f32s.iter().any(|poly| generate::point_in(poly, 25.0, 30.0)));
    }

    #[test]
    fn a_tree_outside_every_exclusion_polygon_is_left_out() {
        let tile = |polygon: &str| {
            format!(
                "<project version=\"16\">\n    <scene>\n        <SCENE_GRAPH name=\"root\" position=\"vector(0,0,0)\" orientation=\"euler(0,0,0)\">\n            <children>\n{polygon}                <VEGETATION_INSTANCE key=\"oak.oak_a\" name=\"in\" position=\"vector(10,0,10)\" orientation=\"euler(0,0,0)\"/>\n                <VEGETATION_INSTANCE key=\"oak.oak_a\" name=\"out\" position=\"vector(100,0,100)\" orientation=\"euler(0,0,0)\"/>\n            </children>\n        </SCENE_GRAPH>\n    </scene>\n</project>\n"
            )
        };
        let polygon = "                <VegetationExclusionPolygonInstance name=\"p\" position=\"vector(0,0,0)\" orientation=\"euler(0,0,0)\">\n                    <points>\n                        <point position=\"0,0,0\"/>\n                        <point position=\"20,0,0\"/>\n                        <point position=\"20,0,20\"/>\n                        <point position=\"0,0,20\"/>\n                    </points>\n                </VegetationExclusionPolygonInstance>\n";
        let scene = TedScene::parse(tile(polygon).into_bytes()).unwrap();
        let out = trees_outside_exclusions(&scene);
        assert_eq!(out.iter().map(|&e| scene.name(e)).collect::<Vec<_>>(), ["out"]);

        let none = TedScene::parse(tile("").into_bytes()).unwrap();
        assert_eq!(trees_outside_exclusions(&none).len(), 2, "without a polygon BOB keeps no manual tree");
    }
}
